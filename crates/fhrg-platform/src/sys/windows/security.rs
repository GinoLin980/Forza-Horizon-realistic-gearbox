use super::{Exemption, from_wide, system_tool, wide};
use libloading::os::windows::Library;
use std::io;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, ERROR_PROC_NOT_FOUND, ERROR_SUCCESS,
};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows_sys::Win32::Security::Isolation::DeriveAppContainerSidFromAppContainerName;
use windows_sys::Win32::Security::{FreeSid, GetLengthSid, PSID, SID_AND_ATTRIBUTES};
use windows_sys::Win32::Storage::Packaging::Appx::GetPackagesByPackageFamily;
use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapFree};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegEnumValueW,
    RegGetValueW, RegOpenKeyExW,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// Whether this Store package is installed for the current user.
pub fn is_installed(family: &str) -> bool {
    let family = wide(family);
    let (mut count, mut length) = (0, 0);
    // SAFETY: without buffers the call only reports the sizes.
    let result = unsafe {
        GetPackagesByPackageFamily(family.as_ptr(), &mut count, null_mut(), &mut length, null_mut())
    };
    matches!(result, ERROR_SUCCESS | ERROR_INSUFFICIENT_BUFFER) && count > 0
}

/// Copies a SID out of system memory.
///
/// # Safety
/// `sid` points to a valid SID.
unsafe fn copy_sid(sid: PSID) -> Vec<u32> {
    // SAFETY: a SID is 8 + 4n bytes long. The source may be unaligned.
    unsafe {
        let words = GetLengthSid(sid) as usize / 4;
        (0..words).map(|i| sid.cast::<u32>().add(i).read_unaligned()).collect()
    }
}

/// The identity of the sandbox a Store app runs in. It depends on nothing but
/// the name, so it works for apps that are not installed.
pub fn container_sid(family: &str) -> Option<Vec<u32>> {
    let family = wide(family);
    let mut sid = null_mut();
    // SAFETY: the name is zero-terminated and `sid` is valid for writing.
    let result = unsafe { DeriveAppContainerSidFromAppContainerName(family.as_ptr(), &mut sid) };
    if result < 0 || sid.is_null() {
        return None;
    }
    // SAFETY: on success `sid` is valid, and ours to free exactly once.
    unsafe {
        let copy = copy_sid(sid);
        FreeSid(sid);
        Some(copy)
    }
}

type GetExemptions = unsafe extern "system" fn(*mut u32, *mut *mut SID_AND_ATTRIBUTES) -> u32;
type SetExemptions = unsafe extern "system" fn(u32, *const SID_AND_ATTRIBUTES) -> u32;

/// The library behind the loopback exemptions.
///
/// Linking to it would keep the whole program from starting on a Windows
/// without it, for the sake of something few people need.
fn firewall_api() -> Option<Library> {
    // SAFETY: loads a system library by its full path. Its initialisation has
    // no requirements.
    unsafe { Library::new(system_tool("FirewallAPI.dll")) }.ok()
}

/// Apps that are exempt from loopback isolation.
pub fn exemptions() -> Option<Vec<Exemption>> {
    let library = firewall_api()?;
    // SAFETY: the signature is that of netfw.h. `library` outlives `get`.
    let get =
        unsafe { library.get::<GetExemptions>(b"NetworkIsolationGetAppContainerConfig\0").ok()? };
    let mut count = 0;
    let mut array: *mut SID_AND_ATTRIBUTES = null_mut();
    // SAFETY: both pointers are valid for writing.
    let result = unsafe { get(&mut count, &mut array) };
    if result != ERROR_SUCCESS {
        return None;
    }
    if array.is_null() {
        return Some(Vec::new());
    }
    let mut list = Vec::with_capacity(count as usize);
    // SAFETY: on success the array has `count` entries with valid SIDs. The
    // documentation says to free each SID and then the array on the process
    // heap. We only keep copies.
    unsafe {
        let heap = GetProcessHeap();
        for i in 0..count as usize {
            let entry = array.add(i).read();
            if !entry.Sid.is_null() {
                list.push(Exemption { sid: copy_sid(entry.Sid), attributes: entry.Attributes });
                HeapFree(heap, 0, entry.Sid);
            }
        }
        HeapFree(heap, 0, array.cast());
    }
    Some(list)
}

/// Replaces the *whole* list, for every app on this PC. Needs administrator
/// rights.
pub fn set_exemptions(list: &[Exemption]) -> Result<(), u32> {
    let library = firewall_api().ok_or(ERROR_PROC_NOT_FOUND)?;
    // SAFETY: the signature is that of netfw.h. `library` outlives `set`.
    let set = unsafe { library.get::<SetExemptions>(b"NetworkIsolationSetAppContainerConfig\0") }
        .map_err(|_| ERROR_PROC_NOT_FOUND)?;
    let array: Vec<_> = list
        .iter()
        .map(|e| SID_AND_ATTRIBUTES {
            // Only read by the call below.
            Sid: e.sid.as_ptr().cast_mut().cast(),
            Attributes: e.attributes,
        })
        .collect();
    // SAFETY: the SIDs are borrowed from `list`, which outlives the call.
    match unsafe { set(array.len() as u32, array.as_ptr()) } {
        ERROR_SUCCESS => Ok(()),
        error => Err(error),
    }
}

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: opened by us and closed only here.
        unsafe { RegCloseKey(self.0) };
    }
}

/// The local firewall rules in their stored form, which is the same in every
/// language, unlike the output of `netsh`. Reading them needs no rights.
pub fn firewall_rules() -> Vec<String> {
    let path = wide(
        r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules",
    );
    let mut key = null_mut();
    // SAFETY: the path is zero-terminated and `key` is valid for writing.
    let result =
        unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_QUERY_VALUE, &mut key) };
    if result != ERROR_SUCCESS {
        return Vec::new();
    }
    let key = RegKey(key);

    let mut rules = Vec::new();
    // Longest possible value name.
    let mut name = vec![0u16; 16_384];
    let mut data = vec![0u16; 8 * 1024];
    let mut index = 0;
    loop {
        let mut name_len = name.len() as u32;
        let mut data_len = size_of_val(data.as_slice()) as u32;
        let mut kind = 0;
        // SAFETY: each length describes its buffer, in characters for the name
        // and in bytes for the data.
        let result = unsafe {
            RegEnumValueW(
                key.0,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                null(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut data_len,
            )
        };
        match result {
            ERROR_SUCCESS => {
                index += 1;
                if kind == REG_SZ {
                    rules.push(from_wide(&data[..(data_len as usize / 2).min(data.len())]));
                }
            }
            ERROR_MORE_DATA if data.len() < 1 << 20 => data.resize(data.len() * 2, 0),
            _ => return rules,
        }
    }
}

/// Runs `netsh` without a console window. `Ok(false)` if it reports a failure.
pub fn netsh(args: &[String]) -> io::Result<bool> {
    Command::new(system_tool("netsh.exe"))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
}

/// A string below HKEY_LOCAL_MACHINE.
pub fn registry_string(path: &str, value: &str) -> Option<String> {
    let (path, value) = (wide(path), wide(value));
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: the names are zero-terminated, and `size` describes `buf`.
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (result == ERROR_SUCCESS).then(|| from_wide(&buf))
}

pub fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut hash = [0; 32];
    let length = u32::try_from(data.len()).ok()?;
    // SAFETY: a pseudo handle, no secret, and both buffers with their sizes.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            data.as_ptr(),
            length,
            hash.as_mut_ptr(),
            32,
        )
    };
    (status >= 0).then_some(hash)
}
