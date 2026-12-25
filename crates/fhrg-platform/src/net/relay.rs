use super::{RESERVED_PORTS, local_ipv4};
use crate::sys;
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

/// Why the relay cannot use its list of targets.
#[derive(Debug)]
pub enum RelayError {
    /// This target is ourselves. Every packet would come back, forever.
    Loop(SocketAddr),
    /// Port 0, or a port the game itself uses on this PC.
    BadTarget(SocketAddr),
    Io(io::Error),
}

impl fmt::Display for RelayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Loop(addr) => write!(f, "{addr} is our own address"),
            Self::BadTarget(addr) => write!(f, "{addr} cannot be a target"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RelayError {}

impl From<io::Error> for RelayError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Passes telemetry on to other programs.
///
/// Forza knows a single receiver. Whoever wants SimHub *and* a gearbox lets one
/// of them forward to the other. Packets go out exactly as they came in.
///
/// A program that sends the packets back to us cannot be detected here. Do not
/// configure both ends to forward to each other.
#[derive(Debug)]
pub struct Relay {
    v4: Option<UdpSocket>,
    v6: Option<UdpSocket>,
    targets: Vec<SocketAddr>,
}

impl Relay {
    pub fn new(targets: &[SocketAddr], listen_port: u16) -> Result<Self, RelayError> {
        check(targets, listen_port, &local_ipv4())?;
        let mut unique = Vec::with_capacity(targets.len());
        for &target in targets {
            if !unique.contains(&target) {
                unique.push(target);
            }
        }
        let open = |is_ours: fn(&SocketAddr) -> bool, any: IpAddr, local: IpAddr| {
            let mut targets = unique.iter().filter(|t| is_ours(t)).peekable();
            if targets.peek().is_none() {
                return io::Result::Ok(None);
            }
            // Without a target elsewhere, stay out of the firewall's sight.
            let from = if targets.all(|t| t.ip().is_loopback()) { local } else { any };
            let socket = UdpSocket::bind((from, 0))?;
            // A full send queue must not delay a gear change.
            socket.set_nonblocking(true)?;
            sys::net::ignore_unreachable(&socket);
            Ok(Some(socket))
        };
        let v4 =
            open(SocketAddr::is_ipv4, Ipv4Addr::UNSPECIFIED.into(), Ipv4Addr::LOCALHOST.into())?;
        let v6 =
            open(SocketAddr::is_ipv6, Ipv6Addr::UNSPECIFIED.into(), Ipv6Addr::LOCALHOST.into())?;
        Ok(Self { v4, v6, targets: unique })
    }

    pub fn targets(&self) -> &[SocketAddr] {
        &self.targets
    }

    /// Sends a copy to every target. A target that is not running, or not
    /// reachable, is no concern of ours and does not affect the others.
    pub fn send(&mut self, datagram: &[u8]) {
        for target in &self.targets {
            let socket = if target.is_ipv4() { &self.v4 } else { &self.v6 };
            if let Some(socket) = socket {
                let _ = socket.send_to(datagram, target);
            }
        }
    }
}

fn check(targets: &[SocketAddr], listen_port: u16, own: &[Ipv4Addr]) -> Result<(), RelayError> {
    for &target in targets {
        let ip = target.ip().to_canonical();
        let is_us = match ip {
            IpAddr::V4(ip) => {
                ip.is_loopback() || ip.is_unspecified() || ip.is_broadcast() || own.contains(&ip)
            }
            IpAddr::V6(ip) => ip.is_loopback() || ip.is_unspecified(),
        };
        if is_us && target.port() == listen_port {
            return Err(RelayError::Loop(target));
        }
        if target.port() == 0 || (is_us && RESERVED_PORTS.contains(&target.port())) {
            return Err(RelayError::BadTarget(target));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{Listener, Scope};
    use std::time::Duration;

    #[test]
    fn refuses_to_talk_to_itself() {
        let own = [Ipv4Addr::new(192, 168, 1, 20)];
        let check = |target: &str| check(&[target.parse().unwrap()], 8000, &own);
        for bad in [
            "127.0.0.1:8000",
            "127.0.0.2:8000",
            "0.0.0.0:8000",
            "192.168.1.20:8000",
            "[::1]:8000",
            "[::ffff:127.0.0.1]:8000",
            "255.255.255.255:8000",
        ] {
            assert!(matches!(check(bad), Err(RelayError::Loop(_))), "{bad}");
        }
        for bad in ["127.0.0.1:5300", "192.168.1.20:5200", "10.0.0.1:0"] {
            assert!(matches!(check(bad), Err(RelayError::BadTarget(_))), "{bad}");
        }
        for good in ["127.0.0.1:9999", "192.168.1.21:8000", "192.168.1.21:5300", "[::1]:9999"] {
            assert!(check(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn copies_to_every_target_despite_a_dead_one() {
        let (a, b) = (
            Listener::open(0, Scope::LocalOnly).unwrap(),
            Listener::open(0, Scope::LocalOnly).unwrap(),
        );
        let dead = Listener::open(0, Scope::LocalOnly).unwrap().local_addr();
        let targets = [a.local_addr(), dead, b.local_addr(), a.local_addr()];
        let mut relay = Relay::new(&targets, 8000).unwrap();
        assert_eq!(relay.targets().len(), 3);
        for i in 0..20u8 {
            relay.send(&[i; 324]);
        }
        for l in [&a, &b] {
            let mut buf = [0; 400];
            for i in 0..20u8 {
                let (len, _) = l.recv(&mut buf, Duration::from_secs(2)).unwrap().unwrap();
                assert_eq!(buf[..len], [i; 324]);
            }
            assert!(l.try_recv(&mut buf).unwrap().is_none());
        }
    }

    #[test]
    fn works_without_targets() {
        Relay::new(&[], 8000).unwrap().send(&[0; 10]);
    }
}
