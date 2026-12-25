//! Calls the system for real. A wrong structure size or pointer shows up here
//! and nowhere else.

use super::{input, net, process, security, system_tool};
use crate::sys::ProcessDetails;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

#[test]
fn finds_this_process() {
    let pid = std::process::id();
    let exe = std::env::current_exe().unwrap();
    let exe = exe.file_name().unwrap().to_string_lossy();
    assert_eq!(process::name(pid).as_deref(), Some(&*exe));
    assert!(process::list().iter().any(|(p, name)| *p == pid && exe.starts_with(&name[..8])));
    let details = process::inspect(pid);
    let age = details.started.unwrap().elapsed();
    assert!(age < Duration::from_secs(600), "{age:?}");
    let ordinary = ProcessDetails {
        app_container: Some(false),
        started: details.started,
        ..Default::default()
    };
    assert_eq!(details, ordinary);
    assert_eq!(process::package_family(pid), None);
    assert!(!process::Watched::new(pid).unwrap().has_exited());
    assert!(process::Watched::new(u32::MAX).is_none());
    // These depend on the machine, but must not fail.
    process::foreground();
    process::is_elevated();
}

/// Comparing two processes proves nothing if both answers are garbage.
#[test]
fn the_integrity_level_is_one_that_exists() {
    let level = process::own_integrity();
    let known = [0x1000, 0x2000, 0x2100, 0x3000, 0x4000];
    assert!(level.is_some_and(|l| known.contains(&l)), "{level:x?}");
    let is_high = level.is_some_and(|l| l >= 0x3000);
    assert_eq!(process::is_elevated(), is_high, "{level:x?}, {:?}", process::own_elevation());
}

#[test]
fn sees_who_owns_a_port() {
    let ours = net::bind_udp(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = ours.local_addr().unwrap().port();
    let owners = net::udp_owners(port);
    // Wine may not know the owner and reports 0.
    assert!(owners == [std::process::id()] || owners == [0], "{owners:?}");
    drop(ours);
    assert!(net::udp_owners(port).is_empty());
}

#[test]
fn detects_a_listener_that_would_take_the_packets() {
    // An ordinary program on 127.0.0.1 does not keep others from binding the
    // same port on all addresses, unless they insist on being alone.
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    assert!(net::bind_udp(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)).is_err());
}

#[test]
fn a_failed_send_does_not_break_receiving() {
    let socket = net::bind_udp(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
    let dead = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    socket.send_to(b"x", dead).unwrap();
    assert!(!net::wait_readable(&socket, Duration::from_millis(100)).unwrap());
    let error = net::recv_from(&socket, &mut [0; 8]).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
}

#[test]
fn lists_adapters_and_reserved_ports() {
    assert!(net::adapters().iter().any(|a| a.ipv4.contains(&Ipv4Addr::LOCALHOST)));
    net::excluded_udp_ports();
    assert!(system_tool("netsh.exe").is_file());
}

#[test]
fn input_calls_return() {
    let f24 = (0x76, false);
    assert!(!input::is_down(f24.0, 0x87));
    // Without a desktop, as on a build server, Windows refuses this.
    if input::send_key(f24.0, f24.1, true).is_ok() {
        input::send_key(f24.0, f24.1, false).unwrap();
    }
    input::is_down(0x12, 0);
    input::key_label(0x12, false);
    let start = Instant::now();
    for slot in 0..4 {
        if input::pad_packet(slot).is_none() {
            input::set_rumble(slot, 0, 0);
        }
    }
    assert!(start.elapsed() < Duration::from_secs(2));
    for chain in input::device_chains() {
        assert!(chain.iter().all(|path| path.contains('\\')), "{chain:?}");
    }
}

#[test]
fn security_calls_return() {
    assert!(!security::is_installed("No.SuchPackage_8wekyb3d8bbwe"));
    security::exemptions();
    security::firewall_rules();
    let version = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    assert!(security::registry_string(version, "CurrentBuild").is_some());
    assert_eq!(security::registry_string(version, "NoSuchValue"), None);
    let hash = security::sha256(b"abc").unwrap();
    assert_eq!(hash[..4], [0xBA, 0x78, 0x16, 0xBF]);
}
