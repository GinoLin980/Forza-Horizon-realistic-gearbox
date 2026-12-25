//! The whole program against a simulated game: real sockets, real threads,
//! real time.

use fhrg_platform::doctor::Fix;
use fhrg_platform::game::Gate;
use fhrg_platform::net::{Listener, Scope};
use fhrg_platform::output::{
    BackendKind, Health, OutputError, OutputWorker, Shift, ShiftOutput, VJoyLayout,
};
use fhrg_runtime::{
    Command, DemoChoice, DriveMode, LinkState, Options, Phase, Runtime, Settings, ShiftBy, Snapshot,
};
use fhrg_sim::{Game, Simulation};
use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

struct Buttons(Sender<Shift>);

impl ShiftOutput for Buttons {
    fn health(&mut self) -> Health {
        Health::Ready
    }

    fn press(&mut self, shift: Shift) -> Result<(), OutputError> {
        self.0.send(shift).map_err(|e| OutputError::System(e.to_string()))
    }

    fn release(&mut self) {}
}

/// The program, its last snapshot and the buttons it presses.
struct Rig {
    runtime: Option<Runtime>,
    latest: Arc<Mutex<Option<Snapshot>>>,
    presses: Receiver<Shift>,
    in_front: Arc<AtomicBool>,
    dir: PathBuf,
    port: u16,
}

impl Rig {
    fn new(name: &str, port: u16, settings: Settings) -> Self {
        let dir = std::env::temp_dir().join(format!("fhrg-e2e-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let settings = Settings { port, check_for_updates: false, ..settings };
        let mut json = serde_json::to_value(&settings).unwrap();
        json["format"] = 1.into();
        fs::write(dir.join("settings.json"), json.to_string()).unwrap();

        let latest = Arc::new(Mutex::new(None));
        let (tx, presses) = mpsc::channel();
        let in_front = Arc::new(AtomicBool::new(true));
        let (seen, front) = (latest.clone(), in_front.clone());
        let runtime = Runtime::start_with(
            Options { dir: Some(dir.clone()), ..Options::default() },
            move |config, _| {
                let gate = move || {
                    if front.load(Ordering::Relaxed) { Gate::Open } else { Gate::NotForeground }
                };
                OutputWorker::spawn_with(
                    config,
                    Box::new(gate),
                    Box::new(move |_| Box::new(Buttons(tx.clone()))),
                )
            },
            move |snapshot| *seen.lock().unwrap() = Some(snapshot),
        )
        .unwrap();
        Self { runtime: Some(runtime), latest, presses, in_front, dir, port }
    }

    fn send(&self, command: Command) {
        self.runtime.as_ref().unwrap().send(command);
    }

    #[track_caller]
    fn wait_for(&self, what: &str, condition: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Some(s) = self.latest.lock().unwrap().clone()
                && condition(&s)
            {
                return s;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let last = self.latest.lock().unwrap().as_ref().map(|s| (s.link.clone(), s.status.phase));
        panic!("waited in vain for: {what}; last seen {last:?}");
    }

    /// Plays the game for a while, in real time.
    fn drive(&self, car: &str, scenario: &str, seconds: f64) -> Simulation {
        let vehicle = fhrg_sim::fleet::find(car).unwrap();
        let scenario = fhrg_sim::scenario::find(scenario).unwrap();
        let mut sim = Simulation::new(&vehicle, scenario, Game::default());
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let start = Instant::now();
        while start.elapsed().as_secs_f64() < seconds {
            while sim.clock() < start.elapsed().as_secs_f64() {
                sim.advance();
            }
            while let Some(packet) = sim.receive() {
                socket.send_to(&packet, ("127.0.0.1", self.port)).unwrap();
            }
            while let Ok(shift) = self.presses.try_recv() {
                assert!(shift.up || sim.body.gear() != 1, "asked for reverse");
                sim.press(shift.up);
            }
            thread::sleep(Duration::from_millis(2));
        }
        sim
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.runtime = None;
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn drives_a_car_and_remembers_it() {
    let mut rig = Rig::new("drive", 20_901, Settings::default());
    rig.wait_for("a socket", |s| s.link.state == LinkState::Waiting);
    let sim = rig.drive("sports", "launch", 7.0);
    assert!(sim.body.gear() >= 3, "still in gear {}", sim.body.gear());

    let s = rig.wait_for("telemetry", |s| s.car.is_some() && !s.shifts.is_empty());
    assert!(s.shifts.iter().all(|r| r.by == ShiftBy::Program), "{:?}", s.shifts);
    assert_eq!(s.status.fault, None);
    rig.wait_for("silence", |s| s.link.state == LinkState::Silent);
    let s = rig.wait_for("the last look at the car", |s| s.map.gears >= 3);
    assert!(s.gears.iter().filter(|g| g.known).count() >= 2, "{:?}", s.gears);
    assert!(!s.engine.curve.is_empty());

    rig.runtime = None;
    let garage = fs::read_to_string(rig.dir.join("garage.json")).unwrap();
    let garage: serde_json::Value = serde_json::from_str(&garage).unwrap();
    assert_eq!(garage["cars"].as_array().unwrap().len(), 1);
}

#[test]
fn does_not_blame_the_game_while_it_is_in_the_background() {
    let rig = Rig::new("background", 20_902, Settings::default());
    rig.in_front.store(false, Ordering::Relaxed);
    let sim = rig.drive("hothatch", "launch", 5.0);
    assert_eq!(sim.body.gear(), 1, "a key was pressed for another window");
    let s = rig.latest.lock().unwrap().clone().unwrap();
    assert_eq!(s.status.fault, None);
    assert!(s.shifts.is_empty());
    // Back in the game it works at once.
    rig.in_front.store(true, Ordering::Relaxed);
    let sim = rig.drive("hothatch", "launch", 4.0);
    assert!(sim.body.gear() >= 2);
}

#[test]
fn switched_off_it_only_watches() {
    let rig = Rig::new("off", 20_903, Settings::default());
    rig.send(Command::SetEnabled(false));
    let sim = rig.drive("sedan", "launch", 3.0);
    assert_eq!(sim.body.gear(), 1);
    let s = rig.wait_for("manual", |s| !s.enabled);
    assert_eq!(s.status.phase, Phase::Manual);
    assert_eq!(s.settings.shifting.mode, DriveMode::Normal, "the setting is untouched");
}

#[test]
fn a_taken_port_is_reported_and_picked_up_once_free() {
    let taken = Listener::bind(20_904, Scope::Any).unwrap();
    let rig = Rig::new("taken", 20_904, Settings::default());
    rig.wait_for("a port error", |s| matches!(s.link.state, LinkState::PortError(_)));
    rig.wait_for("a finding", |s| !s.findings.is_empty());
    drop(taken);
    rig.wait_for("the port", |s| s.link.state == LinkState::Waiting);
    // Changing the port takes effect without a restart.
    rig.send(Command::Configure(Box::new(Settings { port: 20_905, ..Settings::default() })));
    rig.wait_for("the new port", |s| s.link.port == 20_905 && s.link.state == LinkState::Waiting);
    Listener::bind(20_904, Scope::Any).expect("the old port is free again");
}

#[test]
fn strangers_and_menus_are_told_apart() {
    let rig = Rig::new("strangers", 20_906, Settings::default());
    rig.wait_for("a socket", |s| s.link.state == LinkState::Waiting);
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let send = |data: &[u8]| socket.send_to(data, ("127.0.0.1", 20_906)).unwrap();
    send(&[7; 100]);
    rig.wait_for("a stranger", |s| s.link.state == LinkState::WrongFormat(100));
    let deadline = Instant::now() + Duration::from_millis(400);
    while Instant::now() < deadline {
        send(&[0; 324]);
        thread::sleep(Duration::from_millis(16));
    }
    let s = rig.wait_for("a menu", |s| s.link.state == LinkState::NotDriving);
    assert_eq!((s.status.phase, s.car.is_none()), (Phase::Idle, true));
    // A single stray packet changes nothing while the game sends.
    send(&[7; 100]);
    send(&[0; 324]);
    send(&[7; 100]);
    thread::sleep(Duration::from_millis(300));
    let s = rig.latest.lock().unwrap().clone().unwrap();
    assert_eq!(s.link.state, LinkState::NotDriving);
}

/// "Swap the keys" has to swap those in use, and leave the others alone.
#[test]
fn swaps_the_buttons_that_shift() {
    let rig = Rig::new("swap", 20_910, Settings::default());
    let mut settings = (*rig.wait_for("a start", |_| true).settings).clone();
    settings.output.vjoy_layout = VJoyLayout::Sequential { up: 14, down: 13 };
    for backend in [BackendKind::Keyboard, BackendKind::VJoy, BackendKind::GamepadProxy] {
        settings.output.backend = backend;
        rig.send(Command::Configure(Box::new(settings.clone())));
        rig.wait_for("the settings", |s| *s.settings == settings);
        rig.send(Command::Repair(Fix::SwapShiftKeys));
        let o = &mut settings.output;
        match backend {
            BackendKind::VJoy => o.vjoy_layout = VJoyLayout::Sequential { up: 13, down: 14 },
            BackendKind::GamepadProxy => std::mem::swap(&mut o.proxy.up, &mut o.proxy.down),
            _ => std::mem::swap(&mut o.key_up, &mut o.key_down),
        }
        rig.wait_for("swapped buttons", |s| *s.settings == settings);
    }
}

#[test]
fn a_second_copy_gives_way() {
    let mut rig = Rig::new("twice", 20_909, Settings::default());
    let start = |patience| {
        let options = Options { dir: Some(rig.dir.clone()), patience, demo: None };
        Runtime::start(options, |_| {})
    };
    let error = start(Duration::ZERO).err().expect("two copies at once");
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    let old = rig.runtime.take();
    let waiting = thread::scope(|scope| {
        let new = scope.spawn(|| start(Duration::from_secs(10)).map(drop));
        thread::sleep(Duration::from_millis(100));
        drop(old);
        new.join().unwrap()
    });
    waiting.expect("the old copy has ended");
}

#[test]
fn forwards_and_records() {
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let forward_to = vec![other.local_addr().unwrap()];
    let rig = Rig::new("forward", 20_907, Settings { forward_to, ..Settings::default() });
    rig.wait_for("a socket", |s| s.link.state == LinkState::Waiting);
    rig.send(Command::SetMode(DriveMode::Sport));
    rig.send(Command::StartRecording);
    let path = rig.wait_for("a recording", |s| s.recording.is_some()).recording.unwrap();
    rig.drive("ev", "launch", 0.5);
    let mut buf = [0; 400];
    assert_eq!(other.recv(&mut buf).unwrap(), 324);
    rig.send(Command::StopRecording);
    rig.wait_for("the end", |s| s.recording.is_none());
    let (notes, packets) = fhrg_sim::recording::open(&path).unwrap();
    assert_eq!((&*notes.version, notes.shifting.mode), (fhrg_runtime::VERSION, DriveMode::Sport));
    assert!(packets.map(Result::unwrap).count() > 20);
}

#[test]
fn the_demo_runs_until_the_game_does() {
    let rig = Rig::new("demo", 20_908, Settings::default());
    rig.send(Command::StartDemo(DemoChoice { vehicle: "supercar", scenario: "launch" }));
    let s = rig.wait_for("shifts", |s| s.link.state == LinkState::Demo && s.shifts.len() >= 2);
    assert_eq!(s.demo.unwrap().vehicle, "supercar");
    rig.drive("city", "launch", 0.3);
    rig.wait_for("the game", |s| s.demo.is_none() && s.car.is_some());
}
