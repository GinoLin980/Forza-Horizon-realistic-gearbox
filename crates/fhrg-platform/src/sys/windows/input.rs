use super::from_wide;
use std::io;
use std::mem::size_of;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyNameTextW, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW,
    SendInput,
};
use windows_sys::Win32::UI::Input::XboxController::{
    XINPUT_GAMEPAD, XINPUT_STATE, XINPUT_VIBRATION, XInputGetState, XInputSetState,
};

pub const SUPPORTED: bool = true;

/// Marks our key events ("FHRG"), so that other tools can tell them apart.
const INPUT_TAG: usize = 0x4648_5247;

pub fn key_label(scan: u8, extended: bool) -> Option<String> {
    let lparam = i32::from(scan) << 16 | i32::from(extended) << 24;
    let mut buf = [0u16; 64];
    // SAFETY: the pointer and length describe `buf`.
    let len = unsafe { GetKeyNameTextW(lparam, buf.as_mut_ptr(), buf.len() as i32) };
    (len > 0).then(|| from_wide(&buf))
}

/// `vk` 0 asks the current keyboard layout.
pub fn is_down(scan: u8, vk: u8) -> bool {
    // SAFETY: neither function takes a pointer.
    unsafe {
        let vk = if vk == 0 {
            MapVirtualKeyW(scan.into(), MAPVK_VSC_TO_VK_EX) as i32
        } else {
            vk.into()
        };
        // The top bit is "down now". The lowest bit, "pressed since the last
        // call", is shared between all programs and therefore useless.
        vk != 0 && GetAsyncKeyState(vk) < 0
    }
}

pub fn send_key(scan: u8, extended: bool, down: bool) -> io::Result<()> {
    let mut flags = KEYEVENTF_SCANCODE;
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    let key =
        KEYBDINPUT { wVk: 0, wScan: scan.into(), dwFlags: flags, time: 0, dwExtraInfo: INPUT_TAG };
    let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: key } };
    // SAFETY: one valid INPUT with its proper size.
    if unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) } == 1 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// State of the pad in this slot, with a number that changes along with it.
pub fn pad_state(slot: u8) -> Option<(u32, XINPUT_GAMEPAD)> {
    let mut state = XINPUT_STATE::default();
    // SAFETY: `state` is valid for writing.
    let result = unsafe { XInputGetState(slot.into(), &mut state) };
    (result == ERROR_SUCCESS).then_some((state.dwPacketNumber, state.Gamepad))
}

pub fn pad_packet(slot: u8) -> Option<u32> {
    pad_state(slot).map(|(packet, _)| packet)
}

pub fn set_rumble(slot: u8, large: u16, small: u16) {
    let vibration = XINPUT_VIBRATION { wLeftMotorSpeed: large, wRightMotorSpeed: small };
    // SAFETY: `vibration` is valid for reading. It fails when the pad is gone,
    // in which case there is nothing left to vibrate.
    unsafe { XInputSetState(slot.into(), &vibration) };
}
