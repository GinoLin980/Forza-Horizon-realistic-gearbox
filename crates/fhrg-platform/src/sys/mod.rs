//! Safe wrappers around the operating system.
//!
//! Every function exists twice, for Windows and as a stub that answers
//! "unknown" or "unsupported". Callers never need to know which one they got.

use std::net::Ipv4Addr;
use std::time::Instant;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::*;

#[cfg(not(windows))]
mod stub;
#[cfg(not(windows))]
pub(crate) use stub::*;

/// A network adapter that is up.
#[derive(Clone, Debug)]
pub(crate) struct Adapter {
    pub description: String,
    /// IANA interface type.
    pub kind: u32,
    pub ipv4: Vec<Ipv4Addr>,
}

/// What can be learned about another process without touching it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProcessDetails {
    pub package_family: Option<String>,
    pub app_container: Option<bool>,
    pub elevated_above_us: bool,
    pub started: Option<Instant>,
}

/// One entry of the machine's loopback exemption list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Exemption {
    /// The SID as 32 bit words, which also gives it the alignment it needs.
    pub sid: Vec<u32>,
    pub attributes: u32,
}

/// Why something could not be started as administrator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "each system produces only some of these")]
pub(crate) enum ElevateError {
    /// The user answered "No" to the UAC prompt.
    Cancelled,
    Unsupported,
    Os(u32),
}
