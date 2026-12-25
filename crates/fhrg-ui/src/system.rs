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
