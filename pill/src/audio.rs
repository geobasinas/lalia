//! Real-time microphone capture via `cpal`, downmixing to mono and resampling to 16 kHz f32,
//! while maintaining a 16-bar RMS level history for the floating pill waveform.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};

pub const TARGET_SR: u32 = 16_000;
pub const WAVEFORM_BARS: usize = 16;

#[derive(Clone)]
pub struct SharedAudio {
    pub samples_16k: Arc<Mutex<Vec<f32>>>,
    pub levels: Arc<Mutex<[f32; WAVEFORM_BARS]>>,
    pub paused: Arc<AtomicBool>,
}

impl SharedAudio {
    pub fn new() -> Self {
        Self {
            samples_16k: Arc::new(Mutex::new(Vec::with_capacity(TARGET_SR as usize * 30))),
            levels: Arc::new(Mutex::new([0.08; WAVEFORM_BARS])),
            paused: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn set_paused(&self, p: bool) {
        self.paused.store(p, Ordering::Relaxed);
    }

    pub fn clear(&self) {
        self.paused.store(false, Ordering::Relaxed);
        if let Ok(mut s) = self.samples_16k.lock() {
            s.clear();
        }
        if let Ok(mut l) = self.levels.lock() {
            *l = [0.08; WAVEFORM_BARS];
        }
    }

    pub fn snapshot_levels(&self) -> [f32; WAVEFORM_BARS] {
        self.levels.lock().map(|l| *l).unwrap_or([0.08; WAVEFORM_BARS])
    }

    pub fn take_samples(&self) -> Vec<f32> {
        self.samples_16k
            .lock()
            .map(|mut s| std::mem::take(&mut *s))
            .unwrap_or_default()
    }
}

pub struct MicRecorder {
    _stream: Stream,
}

impl MicRecorder {
    pub fn start(shared: SharedAudio) -> Result<Self, String> {
        shared.clear();
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| "No microphone input device found".to_string())?;
        let config = device
            .default_input_config()
            .map_err(|e| format!("Default input config failed: {e}"))?;

        let channels = config.channels() as usize;
        let in_sr = config.sample_rate().0;
        let err_fn = |err| eprintln!("mic stream error: {err}");

        let stream = match config.sample_format() {
            SampleFormat::F32 => {
                let sh = shared.clone();
                device.build_input_stream(
                    &config.into(),
                    move |data: &[f32], _| push_interleaved(data, channels, in_sr, &sh),
                    err_fn,
                    None,
                )
            }
            SampleFormat::I16 => {
                let sh = shared.clone();
                device.build_input_stream(
                    &config.into(),
                    move |data: &[i16], _| {
                        let f: Vec<f32> = data.iter().map(|&v| v as f32 / 32768.0).collect();
                        push_interleaved(&f, channels, in_sr, &sh);
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::U16 => {
                let sh = shared.clone();
                device.build_input_stream(
                    &config.into(),
                    move |data: &[u16], _| {
                        let f: Vec<f32> = data.iter().map(|&v| (v as f32 - 32768.0) / 32768.0).collect();
                        push_interleaved(&f, channels, in_sr, &sh);
                    },
                    err_fn,
                    None,
                )
            }
            other => return Err(format!("Unsupported mic sample format: {other:?}")),
        }
        .map_err(|e| format!("Failed to open mic stream: {e}"))?;

        stream.play().map_err(|e| format!("Failed to start mic stream: {e}"))?;
        Ok(Self { _stream: stream })
    }
}

fn push_interleaved(data: &[f32], channels: usize, in_sr: u32, shared: &SharedAudio) {
    if data.is_empty() || channels == 0 || shared.paused.load(Ordering::Relaxed) {
        return;
    }
    let frames = data.len() / channels;
    let mut mono = Vec::with_capacity(frames);
    let mut sum_sq = 0.0f32;
    for i in 0..frames {
        let mut acc = 0.0f32;
        for c in 0..channels {
            acc += data[i * channels + c];
        }
        let v = acc / channels as f32;
        sum_sq += v * v;
        mono.push(v);
    }
    let rms = (sum_sq / frames.max(1) as f32).sqrt();
    let norm = (rms * 5.5).clamp(0.08, 1.0);

    if let Ok(mut lv) = shared.levels.lock() {
        lv.rotate_left(1);
        lv[WAVEFORM_BARS - 1] = norm;
    }

    // Remove any DC offset from Windows mic hardware before VAD/ASR
    let mean = mono.iter().copied().sum::<f32>() / mono.len().max(1) as f32;
    if mean.abs() > 1e-4 {
        for v in &mut mono {
            *v -= mean;
        }
    }

    // Anti-aliased Blackman-windowed sinc resampling to 16 kHz (eliminates high-frequency
    // aliasing from 44.1/48 kHz Windows mics that blurs s/sh/th/f consonants)
    if let Ok(mut out) = shared.samples_16k.lock() {
        if in_sr == TARGET_SR {
            out.extend_from_slice(&mono);
        } else {
            resample_windowed_sinc(&mono, in_sr, TARGET_SR, &mut out);
        }
    }
}

/// 16-tap Blackman-windowed sinc resampler with anti-aliasing cutoff at 0.90 * Nyquist(out_sr).
fn resample_windowed_sinc(input: &[f32], in_sr: u32, out_sr: u32, out: &mut Vec<f32>) {
    if input.is_empty() {
        return;
    }
    let ratio = in_sr as f64 / out_sr as f64;
    let out_len = ((input.len() as f64) / ratio) as usize;
    if out_len == 0 {
        return;
    }
    out.reserve(out_len);

    // Cutoff frequency relative to input sample rate (0.45 * out_sr / in_sr when downsampling)
    let cutoff = if ratio > 1.0 { 0.45 / ratio } else { 0.45 };
    let half_taps: isize = 8; // 16 taps total
    let pi = std::f64::consts::PI;

    for i in 0..out_len {
        let center = i as f64 * ratio;
        let base = center.floor() as isize;
        let mut acc = 0.0f64;
        let mut wsum = 0.0f64;

        for k in (1 - half_taps)..=half_taps {
            let idx = base + k;
            if idx < 0 || idx as usize >= input.len() {
                continue;
            }
            let x = center - idx as f64;
            let sinc = if x.abs() < 1e-9 {
                2.0 * cutoff
            } else {
                (2.0 * pi * cutoff * x).sin() / (pi * x)
            };
            // Blackman window over [-half_taps, +half_taps]
            let t = (x + half_taps as f64) / (2.0 * half_taps as f64);
            let win = if (0.0..=1.0).contains(&t) {
                0.42 - 0.5 * (2.0 * pi * t).cos() + 0.08 * (4.0 * pi * t).cos()
            } else {
                0.0
            };
            let w = sinc * win;
            acc += input[idx as usize] as f64 * w;
            wsum += w;
        }
        out.push(if wsum.abs() > 1e-9 { (acc / wsum) as f32 } else { 0.0 });
    }
}
