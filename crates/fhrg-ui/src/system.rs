//! What GPUI does not offer.

use gpui::Window;

/// Keeps an ordinary window above all others, or stops doing so.
#[cfg(windows)]
pub fn set_always_on_top(window: &Window, on: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    // `Window` has a method of the same name.
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else { return };
    let place = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    // SAFETY: the window is alive as long as `window` is borrowed.
    let done =
        unsafe { SetWindowPos(HWND(handle.hwnd.get() as _), Some(place), 0, 0, 0, 0, flags) };
    if let Err(e) = done {
        log::warn!("cannot change the window's place: {e}");
    }
}

#[cfg(not(windows))]
pub fn set_always_on_top(_: &Window, _: bool) {}

/// Brings a window of another copy of this program to the front. False if there
/// is none.
#[cfg(windows)]
pub fn show_window(title: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    use windows::core::{HSTRING, PCWSTR};
    // SAFETY: the title is alive during the call, and the handle is only passed
    // to functions that check it.
    unsafe {
        let Ok(window) = FindWindowW(PCWSTR::null(), &HSTRING::from(title)) else { return false };
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        // Windows may only let it blink in the taskbar. That points there, too.
        let _ = SetForegroundWindow(window);
    }
    true
}

#[cfg(not(windows))]
pub fn show_window(_: &str) -> bool {
    false
}

/// Says why there is no window, without one.
#[cfg(windows)]
pub fn complain(title: &str, text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::HSTRING;
    // SAFETY: both strings are alive until the box is closed.
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONERROR) };
}

#[cfg(not(windows))]
pub fn complain(title: &str, text: &str) {
    eprintln!("{title}: {text}");
}
