//! The Windows half of [`sys`](super).

pub(crate) mod input;
pub(crate) mod net;
pub(crate) mod process;
pub(crate) mod security;
#[cfg(test)]
mod tests;

use super::{Adapter, ElevateError, Exemption, ProcessDetails};
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

/// A handle that closes itself.
pub(crate) struct Handle(HANDLE);

// SAFETY: a kernel handle is a number valid in the whole process.
unsafe impl Send for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: `Handle` is only built from handles we own, and only once.
        unsafe { CloseHandle(self.0) };
    }
}

/// UTF-16 with a terminating zero.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Text up to the first zero.
pub(crate) fn from_wide(s: &[u16]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

/// Full path of a tool that comes with Windows.
///
/// A bare name would be looked up next to our own executable first, where
/// anybody could place a program of that name. That matters because some of
/// these run as administrator.
pub(crate) fn system_tool(name: &str) -> PathBuf {
    let mut buf = [0u16; 260];
    // SAFETY: the pointer and the length describe `buf`.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    let dir = if len == 0 || len as usize >= buf.len() {
        PathBuf::from(r"C:\Windows\System32")
    } else {
        PathBuf::from(from_wide(&buf))
    };
    dir.join(name)
}
