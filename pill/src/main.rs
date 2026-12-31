#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod engine;
mod platform;
mod theme;
mod tray;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use gpui::{
    App, Bounds, Context, FontWeight, PathBuilder, Point, Render, Window,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowKind, WindowOptions, canvas,
    div, prelude::*, px, size,
};
use gpui_platform::application;
use tinyasr::bilingual::{BilingualMode, BilingualModels};

use crate::audio::{MicRecorder, SharedAudio, WAVEFORM_BARS};
use crate::theme::{
    BLUSH, BLUSH_HOVER, GRAY_2, GRAY_3, GRAY_4, GRAY_5, GRAY_6, GRAY_7, GRAY_8, GRAY_10, GRAY_11,
    GRAY_12, WAVE, WAVE_DIM, c,
};

const PILL_H: f32 = 36.0;
const W_IDLE: f32 = 164.0;
const W_ACTIVE: f32 = 278.0;
const W_TRANSCRIBING: f32 = 148.0;
const W_LOADING: f32 = 136.0;

#[derive(Clone, Debug, PartialEq)]
enum PillState {
    Loading,
    Idle,
    Recording,
    Paused,
    Transcribing,
    Error(String),
}

impl PillState {
    fn target_width(&self) -> f32 {
        match self {
            PillState::Idle => W_IDLE,
            PillState::Recording | PillState::Paused => W_ACTIVE,
            PillState::Transcribing => W_TRANSCRIBING,
            PillState::Loading => W_LOADING,
            PillState::Error(_) => W_ACTIVE,
        }
    }
}

struct PillView {
    state: PillState,
    mode: BilingualMode,
    engine: Arc<Mutex<Option<Arc<BilingualModels>>>>,
    shared_audio: SharedAudio,
    recorder: Option<MicRecorder>,
    rec_started: Option<Instant>,
    accumulated_ms: u64,
    levels: [f32; WAVEFORM_BARS],
    tick: u64,
    preview_locked: bool,
    last_scale: f32,
    last_width: f32,
    _hotkey: Option<platform::HotkeyHandle>,
    tray: Option<tray::TrayController>,
}

impl PillView {
    fn new(cx: &mut Context<Self>, preview: Option<String>) -> Self {
        let engine: Arc<Mutex<Option<Arc<BilingualModels>>>> = Arc::new(Mutex::new(None));
        let shared_audio = SharedAudio::new();

        let (initial_state, preview_locked, init_levels, init_ms) = match preview.as_deref() {
            Some("idle") => (PillState::Idle, true, [0.12; WAVEFORM_BARS], 0),
            Some("recording") => (
                PillState::Recording,
                true,
                [
                    0.18, 0.36, 0.24, 0.56, 0.32, 0.78, 0.96, 0.52, 0.74, 0.38, 0.50, 0.26, 0.62,
                    0.82, 0.44, 0.22,
                ],
                84_000,
            ),
            Some("paused") => (PillState::Paused, true, [0.12; WAVEFORM_BARS], 84_000),
            Some("transcribing") => (PillState::Transcribing, true, [0.25; WAVEFORM_BARS], 0),
            _ => (PillState::Loading, false, [0.10; WAVEFORM_BARS], 0),
        };

        let hotkey = if !preview_locked {
            platform::register_toggle_hotkey().ok()
        } else {
            None
        };
        let tray_ctrl = if !preview_locked {
            tray::TrayController::new().ok()
        } else {
            None
        };
        let hotkey_id = hotkey.as_ref().map(|h| h.id);

        if !preview_locked {
            let eng_ref = engine.clone();
            let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
            std::thread::spawn(move || match engine::load_warm_engine() {
                Ok(m) => {
                    if let Ok(mut guard) = eng_ref.lock() {
                        *guard = Some(Arc::new(m));
                    }
                    let _ = tx.send(Ok(()));
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            });

            cx.spawn(async move |this, cx| {
                let mut loaded = false;
                loop {
                    cx.background_executor().timer(Duration::from_millis(55)).await;
                    let load_res = if !loaded { rx.try_recv().ok() } else { None };
                    let mut hotkey_pressed = false;
                    if let Some(hid) = hotkey_id {
                        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
                            if ev.id == hid && ev.state == HotKeyState::Pressed {
                                hotkey_pressed = true;
                            }
                        }
                    }
                    let ok = this.update(cx, |view, cx| {
                        view.tick = view.tick.wrapping_add(1);
                        if let Some(res) = load_res {
                            loaded = true;
                            match res {
                                Ok(()) => view.state = PillState::Idle,
                                Err(e) => view.state = PillState::Error(e),
                            }
                        }
                        if hotkey_pressed {
                            view.toggle_start_or_stop(cx);
                        }
                        if let Some(t) = view.tray.as_ref() {
                            for act in t.poll_actions() {
                                match act {
                                    tray::TrayAction::ToggleRecording => {
                                        view.toggle_start_or_stop(cx)
                                    }
                                    tray::TrayAction::CycleMode => view.cycle_mode(cx),
                                    tray::TrayAction::Quit => cx.quit(),
                                }
                            }
                        }
                        let is_rec = view.state == PillState::Recording;
                        if let Some(t) = view.tray.as_mut() {
                            t.set_recording(is_rec);
                        }
                        if is_rec {
                            view.levels = view.shared_audio.snapshot_levels();
                        }
                        cx.notify();
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }

        Self {
            state: initial_state,
            mode: BilingualMode::Adaptive,
            engine,
            shared_audio,
            recorder: None,
            rec_started: None,
            accumulated_ms: init_ms,
            levels: init_levels,
            tick: 0,
            preview_locked,
            last_scale: 0.0,
            last_width: 0.0,
            _hotkey: hotkey,
            tray: tray_ctrl,
        }
    }

    fn elapsed_secs(&self) -> u64 {
        let live_ms = self
            .rec_started
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        (self.accumulated_ms + live_ms) / 1000
    }

    fn start_recording(&mut self, cx: &mut Context<Self>) {
        if self.preview_locked {
            return;
        }
        let ready = self.engine.lock().ok().and_then(|g| g.clone()).is_some();
        if !ready {
            return;
        }
        match MicRecorder::start(self.shared_audio.clone()) {
            Ok(rec) => {
                self.recorder = Some(rec);
                self.accumulated_ms = 0;
                self.rec_started = Some(Instant::now());
                self.state = PillState::Recording;
                cx.notify();
            }
            Err(e) => {
                self.state = PillState::Error(e);
                cx.notify();
            }
        }
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if self.preview_locked {
            return;
        }
        match self.state {
            PillState::Recording => {
                if let Some(t) = self.rec_started.take() {
                    self.accumulated_ms += t.elapsed().as_millis() as u64;
                }
                self.shared_audio.set_paused(true);
                self.state = PillState::Paused;
                cx.notify();
            }
            PillState::Paused => {
                self.shared_audio.set_paused(false);
                self.rec_started = Some(Instant::now());
                self.state = PillState::Recording;
                cx.notify();
            }
            _ => {}
        }
    }

    fn stop_and_transcribe(&mut self, cx: &mut Context<Self>) {
        if self.preview_locked {
            return;
        }
        self.recorder = None;
        self.rec_started = None;
        self.accumulated_ms = 0;
        let pcm = self.shared_audio.take_samples();
        if pcm.len() < 3200 {
            self.state = PillState::Idle;
            cx.notify();
            return;
        }
        let Some(models) = self.engine.lock().ok().and_then(|g| g.clone()) else {
            self.state = PillState::Error("Model not loaded".into());
            cx.notify();
            return;
        };
        let mode = self.mode;
        self.state = PillState::Transcribing;
        cx.notify();

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let res = engine::run_transcribe(&models, &pcm, mode);
            let _ = platform::copy_and_paste(&res.text);
            let _ = tx.send(());
        });

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(30)).await;
                if rx.try_recv().is_ok() {
                    let _ = this.update(cx, |view, cx| {
                        view.state = PillState::Idle;
                        cx.notify();
                    });
                    break;
                }
            }
        })
        .detach();
    }

    fn toggle_start_or_stop(&mut self, cx: &mut Context<Self>) {
        match self.state {
            PillState::Idle | PillState::Error(_) => self.start_recording(cx),
            PillState::Recording | PillState::Paused => self.stop_and_transcribe(cx),
            PillState::Loading | PillState::Transcribing => {}
        }
    }

    fn cycle_mode(&mut self, cx: &mut Context<Self>) {
        self.mode = match self.mode {
            BilingualMode::Adaptive => BilingualMode::VadLid,
            BilingualMode::VadLid => BilingualMode::DualFusion,
            BilingualMode::DualFusion => BilingualMode::Adaptive,
        };
        cx.notify();
    }

    fn mode_label(&self) -> &'static str {
        match self.mode {
            BilingualMode::Adaptive => "Auto",
            BilingualMode::VadLid => "VAD",
            BilingualMode::DualFusion => "Dual",
        }
    }
}

/// Crisp vector play triangle painted directly on the GPU canvas (razor-sharp at any DPI).
fn play_triangle_icon() -> impl IntoElement {
    canvas(
        |_bounds, _window, _cx| {},
        |bounds, _, window, _cx| {
            let x0 = bounds.origin.x + px(1.5);
            let y0 = bounds.origin.y;
            let w = bounds.size.width - px(1.5);
            let h = bounds.size.height;
            let mut pb = PathBuilder::fill();
            pb.move_to(Point { x: x0, y: y0 });
            pb.line_to(Point { x: x0 + w, y: y0 + h / 2.0 });
            pb.line_to(Point { x: x0, y: y0 + h });
            pb.close();
            if let Ok(path) = pb.build() {
                window.paint_path(path, c(GRAY_12));
            }
        },
    )
    .w(px(8.5))
    .h(px(9.5))
}

impl Render for PillView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target_w = self.state.target_width();
        let scale = window.scale_factor();
        if (target_w - self.last_width).abs() > 0.5 || (scale - self.last_scale).abs() > 0.01 {
            if (target_w - self.last_width).abs() > 0.5 {
                window.resize(size(px(target_w), px(PILL_H)));
            }
            self.last_width = target_w;
            self.last_scale = scale;
            platform::apply_windows_pill_shape(window, target_w, PILL_H);
        }

        let mode_chip = |cx: &mut Context<Self>, label: &'static str| {
            div()
                .id("mode-chip")
                .flex()
                .items_center()
                .justify_center()
                .h(px(20.0))
                .px(px(7.0))
                .rounded_full()
                .bg(c(GRAY_3))
                .border_1()
                .border_color(c(GRAY_6))
                .hover(|s| s.bg(c(GRAY_4)).border_color(c(GRAY_7)))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.cycle_mode(cx)))
                .child(
                    div()
                        .text_size(px(10.0))
                        .line_height(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(GRAY_11))
                        .child(label),
                )
        };

        // Subtle 6-dot drag grip using GPUI's native WindowControlArea::Drag (WM_NCHITTEST -> HTCAPTION)
        let drag_grip = || {
            let dot = || div().w(px(2.0)).h(px(2.0)).rounded_full().bg(c(GRAY_8));
            div()
                .flex()
                .items_center()
                .justify_center()
                .h_full()
                .pl(px(11.0))
                .pr(px(5.0))
                .window_control_area(WindowControlArea::Drag)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.5))
                        .child(div().flex().gap(px(2.5)).child(dot()).child(dot()))
                        .child(div().flex().gap(px(2.5)).child(dot()).child(dot()))
                        .child(div().flex().gap(px(2.5)).child(dot()).child(dot())),
                )
        };

        let mode_lbl = self.mode_label();

        let content = match &self.state {
            PillState::Loading => div()
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .px(px(12.0))
                .window_control_area(WindowControlArea::Drag)
                .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(c(GRAY_10)))
                .child(
                    div()
                        .text_size(px(11.5))
                        .line_height(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(GRAY_11))
                        .child("Loading EN+EL…"),
                )
                .into_any_element(),

            PillState::Idle => div()
                .flex()
                .size_full()
                .items_center()
                .pr(px(7.0))
                .child(drag_grip())
                .child(
                    div()
                        .id("dictate-btn")
                        .flex()
                        .items_center()
                        .h(px(26.0))
                        .px(px(6.0))
                        .gap(px(7.0))
                        .rounded_full()
                        .hover(|s| s.bg(c(GRAY_3)))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.start_recording(cx)))
                        .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(c(BLUSH)))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(c(GRAY_12))
                                .child("Dictate"),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
                .child(mode_chip(cx, mode_lbl))
                .into_any_element(),

            PillState::Recording | PillState::Paused => {
                let is_paused = self.state == PillState::Paused;
                let secs = self.elapsed_secs();
                let timer_str = format!("{:02}:{:02}", secs / 60, secs % 60);

                // Left: 16 crisp thin bars when recording, 16 crisp dots when paused
                let mut wave = div().flex().items_center().gap(px(2.0)).h(px(20.0));
                if is_paused {
                    for _ in 0..WAVEFORM_BARS {
                        wave = wave.child(
                            div()
                                .w(px(2.0))
                                .h(px(2.0))
                                .rounded_full()
                                .bg(c(GRAY_10)),
                        );
                    }
                } else {
                    for &lv in &self.levels {
                        let h = (3.0 + lv * 16.0).clamp(3.0, 19.0);
                        let col = if lv > 0.42 { c(WAVE) } else { c(WAVE_DIM) };
                        wave = wave.child(div().w(px(2.0)).h(px(h)).rounded_full().bg(col));
                    }
                }

                // Pause / Play circular button (Radix Gray 4)
                let pause_or_play = div()
                    .id("pause-play-btn")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded_full()
                    .bg(c(GRAY_4))
                    .hover(|s| s.bg(c(GRAY_5)))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx)))
                    .child(if is_paused {
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(play_triangle_icon())
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.5))
                            .child(div().w(px(2.5)).h(px(9.0)).rounded(px(1.0)).bg(c(GRAY_12)))
                            .child(div().w(px(2.5)).h(px(9.0)).rounded(px(1.0)).bg(c(GRAY_12)))
                    });

                // Stop circular button (soft pastel blush with dark rounded square)
                let stop_btn = div()
                    .id("stop-btn")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded_full()
                    .bg(c(BLUSH))
                    .hover(|s| s.bg(c(BLUSH_HOVER)))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.stop_and_transcribe(cx)))
                    .child(
                        div()
                            .w(px(9.0))
                            .h(px(9.0))
                            .rounded(px(2.0))
                            .bg(c(GRAY_2)),
                    );

                div()
                    .flex()
                    .size_full()
                    .items_center()
                    .justify_between()
                    .pr(px(5.0))
                    .gap(px(6.0))
                    .child(
                        // Entire left waveform + timer region is natively draggable via HTCAPTION
                        div()
                            .flex()
                            .flex_1()
                            .h_full()
                            .items_center()
                            .pl(px(14.0))
                            .gap(px(9.0))
                            .window_control_area(WindowControlArea::Drag)
                            .child(wave)
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(c(GRAY_12))
                                    .child(timer_str),
                            ),
                    )
                    .child(mode_chip(cx, mode_lbl))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(pause_or_play)
                            .child(stop_btn),
                    )
                    .into_any_element()
            }

            PillState::Transcribing => {
                let heights = [5.0f32, 10.0, 16.0, 9.0, 5.0];
                let phase = (self.tick / 3) as usize % heights.len();
                let mut mini_wave = div().flex().items_center().gap(px(2.5)).h(px(18.0));
                for i in 0..heights.len() {
                    let h = heights[(i + phase) % heights.len()];
                    let col = if h >= 10.0 { c(WAVE) } else { c(WAVE_DIM) };
                    mini_wave = mini_wave.child(div().w(px(2.0)).h(px(h)).rounded_full().bg(col));
                }
                div()
                    .flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(9.0))
                    .px(px(14.0))
                    .window_control_area(WindowControlArea::Drag)
                    .child(mini_wave)
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(GRAY_12))
                            .child("Transcribing"),
                    )
                    .into_any_element()
            }

            PillState::Error(msg) => {
                let short: String = msg.chars().take(28).collect();
                div()
                    .id("err-pill")
                    .flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .px(px(12.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state = PillState::Idle;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(c(GRAY_11))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(short),
                    )
                    .into_any_element()
            }
        };

        let pill = div()
            .id("floating-pill-root")
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(c(GRAY_2))
            .border_1()
            .border_color(c(GRAY_6))
            .child(content);

        #[cfg(target_os = "windows")]
        let pill = pill.font_family("Segoe UI Variable");

        pill
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let preview = args
        .iter()
        .position(|a| a == "--preview")
        .and_then(|i| args.get(i + 1))
        .cloned();

    let init_w = match preview.as_deref() {
        Some("idle") => W_IDLE,
        Some("recording") | Some("paused") => W_ACTIVE,
        Some("transcribing") => W_TRANSCRIBING,
        _ => W_LOADING,
    };

    application().run(move |cx: &mut App| {
        let bounds = if let Some(display) = cx.primary_display() {
            let db = display.bounds();
            let x = db.origin.x + (db.size.width - px(init_w)) / 2.0;
            let y = db.origin.y + db.size.height - px(PILL_H) - px(64.0);
            Bounds {
                origin: Point { x, y },
                size: size(px(init_w), px(PILL_H)),
            }
        } else {
            Bounds::centered(None, size(px(init_w), px(PILL_H)), cx)
        };

        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            is_movable: true,
            is_resizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };

        let preview_clone = preview.clone();
        cx.open_window(opts, move |window, cx| {
            platform::apply_windows_pill_shape(window, init_w, PILL_H);
            cx.new(|cx| PillView::new(cx, preview_clone))
        })
        .detach_and_log_err(cx);
    });
}
