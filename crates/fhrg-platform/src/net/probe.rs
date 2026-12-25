//! A packet to ourselves, to tell "nobody sends" from "nothing gets through".

use super::Listener;
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::net::{Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

/// Telemetry starts with the number 0 or 1, so it can never look like this.
const MAGIC: [u8; 8] = *b"FHRGprb1";

/// As long as a real FH packet, in case something on the way looks at sizes.
const LEN: usize = 324;

/// The datagram for a self test.
pub fn probe(nonce: u64) -> [u8; LEN] {
    let mut data = [0; LEN];
    data[..8].copy_from_slice(&MAGIC);
    data[8..16].copy_from_slice(&nonce.to_le_bytes());
    data
}

/// The nonce, if this datagram is one of our probes. Check it before parsing.
pub fn is_probe(data: &[u8]) -> Option<u64> {
    let nonce = data.strip_prefix(&MAGIC)?.first_chunk::<8>()?;
    (data.len() == LEN).then_some(u64::from_le_bytes(*nonce))
}

/// Sends a probe to our own port and returns its nonce.
///
/// For a listener that lives on another thread, which then has to look for the
/// nonce with [`is_probe`]. See [`self_test`] to do it in one step.
pub fn send_probe(port: u16) -> io::Result<u64> {
    let nonce = random();
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    socket.send_to(&probe(nonce), (Ipv4Addr::LOCALHOST, port))?;
    Ok(nonce)
}

/// Whether a packet sent on this PC reaches the listener.
///
/// If it does not, another program has taken over the port or security software
/// is in the way, and nothing done in the game will help. Telemetry arriving in
/// the meantime is lost.
pub fn self_test(listener: &Listener, timeout: Duration) -> bool {
    let Ok(nonce) = send_probe(listener.port()) else { return false };
    let deadline = Instant::now() + timeout;
    let mut buf = [0; 2048];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match listener.recv(&mut buf, left) {
            Ok(Some((len, _))) if is_probe(&buf[..len]) == Some(nonce) => return true,
            Ok(_) if left.is_zero() => return false,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
}

/// Random enough to tell two probes, or two of our processes, apart.
pub(crate) fn random() -> u64 {
    // The standard library seeds this from the system's random source.
    RandomState::new().hash_one(Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Scope;

    #[test]
    fn recognises_only_probes() {
        assert_eq!(is_probe(&probe(42)), Some(42));
        assert_eq!(is_probe(&probe(42)[..100]), None);
        assert_eq!(is_probe(&[0; 324]), None);
        assert_eq!(is_probe(&MAGIC), None);
        assert_eq!(is_probe(&[]), None);
    }

    #[test]
    fn reaches_our_own_listener() {
        for scope in [Scope::Any, Scope::LocalOnly] {
            let listener = Listener::open(0, scope).unwrap();
            // Traffic already in the queue must not confuse it.
            let other = UdpSocket::bind("127.0.0.1:0").unwrap();
            for _ in 0..10 {
                other.send_to(&[1; 324], ("127.0.0.1", listener.port())).unwrap();
            }
            assert!(self_test(&listener, Duration::from_secs(2)));
        }
    }

    #[test]
    fn notices_when_the_probe_goes_elsewhere() {
        let ours = Listener::open(0, Scope::LocalOnly).unwrap();
        let other = Listener::open(0, Scope::LocalOnly).unwrap();
        send_probe(other.port()).unwrap();
        let mut buf = [0; 400];
        assert!(ours.recv(&mut buf, Duration::from_millis(50)).unwrap().is_none());
    }
}
