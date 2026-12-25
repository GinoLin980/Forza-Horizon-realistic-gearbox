//! Settings and learned cars on disk.

use crate::settings::Settings;
use fhrg_core::CarProfile;
use fhrg_platform::paths::write_atomic;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

/// Raised when old files can no longer be read as they are.
const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Versioned<T> {
    format: u32,
    #[serde(flatten)]
    data: T,
}

#[derive(Default, Serialize, Deserialize)]
struct Garage {
    cars: Vec<CarProfile>,
}

pub(crate) struct Loaded {
    pub settings: Settings,
    pub cars: Vec<CarProfile>,
    /// Files nobody could make sense of. They were renamed, not deleted.
    pub set_aside: Vec<PathBuf>,
}

fn settings_path(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

fn garage_path(dir: &Path) -> PathBuf {
    dir.join("garage.json")
}

pub(crate) fn load(dir: &Path) -> Loaded {
    let mut set_aside = Vec::new();
    let settings: Settings = read(&settings_path(dir), &mut set_aside);
    let garage: Garage = read(&garage_path(dir), &mut set_aside);
    Loaded { settings: settings.sanitized(), cars: garage.cars, set_aside }
}

fn read<T: DeserializeOwned + Default>(path: &Path, set_aside: &mut Vec<PathBuf>) -> T {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return T::default(),
        Err(_) => String::new(),
    };
    match serde_json::from_str::<Versioned<T>>(&text) {
        Ok(v) if v.format <= FORMAT => v.data,
        _ => {
            // Saving would overwrite what may be repaired by hand, or belong
            // to a newer version of this program.
            let backup = free_name(path);
            if fs::rename(path, &backup).is_ok() {
                set_aside.push(backup);
            }
            T::default()
        }
    }
}

/// Next to the file, and not the name of an earlier backup.
fn free_name(path: &Path) -> PathBuf {
    let name = |n: u32| match n {
        1 => path.with_extension("unreadable.json"),
        n => path.with_extension(format!("unreadable-{n}.json")),
    };
    (1..1000).map(name).find(|p| !p.exists()).unwrap_or_else(|| name(1))
}

enum Job {
    Settings(Box<Settings>),
    Cars(Vec<CarProfile>),
}

/// Writes on a thread of its own, since a disk may take its time.
pub(crate) struct Saver {
    jobs: Option<Sender<Job>>,
    errors: Receiver<String>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn new(dir: PathBuf) -> Self {
        let (jobs, todo) = mpsc::channel::<Job>();
        let (report, errors) = mpsc::channel();
        let work = move || {
            // What has not changed since the start need not be written either.
            let mut written = [settings_path(&dir), garage_path(&dir)]
                .map(|path| fs::read(path).unwrap_or_default());
            for job in todo {
                let (i, path, json) = match job {
                    Job::Settings(s) => (0, settings_path(&dir), encode(*s)),
                    Job::Cars(cars) => (1, garage_path(&dir), encode(Garage { cars })),
                };
                let result = json.map_err(|e| e.to_string()).and_then(|json| {
                    if written[i] != json {
                        write_atomic(&path, &json).map_err(|e| e.to_string())?;
                        written[i] = json;
                    }
                    Ok(())
                });
                if let Err(e) = result {
                    let _ = report.send(e);
                }
            }
        };
        let thread = thread::Builder::new().name("saver".into()).spawn(work).ok();
        Self { jobs: Some(jobs), errors, thread }
    }

    pub fn settings(&self, settings: &Settings) {
        self.send(Job::Settings(Box::new(settings.clone())));
    }

    pub fn cars(&self, cars: Vec<CarProfile>) {
        self.send(Job::Cars(cars));
    }

    fn send(&self, job: Job) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }

    pub fn error(&self) -> Option<String> {
        self.errors.try_recv().ok()
    }
}

fn encode<T: Serialize>(data: T) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec_pretty(&Versioned { format: FORMAT, data })
}

impl Drop for Saver {
    /// Waits until everything is written.
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fhrg-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn round_trip() {
        let dir = scratch("round");
        let settings = Settings { port: 9999, always_on_top: true, ..Settings::default() };
        let cars = vec![CarProfile { ratios: vec![Some(1.5), None], ..CarProfile::default() }];
        let saver = Saver::new(dir.clone());
        saver.settings(&settings);
        saver.cars(cars.clone());
        drop(saver);
        let loaded = load(&dir);
        assert_eq!(loaded.settings, settings);
        assert_eq!(loaded.cars, cars);
        assert!(loaded.set_aside.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unreadable_files_are_kept() {
        let dir = scratch("broken");
        fs::create_dir_all(&dir).unwrap();
        fs::write(settings_path(&dir), "{\"format\": 1, \"port\": ").unwrap();
        fs::write(garage_path(&dir), "{\"format\": 99, \"cars\": []}").unwrap();
        let loaded = load(&dir);
        assert_eq!(loaded.settings, Settings::default());
        assert_eq!(loaded.set_aside.len(), 2);
        assert!(loaded.set_aside.iter().all(|p| p.is_file()));
        assert!(!settings_path(&dir).exists());
        // Another one does not replace the first.
        fs::write(settings_path(&dir), "nonsense").unwrap();
        let again = load(&dir).set_aside;
        assert_eq!(again.len(), 1);
        assert!(!loaded.set_aside.contains(&again[0]));
        fs::remove_dir_all(&dir).unwrap();
    }
}
