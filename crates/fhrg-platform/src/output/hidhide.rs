//! Hiding the real gamepad from the game, with the HidHide driver.
//!
//! HidHide is driven through its command line tool, which merges changes into
//! the existing configuration. Hiding Xbox pads is known to be unreliable: both
//! the `HID\` and the `USB\` path have to be hidden, and the pad usually has to
//! be plugged in again afterwards.

use crate::paths::{config_dir, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A gamepad as HidHide lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gamepad {
    pub name: String,
    pub connected: bool,
    /// Everything to hide so that no trace of it remains.
    pub instances: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct HidHide {
    cli: PathBuf,
}

impl HidHide {
    /// `None` if HidHide is not installed.
    pub fn find() -> Option<Self> {
        if !cfg!(windows) {
            return None;
        }
        let programs = std::env::var_os("ProgramFiles")?;
        let dir = PathBuf::from(programs).join(r"Nefarius Software Solutions\HidHide");
        [dir.join("HidHideCLI.exe"), dir.join(r"x64\HidHideCLI.exe")]
            .into_iter()
            .find(|p| p.is_file())
            .map(|cli| Self { cli })
    }

    /// The gamepads HidHide knows about.
    pub fn gamepads(&self) -> io::Result<Vec<Gamepad>> {
        self.run(&["--dev-gaming"]).map(|json| parse_gamepads(&json))
    }

    /// Whether hiding is switched on. The device list has no effect otherwise.
    pub fn is_active(&self) -> io::Result<bool> {
        self.run(&["--cloak-state"]).map(|out| out.contains("--cloak-on"))
    }

    /// Hides the devices from every program but this one.
    pub fn hide(&self, instances: &[String]) -> io::Result<()> {
        let exe = std::env::current_exe()?;
        let exe = exe.to_string_lossy();
        let mut args = vec!["--app-reg", &*exe];
        args.extend(instances.iter().flat_map(|i| ["--dev-hide", i.as_str()]));
        args.push("--cloak-on");
        self.run(&args).map(drop)
    }

    /// Shows the devices again.
    pub fn unhide(&self, instances: &[String]) -> io::Result<()> {
        let args: Vec<_> = instances.iter().flat_map(|i| ["--dev-unhide", i.as_str()]).collect();
        self.run(&args).map(drop)
    }

    /// Switches hiding off for all devices, including those of other programs.
    pub fn deactivate(&self) -> io::Result<()> {
        self.run(&["--cloak-off"]).map(drop)
    }

    fn run(&self, args: &[&str]) -> io::Result<String> {
        let mut command = Command::new(&self.cli);
        // It keeps reading commands from its input until that ends.
        command.args(args).stdin(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let out = command.output()?;
        // Mistakes only show up as a message, the exit code stays 0.
        if !out.status.success() || !out.stderr.is_empty() {
            let text = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            return Err(io::Error::other(format!("HidHide: {text}")));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// What of HidHide it takes to hide something for a while.
trait Cloak {
    fn hidden(&self) -> io::Result<Vec<String>>;
    fn is_active(&self) -> io::Result<bool>;
    fn hide(&self, instances: &[String]) -> io::Result<()>;
    fn unhide(&self, instances: &[String]) -> io::Result<()>;
    fn deactivate(&self) -> io::Result<()>;
}

impl Cloak for HidHide {
    fn hidden(&self) -> io::Result<Vec<String>> {
        self.run(&["--dev-list"]).map(|out| parse_hidden(&out))
    }
    fn is_active(&self) -> io::Result<bool> {
        self.is_active()
    }
    fn hide(&self, instances: &[String]) -> io::Result<()> {
        self.hide(instances)
    }
    fn unhide(&self, instances: &[String]) -> io::Result<()> {
        self.unhide(instances)
    }
    fn deactivate(&self) -> io::Result<()> {
        self.deactivate()
    }
}

/// What to do to get back to how things were.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Undo {
    /// Devices that were not hidden before.
    unhide: Vec<String>,
    /// Hiding was switched off.
    deactivate: bool,
}

impl Undo {
    fn new(wanted: &[String], already: &[String], was_active: bool) -> Self {
        // Do not take credit for what the user has set up already.
        let ours = |i: &&String| !already.iter().any(|a| a.eq_ignore_ascii_case(i));
        Self { unhide: wanted.iter().filter(ours).cloned().collect(), deactivate: !was_active }
    }

    fn run(&self, cloak: &impl Cloak) -> io::Result<()> {
        if !self.unhide.is_empty() {
            cloak.unhide(&self.unhide)?;
        }
        if self.deactivate {
            cloak.deactivate()?;
        }
        Ok(())
    }
}

/// Where the way back is written down. HidHide remembers what is hidden, even
/// over a reboot, so a crash would otherwise leave the user with a gamepad that
/// no game can see.
fn undo_file() -> PathBuf {
    config_dir().join("hidden-gamepads.json")
}

/// Shows the gamepads that an earlier run has left hidden, if any.
pub(super) fn restore() {
    let file = undo_file();
    if file.is_file()
        && let Some(hidhide) = HidHide::find()
    {
        restore_with(&hidhide, &file);
    }
}

/// Keeps the file if it does not work, for the next time.
fn restore_with(cloak: &impl Cloak, file: &Path) {
    let Ok(text) = fs::read(file) else { return };
    // An unreadable file helps nobody.
    if serde_json::from_slice::<Undo>(&text).map_or(true, |undo| undo.run(cloak).is_ok()) {
        let _ = fs::remove_file(file);
    }
}

/// Keeps devices hidden for as long as it lives, then restores what was there.
pub(super) struct Hidden {
    _hiding: Option<Hiding<HidHide>>,
}

struct Hiding<C: Cloak> {
    cloak: C,
    file: PathBuf,
}

impl Hidden {
    /// Best effort: a pad that is not hidden is a nuisance, not a failure.
    pub fn new(instances: &[String]) -> Self {
        if instances.is_empty() {
            return Self { _hiding: None };
        }
        let start = |cloak| Hiding::start(cloak, instances, undo_file()).ok();
        Self { _hiding: HidHide::find().and_then(start) }
    }
}

impl<C: Cloak> Hiding<C> {
    fn start(cloak: C, instances: &[String], file: PathBuf) -> io::Result<Self> {
        // What a crash has left behind would look like the user's own setup.
        restore_with(&cloak, &file);
        let undo = Undo::new(instances, &cloak.hidden()?, cloak.is_active()?);
        // First the way back. Without one, better do not go there.
        write_atomic(&file, &serde_json::to_vec(&undo)?)?;
        // From here on, dropping undoes whatever has been done.
        let hiding = Self { cloak, file };
        hiding.cloak.hide(instances)?;
        Ok(hiding)
    }
}

impl<C: Cloak> Drop for Hiding<C> {
    fn drop(&mut self) {
        restore_with(&self.cloak, &self.file);
    }
}

/// `[{ "friendlyName": …, "devices": [{ "present": …, "…InstancePath": … }] }]`
fn parse_gamepads(json: &str) -> Vec<Gamepad> {
    let Ok(Value::Array(containers)) = serde_json::from_str(json) else { return Vec::new() };
    containers
        .iter()
        .map(|container| {
            let devices = container["devices"].as_array().map(Vec::as_slice).unwrap_or_default();
            let mut instances = Vec::<String>::new();
            for device in devices {
                for key in [
                    "deviceInstancePath",
                    "xusbDeviceInstancePath",
                    "baseContainerDeviceInstancePath",
                ] {
                    let path = device[key].as_str().unwrap_or_default();
                    if !path.is_empty() && !instances.iter().any(|i| i.eq_ignore_ascii_case(path)) {
                        instances.push(path.into());
                    }
                }
            }
            Gamepad {
                name: container["friendlyName"].as_str().unwrap_or_default().trim().into(),
                connected: devices.iter().any(|d| d["present"] == true),
                instances,
            }
        })
        .filter(|pad| !pad.instances.is_empty())
        .collect()
}

/// One `--dev-hide "path"` per line.
fn parse_hidden(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("--dev-hide"))
        .map(|path| path.trim().trim_matches('"').to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn collects_every_path_of_a_pad() {
        let json = r#" [ { "friendlyName" : "Controller (Xbox One For Windows)" , "devices" : [
            { "present" : true ,
              "gamingDevice" : true ,
              "deviceInstancePath" : "HID\\VID_045E&PID_02FF&IG_00\\8&1", "xusbDeviceInstancePath" : "USB\\VID_045E&PID_02EA\\1" ,
              "baseContainerDeviceInstancePath" : "USB\\VID_045E&PID_02EA\\1" } ] },
            { "friendlyName" : "Ghost", "devices" : [ ] } ] "#;
        assert_eq!(
            parse_gamepads(json),
            [Gamepad {
                name: "Controller (Xbox One For Windows)".into(),
                connected: true,
                instances: vec![
                    r"HID\VID_045E&PID_02FF&IG_00\8&1".into(),
                    r"USB\VID_045E&PID_02EA\1".into(),
                ],
            }]
        );
    }

    #[test]
    fn survives_unexpected_output() {
        for text in ["", "null", "[1, {}]", "Unhandled exception"] {
            assert!(parse_gamepads(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn reads_the_list_of_hidden_devices() {
        let text = "--dev-hide \"HID\\VID_1&PID_2\\3\"\r\n--dev-hide \"USB\\A\"\r\n\r\n";
        assert_eq!(parse_hidden(text), [r"HID\VID_1&PID_2\3", r"USB\A"]);
    }

    #[test]
    fn hiding_nothing_needs_nothing() {
        assert!(Hidden::new(&[])._hiding.is_none());
    }

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<State>>);

    #[derive(Default)]
    struct State {
        hidden: Vec<String>,
        active: bool,
        broken: bool,
    }

    impl Fake {
        fn hidden(&self) -> (Vec<String>, bool) {
            let state = self.0.borrow();
            (state.hidden.clone(), state.active)
        }

        fn change(&self, change: impl FnOnce(&mut State)) -> io::Result<()> {
            let mut state = self.0.borrow_mut();
            if state.broken {
                return Err(io::Error::other("broken"));
            }
            change(&mut state);
            Ok(())
        }
    }

    impl Cloak for Fake {
        fn hidden(&self) -> io::Result<Vec<String>> {
            Ok(self.0.borrow().hidden.clone())
        }
        fn is_active(&self) -> io::Result<bool> {
            Ok(self.0.borrow().active)
        }
        fn hide(&self, instances: &[String]) -> io::Result<()> {
            self.change(|s| {
                s.hidden.extend_from_slice(instances);
                s.hidden.sort();
                s.hidden.dedup();
                s.active = true;
            })
        }
        fn unhide(&self, instances: &[String]) -> io::Result<()> {
            self.change(|s| s.hidden.retain(|h| !instances.contains(h)))
        }
        fn deactivate(&self) -> io::Result<()> {
            self.change(|s| s.active = false)
        }
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    /// A file in a directory of its own.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fhrg-hide-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("undo.json")
    }

    #[test]
    fn restores_what_was_there() {
        let file = scratch("clean");
        let fake = Fake::default();
        // The user hides something already, but has switched it off.
        fake.0.borrow_mut().hidden = names(&["USB\\WHEEL"]);
        let hiding =
            Hiding::start(fake.clone(), &names(&["HID\\PAD", "usb\\wheel"]), file.clone()).unwrap();
        assert!(fake.hidden().0.contains(&"HID\\PAD".to_owned()) && fake.hidden().1);
        assert!(file.is_file());
        drop(hiding);
        assert!(!fake.hidden().0.contains(&"HID\\PAD".to_owned()));
        assert!(fake.hidden().0.contains(&"USB\\WHEEL".to_owned()));
        assert!(!fake.hidden().1);
        assert!(!file.exists());
    }

    #[test]
    fn a_crash_does_not_hide_the_pad_for_good() {
        let file = scratch("crash");
        let fake = Fake::default();
        let pad = names(&["HID\\PAD", "USB\\PAD"]);
        std::mem::forget(Hiding::start(fake.clone(), &pad, file.clone()).unwrap());
        assert_eq!(fake.hidden(), (pad.clone(), true));

        // Either the next start uses the proxy again and ends cleanly …
        drop(Hiding::start(fake.clone(), &pad, file.clone()).unwrap());
        assert_eq!(fake.hidden(), (Vec::new(), false));
        assert!(!file.exists());

        // … or it uses something else.
        std::mem::forget(Hiding::start(fake.clone(), &pad, file.clone()).unwrap());
        restore_with(&fake, &file);
        assert_eq!(fake.hidden(), (Vec::new(), false));
        assert!(!file.exists());
    }

    #[test]
    fn remembers_a_failed_restore() {
        let file = scratch("failed");
        let fake = Fake::default();
        let hiding = Hiding::start(fake.clone(), &names(&["HID\\PAD"]), file.clone()).unwrap();
        fake.0.borrow_mut().broken = true;
        drop(hiding);
        assert!(file.is_file());
        fake.0.borrow_mut().broken = false;
        restore_with(&fake, &file);
        assert_eq!(fake.hidden(), (Vec::new(), false));
        fs::write(&file, "rubbish").unwrap();
        restore_with(&fake, &file);
        assert!(!file.exists());
    }

    #[test]
    fn hides_nothing_without_a_way_back() {
        // A directory in the way of the file.
        let file = scratch("no-way-back");
        fs::create_dir_all(file.join("child")).unwrap();
        let fake = Fake::default();
        assert!(Hiding::start(fake.clone(), &names(&["HID\\PAD"]), file).is_err());
        assert_eq!(fake.hidden(), (Vec::new(), false));
    }
}
