use super::{Health, OutputConfig, OutputError, Shift, ShiftOutput, open};
use crate::game::Gate;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Gap between letting go and the next press. Without one the game may see a
/// single long press.
const GAP: Duration = Duration::from_millis(60);
/// A gear change decided this long ago no longer fits the situation.
const STALE: Duration = Duration::from_millis(250);
/// How often to try again when a key cannot be released.
const RETRY: Duration = Duration::from_millis(100);
const HEALTH_CHECK: Duration = Duration::from_secs(2);
/// More than can be worked off before they go stale.
const MAX_QUEUED: usize = 8;
/// Results nobody asks for must not pile up.
const MAX_RESULTS: usize = 64;

/// The id under which test presses report their result.
pub const TEST_ID: u64 = u64::MAX;

/// What became of a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The key or button went down. Whether the game reacted is another matter.
    Sent,
    /// Not sent, because the game would not have received it.
    Blocked(Gate),
    /// Not sent, because it had waited too long or too many were waiting.
    Stale,
    Failed(OutputError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShiftResult {
    pub id: u64,
    pub outcome: Outcome,
    /// When the key went down, or when the request was given up.
    pub at: Instant,
}

/// Opens the backend a configuration asks for.
pub type OpenFn = Box<dyn FnMut(&OutputConfig) -> Box<dyn ShiftOutput> + Send>;
/// Answers whether a shift may be sent right now.
pub type GateFn = Box<dyn Fn() -> Gate + Send>;

/// Presses keys and buttons on a thread of its own.
///
/// Holding a key takes time, and the gearbox logic must not wait for it. Every
/// request gets exactly one [`ShiftResult`], unless the backend crashes.
///
/// Drop the worker before the process ends. That releases whatever is held, and
/// waits until it is done.
pub struct OutputWorker {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

struct State {
    jobs: VecDeque<Job>,
    test: Option<Test>,
    config: Option<OutputConfig>,
    stop: bool,
    results: VecDeque<ShiftResult>,
    health: Health,
}

struct Job {
    shift: Shift,
    id: u64,
    at: Instant,
}

struct Test {
    shift: Shift,
    due: Instant,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn report(&self, id: u64, outcome: Outcome) {
        let mut state = self.lock();
        if state.results.len() == MAX_RESULTS {
            state.results.pop_front();
        }
        state.results.push_back(ShiftResult { id, outcome, at: Instant::now() });
    }
}

impl OutputWorker {
    /// `gate` is asked right before every press, on the worker's thread.
    pub fn spawn(config: OutputConfig, gate: GateFn) -> Self {
        Self::spawn_with(config, gate, Box::new(open))
    }

    /// With backends of your own, for tests and simulations. `open` is called
    /// on the worker's thread, now and after a change of configuration.
    pub fn spawn_with(config: OutputConfig, gate: GateFn, open: OpenFn) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                jobs: VecDeque::new(),
                test: None,
                config: None,
                stop: false,
                results: VecDeque::new(),
                health: Health::Starting,
            }),
            wake: Condvar::new(),
        });
        let theirs = shared.clone();
        let thread = thread::Builder::new()
            .name("shift output".into())
            .spawn(move || Worker::new(theirs, config, gate, open).run());
        if let Err(error) = &thread {
            shared.lock().health = Health::Error(error.to_string());
        }
        Self { shared, thread: thread.ok() }
    }

    /// Asks for a gear change and returns at once.
    pub fn request(&self, shift: Shift, id: u64) {
        if !self.is_alive() {
            return self
                .shared
                .report(id, Outcome::Failed(OutputError::System("the output has stopped".into())));
        }
        let mut state = self.shared.lock();
        if state.jobs.len() < MAX_QUEUED {
            state.jobs.push_back(Job { shift, id, at: Instant::now() });
            self.shared.wake.notify_one();
        } else {
            drop(state);
            self.shared.report(id, Outcome::Stale);
        }
    }

    /// The oldest result not yet picked up.
    pub fn try_recv_result(&self) -> Option<ShiftResult> {
        self.shared.lock().results.pop_front()
    }

    /// Releases everything, then continues with the new settings.
    pub fn reconfigure(&self, config: OutputConfig) {
        self.shared.lock().config = Some(config);
        self.shared.wake.notify_one();
    }

    /// Checked every two seconds and after every failure.
    pub fn health(&self) -> Health {
        if self.thread.is_some() && !self.is_alive() {
            return Health::Error("the output has stopped".into());
        }
        self.shared.lock().health.clone()
    }

    /// Presses "up" or "down" after a delay, for assigning it in the game.
    ///
    /// Joystick backends do so even while the game is not active, since their
    /// input cannot end up anywhere else. The result carries [`TEST_ID`]. A
    /// later call replaces an earlier one that is still waiting.
    pub fn test_press(&self, up: bool, delay: Duration) {
        self.test_shift(Shift { up, target_gear: if up { 2 } else { 1 } }, delay);
    }

    /// Like [`test_press`](Self::test_press) for a certain gear, to assign the
    /// buttons of [`VJoyLayout::DirectGears`](super::VJoyLayout::DirectGears).
    pub fn test_shift(&self, shift: Shift, delay: Duration) {
        self.shared.lock().test = Some(Test { shift, due: Instant::now() + delay });
        self.shared.wake.notify_one();
    }

    fn is_alive(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for OutputWorker {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_one();
        if let Some(thread) = self.thread.take() {
            // It has panicked if this fails, and has let go of the keys then.
            let _ = thread.join();
        }
    }
}

/// Lets go of the keys however the thread ends, a panic included.
struct Backend(Box<dyn ShiftOutput>);

impl Drop for Backend {
    fn drop(&mut self) {
        self.0.release();
    }
}

enum Step {
    Stop,
    Reconfigure(OutputConfig),
    Test(Shift),
    Shift(Job),
}

struct Worker {
    shared: Arc<Shared>,
    config: OutputConfig,
    gate: GateFn,
    open: OpenFn,
    backend: Backend,
    /// Until when to hold the key, and whether to let go for sure.
    held: Option<(Instant, bool)>,
    /// No press before this.
    next_press: Instant,
    next_check: Instant,
}

impl Worker {
    fn new(shared: Arc<Shared>, config: OutputConfig, gate: GateFn, mut open: OpenFn) -> Self {
        let now = Instant::now();
        let backend = Backend(open(&config));
        Self { shared, config, gate, open, backend, held: None, next_press: now, next_check: now }
    }

    fn run(mut self) {
        loop {
            let now = Instant::now();
            if let Some((until, for_sure)) = self.held {
                if until <= now {
                    self.let_go(for_sure);
                    continue;
                }
            } else if self.next_check <= now {
                self.check_health();
            }
            match self.next_step() {
                None => {}
                Some(Step::Stop) => return,
                Some(Step::Reconfigure(config)) => self.reconfigure(config),
                Some(Step::Test(shift)) => {
                    self.press(Job { shift, id: TEST_ID, at: Instant::now() });
                }
                Some(Step::Shift(job)) => self.press(job),
            }
        }
    }

    /// Takes the next thing to do, or sleeps until there may be something.
    fn next_step(&self) -> Option<Step> {
        let mut state = self.shared.lock();
        if state.stop {
            return Some(Step::Stop);
        }
        if let Some(config) = state.config.take() {
            return Some(Step::Reconfigure(config));
        }
        let now = Instant::now();
        let mut wake = self.held.map_or(self.next_check, |(until, _)| until);
        if self.held.is_none() {
            let is_due = state.test.as_ref().is_some_and(|t| t.due <= now);
            let is_waiting = !state.jobs.is_empty();
            if self.next_press <= now {
                if is_due {
                    return state.test.take().map(|t| Step::Test(t.shift));
                }
                if is_waiting {
                    return state.jobs.pop_front().map(Step::Shift);
                }
            } else if is_due || is_waiting {
                wake = wake.min(self.next_press);
            }
            if let Some(test) = state.test.as_ref().filter(|_| !is_due) {
                wake = wake.min(test.due);
            }
        }
        let timeout = wake.saturating_duration_since(now);
        drop(self.shared.wake.wait_timeout(state, timeout));
        None
    }

    fn press(&mut self, Job { shift, id, at }: Job) {
        let is_test = id == TEST_ID;
        let is_joystick = self.backend.0.is_joystick();
        let gate = match (self.gate)() {
            _ if is_test && is_joystick => Gate::Open,
            // Windows filters keys by rights, but not joysticks.
            Gate::NeedsElevation if is_joystick => Gate::Open,
            gate => gate,
        };
        // Asked last, because the gate may have taken a while to answer.
        if at.elapsed() > STALE {
            return self.shared.report(id, Outcome::Stale);
        }
        if gate != Gate::Open {
            return self.shared.report(id, Outcome::Blocked(gate));
        }
        match self.backend.0.press(shift) {
            Ok(()) => {
                self.held = Some((Instant::now() + self.config.hold(), is_test));
                self.shared.report(id, Outcome::Sent);
            }
            Err(error) => {
                // It may have failed halfway.
                self.next_check = Instant::now();
                self.shared.lock().health = match &error {
                    OutputError::NotReady(health) => health.clone(),
                    other => Health::Error(other.to_string()),
                };
                self.release();
                self.shared.report(id, Outcome::Failed(error));
            }
        }
    }

    fn let_go(&mut self, for_sure: bool) {
        self.held = None;
        if for_sure || !self.backend.0.latches() {
            self.release();
        }
        self.next_press = Instant::now() + GAP;
    }

    /// If this does not work, the key counts as held and comes up again soon.
    fn release(&mut self) {
        self.backend.0.release();
        if self.backend.0.is_stuck() {
            self.held = Some((Instant::now() + RETRY, true));
            self.next_check = Instant::now();
            let problem = Health::Error("Windows does not let us release the key".into());
            self.shared.lock().health = problem;
        }
    }

    fn check_health(&mut self) {
        let health = self.backend.0.health();
        let pause = if health == Health::Starting { HEALTH_CHECK / 10 } else { HEALTH_CHECK };
        self.shared.lock().health = health;
        self.next_check = Instant::now() + pause;
    }

    fn reconfigure(&mut self, config: OutputConfig) {
        if self.held.is_some() {
            self.let_go(true);
        }
        if self.config.needs_reopening(&config) {
            // The old one has to give up the device before the new one opens it.
            // It also takes care of a key that does not come up.
            self.held = None;
            self.backend = Backend(Box::new(super::Null));
            self.shared.lock().health = Health::Starting;
            self.backend = Backend((self.open)(&config));
            self.next_check = Instant::now();
        }
        self.config = config;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: Shift = Shift { up: true, target_gear: 3 };
    const DOWN: Shift = Shift { up: false, target_gear: 2 };
    /// Generous, for busy build machines.
    const SLACK: Duration = Duration::from_millis(400);

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Event {
        Open,
        Press(Shift),
        Release,
    }

    type Log = Arc<Mutex<Vec<(Event, Instant)>>>;

    #[derive(Clone, Default)]
    struct Mock {
        log: Log,
        joystick: bool,
        latches: bool,
        fails: bool,
        panics: bool,
        /// Presses, then reports a failure.
        fails_halfway: bool,
        /// How many releases to ignore.
        sticks: u32,
        pressed: bool,
    }

    impl Mock {
        fn push(&self, event: Event) {
            self.log.lock().unwrap().push((event, Instant::now()));
        }
    }

    impl ShiftOutput for Mock {
        fn health(&mut self) -> Health {
            if self.fails { Health::DriverMissing } else { Health::Ready }
        }
        fn press(&mut self, shift: Shift) -> Result<(), OutputError> {
            if self.fails {
                return Err(OutputError::NotReady(Health::DriverMissing));
            }
            self.push(Event::Press(shift));
            self.pressed = true;
            assert!(!self.panics, "deliberate");
            if self.fails_halfway {
                return Err(OutputError::System("halfway".into()));
            }
            Ok(())
        }
        fn release(&mut self) {
            if self.pressed && self.sticks > 0 {
                self.sticks -= 1;
                return;
            }
            if std::mem::take(&mut self.pressed) {
                self.push(Event::Release);
            }
        }
        fn is_stuck(&self) -> bool {
            self.pressed
        }
        fn is_joystick(&self) -> bool {
            self.joystick
        }
        fn latches(&self) -> bool {
            self.latches
        }
    }

    fn spawn(mock: Mock, hold_ms: u16, gate: Gate) -> (OutputWorker, Log) {
        let log = mock.log.clone();
        let open = move |_: &OutputConfig| -> Box<dyn ShiftOutput> {
            mock.push(Event::Open);
            Box::new(mock.clone())
        };
        let config = OutputConfig { hold_ms, ..Default::default() };
        (OutputWorker::spawn_with(config, Box::new(move || gate), Box::new(open)), log)
    }

    fn wait_result(worker: &OutputWorker) -> ShiftResult {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(result) = worker.try_recv_result() {
                return result;
            }
            assert!(Instant::now() < deadline, "no result");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait_for(log: &Log, count: usize) -> Vec<(Event, Instant)> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let events = log.lock().unwrap().clone();
            if events.len() >= count {
                return events;
            }
            assert!(Instant::now() < deadline, "only {events:?}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn kinds(events: &[(Event, Instant)]) -> Vec<Event> {
        events.iter().map(|e| e.0).collect()
    }

    #[test]
    fn holds_and_keeps_a_gap() {
        let (worker, log) = spawn(Mock::default(), 50, Gate::Open);
        let start = Instant::now();
        worker.request(UP, 1);
        worker.request(DOWN, 2);
        assert!(start.elapsed() < Duration::from_millis(40), "request must not block");
        let events = wait_for(&log, 5);
        let expected =
            [Event::Open, Event::Press(UP), Event::Release, Event::Press(DOWN), Event::Release];
        assert_eq!(kinds(&events), expected);
        for (from, to, least) in [(1, 2, 50), (2, 3, 60), (3, 4, 50)] {
            let took = events[to].1 - events[from].1;
            let least = Duration::from_millis(least);
            assert!(took >= least && took < least + SLACK, "{from} to {to}: {took:?}");
        }
        for id in [1, 2] {
            let result = wait_result(&worker);
            assert_eq!((result.id, result.outcome), (id, Outcome::Sent));
        }
        assert_eq!(worker.health(), Health::Ready);
    }

    /// Puts a request into the queue that has been waiting for a while.
    fn request_from_the_past(worker: &OutputWorker, id: u64, age: Duration) {
        let at = Instant::now().checked_sub(age).unwrap();
        worker.shared.lock().jobs.push_back(Job { shift: UP, id, at });
        worker.shared.wake.notify_one();
    }

    #[test]
    fn drops_what_has_waited_too_long() {
        let (worker, log) = spawn(Mock::default(), 20, Gate::Open);
        request_from_the_past(&worker, 1, STALE + Duration::from_millis(1));
        assert_eq!(wait_result(&worker).outcome, Outcome::Stale);
        worker.request(UP, 2);
        assert_eq!(wait_result(&worker).outcome, Outcome::Sent);
        drop(worker);
        assert_eq!(kinds(&wait_for(&log, 3)), [Event::Open, Event::Press(UP), Event::Release]);
    }

    #[test]
    fn a_full_queue_accepts_no_more() {
        let (worker, _) = spawn(Mock::default(), 200, Gate::Open);
        worker.request(UP, 100);
        assert_eq!(wait_result(&worker).outcome, Outcome::Sent);
        // Nothing gets worked off while the first one is held.
        for id in 0..=MAX_QUEUED as u64 {
            worker.request(UP, id);
        }
        let result = wait_result(&worker);
        assert_eq!((result.id, result.outcome), (MAX_QUEUED as u64, Outcome::Stale));
    }

    #[test]
    fn a_slow_gate_counts_as_waiting() {
        let mock = Mock::default();
        let log = mock.log.clone();
        let gate = || {
            thread::sleep(STALE + Duration::from_millis(10));
            Gate::Open
        };
        let open = move |_: &OutputConfig| -> Box<dyn ShiftOutput> { Box::new(mock.clone()) };
        let worker =
            OutputWorker::spawn_with(OutputConfig::default(), Box::new(gate), Box::new(open));
        worker.request(UP, 1);
        assert_eq!(wait_result(&worker).outcome, Outcome::Stale);
        drop(worker);
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn lets_go_after_a_press_that_failed_halfway() {
        let mock = Mock { fails_halfway: true, ..Default::default() };
        let (worker, log) = spawn(mock, 200, Gate::Open);
        worker.request(UP, 1);
        assert!(matches!(wait_result(&worker).outcome, Outcome::Failed(_)));
        // Without waiting for the end of the program.
        let events = wait_for(&log, 3);
        assert_eq!(kinds(&events), [Event::Open, Event::Press(UP), Event::Release]);
        drop(worker);
    }

    #[test]
    fn tries_again_until_a_stuck_key_is_up() {
        let (worker, log) = spawn(Mock { sticks: 2, ..Default::default() }, 20, Gate::Open);
        worker.request(UP, 1);
        assert_eq!(wait_result(&worker).outcome, Outcome::Sent);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(worker.health(), Health::Error(_)) {
            assert!(Instant::now() < deadline, "nobody mentions the stuck key");
            thread::sleep(Duration::from_millis(1));
        }
        let events = wait_for(&log, 3);
        assert_eq!(kinds(&events), [Event::Open, Event::Press(UP), Event::Release]);
        assert!(events[2].1 - events[1].1 >= RETRY * 2);
        while worker.health() != Health::Ready {
            assert!(Instant::now() < deadline, "still reported");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn respects_the_gate() {
        let (worker, log) = spawn(Mock::default(), 20, Gate::NotForeground);
        worker.request(UP, 5);
        assert_eq!(wait_result(&worker).outcome, Outcome::Blocked(Gate::NotForeground));
        // A key press for testing must not end up in a chat window either.
        worker.test_press(true, Duration::ZERO);
        let result = wait_result(&worker);
        assert_eq!(result.id, TEST_ID);
        assert_eq!(result.outcome, Outcome::Blocked(Gate::NotForeground));
        drop(worker);
        assert_eq!(kinds(&log.lock().unwrap()), [Event::Open]);
    }

    #[test]
    fn a_joystick_can_be_tested_outside_the_game() {
        let mock = Mock { joystick: true, latches: true, ..Default::default() };
        let (worker, log) = spawn(mock, 20, Gate::NotForeground);
        let delay = Duration::from_millis(80);
        let start = Instant::now();
        worker.test_press(false, delay);
        assert_eq!(wait_result(&worker).outcome, Outcome::Sent);
        assert!(start.elapsed() >= delay);
        // A test ends with a release even if gears normally stay engaged.
        wait_for(&log, 3);
        worker.request(UP, 1);
        assert_eq!(wait_result(&worker).outcome, Outcome::Blocked(Gate::NotForeground));
    }

    #[test]
    fn rights_only_matter_for_keys() {
        for (joystick, expected) in
            [(true, Outcome::Sent), (false, Outcome::Blocked(Gate::NeedsElevation))]
        {
            let mock = Mock { joystick, ..Default::default() };
            let (worker, _) = spawn(mock, 20, Gate::NeedsElevation);
            worker.request(UP, 1);
            assert_eq!(wait_result(&worker).outcome, expected);
        }
    }

    #[test]
    fn a_latched_gear_stays_until_the_end() {
        let mock = Mock { latches: true, ..Default::default() };
        let (worker, log) = spawn(mock, 20, Gate::Open);
        worker.request(UP, 1);
        assert_eq!(wait_result(&worker).outcome, Outcome::Sent);
        thread::sleep(Duration::from_millis(80));
        assert_eq!(kinds(&log.lock().unwrap()), [Event::Open, Event::Press(UP)]);
        drop(worker);
        assert_eq!(kinds(&log.lock().unwrap()).last(), Some(&Event::Release));
    }

    #[test]
    fn releases_when_dropped_in_the_middle_of_a_press() {
        let (worker, log) = spawn(Mock::default(), 200, Gate::Open);
        worker.request(UP, 1);
        assert_eq!(wait_result(&worker).outcome, Outcome::Sent);
        let start = Instant::now();
        drop(worker);
        assert!(start.elapsed() < Duration::from_millis(150));
        assert_eq!(kinds(&log.lock().unwrap()), [Event::Open, Event::Press(UP), Event::Release]);
    }

    #[test]
    fn releases_when_reconfigured_in_the_middle_of_a_press() {
        let (worker, log) = spawn(Mock::default(), 200, Gate::Open);
        worker.request(UP, 1);
        assert_eq!(wait_result(&worker).outcome, Outcome::Sent);
        worker.reconfigure(OutputConfig { vjoy_device: 7, ..Default::default() });
        let events = wait_for(&log, 4);
        assert_eq!(kinds(&events), [Event::Open, Event::Press(UP), Event::Release, Event::Open]);
        assert!(events[2].1 - events[1].1 < Duration::from_millis(150));
        // Nobody wants to look at "starting" until the next regular check.
        let reopened = Instant::now();
        while worker.health() != Health::Ready {
            assert!(reopened.elapsed() < HEALTH_CHECK / 2, "{:?}", worker.health());
            thread::sleep(Duration::from_millis(1));
        }
        // A new hold time alone does not disturb the device.
        worker.reconfigure(OutputConfig { vjoy_device: 7, hold_ms: 20, ..Default::default() });
        worker.request(DOWN, 2);
        let events = wait_for(&log, 6);
        assert_eq!(kinds(&events[4..]), [Event::Press(DOWN), Event::Release]);
    }

    #[test]
    fn survives_a_crashing_backend() {
        let (worker, log) = spawn(Mock { panics: true, ..Default::default() }, 20, Gate::Open);
        worker.request(UP, 1);
        assert_eq!(kinds(&wait_for(&log, 3)).last(), Some(&Event::Release));
        let deadline = Instant::now() + Duration::from_secs(5);
        while worker.is_alive() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(matches!(worker.health(), Health::Error(_)));
        worker.request(UP, 2);
        assert!(matches!(wait_result(&worker).outcome, Outcome::Failed(_)));
    }

    #[test]
    fn reports_failures() {
        let (worker, _) = spawn(Mock { fails: true, ..Default::default() }, 20, Gate::Open);
        worker.request(UP, 1);
        assert!(matches!(wait_result(&worker).outcome, Outcome::Failed(_)));
        assert_eq!(worker.health(), Health::DriverMissing);
    }
}
