//! Questions to the operating system that are too slow for the gearbox thread.

use crate::snapshot::GameView;
use fhrg_platform::doctor::{self, Finding, Fix, FixError, Observed, ShiftFault};
use fhrg_platform::game::{GameWatch, Gate};
use fhrg_platform::net::{self, BindError, Scope};
use fhrg_platform::output::{BackendKind, Health, vjoy_info};
use fhrg_platform::reflect::{ReflectState, Reflector};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// What the gearbox thread knows, refreshed several times a second.
#[derive(Clone, Debug)]
pub(crate) struct Facts {
    pub port: u16,
    pub scope: Scope,
    pub bind: Result<(), BindError>,
    pub listening_since: Instant,
    pub packets: u64,
    pub last_packet: Option<Instant>,
    pub wrong_size: Option<usize>,
    pub race_on: Option<bool>,
    pub health: Health,
    pub backend: BackendKind,
    pub vjoy_device: u8,
    pub fault: Option<ShiftFault>,
}

#[derive(Clone, Debug)]
pub(crate) struct Report {
    pub findings: Arc<Vec<Finding>>,
    pub game: GameView,
    pub gate: Gate,
    pub addresses: Arc<Vec<Ipv4Addr>>,
    pub reflecting: bool,
    pub repairing: bool,
}

struct Shared {
    facts: Mutex<Option<Facts>>,
    report: Mutex<Report>,
    reflector: Mutex<Option<Reflector>>,
    probe: AtomicU64,
    watch: GameWatch,
}

pub(crate) struct Monitor {
    shared: Arc<Shared>,
    /// Asks for a thorough look now. Closing it ends the thread.
    wake: Option<Sender<()>>,
    results: Receiver<(Fix, Result<(), FixError>)>,
    report_result: Sender<(Fix, Result<(), FixError>)>,
    thread: Option<JoinHandle<()>>,
}

const TICK: Duration = Duration::from_millis(250);
/// How often to look at ports, firewall and so on: while something is wrong,
/// and while all is well.
const RESCAN: Duration = Duration::from_secs(5);
const RESCAN_LIVE: Duration = Duration::from_secs(30);
const LIVE: Duration = Duration::from_millis(1500);
/// Loading a driver takes a moment, more so with security software.
const REFLECT_START: Duration = Duration::from_secs(20);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Monitor {
    pub fn new(watch: GameWatch) -> Self {
        let shared = Arc::new(Shared {
            facts: Mutex::new(None),
            report: Mutex::new(Report {
                findings: Arc::default(),
                game: GameView::Unknown,
                gate: Gate::GameNotRunning,
                addresses: Arc::default(),
                reflecting: false,
                repairing: false,
            }),
            reflector: Mutex::new(None),
            probe: AtomicU64::new(0),
            watch,
        });
        let (wake, woken) = mpsc::channel();
        let (report_result, results) = mpsc::channel();
        let theirs = shared.clone();
        let thread = thread::Builder::new()
            .name("monitor".into())
            .spawn(move || theirs.watch_over(&woken))
            .ok();
        Self { shared, wake: Some(wake), results, report_result, thread }
    }

    pub fn tell(&self, facts: Facts) {
        *lock(&self.shared.facts) = Some(facts);
    }

    pub fn report(&self) -> Report {
        lock(&self.shared.report).clone()
    }

    pub fn saw_probe(&self, nonce: u64) {
        self.shared.probe.store(nonce, Ordering::Relaxed);
    }

    pub fn look_again(&self) {
        if let Some(wake) = &self.wake {
            let _ = wake.send(());
        }
    }

    /// Carries out a repair in the background. One at a time: there is only
    /// one administrator prompt.
    pub fn repair(&self, fix: Fix, port: u16) {
        {
            let mut report = lock(&self.shared.report);
            if report.repairing {
                return;
            }
            report.repairing = true;
        }
        let shared = self.shared.clone();
        let done = self.report_result.clone();
        let wake = self.wake.clone();
        let work = move || {
            let result = match fix {
                Fix::StartReflect => Reflector::start(port).and_then(|mut r| {
                    r.wait_until_running(REFLECT_START)?;
                    *lock(&shared.reflector) = Some(r);
                    Ok(())
                }),
                _ => doctor::apply_fix(&fix),
            };
            lock(&shared.report).repairing = false;
            let _ = done.send((fix, result));
            if let Some(wake) = wake {
                let _ = wake.send(());
            }
        };
        if thread::Builder::new().name("repair".into()).spawn(work).is_err() {
            lock(&self.shared.report).repairing = false;
        }
    }

    pub fn repaired(&self) -> Option<(Fix, Result<(), FixError>)> {
        self.results.try_recv().ok()
    }

    pub fn stop_reflecting(&self) {
        *lock(&self.shared.reflector) = None;
        self.look_again();
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.wake = None;
        // A repair in progress keeps a sender of its own alive, and nobody
        // wants to wait for an administrator prompt when quitting.
        if !lock(&self.shared.report).repairing
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
        *lock(&self.shared.reflector) = None;
    }
}

impl Shared {
    fn watch_over(&self, woken: &Receiver<()>) {
        let mut slow = Observed::default();
        let mut looked: Option<Instant> = None;
        loop {
            let asked = match woken.recv_timeout(TICK) {
                Ok(()) => true,
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            while woken.try_recv().is_ok() {}
            let gate = self.watch.gate();
            let game = self.watch.game();
            let Some(facts) = lock(&self.facts).clone() else { continue };
            let live = facts.last_packet.is_some_and(|t| t.elapsed() < LIVE);

            let interval = if live { RESCAN_LIVE } else { RESCAN };
            if asked || facts.port != slow.port || looked.is_none_or(|t| t.elapsed() > interval) {
                slow = doctor::observe(facts.port, &self.watch);
                slow.vjoy_has_force_feedback = facts.backend == BackendKind::VJoy
                    && vjoy_info(facts.vjoy_device).is_some_and(|v| v.has_force_feedback);
                slow.self_test = (facts.bind.is_ok() && !live).then(|| self.self_test(facts.port));
                let addresses = net::local_ipv4();
                lock(&self.report).addresses = Arc::new(addresses);
                looked = Some(Instant::now());
            }

            let reflect = lock(&self.reflector).as_mut().map(Reflector::status);
            let reflect = reflect
                .filter(|s| matches!(s.state, ReflectState::Starting | ReflectState::Running));
            let findings = doctor::diagnose(&Observed {
                scope: facts.scope,
                bind: facts.bind,
                listening_for: facts.listening_since.elapsed(),
                packets_seen: facts.packets,
                last_packet_age: facts.last_packet.map(|t| t.elapsed()),
                wrong_size: facts.wrong_size,
                race_on: facts.race_on,
                game: game.clone(),
                reflect: reflect.map(|s| s.counters),
                output: Some(facts.health),
                output_is_keyboard: facts.backend == BackendKind::Keyboard,
                shift_fault: facts.fault,
                ..slow.clone()
            });

            let mut report = lock(&self.report);
            if *report.findings != findings {
                report.findings = Arc::new(findings);
            }
            report.game = game.map_or(GameView::NotRunning, |g| GameView::Running(g.title));
            report.gate = gate;
            report.reflecting = reflect.is_some();
        }
    }

    /// The listener belongs to the gearbox thread, which tells us when it sees
    /// the probe.
    fn self_test(&self, port: u16) -> bool {
        let Ok(nonce) = net::send_probe(port) else { return false };
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if self.probe.load(Ordering::Relaxed) == nonce {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        false
    }
}
