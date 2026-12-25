//! The part of the program that runs as administrator, for a moment.
//!
//! The app itself stays an ordinary program. For a repair it starts a second
//! copy of itself with [`HELPER_FLAG`], which does one thing and ends. The
//! arguments cross a security boundary, so they are only ever a known package,
//! a valid port or a number. Never a command, and never a path.

use super::{firewall, fix::FixError, loopback};
use crate::game::Title;
use crate::net::validate_port;
use crate::reflect;
use crate::sys::{ElevateError, process};

/// First argument of the elevated copy.
///
/// The binary has to be linked with `/DEPENDENTLOADFLAG:0x800`, which makes
/// Windows look for DLLs in System32 only. Several we link to, `xinput1_4.dll`
/// for one, would otherwise be taken from the directory of the executable if a
/// file of that name lies there, and run as administrator before `main` does.
/// A library cannot set this for the programs that use it. It belongs in the
/// `build.rs` of the binary, for the MSVC target:
///
/// ```text
/// println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
/// ```
pub const HELPER_FLAG: &str = "--elevated-fix";

const EXIT_OK: i32 = 0;
pub(crate) const EXIT_BAD_ARGUMENTS: i32 = 2;
pub(crate) const EXIT_FAILED: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HelperCommand {
    Loopback(Title),
    Firewall {
        port: u16,
    },
    /// Runs until the parent ends or says stop, reporting to its `control` port.
    Reflect {
        port: u16,
        parent: u32,
        control: u16,
        nonce: u64,
    },
}

impl HelperCommand {
    pub fn to_args(self) -> Vec<String> {
        let words = match self {
            Self::Loopback(title) => vec!["loopback".into(), title.package_family().into()],
            Self::Firewall { port } => vec!["firewall".into(), port.to_string()],
            Self::Reflect { port, parent, control, nonce } => vec![
                "reflect".into(),
                port.to_string(),
                parent.to_string(),
                control.to_string(),
                nonce.to_string(),
            ],
        };
        std::iter::once(HELPER_FLAG.into()).chain(words).collect()
    }

    /// Accepts exactly what [`to_args`](Self::to_args) produces after the flag.
    fn parse(words: &[String]) -> Option<Self> {
        let port = |s: &str| s.parse().ok().filter(|&p| validate_port(p).is_ok());
        let words: Vec<_> = words.iter().map(String::as_str).collect();
        match words[..] {
            ["loopback", family] => Title::from_package_family(family).map(Self::Loopback),
            ["firewall", p] => Some(Self::Firewall { port: port(p)? }),
            ["reflect", p, parent, control, nonce] => Some(Self::Reflect {
                port: port(p)?,
                parent: parent.parse().ok()?,
                control: control.parse().ok().filter(|&c| c != 0)?,
                nonce: nonce.parse().ok()?,
            }),
            _ => None,
        }
    }

    /// Does the work. Needs administrator rights.
    pub fn run(self) -> Result<(), String> {
        match self {
            Self::Loopback(title) => loopback::allow(title.package_family()),
            Self::Firewall { port } => firewall::allow_telemetry(port),
            Self::Reflect { port, parent, control, nonce } => {
                reflect::run_helper(port, parent, control, nonce)
            }
        }
    }
}

/// Call this first thing in `main`, before any window is opened. If it returns
/// an exit code, this is the elevated copy: end the process with that code.
///
/// Takes the arguments with or without the program name in front.
pub fn run_elevated_helper(args: &[String]) -> Option<i32> {
    let words = match args {
        [flag, words @ ..] if flag == HELPER_FLAG => words,
        [_, flag, words @ ..] if flag == HELPER_FLAG => words,
        _ => return None,
    };
    Some(match HelperCommand::parse(words).map(HelperCommand::run) {
        None => EXIT_BAD_ARGUMENTS,
        Some(Ok(())) => EXIT_OK,
        Some(Err(_)) => EXIT_FAILED,
    })
}

/// Starts the elevated copy. Blocks until the user has answered the prompt.
pub(crate) fn start_helper(command: HelperCommand) -> Result<process::Elevated, FixError> {
    process::run_elevated(&command.to_args(), false).map_err(|error| match error {
        ElevateError::Cancelled => FixError::Cancelled,
        ElevateError::Unsupported => FixError::Unsupported,
        ElevateError::Os(code) => FixError::System(format!("error {code}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn arguments_survive_the_trip() {
        for command in [
            HelperCommand::Loopback(Title::Fh4),
            HelperCommand::Firewall { port: 8000 },
            HelperCommand::Reflect { port: 8000, parent: 77, control: 50123, nonce: u64::MAX },
        ] {
            let args = command.to_args();
            assert_eq!(args[0], HELPER_FLAG);
            assert_eq!(HelperCommand::parse(&args[1..]), Some(command));
            // Nothing quotes the arguments, so they must be plain words.
            let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
            assert!(args.iter().all(|a| !a.is_empty() && a.chars().all(is_plain)));
        }
    }

    #[test]
    fn rejects_anything_else() {
        for bad in [
            "",
            "loopback",
            "loopback Microsoft.WindowsCalculator_8wekyb3d8bbwe",
            "loopback Microsoft.SunriseBaseGame_8wekyb3d8bbwe extra",
            "firewall 0",
            "firewall 5300",
            "firewall 70000",
            "firewall 8000&calc",
            "reflect 8000 1 0 1",
            "reflect 8000 -1 50000 1",
            "run calc.exe",
        ] {
            assert_eq!(HelperCommand::parse(&args(bad)), None, "{bad}");
            let all = args(&format!("app.exe {HELPER_FLAG} {bad}"));
            assert_eq!(run_elevated_helper(&all), Some(EXIT_BAD_ARGUMENTS), "{bad}");
        }
    }

    #[test]
    fn ignores_ordinary_starts() {
        for normal in
            ["", "app.exe", "app.exe --minimized", "app.exe a --elevated-fix firewall 8000"]
        {
            assert_eq!(run_elevated_helper(&args(normal)), None, "{normal}");
        }
    }
}
