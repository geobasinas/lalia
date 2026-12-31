//! Warm in-process TinyASR EN+EL engine loaded from `en-el.tzfb`.

use std::path::PathBuf;
use std::time::Instant;

use tinyasr::bilingual::{BilingualMode, BilingualModels, format_words};

#[allow(dead_code)]
pub struct TranscribeResult {
    pub text: String,
    pub audio_sec: f32,
    pub infer_ms: u32,
    pub xrt: f32,
    pub has_el: bool,
    pub has_en: bool,
}

pub fn find_bundle_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("TINYASR_BUNDLE") {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return Some(pb);
        }
    }
    let candidates = [
        PathBuf::from("en-el.tzfb"),
        PathBuf::from("models/en-el.tzfb"),
        PathBuf::from("../models/en-el.tzfb"),
    ];
    for c in candidates {
        if c.exists() {
            return Some(c);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for rel in ["en-el.tzfb", "models/en-el.tzfb", "../models/en-el.tzfb"] {
                let p = dir.join(rel);
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }
    None
}

#[cfg(feature = "embed-model")]
static EMBEDDED_BUNDLE: &[u8] = include_bytes!("../../models/en-el.tzfb");

pub fn load_warm_engine() -> Result<BilingualModels, String> {
    if let Some(path) = find_bundle_path() {
        let mut m = BilingualModels::load_bundle_file(&path)?;
        m.set_threads(4);
        return Ok(m);
    }

    #[cfg(feature = "embed-model")]
    {
        let mut m = BilingualModels::load_bundle(EMBEDDED_BUNDLE)?;
        m.set_threads(4);
        return Ok(m);
    }

    #[cfg(not(feature = "embed-model"))]
    Err("en-el.tzfb not found (place next to exe or set TINYASR_BUNDLE)".to_string())
}

pub fn run_transcribe(models: &BilingualModels, pcm: &[f32], mode: BilingualMode) -> TranscribeResult {
    let audio_sec = pcm.len() as f32 / 16_000.0;
    let t0 = Instant::now();
    // beam=8 explores 2x more hypotheses than default (4) for better accented EN + EL accuracy
    let words = models.transcribe(pcm, mode, 8);
    let infer_sec = t0.elapsed().as_secs_f32().max(0.001);
    let has_el = words.iter().any(|w| w.lang == "el");
    let has_en = words.iter().any(|w| w.lang == "en");
    let text = format_words(&words);
    TranscribeResult {
        text,
        audio_sec,
        infer_ms: (infer_sec * 1000.0).round() as u32,
        xrt: audio_sec / infer_sec,
        has_el,
        has_en,
    }
}
