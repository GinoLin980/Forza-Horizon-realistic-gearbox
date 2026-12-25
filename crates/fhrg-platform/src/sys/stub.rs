//! Stand-ins for systems other than Windows.

use super::{Adapter, ElevateError, Exemption, ProcessDetails};
use std::io;

pub(crate) mod net {
    use super::*;
    use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
    use std::ops::RangeInclusive;
    use std::time::Duration;

    pub fn bind_udp(addr: SocketAddrV4) -> io::Result<UdpSocket> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        Ok(socket)
    }

    /// Only Windows reports a missing receiver to the sender's next receive.
    pub fn ignore_unreachable(_socket: &UdpSocket) {}

    pub fn wait_readable(socket: &UdpSocket, timeout: Duration) -> io::Result<bool> {
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(timeout))?;
        let result = socket.peek_from(&mut [0]);
        socket.set_nonblocking(true)?;
        match result {
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                Ok(false)
            }
            // Any other error shows up again in the receive that follows.
            _ => Ok(true),
        }
    }

    /// Unlike Windows, this cuts a long datagram short without complaint.
    pub fn recv_from(socket: &UdpSocket, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        socket.recv_from(buf)
    }

    pub fn udp_owners(_port: u16) -> Vec<u32> {
        Vec::new()
    }

    pub fn excluded_udp_ports() -> Vec<RangeInclusive<u16>> {
        Vec::new()
    }

    pub fn adapters() -> Vec<Adapter> {
        Vec::new()
    }
}

pub(crate) mod process {
    use super::*;

    pub fn name(_pid: u32) -> Option<String> {
        None
    }

    pub fn list() -> Vec<(u32, String)> {
        Vec::new()
    }

    pub fn package_family(_pid: u32) -> Option<String> {
        None
    }

    pub fn inspect(_pid: u32) -> ProcessDetails {
        ProcessDetails::default()
    }

    pub fn foreground() -> Vec<u32> {
        Vec::new()
    }

    pub fn is_elevated() -> bool {
        false
    }

    pub struct Elevated;

    impl Elevated {
        pub fn wait(&self, _timeout: std::time::Duration) -> Option<u32> {
            None
        }
    }

    pub fn run_elevated(_args: &[String], _visible: bool) -> Result<Elevated, ElevateError> {
        Err(ElevateError::Unsupported)
    }
}

pub(crate) mod input {
    use super::*;

    pub const SUPPORTED: bool = false;

    pub fn key_label(_scan: u8, _extended: bool) -> Option<String> {
        None
    }

    pub fn is_down(_scan: u8, _vk: u8) -> bool {
        false
    }

    pub fn send_key(_scan: u8, _extended: bool, _down: bool) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Counts state changes of the pad in this slot.
    pub fn pad_packet(_slot: u8) -> Option<u32> {
        None
    }

    pub fn set_rumble(_slot: u8, _large: u16, _small: u16) {}
}

pub(crate) mod security {
    use super::*;

    pub fn is_installed(_family: &str) -> bool {
        false
    }

    pub fn container_sid(_family: &str) -> Option<Vec<u32>> {
        None
    }

    pub fn exemptions() -> Option<Vec<Exemption>> {
        None
    }

    pub fn set_exemptions(_list: &[Exemption]) -> Result<(), u32> {
        Err(UNSUPPORTED)
    }

    pub fn firewall_rules() -> Vec<String> {
        Vec::new()
    }

    pub fn netsh(_args: &[String]) -> io::Result<bool> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// `ERROR_NOT_SUPPORTED`
    const UNSUPPORTED: u32 = 50;
}
