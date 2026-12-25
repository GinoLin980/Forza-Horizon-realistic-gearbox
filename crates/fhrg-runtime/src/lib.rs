//! Runs the gearbox and nothing else.
//!
//! ```text
//!   socket or simulator ──► gearbox thread ──► output thread (keys, buttons)
//!                             │        ▲
//!                  Snapshot   ▼        │ Command
//!                         any front end
//! ```
//!
//! A front end starts a [`Runtime`], receives [`Snapshot`]s and sends
//! [`Command`]s. It cannot slow a gear change down, and replacing it does not
//! touch the logic. Slow questions about the system are asked on a third
//! thread, disk access happens on a fourth.

mod bench;
mod gearbox;
mod monitor;
mod settings;
mod snapshot;
mod store;
mod update;

pub use bench::{DemoChoice, demo_scenarios, demo_vehicles};
pub use gearbox::{Command, Options, Runtime};
pub use settings::{Hotkeys, KeySlot, Language, Settings, Units};
pub use snapshot::{
    CarView, DemoView, EngineView, ForwardError, GameView, GearView, Link, LinkState, Notice,
    NoticeKind, OutputView, ShiftBy, ShiftRecord, Snapshot,
};

// What a front end needs from the crates below, so that it depends on one.
pub use fhrg_core::{
    CarKey, Config, DriveMode, EngineKind, Fault, GearEstimate, GearboxChoice, GearboxKind,
    MAX_GEARS, Phase, Reason, ShiftMap, ShiftMapRow, Signals, Status,
};
pub use fhrg_platform::doctor::{
    Finding, FindingKind, Fix, FixError, ForeignSender, RELAUNCH_FLAG, Severity,
    run_elevated_helper,
};
pub use fhrg_platform::game::{Gate, Title};
pub use fhrg_platform::keys::Key;
pub use fhrg_platform::net::{
    BindError, DEFAULT_PORT, PortProblem, ProcessInfo, Scope, validate_port,
};
pub use fhrg_platform::output::{
    BackendKind, HOLD_MS, Health, OutputConfig, OutputError, PadButton, VJoyLayout,
};
pub use fhrg_platform::reflect::{REFLECT_IP, ReflectError, driver_files, has_driver_files};
pub use fhrg_telemetry::Drivetrain;

/// Where bugs are reported and new versions appear.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
