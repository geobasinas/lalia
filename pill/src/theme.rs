#![allow(dead_code)]
//! Official Radix Colors — Dark Gray scale + restrained pastel rose & cool sage accents
//! matching the minimalist floating dictation pill design.
use gpui::{Rgba, rgb};

pub const GRAY_1: u32 = 0x111111;  // Deepest recess
pub const GRAY_2: u32 = 0x191919;  // Pill body background
pub const GRAY_3: u32 = 0x222222;  // Subtle surface
pub const GRAY_4: u32 = 0x2a2a2a;  // Secondary circular button (Pause / Play)
pub const GRAY_5: u32 = 0x313131;  // Hovered secondary button
pub const GRAY_6: u32 = 0x3a3a3a;  // Subtle pill hairline border
pub const GRAY_7: u32 = 0x484848;  // Active border
pub const GRAY_8: u32 = 0x606060;  // Muted accent
pub const GRAY_9: u32 = 0x6e6e6e;  // Solid muted
pub const GRAY_10: u32 = 0x7b7b7b; // Paused waveform dots
pub const GRAY_11: u32 = 0xb4b4b4; // Secondary text
pub const GRAY_12: u32 = 0xeeeeee; // Crisp primary text & icons

/// Soft pastel rose for the Idle dot and Stop button surface.
pub const BLUSH: u32 = 0xe8b4b4;
pub const BLUSH_HOVER: u32 = 0xf0c4c4;

/// Cool sage-gray tint for active waveform bars.
pub const WAVE: u32 = 0xb8d4c6;
pub const WAVE_DIM: u32 = 0x7f968b;

#[inline]
pub fn c(hex: u32) -> Rgba {
    rgb(hex)
}
