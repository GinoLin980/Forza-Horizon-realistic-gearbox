use crate::settings::{KeySlot, Settings};
use fhrg_core::{CarKey, Reason, ShiftMap, Status};
use fhrg_platform::doctor::{Finding, Fix, FixError};
use fhrg_platform::game::{Gate, Title};
use fhrg_platform::net::BindError;
use fhrg_platform::output::{Health, OutputError};
use fhrg_telemetry::Drivetrain;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

/// Everything there is to show, at one moment.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Seconds since the start.
    pub time: f64,
    pub link: Link,
    /// Whether the program shifts at all, or only watches.
    pub enabled: bool,
    pub status: Status,
    pub car: Option<CarView>,
    /// First gear first, up to the highest one known or guessed.
    pub gears: Arc<Vec<GearView>>,
    pub engine: EngineView,
    pub map: Arc<ShiftMap>,
    /// Newest first.
    pub shifts: Arc<Vec<ShiftRecord>>,
    pub output: OutputView,
    pub settings: Arc<Settings>,
    /// The most serious first.
    pub findings: Arc<Vec<Finding>>,
    pub game: GameView,
    /// A repair is under way, perhaps waiting for the administrator prompt.
    pub repairing: bool,
    /// This PC in the home network, for the settings of an Xbox.
    pub addresses: Arc<Vec<Ipv4Addr>>,
    pub reflecting: bool,
    pub demo: Option<DemoView>,
    /// Waiting for a key to be pressed for this.
    pub capturing: Option<KeySlot>,
    pub recording: Option<Arc<PathBuf>>,
    pub cars_known: usize,
    /// A newer release.
    pub update: Option<Arc<str>>,
    pub notice: Option<Notice>,
    /// The program was started again with more rights: make room for it.
    pub should_quit: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub state: LinkState,
    pub port: u16,
    /// Packets per second.
    pub rate: f32,
    pub packets: u64,
    pub sender: Option<IpAddr>,
    /// Requests to forward packets that cannot be fulfilled.
    pub forward_error: Option<ForwardError>,
}

/// Why no packets are passed on to other programs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForwardError {
    /// This program listens there itself.
    OurOwnAddress(SocketAddr),
    /// Port 0, or one that belongs to the game.
    BadTarget(SocketAddr),
    System(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum LinkState {
    /// No packet yet.
    #[default]
    Waiting,
    Live,
    /// Packets arrive, but nobody is driving: menu, loading, rewind.
    NotDriving,
    /// There were packets, but not lately.
    Silent,
    /// Something arrives that is not Horizon telemetry.
    WrongFormat(usize),
    PortError(BindError),
    /// Packets come from the built-in simulator.
    Demo,
}

impl LinkState {
    /// Whether the car on display is moving right now.
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Live | Self::Demo)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarView {
    pub key: CarKey,
    /// 0 is D.
    pub class: i32,
    pub drivetrain: Drivetrain,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GearView {
    /// Engine rpm per m/s of road speed.
    pub rpm_per_speed: f32,
    /// Measured rather than extrapolated from its neighbours.
    pub known: bool,
}

#[derive(Clone, Debug, Default)]
pub struct EngineView {
    pub idle: f32,
    /// End of the dial.
    pub max: f32,
    pub limit: f32,
    pub limit_known: bool,
    pub calibrated: bool,
    /// Measured share of the torque curve.
    pub coverage: f32,
    /// Assumed full-load curve as (rpm, Nm).
    pub curve: Arc<Vec<(f32, f32)>>,
    /// The part of it that was measured.
    pub measured: Arc<Vec<(f32, f32)>>,
    /// (rpm, W)
    pub peak_power: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftBy {
    Program,
    Driver,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShiftRecord {
    pub time: f64,
    pub from: u8,
    pub to: u8,
    pub by: ShiftBy,
    /// Meaningless for shifts by the driver.
    pub reason: Reason,
    /// m/s
    pub speed: f32,
    /// Engine speed before the shift.
    pub rpm: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OutputView {
    pub health: Health,
    /// Why keys are not sent at the moment. `Open` if they are.
    pub gate: Gate,
    pub last_error: Option<OutputError>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GameView {
    /// Nobody has looked yet.
    #[default]
    Unknown,
    NotRunning,
    /// Without a title if it is one this program does not know.
    Running(Option<Title>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemoView {
    pub vehicle: &'static str,
    pub scenario: &'static str,
    /// 0 to 1.
    pub progress: f32,
}

/// Something that just happened, shown for a while.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    /// Counts up, to tell two equal notices apart.
    pub id: u64,
    pub time: f64,
    pub kind: NoticeKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NoticeKind {
    Fixed(Fix),
    FixFailed(Fix, FixError),
    /// The settings or the garage could not be read. The files were put aside.
    FilesSetAside(Vec<PathBuf>),
    SaveFailed(String),
    RecordingSaved(PathBuf),
    RecordingFailed(String),
    TestSent,
    TestFailed(OutputError),
    /// Nothing was pressed, for this reason.
    TestBlocked(Gate),
    /// The output has changed in the meantime.
    TestDropped,
    /// The driver of the reflect helper looks at one port only.
    ReflectStopped,
    UpToDate,
    UpdateCheckFailed,
}
