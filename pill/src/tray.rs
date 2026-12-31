//! High-DPI native Windows system tray icon + context menu.
//!
//! Queries `GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem())` so Windows loads the exact
//! native pixel frame (16/20/24/32/48 px) from our multi-resolution `.ico` resources with zero
//! blurry bitmap upscaling, and swaps cleanly between Idle (ID 1) and Recording (ID 2).

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    ToggleRecording,
    CycleMode,
    Quit,
}

#[cfg(target_os = "windows")]
mod imp {
    use super::TrayAction;
    use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSMICON;

    pub struct TrayController {
        tray: TrayIcon,
        idle_icon: Icon,
        rec_icon: Icon,
        id_toggle: MenuId,
        id_mode: MenuId,
        id_quit: MenuId,
        last_rec: bool,
    }

    fn native_tray_icon_size() -> u32 {
        unsafe {
            let dpi = GetDpiForSystem();
            let sz = GetSystemMetricsForDpi(SM_CXSMICON, dpi);
            if sz > 0 { sz as u32 } else { 32 }
        }
    }

    impl TrayController {
        pub fn new() -> Result<Self, String> {
            let sz = native_tray_icon_size();
            let idle_icon = Icon::from_resource(1, Some((sz, sz)))
                .map_err(|e| format!("load idle tray icon: {e}"))?;
            let rec_icon = Icon::from_resource(2, Some((sz, sz)))
                .unwrap_or_else(|_| idle_icon.clone());

            let item_toggle = MenuItem::new("Record / Stop  (Ctrl+Alt+Space)", true, None);
            let item_mode = MenuItem::new("Switch Mode  (Auto / VAD / Dual)", true, None);
            let item_quit = MenuItem::new("Quit Lalia", true, None);

            let id_toggle = item_toggle.id().clone();
            let id_mode = item_mode.id().clone();
            let id_quit = item_quit.id().clone();

            let menu = Menu::new();
            let _ = menu.append(&item_toggle);
            let _ = menu.append(&item_mode);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&item_quit);

            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("Lalia — EN + EL (Ctrl+Alt+Space)")
                .with_icon(idle_icon.clone())
                .build()
                .map_err(|e| format!("tray build: {e}"))?;

            Ok(Self {
                tray,
                idle_icon,
                rec_icon,
                id_toggle,
                id_mode,
                id_quit,
                last_rec: false,
            })
        }

        pub fn set_recording(&mut self, recording: bool) {
            if recording == self.last_rec {
                return;
            }
            self.last_rec = recording;
            let icon = if recording {
                self.rec_icon.clone()
            } else {
                self.idle_icon.clone()
            };
            let _ = self.tray.set_icon(Some(icon));
            let tip = if recording {
                "Lalia — Recording…"
            } else {
                "Lalia — EN + EL (Ctrl+Alt+Space)"
            };
            let _ = self.tray.set_tooltip(Some(tip));
        }

        pub fn poll_actions(&self) -> Vec<TrayAction> {
            let mut actions = Vec::new();
            while let Ok(ev) = MenuEvent::receiver().try_recv() {
                if ev.id == self.id_toggle {
                    actions.push(TrayAction::ToggleRecording);
                } else if ev.id == self.id_mode {
                    actions.push(TrayAction::CycleMode);
                } else if ev.id == self.id_quit {
                    actions.push(TrayAction::Quit);
                }
            }
            while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = ev
                {
                    actions.push(TrayAction::ToggleRecording);
                }
            }
            actions
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::TrayAction;

    pub struct TrayController;

    impl TrayController {
        pub fn new() -> Result<Self, String> {
            Ok(Self)
        }
        pub fn set_recording(&mut self, _recording: bool) {}
        pub fn poll_actions(&self) -> Vec<TrayAction> {
            Vec::new()
        }
    }
}

pub use imp::TrayController;
