//! Getting a gear change into the game.
//!
//! There is no way that suits everybody:
//!
//! * A **key press** works without installing anything, but the game follows
//!   the last device used. For a moment the wheel or gamepad is not the active
//!   one, and its force feedback stops or stays frozen (issue #10).
//! * A **vJoy button** is a wheel button like any other, so the wheel is
//!   expected to stay active. This is the choice for wheels, provided the real
//!   wheel remains "Device 1" in the game.
//! * The **gamepad proxy** replaces the pad with a virtual one that presses the
//!   shift button itself. The game sees a single gamepad all the time. It needs
//!   two drivers and loses the impulse triggers, hence experimental.
//!
//! A *second* virtual gamepad is not offered on purpose: every report it sends
//! carries centred sticks and released triggers, which yanks the steering.

// Without Windows, only the tests use the logic around the drivers.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod hidhide;
mod keyboard;
#[cfg_attr(not(windows), allow(dead_code))]
mod proxy;
#[cfg_attr(not(windows), allow(dead_code))]
mod vjoy;
mod worker;

pub use proxy::{PadButton, ProxyConfig};
pub use vjoy::{VJoyInfo, VJoyLayout, vjoy_info};
pub use worker::{GateFn, OpenFn, Outcome, OutputWorker, ShiftResult, TEST_ID};

use crate::keys::Key;
use crate::net::ProcessInfo;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::RangeInclusive;
use std::time::Duration;

/// One gear change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shift {
    pub up: bool,
    /// The gear to end up in, for backends with one button per gear.
    pub target_gear: u8,
}

/// Something that can press "shift up" and "shift down".
///
/// Calls come from one thread, each `press` followed by a `release` after the
/// hold time. Dropping a backend has to release everything as well.
pub trait ShiftOutput: Send {
    /// The current state. May try to connect, so it can take a while.
    fn health(&mut self) -> Health;

    fn press(&mut self, shift: Shift) -> Result<(), OutputError>;

    /// Lets go of everything. Must be harmless when nothing is pressed.
    fn release(&mut self);

    /// Whether `release` has failed, so that something is still down. It gets
    /// called again until this is over, and nothing is pressed before that.
    fn is_stuck(&self) -> bool {
        false
    }

    /// Whether this is a joystick, which reaches the game no matter which
    /// window is active and which rights the game has.
    fn is_joystick(&self) -> bool {
        false
    }

    /// Whether a gear stays engaged by *keeping* its button down, like the
    /// lever of an H-pattern shifter. `release` then only ends a test or the
    /// session, and `press` has to let go of the previous gear.
    fn latches(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputError {
    NotReady(Health),
    /// No button is assigned to this gear.
    NoSuchGear(u8),
    System(String),
}

impl fmt::Display for OutputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotReady(health) => health.fmt(f),
            Self::NoSuchGear(gear) => write!(f, "no button for gear {gear}"),
            Self::System(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for OutputError {}

/// Whether a backend can do its job, and if not, what is missing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    /// Still being opened.
    Starting,
    Ready,
    DriverMissing,
    /// The driver is there, but not the joystick or gamepad.
    DeviceMissing,
    /// Works, but the game sees the real gamepad next to the virtual one and may
    /// listen to both. Either HidHide is missing, or it did not obey.
    PadVisible {
        installed: bool,
    },
    /// Another program feeds this joystick. We never take it away.
    DeviceBusy {
        owner: Option<ProcessInfo>,
    },
    NotEnoughButtons {
        have: u8,
        need: u8,
    },
    /// Not available on this system.
    Unsupported,
    Error(String),
}

impl Health {
    /// Whether a shift would arrive.
    pub fn can_press(&self) -> bool {
        matches!(self, Self::Ready | Self::PadVisible { .. })
    }
}

impl fmt::Display for Health {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Starting => f.write_str("starting"),
            Self::Ready => f.write_str("ready"),
            Self::DriverMissing => f.write_str("driver not installed"),
            Self::DeviceMissing => f.write_str("device not found"),
            Self::PadVisible { .. } => f.write_str("the real gamepad is not hidden"),
            Self::DeviceBusy { owner: Some(p) } => {
                write!(f, "device used by {} (process {})", p.name, p.pid)
            }
            Self::DeviceBusy { owner: None } => f.write_str("device used by another program"),
            Self::NotEnoughButtons { have, need } => {
                write!(f, "device has {have} buttons, {need} are needed")
            }
            Self::Unsupported => f.write_str("not supported on this system"),
            Self::Error(text) => f.write_str(text),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BackendKind {
    #[default]
    Keyboard,
    VJoy,
    GamepadProxy,
    /// Does nothing, successfully.
    Null,
}

/// Shortest and longest useful press in milliseconds. The game looks at its
/// inputs once per frame and misses anything shorter.
pub const HOLD_MS: RangeInclusive<u16> = 20..=200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    pub backend: BackendKind,
    pub key_up: Key,
    pub key_down: Key,
    /// How long to hold the key or button. Values outside [`HOLD_MS`] are
    /// moved to its nearest end. 50 ms are three frames at 60 fps.
    pub hold_ms: u16,
    /// 1 to 16.
    pub vjoy_device: u8,
    pub vjoy_layout: VJoyLayout,
    pub proxy: ProxyConfig,
    /// Keyboard only: switch the gamepad's motors off after a shift if the pad
    /// was not touched meanwhile, in case the game left them running. Untested.
    pub clear_stuck_rumble: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        let (key_up, key_down) = Key::DEFAULT_SHIFT;
        Self {
            backend: BackendKind::default(),
            key_up,
            key_down,
            hold_ms: 50,
            vjoy_device: 1,
            vjoy_layout: VJoyLayout::default(),
            proxy: ProxyConfig::default(),
            clear_stuck_rumble: false,
        }
    }
}

impl OutputConfig {
    /// The hold time within its limits.
    pub fn hold(&self) -> Duration {
        Duration::from_millis(self.hold_ms.clamp(*HOLD_MS.start(), *HOLD_MS.end()).into())
    }

    /// Whether switching to `other` requires opening the device again.
    fn needs_reopening(&self, other: &Self) -> bool {
        Self { hold_ms: 0, ..self.clone() } != Self { hold_ms: 0, ..other.clone() }
    }
}

/// Opens the configured backend. Problems show up in its health.
fn open(config: &OutputConfig) -> Box<dyn ShiftOutput> {
    // Whatever is used now, a crash of the proxy may have left the gamepad
    // hidden from every game.
    hidhide::restore();
    match config.backend {
        BackendKind::Keyboard => Box::new(keyboard::Keyboard::new(config, keyboard::System)),
        BackendKind::VJoy => vjoy::open(config),
        BackendKind::GamepadProxy => proxy::open(config),
        BackendKind::Null => Box::new(Null),
    }
}

struct Null;

impl ShiftOutput for Null {
    fn health(&mut self) -> Health {
        Health::Ready
    }

    fn press(&mut self, _: Shift) -> Result<(), OutputError> {
        Ok(())
    }

    fn release(&mut self) {}
}

/// Takes the place of a backend this system does not have.
#[cfg(not(windows))]
struct Unsupported;

#[cfg(not(windows))]
impl ShiftOutput for Unsupported {
    fn health(&mut self) -> Health {
        Health::Unsupported
    }

    fn press(&mut self, _: Shift) -> Result<(), OutputError> {
        Err(OutputError::NotReady(Health::Unsupported))
    }

    fn release(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_has_sane_defaults_and_survives_a_round_trip() {
        let config = OutputConfig::default();
        assert_eq!((config.key_up, config.key_down), (Key::E, Key::Q));
        assert_eq!(config.hold(), Duration::from_millis(50));
        let json = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<OutputConfig>(&json).unwrap(), config);
        // Old or partial files keep working.
        let partial = r#"{"backend":"VJoy","vjoy_layout":{"DirectGears":{"first_button":3}}}"#;
        let config: OutputConfig = serde_json::from_str(partial).unwrap();
        assert_eq!(config.vjoy_layout, VJoyLayout::DirectGears { first_button: 3 });
        assert_eq!(config.hold_ms, 50);
    }

    #[test]
    fn hold_time_is_limited() {
        let hold = |hold_ms| OutputConfig { hold_ms, ..Default::default() }.hold().as_millis();
        assert_eq!([hold(0), hold(35), hold(9999)], [20, 35, 200]);
    }

    #[test]
    fn only_the_hold_time_changes_without_reopening() {
        let a = OutputConfig::default();
        assert!(!a.needs_reopening(&OutputConfig { hold_ms: 80, ..a.clone() }));
        assert!(a.needs_reopening(&OutputConfig { key_up: Key::Q, ..a.clone() }));
    }

    #[cfg(not(windows))]
    #[test]
    fn backends_admit_that_they_do_not_exist_here() {
        for backend in [BackendKind::Keyboard, BackendKind::VJoy, BackendKind::GamepadProxy] {
            let mut output = open(&OutputConfig { backend, ..Default::default() });
            assert_eq!(output.health(), Health::Unsupported);
            assert!(output.press(Shift { up: true, target_gear: 2 }).is_err());
            output.release();
        }
    }
}
