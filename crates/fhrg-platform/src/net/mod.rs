//! Receiving telemetry, and finding out why it does not arrive.
//!
//! Forza sends its packets to a single address and never learns whether anyone
//! received them, so everything that can go wrong is silent. The types here
//! name each cause instead of reporting "connection failed".

mod listener;
mod probe;
mod relay;

pub use listener::{BindError, Listener, Scope};
pub(crate) use probe::random;
pub use probe::{is_probe, probe, self_test, send_probe};
pub use relay::{Relay, RelayError};

use crate::sys;
use std::fmt;
use std::net::{Ipv4Addr, UdpSocket};
use std::ops::RangeInclusive;

/// The port the program has always used.
pub const DEFAULT_PORT: u16 = 8000;

/// FH6 binds its own sending socket somewhere in this range. Many guides still
/// recommend 5300.
pub const RESERVED_PORTS: RangeInclusive<u16> = 5200..=5300;

/// Why a port number is a bad choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortProblem {
    /// The game uses these ports itself, see [`RESERVED_PORTS`].
    Reserved,
    /// Below 1024, traditionally for system services.
    Privileged,
    /// 49152 and up: handed out to any program, and blocked in chunks by
    /// Hyper-V, WSL and Docker.
    Ephemeral,
}

impl fmt::Display for PortProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Reserved => "ports 5200 to 5300 are used by the game itself",
            Self::Privileged => "ports below 1024 are reserved for the system",
            Self::Ephemeral => "ports from 49152 are handed out by the system",
        })
    }
}

impl std::error::Error for PortProblem {}

pub fn validate_port(port: u16) -> Result<(), PortProblem> {
    match port {
        0..1024 => Err(PortProblem::Privileged),
        p if RESERVED_PORTS.contains(&p) => Err(PortProblem::Reserved),
        49152.. => Err(PortProblem::Ephemeral),
        _ => Ok(()),
    }
}

/// A good port that is free right now, other than `not`.
pub fn free_port(not: u16) -> Option<u16> {
    first_free(not, |port| Listener::bind(port, Scope::Any).is_ok(), co_owners)
}

/// Binding alone proves little: two programs can listen on the same port.
fn first_free(
    not: u16,
    can_bind: impl Fn(u16) -> bool,
    owners: impl Fn(u16) -> Vec<ProcessInfo>,
) -> Option<u16> {
    // The default, round numbers, then something nobody else asks for.
    [DEFAULT_PORT, 8001, 8010, 9000, 9999, 20_440, 20_777, 28_000, 33_740, 41_234]
        .into_iter()
        .chain((21_000..30_000).step_by(97))
        .filter(|&port| port != not && validate_port(port).is_ok())
        .find(|&port| can_bind(port) && owners(port).is_empty())
}

/// A running program. The name comes without a path, which would often give
/// away the user's name in a bug report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
}

impl ProcessInfo {
    pub(crate) fn of(pid: u32) -> Self {
        Self { pid, name: sys::process::name(pid).unwrap_or_default() }
    }
}

/// Other programs with a UDP socket on this port.
///
/// Worth checking even after binding succeeded: on Windows two programs can
/// both listen on a port, and only one of them gets the packets.
pub fn co_owners(port: u16) -> Vec<ProcessInfo> {
    let mut pids = sys::net::udp_owners(port);
    pids.sort_unstable();
    pids.dedup();
    // 0 means "unknown", which could be ourselves.
    pids.retain(|&pid| pid != std::process::id() && pid != 0);
    pids.into_iter().map(ProcessInfo::of).collect()
}

/// Reads the table printed by `netsh int ipv4 show excludedportrange`.
///
/// The output is translated, so only rows that start with two numbers count.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn parse_excluded_ranges(text: &str) -> Vec<RangeInclusive<u16>> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let start = words.next()?.parse().ok()?;
            let end = words.next()?.parse().ok()?;
            (start <= end).then_some(start..=end)
        })
        .collect()
}

/// This PC's addresses in the home network, to be entered on an Xbox or on
/// another PC. The one that leads to the internet comes first.
pub fn local_ipv4() -> Vec<Ipv4Addr> {
    let mut list: Vec<_> = default_route_address().into_iter().collect();
    list.extend(sys::net::adapters().into_iter().flat_map(|a| a.ipv4));
    let mut seen = Vec::new();
    list.retain(|ip| {
        let useful = !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified();
        useful && !seen.contains(ip) && {
            seen.push(*ip);
            true
        }
    });
    list
}

/// Connecting a UDP socket sends nothing, but makes the system pick the
/// address it would send from.
fn default_route_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // TEST-NET-1 belongs to nobody.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        std::net::IpAddr::V6(_) => None,
    }
}

/// Descriptions of active VPN adapters. A VPN may take over local traffic.
pub fn vpn_adapters() -> Vec<String> {
    sys::net::adapters()
        .into_iter()
        .filter(|a| is_vpn(a.kind, &a.description))
        .map(|a| a.description)
        .collect()
}

fn is_vpn(kind: u32, description: &str) -> bool {
    const PPP: u32 = 23;
    const PROPRIETARY_VIRTUAL: u32 = 53;
    let text = description.to_lowercase();
    // Virtual switches of Hyper-V and the like are not in the way.
    if ["hyper-v", "virtualbox", "vmware"].iter().any(|s| text.contains(s)) {
        return false;
    }
    matches!(kind, PPP | PROPRIETARY_VIRTUAL)
        || ["vpn", "wireguard", "wintun", "tap-windows", "tunnel adapter"]
            .iter()
            .any(|s| text.contains(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_limits() {
        for (port, expected) in [
            (0, Err(PortProblem::Privileged)),
            (1023, Err(PortProblem::Privileged)),
            (1024, Ok(())),
            (5199, Ok(())),
            (5200, Err(PortProblem::Reserved)),
            (5300, Err(PortProblem::Reserved)),
            (5301, Ok(())),
            (DEFAULT_PORT, Ok(())),
            (49151, Ok(())),
            (49152, Err(PortProblem::Ephemeral)),
            (u16::MAX, Err(PortProblem::Ephemeral)),
        ] {
            assert_eq!(validate_port(port), expected, "{port}");
        }
    }

    #[test]
    fn suggests_a_port_that_can_be_bound() {
        let port = free_port(DEFAULT_PORT).unwrap();
        assert_ne!(port, DEFAULT_PORT);
        assert_eq!(validate_port(port), Ok(()));
    }

    #[test]
    fn a_shared_port_is_not_free() {
        let shared = |port| match port {
            8001 => vec![ProcessInfo { pid: 1, name: "SimHubWPF.exe".into() }],
            _ => Vec::new(),
        };
        assert_eq!(first_free(DEFAULT_PORT, |_| true, shared), Some(8010));
        assert_eq!(first_free(DEFAULT_PORT, |port| port != 8010, shared), Some(9000));
        assert_eq!(first_free(DEFAULT_PORT, |_| false, shared), None);
    }

    #[test]
    fn reads_the_excluded_ports_in_any_language() {
        let text = "
Protokoll udp Ausschlussbereiche

Startport    Endport
----------    --------
     50000       50059     *
     50865       50964
      junk         1
       700         600

* - Verwaltete Portausschlüsse.
";
        assert_eq!(parse_excluded_ranges(text), [50000..=50059, 50865..=50964]);
        assert!(parse_excluded_ranges("").is_empty());
    }

    #[test]
    fn recognises_vpn_adapters() {
        assert!(is_vpn(53, "WireGuard Tunnel"));
        assert!(is_vpn(23, "Work"));
        assert!(is_vpn(6, "TAP-Windows Adapter V9"));
        assert!(!is_vpn(6, "Intel(R) Ethernet Controller I225-V"));
        assert!(!is_vpn(71, "Wi-Fi 6 AX200"));
        assert!(!is_vpn(53, "Hyper-V Virtual Ethernet Adapter"));
    }

    #[test]
    fn local_addresses_are_usable_elsewhere() {
        assert!(local_ipv4().iter().all(|ip| !ip.is_loopback() && !ip.is_unspecified()));
    }
}
