//! Bilingual English + Greek (EN-EL) bundle format (`TZFB`) and code-switching recognizer.
//!
//! Combines a pruned English model (`en.tzf`), the Greek model (`el.tzf`), Silero VAD, and `tinylid`
//! into a single loadable bundle (`en-el.tzfb`) with three decoding strategies:
//! - `BilingualMode::VadLid`: VAD-segmented `tinylid` routing (fastest for inter-sentence switches).
//! - `BilingualMode::DualFusion`: parallel EN + EL full-context decoding with timestamp alignment,
//!   script filtering, and `tinylid` overlap resolution.
//! - `BilingualMode::Adaptive` (recommended default): fast single-pass primary decoding with
//!   VAD speech-gap detection that invokes the secondary model only on uncovered speech spans
//!   (handling zero-pause intra-sentence code-switching) or uncertain segments.

#[cfg(feature = "std")]
use std::collections::BTreeMap;
#[cfg(feature = "std")]
use std::path::Path;

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::lid;
use crate::vad::{CHUNK as VAD_CHUNK, Vad, VadState};
use crate::{DEFAULT_BEAM, Files, Models, SAMPLE_RATE, Transcription, Word};

/// A recognized word tagged with its detected language (`"en"` or `"el"`).
#[derive(Clone, Debug, PartialEq)]
pub struct BilingualWord {
    pub text: String,
    pub start: f32,
    pub end: f32,
    pub join: bool,
    pub lang: String,
}

/// Decoding strategy for bilingual EN+EL recognition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BilingualMode {
    /// Split on VAD pauses and route each segment via fast `tinylid` to one model.
    VadLid,
    /// Run both EN and EL models (in parallel when threads >= 2) and fuse words by timestamps,
    /// filtering cross-script bleed and resolving overlapping spans with `tinylid`.
    DualFusion,
    /// Run fast `tinylid` + primary model per VAD segment; if `tinylid` is uncertain or the primary
    /// model leaves uncovered VAD speech gaps (intra-sentence code-switching), run the secondary
    /// model on those spans and fuse.
    Adaptive,
}

/// Loaded bilingual English + Greek bundle (`en-el.tzfb`).
pub struct BilingualModels {
    pub en: Models,
    pub el: Models,
    pub lid: lid::Model,
    pub vad: Vad,
    threads: usize,
}

#[cfg(feature = "std")]
fn parse_tzfb(bytes: &[u8]) -> Result<BTreeMap<String, &[u8]>, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"TZFB" {
        return Err("not a TZFB bundle file".into());
    }
    let ver = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if ver != 1 {
        return Err(format!("unsupported TZFB version: {ver}"));
    }
    let count = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let mut pos = 12usize;
    let mut map = BTreeMap::new();
    for _ in 0..count {
        if pos + 2 > bytes.len() {
            return Err("truncated TZFB header".into());
        }
        let nlen = u16::from_le_bytes(bytes[pos..pos + 2].try_into().unwrap()) as usize;
        pos += 2;
        if pos + nlen + 8 > bytes.len() {
            return Err("truncated TZFB entry".into());
        }
        let name = core::str::from_utf8(&bytes[pos..pos + nlen])
            .map_err(|_| "invalid utf-8 in TZFB entry name".to_string())?
            .to_string();
        pos += nlen;
        let dlen = u64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        if pos + dlen > bytes.len() {
            return Err("truncated TZFB payload".into());
        }
        map.insert(name, &bytes[pos..pos + dlen]);
        pos += dlen;
    }
    Ok(map)
}

fn has_ascii_alpha(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_alphabetic())
}

fn has_greek_alpha(s: &str) -> bool {
    s.chars().any(|c| ('\u{0370}'..='\u{03FF}').contains(&c) || ('\u{1F00}'..='\u{1FFF}').contains(&c))
}

fn is_digits_only(s: &str) -> bool {
    let mut any_digit = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            any_digit = true;
        } else if c.is_alphabetic() {
            return false;
        }
    }
    any_digit
}

#[cfg(feature = "std")]
impl BilingualModels {
    /// Load from an in-memory `.tzfb` bundle.
    pub fn load_bundle(bytes: &[u8]) -> Result<Self, String> {
        let blobs = parse_tzfb(bytes)?;
        let en_bytes = blobs.get("en.tzf").ok_or("TZFB missing en.tzf")?;
        let el_bytes = blobs.get("el.tzf").ok_or("TZFB missing el.tzf")?;
        let vad_bytes = blobs.get("silero_vad.onnx").ok_or("TZFB missing silero_vad.onnx")?;
        let lid_bytes = blobs.get("tinylid.bin").ok_or("TZFB missing tinylid.bin")?;

        let en = Models::load(Files { asr: en_bytes, vad: vad_bytes })
            .map_err(|e| format!("load en.tzf: {e}"))?;
        let el = Models::load(Files { asr: el_bytes, vad: vad_bytes })
            .map_err(|e| format!("load el.tzf: {e}"))?;
        let mut lid = lid::Model::from_bytes(lid_bytes)
            .map_err(|e| format!("load tinylid.bin: {e}"))?;
        lid.set_vad(vad_bytes).map_err(|e| format!("lid set_vad: {e}"))?;
        let vad = Vad::from_onnx(vad_bytes).map_err(|e| format!("load vad: {e}"))?;
        Ok(Self { en, el, lid, vad, threads: 1 })
    }

    /// Load from a `.tzfb` file on disk.
    pub fn load_bundle_file<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("read bundle: {e}"))?;
        Self::load_bundle(&bytes)
    }

    /// Configure thread count for EN, EL, and LID models.
    pub fn set_threads(&mut self, threads: usize) {
        self.threads = threads.max(1);
        self.en.set_threads(self.threads);
        self.el.set_threads(self.threads);
        self.lid.set_threads(self.threads);
    }

    /// Run a single model over `pcm` and return timestamped `BilingualWord`s offset by `offset_sec`.
    fn run_single(&self, lang: &str, pcm: &[f32], offset_sec: f32, beam: usize) -> Vec<BilingualWord> {
        let m = if lang == "en" { &self.en } else { &self.el };
        let mut tr = match Transcription::new(m, lang, beam) {
            Ok(t) => t,
            Err(_) => return Vec::new(),
        };
        const CHUNK: usize = 16_000;
        let mut words = Vec::new();
        for c in pcm.chunks(CHUNK) {
            tr.push(c);
            while let Some(piece) = tr.next() {
                for w in piece {
                    words.push(to_bw(w, lang, offset_sec));
                }
            }
        }
        tr.finish();
        while let Some(piece) = tr.next() {
            for w in piece {
                words.push(to_bw(w, lang, offset_sec));
            }
        }
        words
    }

    /// Compute Silero VAD speech probabilities per 512-sample (32 ms) chunk.
    fn vad_probs(&self, pcm: &[f32]) -> Vec<f32> {
        let mut st = VadState::new();
        let n_chunks = pcm.len() / VAD_CHUNK;
        let mut probs = Vec::with_capacity(n_chunks);
        for i in 0..n_chunks {
            let s = i * VAD_CHUNK;
            probs.push(self.vad.chunk(&mut st, &pcm[s..s + VAD_CHUNK]));
        }
        probs
    }

    /// Extract speech segments `(start_sample, end_sample)` from VAD probabilities.
    fn vad_segments(&self, probs: &[f32], total_len: usize, min_silence_ms: usize, pad_ms: usize) -> Vec<(usize, usize)> {
        if probs.is_empty() {
            return if total_len == 0 { vec![] } else { vec![(0, total_len)] };
        }
        let chunk_ms = (VAD_CHUNK * 1000) / SAMPLE_RATE as usize; // 32 ms
        let min_sil_chunks = (min_silence_ms / chunk_ms).max(1);
        let pad_samples = (pad_ms * SAMPLE_RATE as usize) / 1000;

        let mut in_speech = false;
        let mut seg_start = 0usize;
        let mut sil_run = 0usize;
        let mut segs = Vec::new();

        for (i, &p) in probs.iter().enumerate() {
            if !in_speech {
                if p >= 0.35 {
                    in_speech = true;
                    seg_start = i * VAD_CHUNK;
                    sil_run = 0;
                }
            } else if p < 0.20 {
                sil_run += 1;
                if sil_run >= min_sil_chunks {
                    let seg_end = (i + 1 - sil_run) * VAD_CHUNK;
                    segs.push((seg_start, seg_end));
                    in_speech = false;
                    sil_run = 0;
                }
            } else {
                sil_run = 0;
            }
        }
        if in_speech {
            segs.push((seg_start, total_len));
        }
        if segs.is_empty() {
            return vec![(0, total_len)];
        }
        let mut padded: Vec<(usize, usize)> = Vec::new();
        for (s, e) in segs {
            let ps = s.saturating_sub(pad_samples);
            let pe = (e + pad_samples).min(total_len);
            if let Some(last) = padded.last_mut() {
                if ps <= last.1 {
                    last.1 = last.1.max(pe);
                    continue;
                }
            }
            padded.push((ps, pe));
        }
        padded
    }

    /// Fast classification of a speech span between `"en"` and `"el"` using `tinylid` `Mode::Fast`
    /// (~8-15x faster than `Mode::Exact` on short segments).
    fn classify_span(&self, full_pcm: &[f32], t0: f32, t1: f32, min_ctx_sec: f32) -> (String, f32) {
        let sr = SAMPLE_RATE as f32;
        let mut s0 = (t0 * sr).max(0.0) as usize;
        let mut s1 = (t1 * sr).min(full_pcm.len() as f32) as usize;
        let min_len = (min_ctx_sec * sr) as usize;
        if s1 <= s0 {
            return ("en".into(), 0.5);
        }
        if s1 - s0 < min_len {
            let mid = (s0 + s1) / 2;
            s0 = mid.saturating_sub(min_len / 2);
            s1 = (s0 + min_len).min(full_pcm.len());
        }
        // Cap at 8 seconds for fast LID (plenty for EN vs EL)
        let max_len = 8 * SAMPLE_RATE as usize;
        if s1 - s0 > max_len {
            s1 = s0 + max_len;
        }
        let slice = &full_pcm[s0..s1];
        let probs = self.lid.predict_parallel(slice, lid::Mode::Fast);
        let r = self.lid.restrict(&probs, &["en", "el"]);
        let mut p_en = 0.0f32;
        let mut p_el = 0.0f32;
        for (i, code) in self.lid.languages().iter().enumerate() {
            if code == "en" {
                p_en = r[i];
            } else if code == "el" {
                p_el = r[i];
            }
        }
        let sum = p_en + p_el;
        if sum > 1e-6 {
            if p_en >= p_el {
                ("en".into(), p_en / sum)
            } else {
                ("el".into(), p_el / sum)
            }
        } else {
            ("en".into(), 0.5)
        }
    }

    /// Transcribe 16 kHz mono float32 audio using the chosen bilingual strategy.
    pub fn transcribe(&self, pcm: &[f32], mode: BilingualMode, beam: usize) -> Vec<BilingualWord> {
        let beam = if beam == 0 { DEFAULT_BEAM } else { beam };
        match mode {
            BilingualMode::VadLid => self.transcribe_vad_lid(pcm, beam),
            BilingualMode::DualFusion => self.transcribe_dual_fusion(pcm, beam),
            BilingualMode::Adaptive => self.transcribe_adaptive(pcm, beam),
        }
    }

    fn transcribe_vad_lid(&self, pcm: &[f32], beam: usize) -> Vec<BilingualWord> {
        let probs = self.vad_probs(pcm);
        let segs = self.vad_segments(&probs, pcm.len(), 180, 120);
        let mut out = Vec::new();
        for (s, e) in segs {
            let t0 = s as f32 / SAMPLE_RATE as f32;
            let t1 = e as f32 / SAMPLE_RATE as f32;
            let (lang, _p) = self.classify_span(pcm, t0, t1, 0.8);
            let words = self.run_single(&lang, &pcm[s..e], t0, beam);
            out.extend(words);
        }
        out
    }

    fn transcribe_dual_fusion(&self, pcm: &[f32], beam: usize) -> Vec<BilingualWord> {
        let (en_words, el_words) = if self.threads >= 2 {
            std::thread::scope(|s| {
                let h_en = s.spawn(|| self.run_single("en", pcm, 0.0, beam));
                let h_el = s.spawn(|| self.run_single("el", pcm, 0.0, beam));
                (h_en.join().unwrap_or_default(), h_el.join().unwrap_or_default())
            })
        } else {
            (self.run_single("en", pcm, 0.0, beam), self.run_single("el", pcm, 0.0, beam))
        };
        self.fuse_words(pcm, en_words, el_words)
    }

    fn transcribe_adaptive(&self, pcm: &[f32], beam: usize) -> Vec<BilingualWord> {
        let probs = self.vad_probs(pcm);
        let segs = self.vad_segments(&probs, pcm.len(), 200, 220);
        let mut all_words = Vec::new();

        for (s, e) in segs {
            let t0 = s as f32 / SAMPLE_RATE as f32;
            let t1 = e as f32 / SAMPLE_RATE as f32;
            let seg_pcm = &pcm[s..e];
            let (primary, p_primary) = self.classify_span(pcm, t0, t1, 0.8);
            let secondary = if primary == "en" { "el" } else { "en" };

            let primary_words = self.run_single(&primary, seg_pcm, t0, beam);

            // Check for uncovered VAD speech gaps inside [s, e]
            let gaps = find_uncovered_gaps(&probs, s, e, &primary_words, 0.36);

            if p_primary >= 0.93 && gaps.is_empty() {
                // High-confidence monolingual segment with full speech coverage -> fast single pass
                all_words.extend(primary_words);
            } else if p_primary < 0.80 {
                // Mixed / accented-ambiguous segment -> run secondary on full segment and fuse
                let secondary_words = self.run_single(secondary, seg_pcm, t0, beam);
                let (en_w, el_w) = if primary == "en" {
                    (primary_words, secondary_words)
                } else {
                    (secondary_words, primary_words)
                };
                all_words.extend(self.fuse_words(pcm, en_w, el_w));
            } else {
                // Run secondary ONLY on uncovered speech gaps, bracketed with 200ms digital silence
                let audio_pad = (0.06 * SAMPLE_RATE as f32) as usize;
                let sil_pad = (0.20 * SAMPLE_RATE as f32) as usize;
                let sil_sec = sil_pad as f32 / SAMPLE_RATE as f32;
                let mut secondary_words = Vec::new();
                for (gs, ge) in gaps {
                    let g0 = gs as f32 / SAMPLE_RATE as f32;
                    let g1 = ge as f32 / SAMPLE_RATE as f32;
                    let (gap_lang, gap_p) = self.classify_span(pcm, g0, g1, 0.6);
                    // Only veto secondary ASR if tinylid is strongly confident the gap is primary
                    if gap_lang == primary && gap_p > 0.78 {
                        continue;
                    }
                    let ps = gs.saturating_sub(audio_pad).max(s);
                    let pe = (ge + audio_pad).min(e);
                    let mut buf = vec![0.0f32; sil_pad + (pe - ps) + sil_pad];
                    buf[sil_pad..sil_pad + (pe - ps)].copy_from_slice(&pcm[ps..pe]);
                    let gt0 = ps as f32 / SAMPLE_RATE as f32 - sil_sec;
                    let sw = self.run_single(secondary, &buf, gt0, beam);
                    secondary_words.extend(sw);
                }
                let (en_w, el_w) = if primary == "en" {
                    (primary_words, secondary_words)
                } else {
                    (secondary_words, primary_words)
                };
                all_words.extend(self.fuse_words(pcm, en_w, el_w));
            }
        }
        all_words.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(core::cmp::Ordering::Equal));
        all_words
    }

    /// Fuse EN and EL timestamped word streams:
    /// 1. Drop Latin-only words emitted by `el.tzf` (which has 104 Latin BPE loanword tokens and can
    ///    partially echo English words alongside `en.tzf`).
    /// 2. Resolve any time-overlapping clusters via fast `tinylid` on that span.
    /// 3. Drop cross-language numeric/duplicate collisions (e.g. `el` emitting `"8"` right next to `en`'s `"Eight"`).
    fn fuse_words(&self, full_pcm: &[f32], en_words: Vec<BilingualWord>, el_words: Vec<BilingualWord>) -> Vec<BilingualWord> {
        // Filter out pure-Latin echoes from the Greek model when fusing with English
        let el_words: Vec<BilingualWord> = el_words
            .into_iter()
            .filter(|w| !has_ascii_alpha(&w.text) || has_greek_alpha(&w.text))
            .collect();

        if en_words.is_empty() {
            return el_words;
        }
        if el_words.is_empty() {
            return en_words;
        }

        let mut keep_en = vec![true; en_words.len()];
        let mut keep_el = vec![true; el_words.len()];

        // Drop a standalone digit word from one model if the other model emitted a word within ±0.25s
        for (j, gw) in el_words.iter().enumerate() {
            if is_digits_only(&gw.text) {
                if en_words.iter().any(|ew| ew.end >= gw.start - 0.25 && ew.start <= gw.end + 0.25) {
                    keep_el[j] = false;
                }
            }
        }
        for (i, ew) in en_words.iter().enumerate() {
            if is_digits_only(&ew.text) {
                if el_words.iter().enumerate().any(|(j, gw)| keep_el[j] && gw.end >= ew.start - 0.25 && gw.start <= ew.end + 0.25) {
                    keep_en[i] = false;
                }
            }
        }

        // Build overlap graph: mark each (i, j) where active en_words[i] and el_words[j] overlap
        let mut en_conf = vec![false; en_words.len()];
        let mut el_conf = vec![false; el_words.len()];
        for (i, ew) in en_words.iter().enumerate() {
            if !keep_en[i] { continue; }
            for (j, gw) in el_words.iter().enumerate() {
                if !keep_el[j] { continue; }
                let ov = ew.end.min(gw.end) - ew.start.max(gw.start);
                if ov > 0.04 {
                    en_conf[i] = true;
                    el_conf[j] = true;
                }
            }
        }

        // Group contiguous conflicting spans (within 0.35s) and vote once per conflict cluster
        let mut conflict_spans: Vec<(f32, f32)> = Vec::new();
        for (i, ew) in en_words.iter().enumerate() {
            if en_conf[i] {
                conflict_spans.push((ew.start, ew.end));
            }
        }
        for (j, gw) in el_words.iter().enumerate() {
            if el_conf[j] {
                conflict_spans.push((gw.start, gw.end));
            }
        }
        conflict_spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
        let mut merged_conflicts: Vec<(f32, f32)> = Vec::new();
        for (s, e) in conflict_spans {
            if let Some(last) = merged_conflicts.last_mut() {
                if s <= last.1 + 0.35 {
                    last.1 = last.1.max(e);
                    continue;
                }
            }
            merged_conflicts.push((s, e));
        }

        for (cs, ce) in merged_conflicts {
            let (winner, _p) = self.classify_span(full_pcm, cs, ce, 0.8);
            for (i, ew) in en_words.iter().enumerate() {
                if en_conf[i] && ew.end > cs - 0.01 && ew.start < ce + 0.01 && winner != "en" {
                    keep_en[i] = false;
                }
            }
            for (j, gw) in el_words.iter().enumerate() {
                if el_conf[j] && gw.end > cs - 0.01 && gw.start < ce + 0.01 && winner != "el" {
                    keep_el[j] = false;
                }
            }
        }

        let mut merged = Vec::new();
        for (i, w) in en_words.into_iter().enumerate() {
            if keep_en[i] {
                merged.push(w);
            }
        }
        for (j, w) in el_words.into_iter().enumerate() {
            if keep_el[j] {
                merged.push(w);
            }
        }
        merged.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(core::cmp::Ordering::Equal));
        merged
    }
}

fn to_bw(w: Word, lang: &str, offset_sec: f32) -> BilingualWord {
    BilingualWord {
        text: w.text,
        start: w.start + offset_sec,
        end: w.end + offset_sec,
        join: w.join,
        lang: lang.to_string(),
    }
}

/// Find contiguous VAD-active speech regions inside `[seg_start, seg_end]` that have no
/// word coverage for at least `min_gap_sec`.
fn find_uncovered_gaps(
    probs: &[f32],
    seg_start: usize,
    seg_end: usize,
    words: &[BilingualWord],
    min_gap_sec: f32,
) -> Vec<(usize, usize)> {
    let c0 = seg_start / VAD_CHUNK;
    let c1 = (seg_end / VAD_CHUNK).min(probs.len());
    let sr = SAMPLE_RATE as f32;
    let min_gap_chunks = ((min_gap_sec * sr) as usize / VAD_CHUNK).max(1);

    let mut gaps = Vec::new();
    let mut run_start: Option<usize> = None;

    for c in c0..c1 {
        let is_speech = probs[c] >= 0.35;
        let t_mid = (c * VAD_CHUNK + VAD_CHUNK / 2) as f32 / sr;
        let covered = words.iter().any(|w| t_mid >= w.start - 0.15 && t_mid <= w.end + 0.15);
        if is_speech && !covered {
            if run_start.is_none() {
                run_start = Some(c);
            }
        } else if let Some(rs) = run_start.take() {
            if c - rs >= min_gap_chunks {
                gaps.push((rs * VAD_CHUNK, c * VAD_CHUNK));
            }
        }
    }
    if let Some(rs) = run_start {
        if c1 - rs >= min_gap_chunks {
            gaps.push((rs * VAD_CHUNK, c1 * VAD_CHUNK));
        }
    }
    // Merge nearby gaps (< 0.35s apart)
    let merge_dist = (0.35 * sr) as usize;
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (gs, ge) in gaps {
        if let Some(last) = merged.last_mut() {
            if gs <= last.1 + merge_dist {
                last.1 = last.1.max(ge);
                continue;
            }
        }
        merged.push((gs, ge));
    }
    merged
}

/// Format bilingual words into plain text.
pub fn format_words(words: &[BilingualWord]) -> String {
    let mut out = String::new();
    for w in words {
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_script_helpers() {
        assert!(has_ascii_alpha("Hello"));
        assert!(!has_ascii_alpha("Καλημέρα"));
        assert!(has_greek_alpha("Καλημέρα"));
        assert!(!has_greek_alpha("Hello"));
        assert!(is_digits_only("8"));
        assert!(is_digits_only("2026."));
        assert!(!is_digits_only("8-core"));
    }

    #[test]
    fn test_format_words() {
        let words = vec![
            BilingualWord { text: "Γεια".into(), start: 0.0, end: 0.3, join: false, lang: "el".into() },
            BilingualWord { text: "world!".into(), start: 0.4, end: 0.8, join: false, lang: "en".into() },
        ];
        assert_eq!(format_words(&words), "Γεια world!");
    }

    #[test]
    fn test_tzfb_roundtrip_header() {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"TZFB");
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(b"test");
        buf.extend_from_slice(&3u64.to_le_bytes());
        buf.extend_from_slice(b"abc");
        let m = parse_tzfb(&buf).unwrap();
        assert_eq!(m.get("test").copied(), Some(&b"abc"[..]));
    }
}
