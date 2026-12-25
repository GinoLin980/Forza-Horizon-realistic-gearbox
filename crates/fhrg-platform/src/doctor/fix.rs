use super::helper::{HelperCommand, start_helper};
use super::{firewall_state, loopback_status};
use crate::game::Title;
use crate::net::{PortProblem, validate_port};
use crate::reflect::ReflectError;
use crate::sys::{ElevateError, process};
use std::fmt;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A way out of a [`Finding`](super::Finding).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Exempt a sandboxed game from loopback isolation. Asks for administrator
    /// rights. The game has to be restarted afterwards.
    AllowLoopback {
        family: String,
    },
    /// Replace all firewall rules for this program by one that lets telemetry
    /// in. Asks for administrator rights.
    AddFirewallRule {
        port: u16,
    },
    /// Start this program again as administrator, then end this copy.
    RunAsAdmin,

    // For the caller or the user.
    /// Switch to this port here *and* in the game.
    UsePort(u16),
    /// Listen with [`Scope::Any`](crate::net::Scope::Any).
    ListenOnAll,
    /// Start a [`Reflector`](crate::reflect::Reflector). Needs a listener with
    /// [`Scope::Any`](crate::net::Scope::Any) and a file the user has to get.
    StartReflect,
    RestartGame,
    SwapShiftKeys,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixError {
    /// The user said no to the administrator prompt.
    Cancelled,
    /// Not on this system.
    Unsupported,
    /// Nothing [`apply_fix`] could do, see [`Fix`].
    NotAutomatic,
    /// Not a package or port we would touch.
    Invalid,
    /// The elevated copy gave up with this exit code.
    HelperFailed(u32),
    /// The elevated copy did not finish in time.
    Timeout,
    /// Everything seemed to work, but looking again shows no change.
    NotApplied,
    /// The driver of [`Fix::StartReflect`] did not start, or has stopped.
    Reflect(ReflectError),
    System(String),
}

impl fmt::Display for FixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled by the user"),
            Self::Unsupported => f.write_str("not supported on this system"),
            Self::NotAutomatic => f.write_str("this has to be done by hand"),
            Self::Invalid => f.write_str("invalid package or port"),
            Self::HelperFailed(code) => write!(f, "the repair failed with code {code}"),
            Self::Timeout => f.write_str("the repair did not finish"),
            Self::NotApplied => f.write_str("the repair had no effect"),
            Self::Reflect(error) => error.fmt(f),
            Self::System(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for FixError {}

impl From<PortProblem> for FixError {
    fn from(_: PortProblem) -> Self {
        Self::Invalid
    }
}

const PATIENCE: Duration = Duration::from_secs(60);

/// When this program has added a loopback exemption. A game that was running
/// at that time may need a restart to notice.
static EXEMPTED: Mutex<Option<Instant>> = Mutex::new(None);

pub(super) fn exempted_at() -> Option<Instant> {
    *EXEMPTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Carries out a repair and checks that it worked.
///
/// Blocks while the administrator prompt is open, so call it from a background
/// thread.
pub fn apply_fix(fix: &Fix) -> Result<(), FixError> {
    match fix {
        Fix::AllowLoopback { family } => {
            let title = Title::from_package_family(family).ok_or(FixError::Invalid)?;
            run(HelperCommand::Loopback(title))?;
            verify(loopback_status(family))?;
            *EXEMPTED.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
            Ok(())
        }
        &Fix::AddFirewallRule { port } => {
            validate_port(port)?;
            run(HelperCommand::Firewall { port })?;
            verify(firewall_state(port).map(|s| s.allowed && !s.blocked))
        }
        Fix::RunAsAdmin => relaunch_as_admin(),
        Fix::UsePort(_)
        | Fix::ListenOnAll
        | Fix::StartReflect
        | Fix::RestartGame
        | Fix::SwapShiftKeys => Err(FixError::NotAutomatic),
    }
}

/// An exit code says that a program was content, not that it was right.
fn verify(result: Option<bool>) -> Result<(), FixError> {
    if result == Some(true) { Ok(()) } else { Err(FixError::NotApplied) }
}

fn run(command: HelperCommand) -> Result<(), FixError> {
    if process::is_elevated() {
        return command.run().map_err(FixError::System);
    }
    match start_helper(command)?.wait(PATIENCE) {
        Some(0) => Ok(()),
        Some(code) => Err(FixError::HelperFailed(code)),
        None => Err(FixError::Timeout),
    }
}

/// Tells the new copy that the old one is still on its way out.
pub const RELAUNCH_FLAG: &str = "--relaunched";

/// Starts another copy of this program with administrator rights, needed if the
/// game has them. The caller must then quit to make room for it.
pub fn relaunch_as_admin() -> Result<(), FixError> {
    match process::run_elevated(&[RELAUNCH_FLAG.into()], true) {
        Ok(_) => Ok(()),
        Err(ElevateError::Cancelled) => Err(FixError::Cancelled),
        Err(ElevateError::Unsupported) => Err(FixError::Unsupported),
        Err(ElevateError::Os(code)) => Err(FixError::System(format!("error {code}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_unknown_packages_and_ports() {
        let family = "Microsoft.WindowsCalculator_8wekyb3d8bbwe".to_owned();
        assert_eq!(apply_fix(&Fix::AllowLoopback { family }), Err(FixError::Invalid));
        assert_eq!(apply_fix(&Fix::AddFirewallRule { port: 5250 }), Err(FixError::Invalid));
    }

    #[test]
    fn leaves_some_things_to_the_caller() {
        for fix in [
            Fix::UsePort(8001),
            Fix::ListenOnAll,
            Fix::StartReflect,
            Fix::RestartGame,
            Fix::SwapShiftKeys,
        ] {
            assert_eq!(apply_fix(&fix), Err(FixError::NotAutomatic));
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn is_unsupported_elsewhere() {
        assert_eq!(apply_fix(&Fix::AddFirewallRule { port: 8000 }), Err(FixError::Unsupported));
        assert_eq!(apply_fix(&Fix::RunAsAdmin), Err(FixError::Unsupported));
    }

    #[test]
    fn unknown_is_not_success() {
        assert_eq!(verify(Some(true)), Ok(()));
        assert_eq!(verify(Some(false)), Err(FixError::NotApplied));
        assert_eq!(verify(None), Err(FixError::NotApplied));
    }
}
