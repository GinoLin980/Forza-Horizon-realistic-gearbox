use super::{PortProblem, ProcessInfo, co_owners, validate_port};
use crate::sys;
use std::fmt;
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::Duration;

/// Who may send to us.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Scope {
    /// This PC, an Xbox, other PCs, and packets sent back by [`reflect`](crate::reflect).
    #[default]
    Any,
    /// Only this PC. Windows Firewall never asks about it.
    LocalOnly,
}

/// Why listening failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindError {
    /// Another program is listening there, typically a second telemetry tool.
    InUse {
        owner: Option<ProcessInfo>,
    },
    /// Windows refuses. Either the port lies in a range that Hyper-V, WSL or
    /// Docker have set aside, or another program insists on having it alone.
    Forbidden {
        excluded_range: bool,
        owner: Option<ProcessInfo>,
    },
    /// Not a port to use at all.
    Port(PortProblem),
    Other(String),
}

impl fmt::Display for BindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InUse { owner: Some(p) } | Self::Forbidden { owner: Some(p), .. } => {
                write!(f, "the port is used by {} (process {})", p.name, p.pid)
            }
            Self::InUse { owner: None } => f.write_str("the port is used by another program"),
            Self::Forbidden { excluded_range: true, .. } => {
                f.write_str("the port lies in a range reserved by Windows")
            }
            Self::Forbidden { .. } => f.write_str("Windows denies access to the port"),
            Self::Port(problem) => problem.fmt(f),
            Self::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for BindError {}

impl BindError {
    fn new(error: &io::Error, port: u16) -> Self {
        let owner = || co_owners(port).into_iter().next();
        match error.kind() {
            ErrorKind::AddrInUse => Self::InUse { owner: owner() },
            ErrorKind::PermissionDenied => Self::Forbidden {
                excluded_range: sys::net::excluded_udp_ports().iter().any(|r| r.contains(&port)),
                owner: owner(),
            },
            _ => Self::Other(error.to_string()),
        }
    }
}

/// The socket telemetry arrives on.
///
/// Bind it once and keep it. Silence is normal: depending on the title the
/// game stops sending in menus, while paused or without focus.
///
/// Meant to be read by one thread. It never sends anything itself, because on
/// Windows a failed send makes the next receive fail.
#[derive(Debug)]
pub struct Listener {
    socket: UdpSocket,
    addr: SocketAddr,
}

impl Listener {
    pub fn bind(port: u16, scope: Scope) -> Result<Self, BindError> {
        validate_port(port).map_err(BindError::Port)?;
        Self::open(port, scope).map_err(|e| BindError::new(&e, port))
    }

    /// Binds without judging the port. Port 0 lets the system choose.
    pub(crate) fn open(port: u16, scope: Scope) -> io::Result<Self> {
        let ip = match scope {
            Scope::Any => Ipv4Addr::UNSPECIFIED,
            Scope::LocalOnly => Ipv4Addr::LOCALHOST,
        };
        let socket = sys::net::bind_udp(SocketAddrV4::new(ip, port))?;
        let addr = socket.local_addr()?;
        Ok(Self { socket, addr })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Waits up to `timeout` for a datagram and returns its length and sender.
    ///
    /// `Ok(None)` means nothing came. A datagram that does not fit is cut off,
    /// so use a buffer larger than any packet of interest: a result as long as
    /// the buffer is then certain to be foreign.
    pub fn recv(
        &self,
        buf: &mut [u8],
        timeout: Duration,
    ) -> io::Result<Option<(usize, SocketAddr)>> {
        if let Some(received) = self.try_recv(buf)? {
            return Ok(Some(received));
        }
        if timeout.is_zero() || !sys::net::wait_readable(&self.socket, timeout)? {
            return Ok(None);
        }
        self.try_recv(buf)
    }

    /// The next datagram that has already arrived. Call it until it returns
    /// `None` to get to the newest one: decisions made on queued packets are
    /// decisions about the past.
    pub fn try_recv(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        match sys::net::recv_from(&self.socket, buf) {
            Ok(received) => Ok(Some(received)),
            Err(e) if is_harmless(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

fn is_harmless(error: &io::Error) -> bool {
    // Windows reports 10054, or 10052, for an earlier send that went nowhere.
    const WSAENETRESET: i32 = 10052;
    matches!(
        error.kind(),
        ErrorKind::WouldBlock
            | ErrorKind::TimedOut
            | ErrorKind::Interrupted
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionRefused
    ) || error.raw_os_error() == Some(WSAENETRESET)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn listener() -> Listener {
        Listener::open(0, Scope::LocalOnly).unwrap()
    }

    fn sender(to: &Listener) -> UdpSocket {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.connect(to.local_addr()).unwrap();
        socket
    }

    #[test]
    fn times_out_without_an_error() {
        let l = listener();
        let start = Instant::now();
        assert!(l.recv(&mut [0; 16], Duration::from_millis(40)).unwrap().is_none());
        assert!(start.elapsed() >= Duration::from_millis(35));
        assert!(l.recv(&mut [0; 16], Duration::ZERO).unwrap().is_none());
        assert!(l.try_recv(&mut [0; 16]).unwrap().is_none());
    }

    #[test]
    fn receives_and_drains() {
        let l = listener();
        let s = sender(&l);
        for i in 0..5u8 {
            s.send(&[i; 3]).unwrap();
        }
        let mut buf = [0; 16];
        let (len, from) = l.recv(&mut buf, Duration::from_secs(2)).unwrap().unwrap();
        assert_eq!((&buf[..len], from), (&[0; 3][..], s.local_addr().unwrap()));
        let mut last = 0;
        while l.try_recv(&mut buf).unwrap().is_some() {
            last = buf[0];
        }
        assert_eq!(last, 4);
    }

    #[test]
    fn wakes_up_when_something_arrives() {
        let l = listener();
        let s = sender(&l);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            s.send(b"late").unwrap();
        });
        let start = Instant::now();
        assert!(l.recv(&mut [0; 16], Duration::from_secs(5)).unwrap().is_some());
        assert!(start.elapsed() < Duration::from_secs(4));
        thread.join().unwrap();
    }

    #[test]
    fn long_and_empty_datagrams_are_no_errors() {
        let l = listener();
        let s = sender(&l);
        s.send(&[7; 1200]).unwrap();
        s.send(&[]).unwrap();
        let mut buf = [0; 100];
        let wait = Duration::from_secs(2);
        assert_eq!(l.recv(&mut buf, wait).unwrap().unwrap().0, 100);
        assert_eq!(l.recv(&mut buf, wait).unwrap().unwrap().0, 0);
    }

    #[test]
    fn names_the_reason_for_a_failed_bind() {
        let port = crate::net::free_port(0).unwrap();
        let first = Listener::bind(port, Scope::Any).unwrap();
        assert_eq!(first.port(), port);
        let second = Listener::bind(port, Scope::Any).unwrap_err();
        assert!(matches!(second, BindError::InUse { .. }), "{second:?}");
        assert_eq!(
            Listener::bind(5300, Scope::Any).unwrap_err(),
            BindError::Port(PortProblem::Reserved)
        );
    }
}
