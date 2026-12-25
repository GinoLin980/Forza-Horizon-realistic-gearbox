use super::{Adapter, from_wide, system_tool};
use std::io;
use std::mem::{size_of, zeroed};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::ops::RangeInclusive;
use std::os::windows::io::{AsRawSocket, FromRawSocket, RawSocket};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::Once;
use std::time::Duration;
use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    GetExtendedUdpTable, IP_ADAPTER_ADDRESSES_LH, MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID,
    UDP_TABLE_OWNER_PID,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, IN_ADDR, IN_ADDR_0, INVALID_SOCKET, IPPROTO_UDP, POLLRDNORM,
    SIO_UDP_CONNRESET, SIO_UDP_NETRESET, SO_EXCLUSIVEADDRUSE, SO_RCVBUF, SOCK_DGRAM, SOCKADDR_IN,
    SOCKET, SOL_SOCKET, WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED, WSADATA, WSAEMSGSIZE,
    WSAGetLastError, WSAIoctl, WSAPOLLFD, WSAPoll, WSASocketW, WSAStartup, bind, recvfrom,
    setsockopt,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// Room for several seconds of packets, should this PC be busy.
const RECEIVE_BUFFER: i32 = 256 * 1024;

fn last_error() -> io::Error {
    // SAFETY: reads a per-thread value.
    io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
}

/// Binds a non-blocking socket that nobody else can share.
///
/// `std` offers no way to set an option before binding, and the default lets
/// another program bind 127.0.0.1 on the same port without an error for either
/// side. Being exclusive turns that silent loss into "port in use".
pub fn bind_udp(addr: SocketAddrV4) -> io::Result<UdpSocket> {
    static STARTUP: Once = Once::new();
    STARTUP.call_once(|| {
        // SAFETY: WSADATA is plain data, and the pointer is valid for the call.
        // A failure makes WSASocketW fail, which is reported there. Never
        // paired with WSACleanup: the process needs sockets until it ends.
        unsafe { WSAStartup(0x0202, &mut zeroed::<WSADATA>()) };
    });

    // SAFETY: no pointers other than the optional, absent protocol info. The
    // socket must not be inherited, or a child process would keep the port.
    let raw = unsafe {
        WSASocketW(
            AF_INET.into(),
            SOCK_DGRAM,
            IPPROTO_UDP,
            null(),
            0,
            WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT,
        )
    };
    if raw == INVALID_SOCKET {
        return Err(last_error());
    }
    // SAFETY: we own the new socket and hand it over, which also closes it on
    // every error below.
    let socket = unsafe { UdpSocket::from_raw_socket(raw as RawSocket) };

    set_option(raw, SO_EXCLUSIVEADDRUSE, 1)?;
    // A smaller buffer still works.
    let _ = set_option(raw, SO_RCVBUF, RECEIVE_BUFFER);
    ignore_unreachable(&socket);

    let name = to_sockaddr(addr);
    // SAFETY: `name` is a valid SOCKADDR_IN and the length matches.
    if unsafe { bind(raw, (&raw const name).cast(), size_of::<SOCKADDR_IN>() as i32) } != 0 {
        return Err(last_error());
    }
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn set_option(socket: SOCKET, option: i32, value: i32) -> io::Result<()> {
    // SAFETY: the pointer and length describe `value`.
    let result = unsafe {
        setsockopt(socket, SOL_SOCKET, option, (&raw const value).cast(), size_of::<i32>() as i32)
    };
    if result == 0 { Ok(()) } else { Err(last_error()) }
}

fn to_sockaddr(addr: SocketAddrV4) -> SOCKADDR_IN {
    SOCKADDR_IN {
        sin_family: AF_INET,
        sin_port: addr.port().to_be(),
        sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes(addr.ip().octets()) } },
        sin_zero: [0; 8],
    }
}

/// Stops Windows from failing a *receive* because an earlier *send* on the same
/// socket found nobody listening (error 10054).
pub fn ignore_unreachable(socket: &UdpSocket) {
    for code in [SIO_UDP_CONNRESET, SIO_UDP_NETRESET] {
        let off = 0u32;
        let mut returned = 0u32;
        // SAFETY: the input points to a BOOL sized value, there is no output,
        // and without an OVERLAPPED the call finishes before returning. A
        // failure is harmless, callers also tolerate the error itself.
        unsafe {
            WSAIoctl(
                socket.as_raw_socket() as SOCKET,
                code,
                (&raw const off).cast(),
                size_of::<u32>() as u32,
                null_mut(),
                0,
                &mut returned,
                null_mut(),
                None,
            )
        };
    }
}

/// `SO_RCVTIMEO` is known to overshoot on Windows, polling is not.
pub fn wait_readable(socket: &UdpSocket, timeout: Duration) -> io::Result<bool> {
    let mut fd = WSAPOLLFD { fd: socket.as_raw_socket() as SOCKET, events: POLLRDNORM, revents: 0 };
    let millis = timeout.as_millis().clamp(1, i32::MAX as u128) as i32;
    // SAFETY: `fd` is one valid entry, as announced.
    match unsafe { WSAPoll(&mut fd, 1, millis) } {
        0 => Ok(false),
        n if n > 0 => Ok(true),
        _ => Err(last_error()),
    }
}

/// Like `UdpSocket::recv_from`, except that a datagram longer than the buffer
/// is cut off instead of being an error without a sender.
pub fn recv_from(socket: &UdpSocket, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
    let mut from = to_sockaddr(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0));
    let mut from_len = size_of::<SOCKADDR_IN>() as i32;
    // SAFETY: both pointers come with the size of what they point to. Our
    // sockets are IPv4, so the sender always fits.
    let received = unsafe {
        recvfrom(
            socket.as_raw_socket() as SOCKET,
            buf.as_mut_ptr(),
            buf.len().min(i32::MAX as usize) as i32,
            0,
            (&raw mut from).cast(),
            &mut from_len,
        )
    };
    let len = if let Ok(len) = usize::try_from(received) {
        len
    } else {
        let error = last_error();
        if error.raw_os_error() != Some(WSAEMSGSIZE) {
            return Err(error);
        }
        buf.len()
    };
    // SAFETY: every bit pattern is a valid address.
    let ip = Ipv4Addr::from(unsafe { from.sin_addr.S_un.S_addr }.to_ne_bytes());
    Ok((len, SocketAddr::from((ip, u16::from_be(from.sin_port)))))
}

/// Processes with a UDP socket on this port that can receive IPv4.
pub fn udp_owners(port: u16) -> Vec<u32> {
    // The port is in network order in the low 16 bits.
    let matches = |raw: u32| u16::from_be(raw as u16) == port;
    let v4 = udp_table(AF_INET.into())
        .map(|t| rows::<MIB_UDPROW_OWNER_PID>(&t))
        .unwrap_or_default()
        .into_iter()
        .filter(|row| matches(row.dwLocalPort))
        .map(|row| row.dwOwningPid);
    // An IPv6 wildcard socket may be dual-stack and take IPv4 as well.
    let v6 = udp_table(AF_INET6.into())
        .map(|t| rows::<MIB_UDP6ROW_OWNER_PID>(&t))
        .unwrap_or_default()
        .into_iter()
        .filter(|row| matches(row.dwLocalPort) && row.ucLocalAddr == [0; 16])
        .map(|row| row.dwOwningPid);
    v4.chain(v6).collect()
}

fn udp_table(family: u32) -> Option<Vec<u32>> {
    let mut size = 0u32;
    // The table can grow between asking for its size and fetching it.
    for _ in 0..5 {
        let mut table = vec![0u32; (size as usize).div_ceil(4)];
        // SAFETY: `size` is at most the size of `table` in bytes.
        let result = unsafe {
            GetExtendedUdpTable(
                table.as_mut_ptr().cast(),
                &mut size,
                0,
                family,
                UDP_TABLE_OWNER_PID,
                0,
            )
        };
        match result {
            NO_ERROR if !table.is_empty() => return Some(table),
            ERROR_INSUFFICIENT_BUFFER | NO_ERROR => {}
            _ => return None,
        }
    }
    None
}

/// The rows behind the leading count. `Row` must be a plain Win32 table row.
fn rows<Row: Copy>(table: &[u32]) -> Vec<Row> {
    let Some((&count, body)) = table.split_first() else { return Vec::new() };
    let fitting = size_of_val(body) / size_of::<Row>();
    let first = body.as_ptr().cast::<Row>();
    (0..fitting.min(count as usize))
        // SAFETY: the index stays within `body`, which the system has filled
        // with rows. They consist of integers and bytes only.
        .map(|i| unsafe { first.add(i).read_unaligned() })
        .collect()
}

/// Ports set aside by Hyper-V, WSL or Docker. There is no API for this list.
pub fn excluded_udp_ports() -> Vec<RangeInclusive<u16>> {
    Command::new(system_tool("netsh.exe"))
        .args(["int", "ipv4", "show", "excludedportrange", "protocol=udp"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .output()
        .map(|out| crate::net::parse_excluded_ranges(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or_default()
}

/// Adapters that are up, with their IPv4 addresses.
pub fn adapters() -> Vec<Adapter> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    let mut buffer = Vec::<u64>::new();
    let mut result = ERROR_BUFFER_OVERFLOW;
    for _ in 0..3 {
        buffer = vec![0; (size as usize).div_ceil(8)];
        // SAFETY: `buffer` holds at least `size` bytes, aligned to 8.
        result = unsafe {
            GetAdaptersAddresses(
                AF_INET.into(),
                flags,
                null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result != ERROR_BUFFER_OVERFLOW {
            break;
        }
    }
    if result != NO_ERROR {
        return Vec::new();
    }

    let mut adapters = Vec::new();
    let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // SAFETY: on success the buffer starts with a linked list whose pointers
    // all lead into the same buffer, which outlives this loop.
    while let Some(adapter) = unsafe { next.as_ref() } {
        next = adapter.Next;
        if adapter.OperStatus != IfOperStatusUp {
            continue;
        }
        let mut ipv4 = Vec::new();
        let mut unicast = adapter.FirstUnicastAddress;
        // SAFETY: as above.
        while let Some(entry) = unsafe { unicast.as_ref() } {
            unicast = entry.Next;
            // SAFETY: the socket address is null or valid, and we asked for
            // IPv4 only. The family is checked before the cast is relied upon.
            unsafe {
                if let Some(address) = entry.Address.lpSockaddr.as_ref()
                    && address.sa_family == AF_INET
                {
                    let v4 = entry.Address.lpSockaddr.cast::<SOCKADDR_IN>().read_unaligned();
                    ipv4.push(Ipv4Addr::from(v4.sin_addr.S_un.S_addr.to_ne_bytes()));
                }
            }
        }
        // SAFETY: a zero-terminated string inside the same buffer.
        let description = unsafe { read_wide(adapter.Description) };
        adapters.push(Adapter { description, kind: adapter.IfType, ipv4 });
    }
    adapters
}

/// # Safety
/// `text` is null or points to a zero-terminated string.
unsafe fn read_wide(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    let mut len = 0;
    // SAFETY: we stop at the terminator the caller guarantees.
    let text = unsafe {
        while *text.add(len) != 0 {
            len += 1;
        }
        std::slice::from_raw_parts(text, len)
    };
    from_wide(text)
}
