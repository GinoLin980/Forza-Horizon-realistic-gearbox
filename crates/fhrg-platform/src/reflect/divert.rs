//! The packet loop on top of WinDivert 2.2.

use super::{
    ReflectCounters, ReflectError, ReflectState, ReflectStatus, as_inbound, driver_files, filter,
    turn_around,
};
use crate::sys::security::sha256;
use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
use std::ffi::{CString, c_char, c_void};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::thread::{self, JoinHandle};
use windows_sys::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_NO_DATA, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};

/// SHA-256 of the files in WinDivert-2.2.2-A.zip, folder x64.
const DLL_HASH: &str = "c1e060ee19444a259b2162f8af0f3fe8c4428a1c6f694dce20de194ac8d7d9a2";
const SYS_HASH: &str = "8da085332782708d8767bcace5327a6ec7283c17cfb85e40b03cd2323a90ddc2";

/// `WINDIVERT_ADDRESS` from windivert.h. The union at its end holds the network
/// interface, which has to be passed back unchanged.
#[repr(C)]
struct Address {
    timestamp: i64,
    flags: u32,
    reserved: u32,
    data: [u64; 8],
}

const _: () = assert!(size_of::<Address>() == 80);

type OpenFn = unsafe extern "C" fn(*const c_char, i32, i16, u64) -> HANDLE;
type RecvFn = unsafe extern "C" fn(HANDLE, *mut c_void, u32, *mut u32, *mut Address) -> i32;
type SendFn = unsafe extern "C" fn(HANDLE, *const c_void, u32, *mut u32, *const Address) -> i32;
type ShutdownFn = unsafe extern "C" fn(HANDLE, i32) -> i32;
type CloseFn = unsafe extern "C" fn(HANDLE) -> i32;

const LAYER_NETWORK: i32 = 0;
const SHUTDOWN_BOTH: i32 = 3;
/// `WINDIVERT_MTU_MAX`: 40 + 0xFFFF
const LONGEST_PACKET: usize = 40 + 0xFFFF;

struct Api {
    open: OpenFn,
    recv: RecvFn,
    send: SendFn,
    shutdown: ShutdownFn,
    close: CloseFn,
    /// The functions above live only as long as this.
    _library: Library,
}

fn last_error() -> u32 {
    // SAFETY: reads a per-thread value.
    unsafe { GetLastError() }
}

/// Opens a file, denying everyone else to change or replace it, and compares
/// its content. Keep the result until the file is loaded.
fn open_verified(path: &Path, hash: &str) -> Result<File, ReflectError> {
    const FILE_SHARE_READ: u32 = 1;
    /// Both files are much smaller.
    const LIMIT: u64 = 4 << 20;
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|_| ReflectError::FilesMissing)?;
    let mut data = Vec::new();
    file.by_ref().take(LIMIT).read_to_end(&mut data).map_err(|_| ReflectError::FilesMissing)?;
    let actual = sha256(&data).unwrap_or_default();
    let actual: String = actual.iter().map(|byte| format!("{byte:02x}")).collect();
    if actual == hash { Ok(file) } else { Err(ReflectError::FilesUnknown) }
}

impl Api {
    fn load(dll: &Path) -> Result<Self, ReflectError> {
        // SAFETY: loading runs the library's initialisation code. The path is
        // absolute, and the caller has checked and locked the file.
        let library = unsafe { Library::load_with_flags(dll, LOAD_WITH_ALTERED_SEARCH_PATH) }
            .map_err(|_| ReflectError::Os(last_error()))?;
        let missing = |_| ReflectError::FilesUnknown;
        // SAFETY: names and signatures are those of windivert.h 2.2, and the
        // pointers are stored along with the library.
        unsafe {
            Ok(Self {
                open: *library.get(b"WinDivertOpen\0").map_err(missing)?,
                recv: *library.get(b"WinDivertRecv\0").map_err(missing)?,
                send: *library.get(b"WinDivertSend\0").map_err(missing)?,
                shutdown: *library.get(b"WinDivertShutdown\0").map_err(missing)?,
                close: *library.get(b"WinDivertClose\0").map_err(missing)?,
                _library: library,
            })
        }
    }
}

/// An open filter. Packets that match it wait here.
struct Session {
    api: Api,
    handle: HANDLE,
}

// SAFETY: WinDivert allows using a handle from several threads, and
// WinDivertShutdown exists to interrupt a receive on another one.
unsafe impl Send for Session {}
// SAFETY: see above.
unsafe impl Sync for Session {}

impl Session {
    fn open(port: u16) -> Result<Self, ReflectError> {
        let [dll, sys] = driver_files().map_err(|_| ReflectError::FilesMissing)?;
        let _dll = open_verified(&dll, DLL_HASH)?;
        let _sys = open_verified(&sys, SYS_HASH)?;
        let api = Api::load(&dll)?;
        let filter = CString::new(filter(port)).map_err(|_| ReflectError::Os(87))?;
        // SAFETY: the filter is zero-terminated and outlives the call.
        let handle = unsafe { (api.open)(filter.as_ptr(), LAYER_NETWORK, 0, 0) };
        if handle == INVALID_HANDLE_VALUE {
            return Err(ReflectError::from_code(last_error()));
        }
        Ok(Self { api, handle })
    }

    /// Makes [`recv`](Self::recv) fail once nothing is left.
    fn shut_down(&self) {
        // SAFETY: the handle is open until `self` is dropped.
        unsafe { (self.api.shutdown)(self.handle, SHUTDOWN_BOTH) };
    }

    fn recv<'a>(&self, buf: &'a mut [u8]) -> Result<(&'a mut [u8], Address), u32> {
        let mut address = Address { timestamp: 0, flags: 0, reserved: 0, data: [0; 8] };
        let mut len = 0;
        // SAFETY: the pointers are valid for writing, and the length is that of
        // the buffer.
        let ok = unsafe {
            (self.api.recv)(
                self.handle,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut len,
                &mut address,
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        let len = buf.len().min(len as usize);
        Ok((&mut buf[..len], address))
    }

    fn send(&self, packet: &[u8], address: &Address) -> bool {
        // SAFETY: the pointers are valid for reading, the optional result
        // pointer is null.
        unsafe {
            (self.api.send)(
                self.handle,
                packet.as_ptr().cast(),
                packet.len() as u32,
                std::ptr::null_mut(),
                address,
            ) != 0
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: opened by us, closed only here. The driver unloads itself
        // when the last handle is gone.
        unsafe { (self.api.close)(self.handle) };
    }
}

#[derive(Default)]
struct Progress {
    diverted: AtomicU64,
    reinjected: AtomicU64,
    /// Error that ended the loop, 0 if there was none.
    error: AtomicU32,
}

/// The packet loop on its own thread.
pub(super) struct Divert {
    session: Arc<Session>,
    progress: Arc<Progress>,
    thread: Option<JoinHandle<()>>,
}

impl Divert {
    pub fn start(port: u16) -> Result<Self, ReflectError> {
        let session = Arc::new(Session::open(port)?);
        let progress = Arc::new(Progress::default());
        let (s, p) = (session.clone(), progress.clone());
        let thread = thread::Builder::new()
            .name("reflect".into())
            .spawn(move || run(&s, &p))
            .map_err(|e| ReflectError::Os(e.raw_os_error().unwrap_or_default() as u32))?;
        Ok(Self { session, progress, thread: Some(thread) })
    }

    pub fn status(&self) -> ReflectStatus {
        let is_running = self.thread.as_ref().is_some_and(|t| !t.is_finished());
        let state = match self.progress.error.load(Relaxed) {
            0 if is_running => ReflectState::Running,
            0 => ReflectState::Stopped,
            code => ReflectState::Failed(ReflectError::from_code(code)),
        };
        let counters = ReflectCounters {
            diverted: self.progress.diverted.load(Relaxed),
            reinjected: self.progress.reinjected.load(Relaxed),
        };
        ReflectStatus { state, counters }
    }
}

impl Drop for Divert {
    fn drop(&mut self) {
        self.session.shut_down();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(session: &Session, progress: &Progress) {
    let mut buf = vec![0; LONGEST_PACKET];
    loop {
        let (packet, mut address) = match session.recv(&mut buf) {
            Ok(received) => received,
            // Shut down, and nothing is left.
            Err(ERROR_NO_DATA) => return,
            Err(error) => {
                progress.error.store(error.max(ERROR_INVALID_FUNCTION), Relaxed);
                return;
            }
        };
        progress.diverted.fetch_add(1, Relaxed);
        if turn_around(packet) {
            address.flags = as_inbound(address.flags);
        }
        if session.send(packet, &address) {
            progress.reinjected.fetch_add(1, Relaxed);
        }
    }
}
