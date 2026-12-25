//! Buttons on a vJoy joystick.
//!
//! The library is loaded at run time, because most users do not have it. The
//! existing crate would grab *every* free device, which breaks EmuWheel, SimHub
//! and others that feed their own. We only ever touch the configured one and
//! leave it alone if somebody else has it.

use super::{Health, OutputConfig, OutputError, Shift, ShiftOutput};
use crate::net::ProcessInfo;
use serde::{Deserialize, Serialize};
use std::thread;
use std::time::Duration;

/// Which button does what.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VJoyLayout {
    /// Two buttons, bound to "Shift Up" and "Shift Down". The game seems to
    /// keep one binding per action, so the paddles of the wheel may lose theirs.
    Sequential { up: u8, down: u8 },
    /// One button per gear, bound to "Gear 1" to "Gear 10" like an H-pattern
    /// shifter. The button of the current gear stays down. This should leave
    /// the paddles their bindings.
    DirectGears { first_button: u8 },
}

impl Default for VJoyLayout {
    fn default() -> Self {
        // Beyond the buttons that gear bindings of other tools use.
        Self::Sequential { up: 13, down: 14 }
    }
}

const GEARS: u8 = 10;

impl VJoyLayout {
    /// The button for a shift, counted from 1.
    pub fn button(self, shift: Shift) -> Option<u8> {
        match self {
            Self::Sequential { up, down } => Some(if shift.up { up } else { down }),
            Self::DirectGears { first_button } => (1..=GEARS)
                .contains(&shift.target_gear)
                .then(|| first_button.checked_add(shift.target_gear - 1))
                .flatten(),
        }
        .filter(|b| (1..=128).contains(b))
    }

    /// How many buttons the device must have.
    pub fn buttons_needed(self) -> u8 {
        match self {
            Self::Sequential { up, down } => up.max(down),
            Self::DirectGears { first_button } => first_button.saturating_add(GEARS - 1),
        }
    }
}

/// What the vJoy driver says about a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    /// Ours already.
    Own,
    Free,
    /// Somebody else's.
    Busy,
    Missing,
    Unknown,
}

/// The part of `vJoyInterface.dll` we use.
trait Driver: Send {
    fn is_enabled(&self) -> bool;
    fn status(&self, device: u8) -> Status;
    fn owner(&self, device: u8) -> Option<ProcessInfo>;
    fn buttons(&self, device: u8) -> u8;
    fn acquire(&self, device: u8) -> bool;
    /// All buttons up, also those that whoever had the device before us has
    /// left down.
    fn reset(&self, device: u8);
    /// The library changes the button in its copy of the state, then sends all
    /// of it. So the button counts as down there even if this fails.
    fn set_button(&self, device: u8, button: u8, down: bool) -> bool;
    fn relinquish(&self, device: u8);
}

struct VJoy<D: Driver> {
    /// `None` if the library could not be loaded (yet).
    driver: Option<D>,
    load: fn() -> Option<D>,
    device: u8,
    layout: VJoyLayout,
    acquired: bool,
    held: Option<u8>,
}

/// How long a gear button stays up when the same gear is selected again.
const REPRESS: Duration = Duration::from_millis(60);

impl<D: Driver> VJoy<D> {
    fn new(config: &OutputConfig, load: fn() -> Option<D>) -> Self {
        Self {
            driver: None,
            load,
            device: config.vjoy_device,
            layout: config.vjoy_layout,
            acquired: false,
            held: None,
        }
    }

    fn connect(&mut self) -> Health {
        if self.driver.is_none() {
            self.driver = (self.load)();
        }
        let Some(driver) = self.driver.as_ref().filter(|d| d.is_enabled()) else {
            self.acquired = false;
            return Health::DriverMissing;
        };
        if !(1..=16).contains(&self.device) {
            return Health::DeviceMissing;
        }
        match driver.status(self.device) {
            Status::Own if self.acquired => return Health::Ready,
            Status::Own | Status::Free => {}
            Status::Busy => {
                self.acquired = false;
                return Health::DeviceBusy { owner: driver.owner(self.device) };
            }
            Status::Missing => {
                self.acquired = false;
                return Health::DeviceMissing;
            }
            Status::Unknown => return Health::Error("vJoy reports an unknown state".into()),
        }
        let (have, need) = (driver.buttons(self.device), self.layout.buttons_needed());
        if have < need {
            return Health::NotEnoughButtons { have, need };
        }
        if !driver.acquire(self.device) {
            // Somebody was faster.
            return Health::DeviceBusy { owner: driver.owner(self.device) };
        }
        self.acquired = true;
        self.held = None;
        driver.reset(self.device);
        Health::Ready
    }

    fn set(&self, button: u8, down: bool) -> bool {
        self.driver.as_ref().is_some_and(|d| d.set_button(self.device, button, down))
    }
}

impl<D: Driver> ShiftOutput for VJoy<D> {
    fn health(&mut self) -> Health {
        self.connect()
    }

    fn press(&mut self, shift: Shift) -> Result<(), OutputError> {
        let button = self.layout.button(shift).ok_or(OutputError::NoSuchGear(shift.target_gear))?;
        if !self.acquired {
            let health = self.connect();
            if health != Health::Ready {
                return Err(OutputError::NotReady(health));
            }
        }
        if let Some(previous) = self.held.take() {
            self.set(previous, false);
            if previous == button {
                // The driver has shifted by hand since. The game only reacts to
                // a change, so it has to see the button come up first.
                thread::sleep(REPRESS);
            }
        }
        if !self.set(button, true) {
            // Or the next button to get through would press this one as well.
            self.set(button, false);
            self.acquired = false;
            return Err(OutputError::System("vJoy did not accept the button".into()));
        }
        self.held = Some(button);
        Ok(())
    }

    fn release(&mut self) {
        if let Some(button) = self.held.take()
            && !self.set(button, false)
        {
            self.acquired = false;
        }
    }

    fn is_joystick(&self) -> bool {
        true
    }

    fn latches(&self) -> bool {
        matches!(self.layout, VJoyLayout::DirectGears { .. })
    }
}

/// The process behind the owner's id as vJoyInterface.dll reports it.
///
/// It only returns the lower 16 bits, and ids beyond that are common on a PC
/// that has been running for a while. Naming the wrong program would be worse
/// than naming none, so there must be exactly one candidate.
fn owner_among(processes: Vec<(u32, String)>, truncated: u32) -> Option<ProcessInfo> {
    let mut matching = processes.into_iter().filter(|(pid, _)| pid & 0xFFFF == truncated);
    let (pid, name) = matching.next()?;
    matching.next().is_none().then_some(ProcessInfo { pid, name })
}

impl<D: Driver> Drop for VJoy<D> {
    fn drop(&mut self) {
        self.release();
        if self.acquired
            && let Some(driver) = &self.driver
        {
            driver.relinquish(self.device);
        }
    }
}

/// Facts about a vJoy device, for the setup page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VJoyInfo {
    /// `None` if the device is not configured.
    pub buttons: Option<u8>,
    /// The device offers force feedback effects. The game may then choose it,
    /// instead of the wheel, as the one to send force feedback to. Only
    /// EmuWheel users want that.
    pub has_force_feedback: bool,
}

#[cfg(not(windows))]
pub(super) fn open(_: &OutputConfig) -> Box<dyn ShiftOutput> {
    Box::new(super::Unsupported)
}

/// Looks at a device without using it. `None` if vJoy is not installed.
#[cfg(not(windows))]
pub fn vjoy_info(_device: u8) -> Option<VJoyInfo> {
    None
}

#[cfg(windows)]
pub(super) fn open(config: &OutputConfig) -> Box<dyn ShiftOutput> {
    Box::new(VJoy::new(config, dll::VJoyDll::load))
}

/// Looks at a device without using it. `None` if vJoy is not installed.
#[cfg(windows)]
pub fn vjoy_info(device: u8) -> Option<VJoyInfo> {
    let driver = dll::VJoyDll::load().filter(|d| d.is_enabled())?;
    let exists = driver.status(device) != Status::Missing;
    Some(VJoyInfo {
        buttons: exists.then(|| driver.buttons(device)),
        has_force_feedback: exists && driver.has_force_feedback(device),
    })
}

#[cfg(windows)]
mod dll {
    use super::{Driver, Status, owner_among};
    use crate::net::ProcessInfo;
    use crate::sys::process;
    use crate::sys::security::registry_string;
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock, PoisonError};

    // From SDK/inc/vjoyinterface.h: `extern "C"` and __cdecl, with BOOL and
    // UINT as 32 bit integers.
    type NoArgs = unsafe extern "C" fn() -> i32;
    type OfDevice = unsafe extern "C" fn(u32) -> i32;
    type SetBtn = unsafe extern "C" fn(i32, u32, u8) -> i32;
    type Relinquish = unsafe extern "C" fn(u32);

    #[derive(Clone, Copy)]
    struct Functions {
        enabled: NoArgs,
        status: OfDevice,
        owner_pid: OfDevice,
        button_number: OfDevice,
        acquire: OfDevice,
        reset: OfDevice,
        reset_buttons: OfDevice,
        set_button: SetBtn,
        relinquish: Relinquish,
        /// Not in every version.
        is_ffb: Option<OfDevice>,
    }

    /// The library, loaded once and never unloaded.
    ///
    /// It starts threads of its own, for a hidden window and for force
    /// feedback, and never ends them. Unloading it would pull the code out from
    /// under them, and a second copy could not register its window again.
    ///
    /// It also keeps global state without any lock, and both the output thread
    /// and [`vjoy_info`](super::vjoy_info) use it. Hence the mutex, which is
    /// only held for a single call, so that a gear change never waits for long.
    #[derive(Clone, Copy)]
    pub struct VJoyDll(&'static Mutex<Functions>);

    impl VJoyDll {
        /// Tries again if vJoy was not there the last time.
        pub fn load() -> Option<Self> {
            static DLL: OnceLock<Mutex<Functions>> = OnceLock::new();
            if DLL.get().is_none() {
                let functions =
                    candidates().iter().filter(|p| p.is_file()).find_map(|p| load(p))?;
                // Somebody else may have been faster, with the same result.
                let _ = DLL.set(Mutex::new(functions));
            }
            DLL.get().map(Self)
        }

        fn with<T>(&self, call: impl FnOnce(&Functions) -> T) -> T {
            call(&self.0.lock().unwrap_or_else(PoisonError::into_inner))
        }

        fn ask(&self, function: impl FnOnce(&Functions) -> OfDevice, device: u8) -> i32 {
            // SAFETY: the library stays loaded, `with` keeps other threads out,
            // and any device number is allowed.
            self.with(|f| unsafe { function(f)(device.into()) })
        }

        pub fn has_force_feedback(&self, device: u8) -> bool {
            // SAFETY: see `ask`.
            self.with(|f| f.is_ffb.is_some_and(|is_ffb| unsafe { is_ffb(device.into()) } != 0))
        }
    }

    fn load(path: &Path) -> Option<Functions> {
        // SAFETY: loading runs the library's initialisation code. The path is
        // absolute and points to where the vJoy installer puts it, which only
        // administrators can write to.
        let library =
            unsafe { Library::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH) }.ok()?;
        // SAFETY: names and signatures are those of the header cited above. The
        // pointers stay valid because the library is never unloaded, see below.
        let functions = unsafe {
            Functions {
                enabled: *library.get(b"vJoyEnabled\0").ok()?,
                status: *library.get(b"GetVJDStatus\0").ok()?,
                owner_pid: *library.get(b"GetOwnerPid\0").ok()?,
                button_number: *library.get(b"GetVJDButtonNumber\0").ok()?,
                acquire: *library.get(b"AcquireVJD\0").ok()?,
                reset: *library.get(b"ResetVJD\0").ok()?,
                reset_buttons: *library.get(b"ResetButtons\0").ok()?,
                set_button: *library.get(b"SetBtn\0").ok()?,
                relinquish: *library.get(b"RelinquishVJD\0").ok()?,
                is_ffb: library.get(b"IsDeviceFfb\0").ok().map(|f| *f),
            }
        };
        std::mem::forget(library);
        Some(functions)
    }

    impl Driver for VJoyDll {
        fn is_enabled(&self) -> bool {
            // SAFETY: see `ask`.
            self.with(|f| unsafe { (f.enabled)() != 0 })
        }

        fn status(&self, device: u8) -> Status {
            match self.ask(|f| f.status, device) {
                0 => Status::Own,
                1 => Status::Free,
                2 => Status::Busy,
                3 => Status::Missing,
                _ => Status::Unknown,
            }
        }

        fn owner(&self, device: u8) -> Option<ProcessInfo> {
            // Negative values are error codes.
            let pid = u32::try_from(self.ask(|f| f.owner_pid, device)).ok()?;
            owner_among(process::list(), pid)
        }

        fn buttons(&self, device: u8) -> u8 {
            self.ask(|f| f.button_number, device).clamp(0, 128) as u8
        }

        fn acquire(&self, device: u8) -> bool {
            self.ask(|f| f.acquire, device) != 0
        }

        fn reset(&self, device: u8) {
            // The first resets the device, but not the library's copy of its
            // state from before. The second does that for the buttons.
            self.ask(|f| f.reset, device);
            self.ask(|f| f.reset_buttons, device);
        }

        fn set_button(&self, device: u8, button: u8, down: bool) -> bool {
            // SAFETY: see `ask`. It rejects devices we do not own and buttons
            // that do not exist.
            self.with(|f| unsafe { (f.set_button)(down.into(), device.into(), button) != 0 })
        }

        fn relinquish(&self, device: u8) {
            // SAFETY: see `ask`.
            self.with(|f| unsafe { (f.relinquish)(device.into()) });
        }
    }

    fn candidates() -> Vec<PathBuf> {
        const DLL: &str = "vJoyInterface.dll";
        const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{8E31F76F-74C3-47F1-9550-E041EEDC5FBB}_is1";
        let mut dirs = Vec::new();
        dirs.extend(registry_string(UNINSTALL, "DllX64Location").map(PathBuf::from));
        if let Some(programs) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            dirs.push(programs.join(r"vJoy\x64"));
            dirs.push(programs.join("vJoy"));
        }
        dirs.retain(|d| d.is_absolute());
        dirs.into_iter().map(|d| d.join(DLL)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::Instant;

    const UP: Shift = Shift { up: true, target_gear: 4 };
    const DOWN: Shift = Shift { up: false, target_gear: 3 };

    #[derive(Clone)]
    struct Fake(Arc<Mutex<FakeState>>);

    struct FakeState {
        status: Status,
        buttons: u8,
        log: Vec<(String, Instant)>,
        /// Buttons that are down in the library's copy, and in the device.
        copy: BTreeSet<u8>,
        device: BTreeSet<u8>,
    }

    impl Fake {
        fn state(&self) -> MutexGuard<'_, FakeState> {
            self.0.lock().unwrap()
        }

        fn log(&self, entry: String) {
            self.state().log.push((entry, Instant::now()));
        }

        fn take_log(&self) -> Vec<String> {
            self.state().log.drain(..).map(|(entry, _)| entry).collect()
        }

        fn set_status(&self, status: Status) {
            self.state().status = status;
        }

        fn down(&self) -> Vec<u8> {
            self.state().device.iter().copied().collect()
        }
    }

    impl Driver for Fake {
        fn is_enabled(&self) -> bool {
            true
        }
        fn status(&self, _: u8) -> Status {
            self.state().status
        }
        fn owner(&self, _: u8) -> Option<ProcessInfo> {
            Some(ProcessInfo { pid: 99, name: "other.exe".into() })
        }
        fn buttons(&self, _: u8) -> u8 {
            self.state().buttons
        }
        fn acquire(&self, device: u8) -> bool {
            self.log(format!("acquire {device}"));
            self.set_status(Status::Own);
            true
        }
        fn reset(&self, device: u8) {
            self.log(format!("reset {device}"));
            let mut state = self.state();
            state.copy.clear();
            state.device.clear();
        }
        fn set_button(&self, _: u8, button: u8, down: bool) -> bool {
            self.log(format!("{}{button}", if down { "+" } else { "-" }));
            let mut state = self.state();
            if down {
                state.copy.insert(button);
            } else {
                state.copy.remove(&button);
            }
            let accepted = state.status == Status::Own;
            if accepted {
                state.device = state.copy.clone();
            }
            accepted
        }
        fn relinquish(&self, device: u8) {
            self.log(format!("relinquish {device}"));
        }
    }

    fn vjoy(status: Status, buttons: u8, layout: VJoyLayout) -> (VJoy<Fake>, Fake) {
        let fake = Fake(Arc::new(Mutex::new(FakeState {
            status,
            buttons,
            log: Vec::new(),
            copy: BTreeSet::new(),
            device: BTreeSet::new(),
        })));
        let config = OutputConfig { vjoy_device: 2, vjoy_layout: layout, ..Default::default() };
        let mut vjoy = VJoy::new(&config, || None);
        vjoy.driver = Some(fake.clone());
        (vjoy, fake)
    }

    #[test]
    fn button_numbers() {
        let direct = VJoyLayout::DirectGears { first_button: 1 };
        assert_eq!(VJoyLayout::default().button(UP), Some(13));
        assert_eq!(VJoyLayout::default().button(DOWN), Some(14));
        assert_eq!(direct.button(UP), Some(4));
        assert_eq!(direct.button(Shift { up: false, target_gear: 0 }), None);
        assert_eq!(direct.button(Shift { up: true, target_gear: 11 }), None);
        assert_eq!(VJoyLayout::DirectGears { first_button: 255 }.button(UP), None);
        assert_eq!(VJoyLayout::Sequential { up: 0, down: 1 }.button(UP), None);
        assert_eq!((VJoyLayout::default().buttons_needed(), direct.buttons_needed()), (14, 10));
    }

    #[test]
    fn takes_only_its_own_device_and_gives_it_back() {
        let (mut v, fake) = vjoy(Status::Free, 16, VJoyLayout::default());
        assert_eq!(v.health(), Health::Ready);
        assert_eq!(v.health(), Health::Ready);
        v.press(UP).unwrap();
        v.release();
        v.release();
        v.press(DOWN).unwrap();
        drop(v);
        assert_eq!(
            fake.take_log(),
            ["acquire 2", "reset 2", "+13", "-13", "+14", "-14", "relinquish 2"]
        );
    }

    #[test]
    fn leaves_a_busy_device_alone_until_it_is_free() {
        let (mut v, fake) = vjoy(Status::Busy, 16, VJoyLayout::default());
        assert!(matches!(v.health(), Health::DeviceBusy { owner: Some(p) } if p.pid == 99));
        assert!(matches!(v.press(UP), Err(OutputError::NotReady(_))));
        assert!(fake.take_log().is_empty());
        fake.set_status(Status::Free);
        assert_eq!(v.health(), Health::Ready);
        assert!(v.press(UP).is_ok());
    }

    #[test]
    fn explains_what_is_missing() {
        let (mut v, _) = vjoy(Status::Free, 8, VJoyLayout::default());
        assert_eq!(v.health(), Health::NotEnoughButtons { have: 8, need: 14 });
        let (mut v, _) = vjoy(Status::Missing, 0, VJoyLayout::default());
        assert_eq!(v.health(), Health::DeviceMissing);
        v.driver = None;
        assert_eq!(v.health(), Health::DriverMissing);
    }

    #[test]
    fn recovers_after_losing_the_device() {
        let (mut v, fake) = vjoy(Status::Free, 16, VJoyLayout::default());
        assert_eq!(v.health(), Health::Ready);
        fake.set_status(Status::Free);
        assert!(v.press(UP).is_err());
        assert_eq!(v.health(), Health::Ready);
        assert!(v.press(UP).is_ok());
    }

    #[test]
    fn a_failed_press_does_not_come_back_later() {
        let (mut v, fake) = vjoy(Status::Free, 16, VJoyLayout::default());
        assert_eq!(v.health(), Health::Ready);
        // The device refuses a moment, without anybody taking it away.
        fake.set_status(Status::Unknown);
        assert!(v.press(UP).is_err());
        assert!(fake.state().copy.is_empty());
        fake.set_status(Status::Own);
        v.press(DOWN).unwrap();
        assert_eq!(fake.down(), [14]);
    }

    #[test]
    fn a_device_that_was_taken_away_is_no_longer_ours() {
        let (mut v, fake) = vjoy(Status::Free, 16, VJoyLayout::default());
        assert_eq!(v.health(), Health::Ready);
        fake.set_status(Status::Busy);
        assert!(matches!(v.health(), Health::DeviceBusy { .. }));
        fake.take_log();
        assert!(matches!(v.press(UP), Err(OutputError::NotReady(_))));
        drop(v);
        assert!(fake.take_log().is_empty(), "neither pressed nor given back");
    }

    #[test]
    fn names_the_owner_only_if_it_is_certain() {
        let all = || vec![(4464, "explorer.exe".to_owned()), (70_001, "SimHubWPF.exe".to_owned())];
        let simhub = ProcessInfo { pid: 70_001, name: "SimHubWPF.exe".into() };
        assert_eq!(owner_among(all(), 70_001 & 0xFFFF), Some(simhub));
        assert_eq!(owner_among(all(), 4464).map(|p| p.pid), Some(4464));
        assert_eq!(owner_among(all(), 5), None);
        let mut two = all();
        two.push((70_000, "other.exe".into()));
        assert_eq!(owner_among(two, 4464), None);
    }

    #[test]
    fn gear_buttons_work_like_a_lever() {
        let (mut v, fake) = vjoy(Status::Free, 16, VJoyLayout::DirectGears { first_button: 1 });
        assert!(v.latches());
        v.press(DOWN).unwrap();
        v.press(UP).unwrap();
        v.press(UP).unwrap();
        fake.state().log.drain(..2);
        let released_for = {
            let log = &fake.state().log;
            log[4].1 - log[3].1
        };
        assert!(released_for >= REPRESS, "the game has to see the button up: {released_for:?}");
        assert_eq!(fake.take_log(), ["+3", "-3", "+4", "-4", "+4"]);
        assert_eq!(fake.down(), [4]);
        drop(v);
        assert_eq!(fake.take_log(), ["-4", "relinquish 2"]);
    }
}
