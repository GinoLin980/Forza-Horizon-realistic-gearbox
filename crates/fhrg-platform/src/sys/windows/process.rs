use super::{ElevateError, Handle, ProcessDetails, from_wide, wide};
use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_SUCCESS, FILETIME, GetLastError, HANDLE, HWND,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_INFORMATION_CLASS,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenElevation, TokenIntegrityLevel, TokenIsAppContainer,
};
use windows_sys::Win32::Storage::Packaging::Appx::GetPackageFamilyName;
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, SW_HIDE,
    SW_SHOWNORMAL,
};

fn open(pid: u32, access: u32) -> Option<Handle> {
    // SAFETY: takes no pointers.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    (!handle.is_null()).then_some(Handle(handle))
}

/// File name of a running program, without its path: paths tend to contain the
/// name of the user.
pub fn name(pid: u32) -> Option<String> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `len` says how much room there is in `buf`.
    let ok = unsafe {
        QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
    };
    if ok == 0 {
        return None;
    }
    from_wide(&buf).rsplit('\\').next().map(str::to_owned)
}

/// All running programs as `(pid, file name)`.
pub fn list() -> Vec<(u32, String)> {
    // SAFETY: takes no pointers.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let snapshot = Handle(raw);
    let mut entry =
        PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut all = Vec::with_capacity(256);
    // SAFETY: `entry` is valid and announces its own size, here and below.
    let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while more != 0 {
        all.push((entry.th32ProcessID, from_wide(&entry.szExeFile)));
        // SAFETY: see above.
        more = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    all
}

/// The access token of a process, or the error code.
fn token(process: HANDLE) -> Result<Handle, u32> {
    let mut token = null_mut();
    // SAFETY: `token` is valid for writing. `process` may be the pseudo handle
    // of the current process, which is valid as well.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        // SAFETY: reads a per-thread value.
        return Err(unsafe { GetLastError() });
    }
    Ok(Handle(token))
}

/// Room for a label with its SID.
type TokenBuffer = [u64; 16];

/// Fills `out` in place. Some answers contain pointers into the buffer itself,
/// so they are only good for as long as it stays where it is.
fn token_info<T: Copy>(
    token: &Handle,
    class: TOKEN_INFORMATION_CLASS,
    out: &mut T,
) -> Result<(), u32> {
    let mut len = 0;
    let size = size_of::<T>() as u32;
    // SAFETY: the pointer and size describe `out`. The callers use plain
    // numbers, for which every bit pattern is valid.
    if unsafe { GetTokenInformation(token.0, class, (&raw mut *out).cast(), size, &mut len) } == 0 {
        // SAFETY: reads a per-thread value.
        return Err(unsafe { GetLastError() });
    }
    Ok(())
}

/// For answers that are a single 32 bit number. Windows may insist on a buffer
/// of exactly that size, so a larger one will not do.
fn token_number(token: &Handle, class: TOKEN_INFORMATION_CLASS) -> Result<u32, u32> {
    let mut number = 0_u32;
    token_info(token, class, &mut number).map(|()| number)
}

/// The integrity level: medium for ordinary programs, high for administrators.
fn integrity(token: &Handle) -> Option<u32> {
    let mut buf: TokenBuffer = [0; 16];
    token_info(token, TokenIntegrityLevel, &mut buf).ok()?;
    // SAFETY: on success the buffer starts with this structure.
    let label = unsafe { buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>().read() };
    let sid = label.Label.Sid;
    debug_assert!(buf.as_ptr_range().contains(&sid.cast_const().cast()));
    // SAFETY: the SID lies in `buf`, which has not moved since the call and
    // lives until we return. The last of its sub authorities is the level.
    unsafe {
        let last = u32::from(*GetSidSubAuthorityCount(sid)).checked_sub(1)?;
        Some(*GetSidSubAuthority(sid, last))
    }
}

pub(super) fn own_integrity() -> Option<u32> {
    // SAFETY: returns a constant pseudo handle.
    integrity(&token(unsafe { GetCurrentProcess() }).ok()?)
}

pub fn is_elevated() -> bool {
    own_elevation().is_ok_and(|e| e != 0)
}

/// The answer is a `TOKEN_ELEVATION`, which holds nothing but one number.
pub(super) fn own_elevation() -> Result<u32, u32> {
    // SAFETY: returns a constant pseudo handle.
    token_number(&token(unsafe { GetCurrentProcess() })?, TokenElevation)
}

/// When a process has started, on the clock of `Instant`.
fn started(process: &Handle) -> Option<Instant> {
    let (mut created, mut ended, mut kernel, mut user) = Default::default();
    // SAFETY: all four are valid for writing.
    if unsafe { GetProcessTimes(process.0, &mut created, &mut ended, &mut kernel, &mut user) } == 0
    {
        return None;
    }
    let mut now = FILETIME::default();
    // SAFETY: `now` is valid for writing.
    unsafe { GetSystemTimeAsFileTime(&mut now) };
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // Units of 100 ns.
    let micros = ticks(now).saturating_sub(ticks(created)) / 10;
    Instant::now().checked_sub(Duration::from_micros(micros))
}

/// What Windows tells about another process without special rights.
pub fn inspect(pid: u32) -> ProcessDetails {
    let Some(process) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        return ProcessDetails::default();
    };
    let package_family = family(&process);
    let (app_container, elevated_above_us) = match token(process.0) {
        Ok(theirs) => {
            let levels = (integrity(&theirs), own_integrity());
            let above = matches!(levels, (Some(theirs), Some(ours)) if theirs > ours);
            (token_number(&theirs, TokenIsAppContainer).ok().map(|n| n != 0), above)
        }
        Err(error) => {
            // A token we may not read belongs to somebody with more rights, or
            // is protected some other way. Store games are locked down as well,
            // and so may be a game with anti-cheat. An administrator can read
            // all others, so it proves nothing once we are one: asking for more
            // rights would go round in circles.
            let denied = error == ERROR_ACCESS_DENIED;
            (None, denied && package_family.is_none() && !is_elevated())
        }
    };
    ProcessDetails { package_family, app_container, elevated_above_us, started: started(&process) }
}

/// Name of the Store package a process belongs to, if any.
pub fn package_family(pid: u32) -> Option<String> {
    family(&open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?)
}

fn family(process: &Handle) -> Option<String> {
    let mut buf = [0u16; 128];
    let mut len = buf.len() as u32;
    // SAFETY: `len` says how much room there is in `buf`.
    let result = unsafe { GetPackageFamilyName(process.0, &mut len, buf.as_mut_ptr()) };
    (result == ERROR_SUCCESS).then(|| from_wide(&buf))
}

fn window_pid(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: `pid` is valid for writing. A stale window yields 0.
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}

/// Processes that own the active window.
///
/// Usually that is one. The window of a UWP game (Store FH4) belongs to
/// ApplicationFrameHost.exe though, and the game only owns a child of it.
pub fn foreground() -> Vec<u32> {
    // SAFETY: takes no pointers.
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return Vec::new();
    }
    let mut pids = vec![window_pid(window)];
    let mut class = [0u16; 64];
    // SAFETY: the pointer and length describe `class`.
    unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    if from_wide(&class) == "ApplicationFrameWindow" {
        let mut child = null_mut();
        // Bounded, in case windows come and go while we look.
        for _ in 0..32 {
            // SAFETY: null strings mean "any".
            child = unsafe { FindWindowExW(window, child, null(), null()) };
            if child.is_null() {
                break;
            }
            pids.push(window_pid(child));
        }
    }
    pids
}

/// A process with administrator rights that we have started.
pub struct Elevated(Handle);

impl Elevated {
    /// The exit code, or `None` if it is still running after `timeout`.
    pub fn wait(&self, timeout: Duration) -> Option<u32> {
        if !wait(&self.0, timeout) {
            return None;
        }
        let mut code = 0;
        // SAFETY: `code` is valid for writing.
        (unsafe { GetExitCodeProcess(self.0.0, &mut code) } != 0).then_some(code)
    }
}

fn wait(process: &Handle, timeout: Duration) -> bool {
    let millis = timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32;
    // SAFETY: the handle is open.
    unsafe { WaitForSingleObject(process.0, millis) == WAIT_OBJECT_0 }
}

/// Watches whether another process is still alive.
pub struct Watched(Handle);

impl Watched {
    pub fn new(pid: u32) -> Option<Self> {
        open(pid, PROCESS_SYNCHRONIZE).map(Self)
    }

    pub fn has_exited(&self) -> bool {
        wait(&self.0, Duration::ZERO)
    }
}

/// Starts this program again as administrator. Blocks while the UAC prompt is
/// open.
///
/// `args` must be plain words: nothing here quotes them.
///
/// The copy loads DLLs from its own directory before any of our code runs, see
/// [`HELPER_FLAG`](crate::doctor::HELPER_FLAG) for what the binary has to do.
pub fn run_elevated(args: &[String], visible: bool) -> Result<Elevated, ElevateError> {
    let exe = std::env::current_exe().map_err(|_| ElevateError::Os(ERROR_ACCESS_DENIED))?;
    let exe = wide_path(&exe);
    let verb = wide("runas");
    let parameters = wide(&args.join(" "));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: exe.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: if visible { SW_SHOWNORMAL } else { SW_HIDE },
        ..Default::default()
    };

    // The shell may need COM on this thread. If the UI has initialised it
    // differently that is fine too, but then we must not uninitialise it.
    // SAFETY: the reserved pointer is null, as required.
    let com = unsafe {
        CoInitializeEx(null::<c_void>(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32)
    };
    // SAFETY: `info` announces its size, and its strings are zero-terminated
    // and outlive the call.
    let ok = unsafe { ShellExecuteExW(&mut info) } != 0;
    // SAFETY: reads a per-thread value.
    let error = unsafe { GetLastError() };
    if com >= 0 {
        // SAFETY: balances the successful call above.
        unsafe { CoUninitialize() };
    }
    match (ok, error) {
        (true, _) if !info.hProcess.is_null() => Ok(Elevated(Handle(info.hProcess))),
        (false, ERROR_CANCELLED) => Err(ElevateError::Cancelled),
        (_, error) => Err(ElevateError::Os(error)),
    }
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}
