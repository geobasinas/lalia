//! Platform helpers: clipboard copy, Windows `Ctrl+V` paste injection via Win32 `SendInput`,
//! and global hotkey registration (`Ctrl+Alt+Space`).

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::GlobalHotKeyManager;

/// Copy text to clipboard, and on Windows immediately paste it into the active foreground app.
pub fn copy_and_paste(text: &str) -> Result<bool, String> {
    if text.trim().is_empty() {
        return Ok(false);
    }
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("clipboard: {e}"))?;
    cb.set_text(text.to_string()).map_err(|e| format!("clipboard set: {e}"))?;

    #[cfg(target_os = "windows")]
    {
        std::thread::sleep(std::time::Duration::from_millis(35));
        send_ctrl_v_windows();
        return Ok(true);
    }

    #[cfg(not(target_os = "windows"))]
    {
        Ok(false)
    }
}

#[cfg(target_os = "windows")]
fn send_ctrl_v_windows() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_CONTROL, VK_V,
    };

    let make_key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };

    let inputs = [
        make_key(VK_CONTROL, false),
        make_key(VK_V, false),
        make_key(VK_V, true),
        make_key(VK_CONTROL, true),
    ];
    unsafe {
        SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

pub struct HotkeyHandle {
    _manager: GlobalHotKeyManager,
    pub id: u32,
}

/// On Windows 11, disable DWM's default 8px corner rounding, 1px border, and non-client
/// shadow/frame so GPUI's DirectComposition per-pixel alpha renders the rounded pill
/// with smooth GPU anti-aliasing (no jagged 1-bit GDI `SetWindowRgn` stair-stepping).
#[cfg(target_os = "windows")]
pub fn apply_windows_pill_shape(window: &gpui::Window, _logical_w: f32, _logical_h: f32) {
    use core::ffi::c_void;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as *mut c_void;

    unsafe {
        // DWMWA_NCRENDERING_POLICY (2) = DWMNCRP_DISABLED (1) — removes DWM frame/shadow artifacts
        let ncrp: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            2,
            &ncrp as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
        // DWMWA_WINDOW_CORNER_PREFERENCE (33) = DWMWCP_DONOTROUND (1)
        let corner_pref: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            33,
            &corner_pref as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
        // DWMWA_BORDER_COLOR (34) = DWMWA_COLOR_NONE (0xFFFFFFFE)
        let no_border: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            34,
            &no_border as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(not(target_os = "windows"))]
pub fn apply_windows_pill_shape(_window: &gpui::Window, _logical_w: f32, _logical_h: f32) {}

/// Register global `Ctrl+Alt+Space` toggle hotkey (works natively on Windows and X11).
pub fn register_toggle_hotkey() -> Result<HotkeyHandle, String> {
    let manager = GlobalHotKeyManager::new().map_err(|e| format!("hotkey manager: {e}"))?;
    let hk = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space);
    let id = hk.id();
    manager.register(hk).map_err(|e| format!("register hotkey: {e}"))?;
    Ok(HotkeyHandle { _manager: manager, id })
}
