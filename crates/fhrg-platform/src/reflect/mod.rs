//! Last resort for a game that may not talk to this PC: let the network driver
//! turn its packets around.
//!
//! The game is told to send to [`REFLECT_IP`], an address that belongs to
//! nobody. The packets leave for the network, where the sandbox does not object.
//! WinDivert catches them on the way out, swaps sender and receiver, and hands
//! them back as if they had just come in.
//!
//! Use the loopback exemption first, see [`doctor`](crate::doctor). This needs a
//! kernel driver that virus scanners like to complain about, administrator
//! rights for as long as it runs, and a network connection. Whether the game's
//! anti-cheat minds is unknown. Therefore:
//!
//! * It never starts by itself.
//! * The program neither contains nor downloads the driver. The user puts
//!   `WinDivert.dll` and `WinDivert64.sys` (x64, from WinDivert-2.2.2-A) next to
//!   our executable. Only the original files are accepted, because they are
//!   loaded with administrator rights.
//! * The driver works in an elevated copy of this program that ends with us.
//!
//! ```text
//!  Reflector ◄── state and counters, over local UDP ── run_helper (elevated)
//!            ── stop ──►                                 └ divert: the packet loop
//! ```

#[cfg(windows)]
mod divert;

use crate::doctor::{EXIT_BAD_ARGUMENTS, EXIT_FAILED, FixError, HelperCommand, start_helper};
use crate::net::validate_port;
use crate::sys::process::Elevated;
use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The address to enter in the game while this is running. TEST-NET-1 is set
/// aside for documentation, so no real computer has it.
pub const REFLECT_IP: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

/// What has passed through the driver so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReflectCounters {
    /// Packets the game has sent. Zero proves that it does not send.
    pub diverted: u64,
    /// Packets handed back successfully.
    pub reinjected: u64,
}

/// Why the driver does not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReflectError {
    /// The two files are not next to our executable.
    FilesMissing,
    /// They are not the original ones of WinDivert 2.2.2-A for x64.
    FilesUnknown,
    NotAdmin,
    /// Windows does not accept the driver's signature.
    SignatureRejected,
    /// Another program has loaded a different version. A reboot helps.
    OtherVersionLoaded,
    /// Security software, or a virtual machine.
    Blocked,
    /// The Windows service "Base Filtering Engine" is not running.
    FilteringEngineOff,
    /// The elevated copy has given up before it got to the driver.
    HelperFailed,
    Os(u32),
}

impl ReflectError {
    // Codes of our own use the bit Windows reserves for applications.
    const FILES_MISSING: u32 = 1 << 29 | 1;
    const FILES_UNKNOWN: u32 = 1 << 29 | 2;
    const HELPER_FAILED: u32 = 1 << 29 | 3;

    fn from_code(code: u32) -> Self {
        match code {
            Self::FILES_MISSING | 2 => Self::FilesMissing,
            Self::FILES_UNKNOWN => Self::FilesUnknown,
            5 => Self::NotAdmin,
            577 => Self::SignatureRejected,
            654 => Self::OtherVersionLoaded,
            1275 => Self::Blocked,
            1753 => Self::FilteringEngineOff,
            Self::HELPER_FAILED => Self::HelperFailed,
            other => Self::Os(other),
        }
    }

    fn code(self) -> u32 {
        match self {
            Self::FilesMissing => Self::FILES_MISSING,
            Self::FilesUnknown => Self::FILES_UNKNOWN,
            Self::NotAdmin => 5,
            Self::SignatureRejected => 577,
            Self::OtherVersionLoaded => 654,
            Self::Blocked => 1275,
            Self::FilteringEngineOff => 1753,
            Self::HelperFailed => Self::HELPER_FAILED,
            Self::Os(code) => code,
        }
    }
}

impl fmt::Display for ReflectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::FilesMissing => "WinDivert.dll or WinDivert64.sys is missing",
            Self::FilesUnknown => "not the files of WinDivert 2.2.2-A for x64",
            Self::NotAdmin => "administrator rights are missing",
            Self::SignatureRejected => "Windows rejects the driver's signature",
            Self::OtherVersionLoaded => "another version of the driver is loaded",
            Self::Blocked => "the driver was blocked",
            Self::FilteringEngineOff => "the Base Filtering Engine service is off",
            Self::HelperFailed => "the elevated copy of the program has failed",
            Self::Os(code) => return write!(f, "error {code}"),
        })
    }
}

impl std::error::Error for ReflectError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReflectState {
    Starting,
    Running,
    Stopped,
    Failed(ReflectError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReflectStatus {
    pub state: ReflectState,
    pub counters: ReflectCounters,
}

/// Where the user has to put the two files.
pub fn driver_files() -> io::Result<[PathBuf; 2]> {
    let exe = std::env::current_exe()?;
    Ok(["WinDivert.dll", "WinDivert64.sys"].map(|name| exe.with_file_name(name)))
}

/// Whether the two files are there. They are examined when they get loaded.
pub fn has_driver_files() -> bool {
    driver_files().is_ok_and(|files| files.iter().all(|f| f.is_file()))
}

/// The running reflection, as seen by the app. Dropping it ends it.
pub struct Reflector {
    process: Option<Elevated>,
    control: UdpSocket,
    nonce: u64,
    /// Where the helper sends from, once it has reported.
    helper: Option<SocketAddr>,
    status: ReflectStatus,
}

impl Reflector {
    /// Asks for administrator rights and starts the helper. Blocks while the
    /// prompt is open. Whether the driver works shows in [`status`](Self::status)
    /// a moment later.
    pub fn start(port: u16) -> Result<Self, FixError> {
        validate_port(port)?;
        if cfg!(windows) && !has_driver_files() {
            // No need to bother anybody with an administrator prompt.
            return Err(FixError::Reflect(ReflectError::FilesMissing));
        }
        let mut reflector = Self::open().map_err(|e| FixError::System(e.to_string()))?;
        let control = reflector.control_port().map_err(|e| FixError::System(e.to_string()))?;
        reflector.process = Some(start_helper(HelperCommand::Reflect {
            port,
            parent: std::process::id(),
            control,
            nonce: reflector.nonce,
        })?);
        Ok(reflector)
    }

    fn open() -> io::Result<Self> {
        let control = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        control.set_nonblocking(true)?;
        let status =
            ReflectStatus { state: ReflectState::Starting, counters: ReflectCounters::default() };
        Ok(Self { process: None, control, nonce: crate::net::random(), helper: None, status })
    }

    fn control_port(&self) -> io::Result<u16> {
        self.control.local_addr().map(|a| a.port())
    }

    /// Never blocks.
    pub fn status(&mut self) -> ReflectStatus {
        self.read_reports();
        let is_over = |s| matches!(s, ReflectState::Stopped | ReflectState::Failed(_));
        if !is_over(self.status.state)
            && let Some(code) = self.process.as_ref().and_then(|p| p.wait(Duration::ZERO))
        {
            // Its last words may have arrived just before it ended.
            self.read_reports();
            if !is_over(self.status.state) {
                self.status.state = state_after_exit(code);
            }
        }
        self.status
    }

    /// Waits until the driver works, or has failed.
    pub fn wait_until_running(&mut self, patience: Duration) -> Result<(), FixError> {
        let end = Instant::now() + patience;
        loop {
            match self.status().state {
                ReflectState::Running => return Ok(()),
                ReflectState::Failed(error) => return Err(FixError::Reflect(error)),
                ReflectState::Stopped => return Err(FixError::Reflect(ReflectError::HelperFailed)),
                ReflectState::Starting if Instant::now() >= end => return Err(FixError::Timeout),
                ReflectState::Starting => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    fn read_reports(&mut self) {
        let mut buf = [0; 64];
        // Errors are "nothing there" or the echo of a failed send.
        while let Ok((len, from)) = self.control.recv_from(&mut buf) {
            if let Some(status) = decode_status(&buf[..len], self.nonce) {
                self.helper = Some(from);
                self.status = status;
            }
        }
    }
}

/// What it means that the helper has ended without saying why. Its own exit
/// codes are not those of Windows, all others are.
fn state_after_exit(code: u32) -> ReflectState {
    match i32::try_from(code) {
        Ok(0) => ReflectState::Stopped,
        Ok(EXIT_BAD_ARGUMENTS | EXIT_FAILED) => ReflectState::Failed(ReflectError::HelperFailed),
        _ => ReflectState::Failed(ReflectError::Os(code)),
    }
}

impl Drop for Reflector {
    fn drop(&mut self) {
        self.read_reports();
        // If this gets lost, the helper notices that our socket is gone.
        if let Some(helper) = self.helper {
            let _ = self.control.send_to(&stop_message(self.nonce), helper);
        }
    }
}

// The conversation between app and helper. The nonce keeps out strangers.

const STATUS: &[u8; 4] = b"FHRS";
const STOP: &[u8; 4] = b"FHRX";
const STATUS_LEN: usize = 33;

fn stop_message(nonce: u64) -> [u8; 12] {
    let mut message = [0; 12];
    message[..4].copy_from_slice(STOP);
    message[4..].copy_from_slice(&nonce.to_le_bytes());
    message
}

fn encode_status(status: ReflectStatus, nonce: u64) -> [u8; STATUS_LEN] {
    let (state, code) = match status.state {
        ReflectState::Starting => (0, 0),
        ReflectState::Running => (1, 0),
        ReflectState::Stopped => (2, 0),
        ReflectState::Failed(error) => (3, error.code()),
    };
    let mut message = [0; STATUS_LEN];
    message[..4].copy_from_slice(STATUS);
    message[4..12].copy_from_slice(&nonce.to_le_bytes());
    message[12] = state;
    message[13..17].copy_from_slice(&code.to_le_bytes());
    message[17..25].copy_from_slice(&status.counters.diverted.to_le_bytes());
    message[25..].copy_from_slice(&status.counters.reinjected.to_le_bytes());
    message
}

fn decode_status(message: &[u8], nonce: u64) -> Option<ReflectStatus> {
    let message: &[u8; STATUS_LEN] = message.try_into().ok()?;
    let number = |at: usize| message[at..].first_chunk().map(|b| u64::from_le_bytes(*b));
    if &message[..4] != STATUS || number(4)? != nonce {
        return None;
    }
    let code = message[13..].first_chunk().map(|b| u32::from_le_bytes(*b))?;
    let state = match message[12] {
        0 => ReflectState::Starting,
        1 => ReflectState::Running,
        2 => ReflectState::Stopped,
        3 => ReflectState::Failed(ReflectError::from_code(code)),
        _ => return None,
    };
    let counters = ReflectCounters { diverted: number(17)?, reinjected: number(25)? };
    Some(ReflectStatus { state, counters })
}

/// Reports to the app until it says stop or is gone.
fn report_until_stopped(
    control: &UdpSocket,
    nonce: u64,
    mut status: impl FnMut() -> ReflectStatus,
    mut parent_is_gone: impl FnMut() -> bool,
) -> io::Result<()> {
    control.set_read_timeout(Some(Duration::from_millis(250)))?;
    let mut buf = [0; 64];
    loop {
        let status = status();
        let sent = control.send(&encode_status(status, nonce));
        let is_over = !matches!(status.state, ReflectState::Starting | ReflectState::Running);
        if is_over || parent_is_gone() {
            return Ok(());
        }
        // Nobody listens on the app's port any more: it has dropped us.
        let is_refused = |e: &io::Error| {
            matches!(e.kind(), io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionRefused)
        };
        if sent.is_err_and(|e| is_refused(&e)) {
            return Ok(());
        }
        match control.recv(&mut buf) {
            Ok(len) if buf[..len] == stop_message(nonce) => return Ok(()),
            Err(e) if is_refused(&e) => return Ok(()),
            _ => {}
        }
    }
}

/// The elevated side. Returns when it is no longer needed.
#[cfg(windows)]
pub(crate) fn run_helper(port: u16, parent: u32, control: u16, nonce: u64) -> Result<(), String> {
    use crate::sys::process::Watched;

    // With a standard account, an administrator has signed in for us, and that
    // is a different user who may not open the app's process. We still notice
    // when it is gone, because nobody receives our reports any more.
    let parent = Watched::new(parent);
    let parent_is_gone = || parent.as_ref().is_some_and(Watched::has_exited);
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    socket.connect((Ipv4Addr::LOCALHOST, control)).map_err(|e| e.to_string())?;

    match divert::Divert::start(port) {
        Ok(divert) => {
            // Reflected packets come from outside as far as the firewall can
            // tell. Should this fail, the counters will tell the user.
            let state = crate::doctor::firewall_state(port);
            if state.is_none_or(|s| s.blocked || !s.allows_reflected) {
                let _ = crate::doctor::allow_telemetry(port);
            }
            let result = report_until_stopped(&socket, nonce, || divert.status(), parent_is_gone);
            drop(divert);
            result.map_err(|e| e.to_string())
        }
        Err(error) => {
            let status = ReflectStatus {
                state: ReflectState::Failed(error),
                counters: ReflectCounters::default(),
            };
            let _ = socket.send(&encode_status(status, nonce));
            Err(error.to_string())
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn run_helper(_: u16, _: u32, _: u16, _: u64) -> Result<(), String> {
    Err("not supported on this system".into())
}

/// Selects outgoing telemetry to [`REFLECT_IP`] and nothing else.
fn filter(port: u16) -> String {
    format!(
        "outbound and !loopback and ip and udp and ip.DstAddr == {REFLECT_IP} and udp.DstPort == {port}"
    )
}

/// Swaps sender and receiver of an IPv4 packet to [`REFLECT_IP`], so that it
/// arrives here and seems to come from there. Returns `false`, and changes
/// nothing, if it is any other packet.
///
/// Both addresses enter the IP and UDP checksums as a sum, so swapping them
/// leaves the checksums valid.
fn turn_around(packet: &mut [u8]) -> bool {
    const UDP: u8 = 17;
    if packet.len() < 20 || packet[0] >> 4 != 4 || packet[9] != UDP {
        return false;
    }
    let (source, destination) = packet[12..20].split_at_mut(4);
    if *destination != REFLECT_IP.octets() {
        return false;
    }
    source.swap_with_slice(destination);
    true
}

/// Clears "outbound" in the flags of a packet, and the marks that say its
/// checksums are valid. Those are often left to the network card, which this
/// packet will never see, so the driver has to calculate them.
fn as_inbound(flags: u32) -> u32 {
    const OUTBOUND: u32 = 1 << 17;
    const IP_CHECKSUM: u32 = 1 << 21;
    const UDP_CHECKSUM: u32 = 1 << 23;
    flags & !(OUTBOUND | IP_CHECKSUM | UDP_CHECKSUM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn packet(source: [u8; 4], destination: [u8; 4]) -> Vec<u8> {
        let mut p = vec![
            0x45, 0, 0, 32, 0x12, 0x34, 0, 0, 128, 17, 0, 0, // checksum follows
        ];
        p.extend(source);
        p.extend(destination);
        p.extend([0x14, 0x82, 0x1F, 0x40, 0, 12, 0, 0, 1, 2, 3, 4]);
        let checksum = !sum(&p[..20]);
        p[10..12].copy_from_slice(&checksum.to_be_bytes());
        p
    }

    fn sum(data: &[u8]) -> u16 {
        let mut sum: u32 =
            data.chunks(2).map(|w| u32::from(w[0]) << 8 | u32::from(*w.get(1).unwrap_or(&0))).sum();
        while sum > 0xFFFF {
            sum = (sum & 0xFFFF) + (sum >> 16);
        }
        sum as u16
    }

    #[test]
    fn turns_telemetry_around() {
        let before = packet([192, 168, 1, 20], REFLECT_IP.octets());
        let mut p = before.clone();
        assert!(turn_around(&mut p));
        assert_eq!(p[12..16], REFLECT_IP.octets());
        assert_eq!(p[16..20], [192, 168, 1, 20]);
        assert_eq!((&p[..12], &p[20..]), (&before[..12], &before[20..]));
        assert_eq!(sum(&p[..20]), 0xFFFF, "the checksum stays valid");
    }

    #[test]
    fn leaves_everything_else_alone() {
        let good = packet([192, 168, 1, 20], REFLECT_IP.octets());
        let mut tcp = good.clone();
        tcp[9] = 6;
        let mut v6 = good.clone();
        v6[0] = 0x60;
        for mut p in
            [packet([192, 168, 1, 20], [8, 8, 8, 8]), tcp, v6, good[..19].to_vec(), Vec::new()]
        {
            let before = p.clone();
            assert!(!turn_around(&mut p));
            assert_eq!(p, before);
        }
    }

    #[test]
    fn flags_and_filter() {
        assert_eq!(as_inbound(u32::MAX), !(1 << 17 | 1 << 21 | 1 << 23));
        assert_eq!(as_inbound(1 << 18), 1 << 18);
        assert_eq!(
            filter(8000),
            "outbound and !loopback and ip and udp and ip.DstAddr == 192.0.2.1 \
             and udp.DstPort == 8000"
        );
    }

    #[test]
    fn errors_survive_the_trip() {
        for code in [2, 5, 577, 654, 1275, 1753, 87] {
            let error = ReflectError::from_code(code);
            assert_eq!(ReflectError::from_code(error.code()), error);
        }
        assert_eq!(ReflectError::from_code(87), ReflectError::Os(87));
        for error in
            [ReflectError::FilesMissing, ReflectError::FilesUnknown, ReflectError::HelperFailed]
        {
            assert_eq!(ReflectError::from_code(error.code()), error);
        }
    }

    #[test]
    fn exit_codes_of_the_helper_are_not_those_of_windows() {
        assert_eq!(state_after_exit(0), ReflectState::Stopped);
        for code in [EXIT_BAD_ARGUMENTS, EXIT_FAILED] {
            let failed = ReflectState::Failed(ReflectError::HelperFailed);
            assert_eq!(state_after_exit(code as u32), failed);
        }
        let crashed = 0xC000_0005;
        assert_eq!(state_after_exit(crashed), ReflectState::Failed(ReflectError::Os(crashed)));
    }

    #[test]
    fn messages_survive_the_trip() {
        for state in [
            ReflectState::Starting,
            ReflectState::Running,
            ReflectState::Stopped,
            ReflectState::Failed(ReflectError::Blocked),
        ] {
            let counters = ReflectCounters { diverted: 1 << 40, reinjected: 3 };
            let status = ReflectStatus { state, counters };
            let message = encode_status(status, 77);
            assert_eq!(decode_status(&message, 77), Some(status));
            assert_eq!(decode_status(&message, 78), None);
            assert_eq!(decode_status(&message[..32], 77), None);
        }
    }

    fn helper(app: &Reflector) -> thread::JoinHandle<io::Result<()>> {
        let (port, nonce) = (app.control_port().unwrap(), app.nonce);
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.connect(("127.0.0.1", port)).unwrap();
        thread::spawn(move || {
            let mut packets = 0;
            let status = || {
                packets += 1;
                let counters = ReflectCounters { diverted: packets, reinjected: packets };
                ReflectStatus { state: ReflectState::Running, counters }
            };
            report_until_stopped(&socket, nonce, status, || false)
        })
    }

    fn join_soon(helper: thread::JoinHandle<io::Result<()>>) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !helper.is_finished() {
            assert!(Instant::now() < deadline, "the helper does not stop");
            thread::sleep(Duration::from_millis(5));
        }
        helper.join().unwrap().unwrap();
    }

    #[test]
    fn the_app_follows_and_stops_the_helper() {
        let mut app = Reflector::open().unwrap();
        assert_eq!(app.status().state, ReflectState::Starting);
        let helper = helper(&app);
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.status().counters.reinjected < 2 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(app.status().state, ReflectState::Running);
        drop(app);
        join_soon(helper);
    }

    #[test]
    fn the_helper_ends_when_the_app_is_gone() {
        let app = Reflector::open().unwrap();
        let helper = helper(&app);
        drop(app);
        join_soon(helper);

        let app = Reflector::open().unwrap();
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.connect(("127.0.0.1", app.control_port().unwrap())).unwrap();
        let status =
            ReflectStatus { state: ReflectState::Running, counters: ReflectCounters::default() };
        report_until_stopped(&socket, app.nonce, || status, || true).unwrap();
    }
}
