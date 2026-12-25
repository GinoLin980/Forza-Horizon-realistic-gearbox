use super::{from_wide, wide};
use crate::output::hidhide::instance_path;
use std::io;
use std::mem::size_of;
use std::ptr::null_mut;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_IDW, CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS,
};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyNameTextW, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW,
    SendInput,
};
use windows_sys::Win32::UI::Input::XboxController::{
    XINPUT_GAMEPAD, XINPUT_STATE, XINPUT_VIBRATION, XInputGetState, XInputSetState,
};
use windows_sys::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICENAME, RIM_TYPEHID,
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

/// Instance paths of every input device other than keyboards and mice, each
/// followed by what it is connected to, up to the root of the system.
pub fn device_chains() -> Vec<Vec<String>> {
    let size = size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut count = 0;
    // SAFETY: a null list asks for the number of devices.
    unsafe { GetRawInputDeviceList(null_mut(), &mut count, size) };
    // Some more, in case one is plugged in right now.
    count += 8;
    let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
    // SAFETY: `count` says how many entries `list` has.
    let found = unsafe { GetRawInputDeviceList(list.as_mut_ptr(), &mut count, size) };
    if found == u32::MAX {
        return Vec::new();
    }
    list.truncate(found as usize);
    list.iter()
        .filter(|d| d.dwType == RIM_TYPEHID)
        .filter_map(|d| {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            // SAFETY: `len` says how many characters fit into `name`.
            let written = unsafe {
                GetRawInputDeviceInfoW(
                    d.hDevice,
                    RIDI_DEVICENAME,
                    name.as_mut_ptr().cast(),
                    &mut len,
                )
            };
            let is_ok = written != u32::MAX && written > 0;
            instance_path(&from_wide(&name)).filter(|_| is_ok).map(ancestry)
        })
        .collect()
}

fn ancestry(path: String) -> Vec<String> {
    let mut device = 0;
    let name = wide(&path);
    let mut chain = vec![path];
    // SAFETY: `device` is valid for writing and `name` ends with a zero.
    let mut result =
        unsafe { CM_Locate_DevNodeW(&mut device, name.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) };
    // No device is this many levels deep.
    while result == CR_SUCCESS && chain.len() < 16 {
        let mut parent = 0;
        let mut id = [0u16; 256];
        // SAFETY: `parent` is valid for writing, and the length describes `id`.
        result = unsafe {
            match CM_Get_Parent(&mut parent, device, 0) {
                CR_SUCCESS => CM_Get_Device_IDW(parent, id.as_mut_ptr(), id.len() as u32, 0),
                error => error,
            }
        };
        if result == CR_SUCCESS {
            chain.push(from_wide(&id));
            device = parent;
        }
    }
    chain
}
