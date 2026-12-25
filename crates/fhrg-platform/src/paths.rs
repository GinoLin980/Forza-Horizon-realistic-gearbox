//! Where settings live, and how to replace a file without ever losing it.

use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const APP: &str = "ForzaHorizonRealisticGearbox";

/// The directory for settings and learned cars. It may not exist yet.
///
/// The old program wrote next to its unpacked executable, a directory that is
/// deleted on exit. Should the environment name no home at all, the temporary
/// directory is still better than failing.
pub fn config_dir() -> PathBuf {
    base_dir(|name| std::env::var_os(name).map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir)
        .join(APP)
}

#[cfg(windows)]
fn base_dir(var: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    var("APPDATA").filter(|p| p.is_absolute())
}

#[cfg(not(windows))]
fn base_dir(var: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    // The XDG specification says to ignore relative paths.
    var("XDG_CONFIG_HOME")
        .filter(|p| p.is_absolute())
        .or_else(|| var("HOME").filter(|p| p.is_absolute()).map(|p| p.join(".config")))
}

/// Proof that no other copy of the program uses a directory. Ends with it.
#[derive(Debug)]
pub struct Claim(#[allow(dead_code, reason = "holds the lock")] Option<File>);

/// Claims a directory for this copy of the program, or returns `None` if another
/// one has it. Two copies would overwrite each other's settings, compete for the
/// port and press every key twice.
pub fn claim(dir: &Path, patience: Duration) -> Option<Claim> {
    let end = Instant::now() + patience;
    let open = || {
        fs::create_dir_all(dir)?;
        File::options().create(true).truncate(false).write(true).open(dir.join("running.lock"))
    };
    // A disk that does not cooperate is no reason to refuse work.
    let Ok(file) = open() else { return Some(Claim(None)) };
    loop {
        match file.try_lock() {
            Ok(()) => return Some(Claim(Some(file))),
            Err(TryLockError::Error(_)) => return Some(Claim(None)),
            Err(TryLockError::WouldBlock) if Instant::now() >= end => return None,
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Writes a file so that a crash or a full disk leaves the old content intact.
///
/// The data goes to a temporary file in the same directory, which then takes
/// the place of the old one in a single step. Missing directories are created.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    // Two threads may save at the same time.
    static COUNTER: AtomicU32 = AtomicU32::new(0);

    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file name"))?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let mut temp_name = name.to_os_string();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    temp_name.push(format!(".{}-{n}.tmp", std::process::id()));
    let temp = path.with_file_name(temp_name);

    let write = || -> io::Result<()> {
        let mut file = File::create(&temp)?;
        file.write_all(data)?;
        // Without this a power cut can leave a renamed but empty file.
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_has_one_user() {
        let dir = scratch("claim");
        let first = claim(&dir, Duration::ZERO).unwrap();
        assert!(claim(&dir, Duration::ZERO).is_none());
        // The old copy is on its way out while the new one waits.
        let leaving = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(first);
        });
        assert!(claim(&dir, Duration::from_secs(10)).is_some());
        leaving.join().unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fhrg-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn replaces_the_file_and_leaves_nothing_behind() {
        let dir = scratch("write");
        let path = dir.join("deep").join("config.json");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_write_keeps_the_target_and_cleans_up() {
        let dir = scratch("fail");
        let path = dir.join("taken");
        // A directory in the way makes the final step fail.
        fs::create_dir_all(path.join("child")).unwrap();
        assert!(write_atomic(&path, b"x").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert!(write_atomic(Path::new("/"), b"x").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn config_dir_is_ours() {
        assert!(config_dir().ends_with(APP));
        assert!(config_dir().is_absolute());
    }

    #[cfg(not(windows))]
    #[test]
    fn follows_xdg() {
        let env = |xdg: &'static str| {
            move |name: &str| match name {
                "XDG_CONFIG_HOME" => Some(PathBuf::from(xdg)),
                "HOME" => Some(PathBuf::from("/home/me")),
                _ => None,
            }
        };
        assert_eq!(base_dir(env("/cfg")), Some("/cfg".into()));
        assert_eq!(base_dir(env("relative")), Some("/home/me/.config".into()));
        assert_eq!(base_dir(|_| None), None);
    }
}
