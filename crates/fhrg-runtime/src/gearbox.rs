use crate::bench::{Demo, DemoChoice};
use crate::monitor::{Facts, Monitor};
use crate::settings::{KeySlot, Settings};
use crate::snapshot::{
    CarView, EngineView, ForwardError, GearView, Link, LinkState, Notice, NoticeKind, OutputView,
    ShiftBy, ShiftRecord, Snapshot,
};
use crate::store::{self, Saver};
use crate::update;
use fhrg_core::{Config, Controller, DriveMode, Fault, GearboxChoice, Request, ShiftMap, Status};
use fhrg_platform::doctor::{Fix, FixError, ShiftFault};
use fhrg_platform::game::{GameWatch, Gate};
use fhrg_platform::keys::{HotkeyWatcher, Key, capture_pressed};
use fhrg_platform::net::{BindError, Listener, Relay, RelayError, Scope, is_probe};
use fhrg_platform::output::{
    BackendKind, GateFn, Outcome, OutputConfig, OutputError, OutputWorker, Shift, TEST_ID,
    VJoyLayout,
};
use fhrg_platform::paths::{self, Claim};
use fhrg_sim::recording::{self, Notes, Recorder};
use fhrg_telemetry::Frame;
use std::fs;
use std::io;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What a front end can ask for.
#[derive(Clone, Debug)]
pub enum Command {
    /// Shift, or only watch.
    SetEnabled(bool),
    SetMode(DriveMode),
    SetGearbox(GearboxChoice),
    /// Replaces all settings. They are saved.
    Configure(Box<Settings>),
    /// Forget what was learned about the current car.
    Relearn,
    /// Press the shift key or button after a delay, to assign it in the game.
    TestShift {
        up: bool,
        delay: Duration,
    },
    /// The same for one gear of [`VJoyLayout::DirectGears`](crate::VJoyLayout).
    TestGear {
        gear: u8,
        delay: Duration,
    },
    Diagnose,
    Repair(Fix),
    StopReflecting,
    StartDemo(DemoChoice),
    StopDemo,
    /// The next key pressed is assigned to this. Escape keeps the old one.
    Capture(KeySlot),
    CancelCapture,
    StartRecording,
    StopRecording,
    CheckForUpdates,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Where settings are kept. `None` for the usual place.
    pub dir: Option<PathBuf>,
    pub demo: Option<DemoChoice>,
    /// How long to wait for another copy of the program to end.
    pub patience: Duration,
}

/// The running gearbox. Dropping it saves everything and releases all keys.
pub struct Runtime {
    commands: Option<Sender<Command>>,
    thread: Option<JoinHandle<()>>,
    /// Given back after the last file is written, see [`Drop`].
    _claim: Claim,
}

impl Runtime {
    /// Starts working at once. `publish` is called on the gearbox thread up to
    /// 60 times a second and must not block.
    ///
    /// Fails with [`io::ErrorKind::AlreadyExists`] if the program is running
    /// already: two of them would press every key twice.
    pub fn start(
        options: Options,
        publish: impl FnMut(Snapshot) + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_with(options, OutputWorker::spawn, publish)
    }

    /// With an output of your own, to connect something else than the game.
    pub fn start_with(
        options: Options,
        output: impl FnOnce(OutputConfig, GateFn) -> OutputWorker + Send + 'static,
        publish: impl FnMut(Snapshot) + Send + 'static,
    ) -> io::Result<Self> {
        let dir = options.dir.unwrap_or_else(paths::config_dir);
        let claim = paths::claim(&dir, options.patience).ok_or(io::ErrorKind::AlreadyExists)?;
        let demo = options.demo;
        let (commands, inbox) = mpsc::channel();
        let thread = thread::Builder::new().name("gearbox".into()).spawn(move || {
            // The simulator cannot move between threads, so all is built here.
            Gearbox::new(dir, demo, output, Box::new(publish)).run(&inbox);
        })?;
        Ok(Self { commands: Some(commands), thread: Some(thread), _claim: claim })
    }

    pub fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.commands = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Longest wait for a packet. Hotkeys and commands wait as long.
const WAIT: Duration = Duration::from_millis(4);
const PUBLISH: f64 = 1.0 / 60.0;
const PUBLISH_IDLE: f64 = 0.2;
const REBIND: f64 = 2.0;
const SAVE_CARS: f64 = 20.0;
const LIVE: f64 = 0.7;
/// How long to leave the game alone after it could not be reached.
const HOLD_OFF: f64 = 0.3;
/// How long something foreign on our port is worth mentioning.
const FOREIGN: Duration = Duration::from_secs(5);
/// How long to wait for a key to assign.
const CAPTURE: Duration = Duration::from_secs(10);
const MAP_ROWS: usize = 21;
const MAX_SHIFTS: usize = 40;

/// A shift program with the bookkeeping for its display.
struct Seat {
    controller: Controller,
    car: Option<CarView>,
    gear: u8,
    rpm: f32,
    seen_shift: f64,
    shifts: Arc<Vec<ShiftRecord>>,
    map: Arc<ShiftMap>,
    gears: Arc<Vec<GearView>>,
    engine: EngineView,
    drawn_at: f64,
}

impl Seat {
    fn new(cfg: Config) -> Self {
        Self {
            controller: Controller::new(cfg),
            car: None,
            gear: 0,
            rpm: 0.0,
            seen_shift: f64::NEG_INFINITY,
            shifts: Arc::default(),
            map: Arc::default(),
            gears: Arc::default(),
            engine: EngineView::default(),
            drawn_at: f64::NEG_INFINITY,
        }
    }

    fn step(&mut self, frame: &Frame, now: f64) -> Option<Request> {
        let request = self.controller.step(frame, now);
        let Status { gear, signals, last_shift, .. } = *self.controller.status();
        if !frame.is_race_on {
            self.gear = 0;
            return request;
        }
        let car = self.controller.car().map(|key| CarView {
            key,
            class: frame.car_class,
            drivetrain: frame.drivetrain,
        });
        if car != self.car {
            self.car = car;
            self.gear = 0;
            self.shifts = Arc::default();
            self.drawn_at = f64::NEG_INFINITY;
        }
        if gear != self.gear {
            let ours = last_shift.filter(|s| s.at > self.seen_shift && s.to == gear);
            if let Some(s) = ours {
                self.seen_shift = s.at;
            }
            if gear > 0 && self.gear > 0 {
                let record = ShiftRecord {
                    time: now,
                    from: self.gear,
                    to: gear,
                    by: if ours.is_some() { ShiftBy::Program } else { ShiftBy::Driver },
                    reason: ours.map(|s| s.reason).unwrap_or_default(),
                    speed: signals.speed,
                    rpm: self.rpm,
                };
                let shifts = Arc::make_mut(&mut self.shifts);
                shifts.insert(0, record);
                shifts.truncate(MAX_SHIFTS);
            }
            self.gear = gear;
        }
        if frame.gear == gear {
            self.rpm = signals.rpm;
        }
        request
    }

    /// Recomputes what is too expensive for every frame.
    fn draw(&mut self, now: f64) {
        // A gear used for the first time should not have to wait.
        let missing = usize::from(self.controller.status().gear) > self.gears.len();
        let wait = if missing { 0.2 } else { 1.0 };
        if self.car.is_none() || now - self.drawn_at < wait {
            return;
        }
        self.drawn_at = now;
        let c = &self.controller;
        self.map = Arc::new(c.shift_map(MAP_ROWS));
        let radius = c.radius();
        let known = c.ratios();
        self.gears = Arc::new(
            // The current gear belongs there, measured or not.
            (1..=self.map.gears.max(c.status().gear))
                .map_while(|g| {
                    let rpm_per_speed = known.ratio(g)? / radius;
                    Some(GearView { rpm_per_speed, known: known.is_known(g) })
                })
                .collect(),
        );
        let e = c.engine();
        let points = 48;
        let span = e.limit() - e.idle();
        self.engine = EngineView {
            idle: e.idle(),
            max: e.max(),
            limit: e.limit(),
            limit_known: e.limit_known(),
            calibrated: e.is_calibrated(),
            coverage: e.coverage(),
            curve: Arc::new(
                (0..=points)
                    .map(|i| e.idle() + span * i as f32 / points as f32)
                    .map(|rpm| (rpm, e.torque(rpm)))
                    .collect(),
            ),
            measured: Arc::new(e.measured().collect()),
            peak_power: (e.peak_power_rpm(), e.peak_power()),
        };
    }
}

struct Recording {
    path: Arc<PathBuf>,
    out: Recorder,
    since: Instant,
}

/// Packets per second, counted over one second.
#[derive(Default)]
struct Rate {
    since: f64,
    count: u32,
    value: f32,
}

impl Rate {
    fn update(&mut self, now: f64, packets: u32) {
        self.count += packets;
        let span = now - self.since;
        if span >= 1.0 {
            self.value = (f64::from(self.count) / span) as f32;
            (self.since, self.count) = (now, 0);
        }
    }
}

struct Gearbox {
    start: Instant,
    dir: PathBuf,
    publish: Box<dyn FnMut(Snapshot) + Send>,
    published: f64,
    settings: Arc<Settings>,
    enabled: bool,

    listener: Result<Listener, BindError>,
    listening_since: Instant,
    bind_again: f64,
    relay: Option<Relay>,
    relay_error: Option<ForwardError>,
    packets: u64,
    last_packet: Option<Instant>,
    sender: Option<IpAddr>,
    race_on: Option<bool>,
    /// Size of the last packet nobody could read, and when it came.
    foreign: Option<(usize, Instant)>,
    rate: Rate,

    seat: Seat,
    demo: Option<(Demo, Seat)>,

    output: OutputWorker,
    next_id: u64,
    hold_off: f64,
    last_error: Option<OutputError>,

    hotkeys: HotkeyWatcher<KeySlot>,
    capture: Option<Capture>,

    monitor: Monitor,
    watch: GameWatch,
    saver: Saver,
    saved_cars: f64,
    cars_known: usize,
    recording: Option<Recording>,
    update: Option<Arc<str>>,
    updates: (Sender<UpdateCheck>, Receiver<UpdateCheck>),
    notice: Option<Notice>,
    should_quit: bool,
}

/// Waiting for a key to assign.
#[derive(Clone, Copy)]
struct Capture {
    slot: KeySlot,
    since: Instant,
    /// Whether all keys have been up since. The one that was pressed to get
    /// here may still be down.
    released: bool,
}

/// Whether the user asked, and what came out.
type UpdateCheck = (bool, Result<Option<String>, ()>);

impl Gearbox {
    fn new(
        dir: PathBuf,
        demo: Option<DemoChoice>,
        output: impl FnOnce(OutputConfig, GateFn) -> OutputWorker,
        publish: Box<dyn FnMut(Snapshot) + Send>,
    ) -> Self {
        let loaded = store::load(&dir);
        let settings = loaded.settings;
        let watch = GameWatch::new(settings.game_exe.clone());
        let gate = watch.clone();
        let mut seat = Seat::new(settings.shifting);
        seat.controller.import_profiles(loaded.cars);
        let mut this = Self {
            start: Instant::now(),
            publish,
            published: f64::NEG_INFINITY,
            enabled: true,
            listener: Listener::bind(settings.port, settings.scope),
            listening_since: Instant::now(),
            bind_again: 0.0,
            relay: None,
            relay_error: None,
            packets: 0,
            last_packet: None,
            sender: None,
            race_on: None,
            foreign: None,
            rate: Rate::default(),
            seat,
            demo: None,
            output: output(settings.output.clone(), Box::new(move || gate.gate())),
            next_id: 0,
            hold_off: 0.0,
            last_error: None,
            hotkeys: HotkeyWatcher::new(settings.bindings()),
            capture: None,
            monitor: Monitor::new(watch.clone()),
            watch,
            saver: Saver::new(dir.clone()),
            saved_cars: f64::NEG_INFINITY,
            cars_known: 0,
            dir,
            recording: None,
            update: None,
            updates: mpsc::channel(),
            notice: None,
            should_quit: false,
            settings: Arc::new(settings),
        };
        this.open_relay();
        if !loaded.set_aside.is_empty() {
            this.notify(NoticeKind::FilesSetAside(loaded.set_aside));
        }
        if this.settings.check_for_updates {
            this.check_for_updates(false);
        }
        if let Some(choice) = demo {
            this.command(Command::StartDemo(choice));
        }
        this
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn run(mut self, inbox: &Receiver<Command>) {
        loop {
            loop {
                match inbox.try_recv() {
                    Ok(command) => self.command(command),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return self.finish(),
                }
            }
            self.listen();
            self.drive_demo();
            self.read_results();
            self.read_keys();
            self.housekeeping();
            self.show();
        }
    }

    fn finish(mut self) {
        self.stop_recording();
        self.saver.settings(&self.settings);
        self.saver.cars(self.seat.controller.profiles());
    }

    fn notify(&mut self, kind: NoticeKind) {
        let id = self.notice.as_ref().map_or(0, |n| n.id) + 1;
        self.notice = Some(Notice { id, time: self.now(), kind });
    }

    // Commands

    fn command(&mut self, command: Command) {
        match command {
            Command::SetEnabled(on) => {
                self.enabled = on;
                if on {
                    // Whatever kept it from shifting, this is a new attempt.
                    self.seat.controller.keys_changed();
                }
                self.apply_shifting();
            }
            Command::SetMode(mode) => self.change(|s| s.shifting.mode = mode),
            Command::SetGearbox(choice) => self.change(|s| s.shifting.gearbox = choice),
            Command::Configure(settings) => self.change(|s| *s = *settings),
            Command::Relearn => {
                let seat = self.demo.as_mut().map_or(&mut self.seat, |(_, seat)| seat);
                seat.controller.relearn();
                seat.drawn_at = f64::NEG_INFINITY;
            }
            Command::TestShift { up, delay } => self.output.test_press(up, delay),
            Command::TestGear { gear, delay } => {
                self.output.test_shift(Shift { up: true, target_gear: gear }, delay);
            }
            Command::Diagnose => self.monitor.look_again(),
            Command::Repair(fix) => self.repair(fix),
            Command::StopReflecting => self.monitor.stop_reflecting(),
            Command::StartDemo(choice) => {
                let seat = Seat::new(self.settings.shifting);
                self.demo = Demo::new(choice, self.now()).map(|demo| (demo, seat));
            }
            Command::StopDemo => self.demo = None,
            Command::Capture(slot) => {
                self.capture = Some(Capture { slot, since: Instant::now(), released: false });
            }
            Command::CancelCapture => self.capture = None,
            Command::StartRecording => self.start_recording(),
            Command::StopRecording => self.stop_recording(),
            Command::CheckForUpdates => self.check_for_updates(true),
        }
    }

    /// Changes the settings, saves them, and tells whoever is concerned.
    fn change(&mut self, edit: impl FnOnce(&mut Settings)) {
        let mut new = (*self.settings).clone();
        edit(&mut new);
        let new = new.sanitized();
        if new == *self.settings {
            return;
        }
        let old = std::mem::replace(&mut self.settings, Arc::new(new));
        let new = self.settings.clone();
        self.saver.settings(&new);
        if (old.port, old.scope) != (new.port, new.scope) {
            self.bind();
        }
        if old.port != new.port && self.monitor.report().reflecting {
            // It would need another administrator prompt, so ask first.
            self.monitor.stop_reflecting();
            self.notify(NoticeKind::ReflectStopped);
        }
        if (old.port, &old.forward_to) != (new.port, &new.forward_to) {
            self.open_relay();
        }
        if old.output != new.output {
            self.last_error = None;
            self.output.reconfigure(new.output.clone());
            self.seat.controller.keys_changed();
        }
        if old.hotkeys != new.hotkeys {
            self.hotkeys = HotkeyWatcher::new(new.bindings());
        }
        if old.game_exe != new.game_exe {
            self.watch.set_extra_exe(new.game_exe.clone());
        }
        if old.shifting != new.shifting {
            self.apply_shifting();
        }
    }

    /// While the program is switched off it watches, so that it knows the car
    /// by the time it is switched on.
    fn apply_shifting(&mut self) {
        let mut cfg = self.settings.shifting;
        if let Some((_, seat)) = &mut self.demo {
            seat.controller.set_config(cfg);
        }
        if !self.enabled {
            cfg.mode = DriveMode::Manual;
        }
        self.seat.controller.set_config(cfg);
    }

    fn repair(&mut self, fix: Fix) {
        match fix {
            Fix::UsePort(port) => self.change(|s| s.port = port),
            Fix::ListenOnAll => self.change(|s| s.scope = Scope::Any),
            Fix::SwapShiftKeys => {
                self.change(|s| {
                    let o = &mut s.output;
                    match (o.backend, &mut o.vjoy_layout) {
                        (BackendKind::GamepadProxy, _) => {
                            std::mem::swap(&mut o.proxy.up, &mut o.proxy.down);
                        }
                        (BackendKind::VJoy, VJoyLayout::Sequential { up, down }) => {
                            std::mem::swap(up, down);
                        }
                        // One button per gear: only the game can change that.
                        (BackendKind::VJoy, VJoyLayout::DirectGears { .. }) => {}
                        _ => std::mem::swap(&mut o.key_up, &mut o.key_down),
                    }
                });
                // A new attempt, even if there was nothing to swap here.
                self.seat.controller.keys_changed();
            }
            // Nothing this program could do.
            Fix::RestartGame => return self.monitor.look_again(),
            Fix::StartReflect => {
                self.change(|s| s.scope = Scope::Any);
                return self.monitor.repair(fix, self.settings.port);
            }
            _ => return self.monitor.repair(fix, self.settings.port),
        }
        self.notify(NoticeKind::Fixed(fix));
        self.monitor.look_again();
    }

    fn check_for_updates(&mut self, asked: bool) {
        let done = self.updates.0.clone();
        let _ = thread::Builder::new().name("update check".into()).spawn(move || {
            let _ = done.send((asked, update::newer_release()));
        });
    }

    // Telemetry

    fn bind(&mut self) {
        // The old socket has to go first: it may hold the same port.
        self.listener = Err(BindError::Other(String::new()));
        self.listener = Listener::bind(self.settings.port, self.settings.scope);
        self.listening_since = Instant::now();
        self.packets = 0;
        self.last_packet = None;
        self.sender = None;
        self.race_on = None;
        self.foreign = None;
        self.bind_again = self.now() + REBIND;
    }

    fn open_relay(&mut self) {
        self.relay = None;
        self.relay_error = None;
        if self.settings.forward_to.is_empty() {
            return;
        }
        match Relay::new(&self.settings.forward_to, self.settings.port) {
            Ok(relay) => self.relay = Some(relay),
            Err(e) => {
                self.relay_error = Some(match e {
                    RelayError::Loop(addr) => ForwardError::OurOwnAddress(addr),
                    RelayError::BadTarget(addr) => ForwardError::BadTarget(addr),
                    RelayError::Io(e) => ForwardError::System(e.to_string()),
                });
            }
        }
    }

    /// Waits for packets and acts on the newest one. Older ones are history:
    /// they are forwarded and recorded, but not worth a decision.
    fn listen(&mut self) {
        // Larger than any packet of interest, see `Listener::recv`.
        let mut buf = [0; 2048];
        let mut wait = WAIT;
        let mut newest = None;
        let mut count = 0;
        loop {
            let received = match &self.listener {
                Ok(listener) => listener.recv(&mut buf, wait),
                Err(_) => {
                    thread::sleep(WAIT);
                    break;
                }
            };
            let (len, from) = match received {
                Ok(Some(packet)) => packet,
                Ok(None) => break,
                Err(e) => {
                    self.listener = Err(BindError::Other(e.to_string()));
                    self.bind_again = self.now() + REBIND;
                    break;
                }
            };
            wait = Duration::ZERO;
            let data = &buf[..len];
            if let Some(nonce) = is_probe(data) {
                self.monitor.saw_probe(nonce);
                continue;
            }
            if let Some(relay) = &mut self.relay {
                relay.send(data);
            }
            self.record(&buf[..len]);
            match Frame::parse(&buf[..len]) {
                Ok(frame) => {
                    newest = Some(frame);
                    self.sender = Some(from.ip());
                    count += 1;
                }
                Err(_) => self.foreign = Some((len, Instant::now())),
            }
            // Never let a flood of packets keep us from everything else.
            if count >= 64 {
                break;
            }
        }
        let now = self.now();
        self.rate.update(now, count);
        let Some(frame) = newest else { return };
        self.packets += u64::from(count);
        self.last_packet = Some(Instant::now());
        self.foreign = None;
        self.race_on = Some(frame.is_race_on);
        if frame.is_race_on && self.demo.take().is_some() {
            // The game is more interesting than the simulator.
            self.published = f64::NEG_INFINITY;
        }
        if let Some(request) = self.seat.step(&frame, now) {
            self.shift(request, now);
        }
    }

    fn drive_demo(&mut self) {
        let now = self.now();
        let Some((demo, seat)) = &mut self.demo else { return };
        let mut requests = Vec::new();
        demo.run(now, |packet| {
            if let Ok(frame) = Frame::parse(packet) {
                requests.extend(seat.step(&frame, now));
            }
        });
        for request in requests {
            demo.press(request == Request::Up);
        }
    }

    // Shifting

    fn shift(&mut self, request: Request, now: f64) {
        if now < self.hold_off {
            return self.seat.controller.cancel();
        }
        let up = request == Request::Up;
        let gear = self.seat.controller.status().gear;
        let target_gear = if up { gear + 1 } else { gear.saturating_sub(1).max(1) };
        self.next_id += 1;
        self.output.request(Shift { up, target_gear }, self.next_id);
    }

    fn read_results(&mut self) {
        while let Some(result) = self.output.try_recv_result() {
            if result.id == TEST_ID {
                self.notify(match result.outcome {
                    Outcome::Sent => NoticeKind::TestSent,
                    Outcome::Failed(e) => NoticeKind::TestFailed(e),
                    Outcome::Stale => NoticeKind::TestDropped,
                    Outcome::Blocked(gate) => NoticeKind::TestBlocked(gate),
                });
                continue;
            }
            match result.outcome {
                Outcome::Sent => {
                    self.last_error = None;
                    continue;
                }
                Outcome::Failed(e) => self.last_error = Some(e),
                Outcome::Blocked(_) | Outcome::Stale => {}
            }
            // Not the game's fault, so it must not count as a missed shift.
            if result.id == self.next_id {
                self.seat.controller.cancel();
                self.hold_off = self.now() + HOLD_OFF;
            }
        }
    }

    // Keys

    fn read_keys(&mut self) {
        let Some(Capture { slot, since, released }) = self.capture else {
            for slot in self.hotkeys.poll() {
                // Elsewhere these are ordinary keys. A figure typed into a form
                // must not change how the car shifts.
                if !matches!(self.watch.gate(), Gate::Open | Gate::NeedsElevation) {
                    continue;
                }
                match slot {
                    KeySlot::Mode(mode) => self.command(Command::SetMode(mode)),
                    KeySlot::Toggle => self.command(Command::SetEnabled(!self.enabled)),
                    KeySlot::ShiftUp | KeySlot::ShiftDown => {}
                }
            }
            return;
        };
        if since.elapsed() > CAPTURE {
            self.capture = None;
            return;
        }
        // These switch to another window, or were meant to.
        let leaves = |key: Key| matches!(key.name(), "Left Alt" | "Right Alt" | "Tab");
        match capture_pressed() {
            None => self.capture = Some(Capture { slot, since, released: true }),
            Some(key) if !released || leaves(key) => {}
            Some(key) => {
                self.capture = None;
                if Some(key) != "Escape".parse::<Key>().ok() {
                    self.change(|s| s.assign(slot, Some(key)));
                }
                // The new hotkey is still held and must not act right away.
                self.hotkeys = HotkeyWatcher::new(self.settings.bindings());
            }
        }
    }

    // Recording

    fn start_recording(&mut self) {
        if self.recording.is_some() {
            return;
        }
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let path =
            self.dir.join("recordings").join(format!("telemetry-{stamp}.{}", recording::EXTENSION));
        let notes = Notes {
            version: crate::VERSION.into(),
            shifting: *self.seat.controller.config(),
            cars: self.seat.controller.profiles(),
        };
        let open = || -> io::Result<_> {
            fs::create_dir_all(path.parent().unwrap_or(&self.dir))?;
            Recorder::create(&path, &notes)
        };
        match open() {
            Ok(out) => {
                let path = Arc::new(path);
                self.recording = Some(Recording { path, out, since: Instant::now() });
            }
            Err(e) => self.notify(NoticeKind::RecordingFailed(e.to_string())),
        }
    }

    fn record(&mut self, data: &[u8]) {
        let Some(r) = &mut self.recording else { return };
        let at = r.since.elapsed().as_millis().try_into().unwrap_or(u32::MAX);
        if let Err(e) = r.out.push(at, data) {
            self.recording = None;
            self.notify(NoticeKind::RecordingFailed(e.to_string()));
        }
    }

    fn stop_recording(&mut self) {
        let Some(r) = self.recording.take() else { return };
        let path = r.path.to_path_buf();
        self.notify(match r.out.finish() {
            Ok(_) => NoticeKind::RecordingSaved(path),
            Err(e) => NoticeKind::RecordingFailed(e.to_string()),
        });
    }

    // Everything else

    fn housekeeping(&mut self) {
        let now = self.now();
        if self.listener.is_err() && now >= self.bind_again {
            self.bind();
        }
        if now - self.saved_cars > SAVE_CARS {
            self.saved_cars = now;
            let cars = self.seat.controller.profiles();
            self.cars_known = cars.len();
            self.saver.cars(cars);
        }
        if let Some(e) = self.saver.error() {
            self.notify(NoticeKind::SaveFailed(e));
        }
        if let Some((fix, result)) = self.monitor.repaired() {
            match result {
                Ok(()) => {
                    self.should_quit |= fix == Fix::RunAsAdmin;
                    self.notify(NoticeKind::Fixed(fix));
                }
                Err(FixError::Cancelled) => {}
                Err(e) => self.notify(NoticeKind::FixFailed(fix, e)),
            }
        }
        if let Ok((asked, result)) = self.updates.1.try_recv() {
            match result {
                Ok(Some(version)) => self.update = Some(version.into()),
                Ok(None) if asked => self.notify(NoticeKind::UpToDate),
                Err(()) if asked => self.notify(NoticeKind::UpdateCheckFailed),
                _ => {}
            }
        }
    }

    /// Size of what arrives instead of telemetry. A single stray packet is
    /// soon forgotten, and does not matter as long as the game sends.
    fn wrong_size(&self) -> Option<usize> {
        let (size, at) = self.foreign?;
        let is_live = self.last_packet.is_some_and(|t| t.elapsed().as_secs_f64() < LIVE);
        (at.elapsed() < FOREIGN && !is_live).then_some(size)
    }

    fn link_state(&self) -> LinkState {
        if self.demo.is_some() {
            return LinkState::Demo;
        }
        if let Err(e) = &self.listener {
            return LinkState::PortError(e.clone());
        }
        match (self.last_packet, self.wrong_size()) {
            (_, Some(size)) => LinkState::WrongFormat(size),
            (None, _) => LinkState::Waiting,
            (Some(t), _) if t.elapsed().as_secs_f64() > LIVE => LinkState::Silent,
            _ if self.race_on == Some(false) => LinkState::NotDriving,
            _ => LinkState::Live,
        }
    }

    fn show(&mut self) {
        let now = self.now();
        let state = self.link_state();
        let interval = if state.is_live() { PUBLISH } else { PUBLISH_IDLE };
        if now - self.published < interval && !self.should_quit {
            return;
        }
        self.published = now;
        let health = self.output.health();
        self.monitor.tell(Facts {
            port: self.settings.port,
            scope: self.settings.scope,
            bind: self.listener.as_ref().map(|_| ()).map_err(Clone::clone),
            listening_since: self.listening_since,
            packets: self.packets,
            last_packet: self.last_packet,
            wrong_size: self.wrong_size(),
            race_on: self.race_on,
            health: health.clone(),
            backend: self.settings.output.backend,
            vjoy_device: self.settings.output.vjoy_device,
            fault: self.seat.controller.status().fault.map(|f| match f {
                Fault::NoResponse => ShiftFault::NoResponse,
                Fault::Swapped => ShiftFault::Swapped,
            }),
        });
        let report = self.monitor.report();
        let seat = self.demo.as_mut().map_or(&mut self.seat, |(_, seat)| seat);
        seat.draw(now);
        let snapshot = Snapshot {
            time: now,
            enabled: self.enabled,
            status: *seat.controller.status(),
            car: seat.car,
            gears: seat.gears.clone(),
            engine: seat.engine.clone(),
            map: seat.map.clone(),
            shifts: seat.shifts.clone(),
            link: Link {
                state,
                port: self.settings.port,
                rate: self.rate.value,
                packets: self.packets,
                sender: self.sender,
                forward_error: self.relay_error.clone(),
            },
            output: OutputView {
                health,
                gate: match report.gate {
                    _ if self.demo.is_some() => Gate::Open,
                    // Only keys are filtered by rights, see the output worker.
                    Gate::NeedsElevation
                        if self.settings.output.backend != BackendKind::Keyboard =>
                    {
                        Gate::Open
                    }
                    gate => gate,
                },
                last_error: self.last_error.clone(),
            },
            settings: self.settings.clone(),
            findings: report.findings,
            game: report.game,
            repairing: report.repairing,
            addresses: report.addresses,
            reflecting: report.reflecting,
            demo: self.demo.as_ref().map(|(demo, _)| demo.view()),
            capturing: self.capture.map(|c| c.slot),
            recording: self.recording.as_ref().map(|r| r.path.clone()),
            cars_known: self.cars_known,
            update: self.update.clone(),
            notice: self.notice.clone(),
            should_quit: self.should_quit,
        };
        (self.publish)(snapshot);
    }
}
