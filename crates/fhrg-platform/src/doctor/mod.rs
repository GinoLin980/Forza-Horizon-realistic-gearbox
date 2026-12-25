//! Finds out why no telemetry arrives or no gear is changed, and repairs what a
//! program can repair.
//!
//! [`diagnose`] is a function from observations to findings. All it looks at
//! besides is the time that has passed since the game was started. It returns
//! codes instead of sentences, so that the UI can translate them. [`observe`]
//! collects the observations that concern the system, the rest comes from
//! whoever runs the listener.
//!
//! The advice found on the web is mostly "add a loopback exemption". That helps
//! only if the game runs in an AppContainer, as the Store version of FH4 does.
//! Suggesting it to everybody else sends them looking in the wrong place, so
//! the running process decides.

mod firewall;
mod fix;
mod helper;
mod loopback;

pub use firewall::{FirewallState, firewall_state};
pub use fix::{Fix, FixError, RELAUNCH_FLAG, apply_fix, relaunch_as_admin};
pub use helper::{HELPER_FLAG, run_elevated_helper};
pub use loopback::{installed_families, loopback_status};

#[cfg(windows)]
pub(crate) use firewall::allow_telemetry;
pub(crate) use helper::{EXIT_BAD_ARGUMENTS, EXIT_FAILED, HelperCommand, start_helper};

use crate::game::{GameProcess, GameWatch, Title};
use crate::net;
use crate::net::{BindError, DEFAULT_PORT, PortProblem, ProcessInfo, Scope, validate_port};
use crate::output::Health;
use crate::reflect::ReflectCounters;
use crate::sys;
use std::time::{Duration, Instant};

/// What is known about the situation. Fields that nobody has looked into yet
/// keep their default, which never leads to a finding by itself.
#[derive(Clone, Debug)]
pub struct Observed {
    pub port: u16,
    pub scope: Scope,
    pub bind: Result<(), BindError>,
    /// How long we have been listening without interruption.
    pub listening_for: Duration,
    /// A port that is free, from [`free_port`](crate::net::free_port).
    pub suggested_port: Option<u16>,
    /// Others with a socket on our port.
    pub co_owners: Vec<ProcessInfo>,
    /// Valid telemetry packets so far. Those from before the running game was
    /// started, or from before we listened here, do not count: see
    /// `last_packet_age`.
    pub packets_seen: u64,
    pub last_packet_age: Option<Duration>,
    /// Length of the last packet that was no Horizon telemetry, if it came
    /// after the last valid one.
    pub wrong_size: Option<usize>,
    /// `IsRaceOn` of the last packet.
    pub race_on: Option<bool>,
    /// Result of [`self_test`](crate::net::self_test).
    pub self_test: Option<bool>,
    pub game: Option<GameProcess>,
    /// For the package of the running game, see [`loopback_status`].
    pub loopback_exempt: Option<bool>,
    /// When this program has added that exemption, if it was this time.
    pub exempted_at: Option<Instant>,
    pub firewall: Option<FirewallState>,
    pub vpn_adapters: Vec<String>,
    /// Set while the [`reflect`](crate::reflect) mode is running.
    pub reflect: Option<ReflectCounters>,
    /// State of the backend that presses the keys.
    pub output: Option<Health>,
    /// The backend sends keys rather than joystick buttons.
    pub output_is_keyboard: bool,
    /// This program runs as administrator.
    pub are_we_admin: bool,
    pub shift_fault: Option<ShiftFault>,
    /// From [`vjoy_info`](crate::output::vjoy_info), if vJoy is in use.
    pub vjoy_has_force_feedback: bool,
}

impl Default for Observed {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            scope: Scope::Any,
            bind: Ok(()),
            listening_for: Duration::ZERO,
            suggested_port: None,
            co_owners: Vec::new(),
            packets_seen: 0,
            last_packet_age: None,
            wrong_size: None,
            race_on: None,
            self_test: None,
            game: None,
            loopback_exempt: None,
            exempted_at: None,
            firewall: None,
            vpn_adapters: Vec::new(),
            reflect: None,
            output: None,
            output_is_keyboard: true,
            are_we_admin: false,
            shift_fault: None,
            vjoy_has_force_feedback: false,
        }
    }
}

impl Observed {
    fn game_age(&self) -> Option<Duration> {
        self.game.as_ref()?.started.map(|t| t.elapsed())
    }

    /// For how long somebody could have been driving without us noticing.
    fn silent_for(&self) -> Duration {
        let driving = self.game_age().map(|age| age.saturating_sub(LAUNCH));
        driving.map_or(self.listening_for, |d| d.min(self.listening_for))
    }

    /// Whether anything has arrived since both the game and we are there. It
    /// says nothing if FH5 got through earlier and FH4 is running now.
    fn has_heard(&self) -> bool {
        let waiting = self.game_age().map_or(self.listening_for, |a| a.min(self.listening_for));
        self.packets_seen > 0 && self.last_packet_age.is_some_and(|age| age <= waiting)
    }
}

/// What the gearbox logic says about the game's reaction to shifts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftFault {
    /// The gear does not change.
    NoResponse,
    /// It changes the other way.
    Swapped,
}

/// Ordered from good to bad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Ok,
    Info,
    Warning,
    Error,
}

/// Something worth telling the user, with a way out if there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub kind: FindingKind,
    pub fix: Option<Fix>,
}

/// Which program a packet of the wrong size comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForeignSender {
    /// Forza Motorsport, set to "Sled".
    MotorsportSled,
    /// Forza Motorsport, set to "Car Dash".
    MotorsportDash,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindingKind {
    // Listening
    PortUnusable(PortProblem),
    PortInUse {
        owner: Option<ProcessInfo>,
    },
    /// Windows keeps the port for Hyper-V, WSL or Docker (`excluded_range`), or
    /// another program does not share it.
    PortForbidden {
        excluded_range: bool,
        owner: Option<ProcessInfo>,
    },
    BindFailed(String),
    /// We are listening, but somebody else is too and may get the packets.
    PortShared {
        owners: Vec<ProcessInfo>,
    },
    /// Our own packet to ourselves did not arrive.
    SelfTestFailed,

    // The stream
    Receiving,
    /// Packets arrive, but nobody is driving.
    NotDriving,
    /// The running game has sent packets before. Normal in menus, when paused,
    /// or while the game is not the active window.
    StreamPaused,
    WrongFormat {
        size: usize,
        sender: ForeignSender,
    },
    /// Not on this PC, at least.
    GameNotRunning,
    /// Too early to worry. Asks the user to drive a few metres.
    WaitingForPackets,

    // Reasons for silence
    /// The game runs in a sandbox that must not talk to this PC.
    LoopbackBlocked {
        family: String,
    },
    /// The exemption is in place, but the game has been running since before.
    /// Only a guess if the severity is [`Severity::Info`].
    ExemptionNeedsRestart,
    /// A Store game that should not need an exemption, but nothing else has
    /// helped. Costs nothing to try, before [`TryReflect`](Self::TryReflect).
    TryExemption {
        family: String,
    },
    /// Settings to compare in the game: Data Out on, address, and port.
    CheckDataOut {
        port: u16,
    },
    VpnActive {
        adapters: Vec<String>,
    },
    /// Windows Firewall has rules against us. Matters for an Xbox, another PC
    /// and reflect mode, not for a game on this PC.
    FirewallBlocks,
    /// No rule lets other devices in. See [`net::local_ipv4`]
    /// for the address to enter there.
    OtherDeviceNeedsRule,
    /// We listen with [`Scope::LocalOnly`], which other devices and reflected
    /// packets cannot reach. No firewall rule changes that.
    ListeningLocallyOnly,
    /// Nothing else is left to try.
    TryReflect,
    /// Reflect mode is on and has not seen a single packet: the game does not
    /// send any, or not to [`REFLECT_IP`](crate::reflect::REFLECT_IP).
    ReflectSeesNothing,
    /// The game sends, but Windows does not take the packets back.
    ReflectInjectionFailed,
    /// Reflect mode returns packets that never arrive.
    ReflectedPacketsLost,

    // Shifting
    OutputNotReady(Health),
    /// Works, but the game sees two gamepads.
    PadVisible {
        /// Whether HidHide is there.
        installed: bool,
    },
    /// Windows discards our keys because the game has more rights.
    GameIsElevated,
    /// Not in manual mode, or key not bound.
    ShiftsIgnored,
    ShiftsSwapped,
    /// The game may send force feedback to vJoy instead of the wheel.
    VJoyHasForceFeedback,
}

/// Packets come at the frame rate. While loading there are gaps of over a second.
const LIVE: Duration = Duration::from_millis(1500);
/// From starting the game to the road. The title screen sends nothing.
const LAUNCH: Duration = Duration::from_secs(60);
/// Time for the user to get back into the game and drive.
const PATIENCE: Duration = Duration::from_secs(20);
/// When to bring up solutions that take effort.
const DESPAIR: Duration = Duration::from_secs(60);
/// Reflected packets that may be on their way, about a second's worth. The
/// counters and our own packets are not looked at in the same moment.
const ON_THE_WAY: u64 = 60;

/// Turns observations into findings, the most serious first.
pub fn diagnose(o: &Observed) -> Vec<Finding> {
    let mut findings = Findings::default();
    if findings.about_listening(o) {
        findings.about_the_stream(o);
    }
    findings.about_shifting(o);
    findings.0.sort_by_key(|f| std::cmp::Reverse(f.severity));
    findings.0
}

/// Collects what [`diagnose`] needs to know about the system. Takes up to a
/// second, so call it from a background thread.
pub fn observe(port: u16, watch: &GameWatch) -> Observed {
    let game = watch.game();
    Observed {
        port,
        suggested_port: net::free_port(port),
        co_owners: net::co_owners(port),
        loopback_exempt: game
            .as_ref()
            .and_then(|g| g.package_family.as_deref())
            .and_then(loopback_status),
        exempted_at: fix::exempted_at(),
        are_we_admin: sys::process::is_elevated(),
        game,
        firewall: firewall_state(port),
        vpn_adapters: net::vpn_adapters(),
        ..Observed::default()
    }
}

/// Only for packages the repair would accept.
fn allow_loopback(family: &str) -> Option<Fix> {
    let title = Title::from_package_family(family)?;
    Some(Fix::AllowLoopback { family: title.package_family().to_owned() })
}

#[derive(Default)]
struct Findings(Vec<Finding>);

impl Findings {
    fn add(&mut self, severity: Severity, kind: FindingKind, fix: Option<Fix>) {
        self.0.push(Finding { severity, kind, fix });
    }

    /// Returns whether we are listening.
    fn about_listening(&mut self, o: &Observed) -> bool {
        use FindingKind as K;
        let other_port = o.suggested_port.map(Fix::UsePort);
        if let Err(problem) = validate_port(o.port) {
            let fix = other_port.or(Some(Fix::UsePort(DEFAULT_PORT)));
            self.add(Severity::Error, K::PortUnusable(problem), fix);
            return false;
        }
        let Err(error) = &o.bind else { return true };
        let kind = match error.clone() {
            BindError::InUse { owner } => K::PortInUse { owner },
            BindError::Forbidden { excluded_range, owner } => {
                K::PortForbidden { excluded_range, owner }
            }
            BindError::Port(problem) => K::PortUnusable(problem),
            BindError::Other(text) => K::BindFailed(text),
        };
        self.add(Severity::Error, kind, other_port);
        false
    }

    fn about_the_stream(&mut self, o: &Observed) {
        use FindingKind as K;
        let other_port = o.suggested_port.map(Fix::UsePort);

        if o.packets_seen > 0 && o.last_packet_age.is_some_and(|age| age < LIVE) {
            if o.race_on == Some(false) {
                self.add(Severity::Info, K::NotDriving, None);
            } else {
                self.add(Severity::Ok, K::Receiving, None);
            }
            return;
        }
        if let Some(size) = o.wrong_size {
            let sender = match size {
                232 => ForeignSender::MotorsportSled,
                311 | 331 => ForeignSender::MotorsportDash,
                _ => ForeignSender::Unknown,
            };
            // A stranger on our port is best left alone by moving away.
            let fix = other_port.clone().filter(|_| sender == ForeignSender::Unknown);
            self.add(Severity::Warning, K::WrongFormat { size, sender }, fix);
        }
        let has_heard = o.has_heard();
        if has_heard && o.game.is_some() {
            self.add(Severity::Info, K::StreamPaused, None);
            return;
        }

        // First what is wrong on our side.
        if o.self_test == Some(false) {
            self.add(Severity::Error, K::SelfTestFailed, other_port.clone());
        }
        if !has_heard && !o.co_owners.is_empty() {
            let kind = K::PortShared { owners: o.co_owners.clone() };
            self.add(Severity::Warning, kind, other_port.clone());
        }
        if let Some(counters) = o.reflect {
            self.about_reflect(o, counters);
            return;
        }
        let Some(game) = &o.game else {
            self.add(Severity::Info, K::GameNotRunning, None);
            if !has_heard {
                self.about_other_devices(o);
            }
            return;
        };
        if game.is_sandboxed() {
            self.about_the_sandbox(o, game);
        } else {
            self.about_silence(o);
        }
        if o.silent_for() < DESPAIR {
            return;
        }
        if !game.is_sandboxed()
            && o.loopback_exempt != Some(true)
            && let Some(family) = &game.package_family
            && let Some(fix) = allow_loopback(family)
        {
            self.add(Severity::Info, K::TryExemption { family: family.clone() }, Some(fix));
        }
        // Even if the exemption is missing: on some PCs it cannot be added.
        self.add(Severity::Info, K::TryReflect, Some(Fix::StartReflect));
    }

    fn about_the_sandbox(&mut self, o: &Observed, game: &GameProcess) {
        use FindingKind as K;
        if o.loopback_exempt == Some(true) {
            let severity = match (game.started, o.exempted_at) {
                (Some(started), Some(exempted)) if started < exempted => Some(Severity::Warning),
                (Some(_), Some(_)) => None,
                // Added some other time, maybe while this game was running.
                _ => (o.silent_for() >= DESPAIR).then_some(Severity::Info),
            };
            if let Some(severity) = severity {
                self.add(severity, K::ExemptionNeedsRestart, Some(Fix::RestartGame));
            }
            self.about_silence(o);
            return;
        }
        // There is no point in waiting: this cannot work.
        let family = game
            .package_family
            .clone()
            .or_else(|| game.title.map(|t| t.package_family().to_owned()))
            .unwrap_or_default();
        let fix = allow_loopback(&family);
        self.add(Severity::Error, K::LoopbackBlocked { family }, fix);
    }

    /// The game runs, could reach us, and does not.
    fn about_silence(&mut self, o: &Observed) {
        use FindingKind as K;
        let check = K::CheckDataOut { port: o.port };
        if o.silent_for() < PATIENCE {
            self.add(Severity::Info, K::WaitingForPackets, None);
            self.add(Severity::Info, check, None);
            return;
        }
        // A new port on both sides rules out a mistyped one, and one that
        // something on the way does not let through.
        self.add(Severity::Warning, check, o.suggested_port.map(Fix::UsePort));
        if !o.vpn_adapters.is_empty() {
            let adapters = o.vpn_adapters.clone();
            self.add(Severity::Warning, K::VpnActive { adapters }, None);
        }
    }

    /// No game here, so it may run on an Xbox or on another PC.
    fn about_other_devices(&mut self, o: &Observed) {
        use FindingKind as K;
        if o.scope == Scope::LocalOnly {
            self.add(Severity::Info, K::ListeningLocallyOnly, Some(Fix::ListenOnAll));
            return;
        }
        let fix = Some(Fix::AddFirewallRule { port: o.port });
        match o.firewall {
            Some(FirewallState { blocked: true, .. }) => {
                self.add(Severity::Info, K::FirewallBlocks, fix);
            }
            Some(FirewallState { allowed: false, .. }) => {
                self.add(Severity::Info, K::OtherDeviceNeedsRule, fix);
            }
            _ => {}
        }
    }

    /// The counters are the best evidence there is of whether the game sends.
    fn about_reflect(&mut self, o: &Observed, counters: ReflectCounters) {
        use FindingKind as K;
        if o.scope == Scope::LocalOnly {
            self.add(Severity::Error, K::ListeningLocallyOnly, Some(Fix::ListenOnAll));
            return;
        }
        let ReflectCounters { diverted, reinjected } = counters;
        if diverted == 0 {
            if o.game.is_none() {
                self.add(Severity::Info, K::GameNotRunning, None);
            } else if o.silent_for() >= PATIENCE {
                self.add(Severity::Warning, K::ReflectSeesNothing, None);
            } else {
                self.add(Severity::Info, K::WaitingForPackets, None);
            }
        } else if reinjected == 0 && diverted > 1 {
            // They are handled one by one, so all but the last were refused.
            self.add(Severity::Error, K::ReflectInjectionFailed, None);
        } else if reinjected >= ON_THE_WAY {
            let fix = Some(Fix::AddFirewallRule { port: o.port });
            self.add(Severity::Error, K::ReflectedPacketsLost, fix);
        } else {
            self.add(Severity::Info, K::WaitingForPackets, None);
        }
    }

    fn about_shifting(&mut self, o: &Observed) {
        use FindingKind as K;
        match &o.output {
            None | Some(Health::Ready | Health::Starting) => {}
            &Some(Health::PadVisible { installed }) => {
                self.add(Severity::Warning, K::PadVisible { installed }, None);
            }
            Some(health) => self.add(Severity::Error, K::OutputNotReady(health.clone()), None),
        }
        if o.output_is_keyboard && o.game.as_ref().is_some_and(|g| g.elevated_above_us) {
            // No use if we are administrator already.
            let fix = (!o.are_we_admin).then_some(Fix::RunAsAdmin);
            self.add(Severity::Error, K::GameIsElevated, fix);
        }
        match o.shift_fault {
            Some(ShiftFault::NoResponse) => {
                self.add(Severity::Warning, K::ShiftsIgnored, None);
            }
            Some(ShiftFault::Swapped) => {
                self.add(Severity::Error, K::ShiftsSwapped, Some(Fix::SwapShiftKeys));
            }
            None => {}
        }
        if o.vjoy_has_force_feedback && !o.output_is_keyboard {
            self.add(Severity::Warning, K::VJoyHasForceFeedback, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use FindingKind as K;

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn game(title: Title, app_container: Option<bool>, store: bool) -> GameProcess {
        GameProcess {
            pid: 1,
            exe: "game.exe".into(),
            title: Some(title),
            package_family: store.then(|| title.package_family().into()),
            app_container,
            elevated_above_us: false,
            started: None,
        }
    }

    fn ago(seconds: u64) -> Option<Instant> {
        Instant::now().checked_sub(secs(seconds))
    }

    fn silent(game: GameProcess, seconds: u64) -> Observed {
        Observed {
            game: Some(game),
            listening_for: secs(seconds),
            suggested_port: Some(8001),
            self_test: Some(true),
            ..Default::default()
        }
    }

    fn kinds(o: &Observed) -> Vec<K> {
        diagnose(o).into_iter().map(|f| f.kind).collect()
    }

    fn fix_for(o: &Observed, kind: &K) -> Option<Fix> {
        diagnose(o).into_iter().find(|f| f.kind == *kind).and_then(|f| f.fix)
    }

    #[test]
    fn a_bad_port_is_all_that_matters() {
        let mut o = Observed { port: 5300, ..Default::default() };
        o.game = Some(game(Title::Fh4, Some(true), true));
        let findings = diagnose(&o);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, K::PortUnusable(PortProblem::Reserved));
        assert_eq!(findings[0].fix, Some(Fix::UsePort(DEFAULT_PORT)));
    }

    #[test]
    fn names_the_owner_of_a_taken_port() {
        let simhub = ProcessInfo { pid: 42, name: "SimHubWPF.exe".into() };
        let o = Observed {
            bind: Err(BindError::InUse { owner: Some(simhub.clone()) }),
            suggested_port: Some(8001),
            ..Default::default()
        };
        let kind = K::PortInUse { owner: Some(simhub) };
        assert_eq!(kinds(&o), std::slice::from_ref(&kind));
        assert_eq!(fix_for(&o, &kind), Some(Fix::UsePort(8001)));

        let o = Observed {
            bind: Err(BindError::Forbidden { excluded_range: true, owner: None }),
            ..Default::default()
        };
        assert_eq!(kinds(&o), [K::PortForbidden { excluded_range: true, owner: None }]);
    }

    #[test]
    fn a_running_stream_needs_no_advice() {
        let mut o = silent(game(Title::Fh4, Some(true), true), 100);
        o.loopback_exempt = Some(false);
        o.packets_seen = 500;
        o.last_packet_age = Some(Duration::from_millis(10));
        o.race_on = Some(true);
        assert_eq!(kinds(&o), [K::Receiving]);
        assert_eq!(diagnose(&o)[0].severity, Severity::Ok);
        o.race_on = Some(false);
        assert_eq!(kinds(&o), [K::NotDriving]);
        // A pause is never an error, however long it lasts.
        o.last_packet_age = Some(secs(3600));
        o.listening_for = secs(4000);
        o.game.as_mut().unwrap().started = ago(3900);
        assert_eq!(kinds(&o), [K::StreamPaused]);
        assert_eq!(diagnose(&o)[0].severity, Severity::Info);
    }

    #[test]
    fn packets_of_another_game_prove_nothing() {
        // FH5 has worked, then the user has started the Store version of FH4.
        let mut o = silent(game(Title::Fh4, Some(true), true), 3600);
        o.loopback_exempt = Some(false);
        o.packets_seen = 50_000;
        o.last_packet_age = Some(secs(300));
        o.game.as_mut().unwrap().started = ago(100);
        let family = Title::Fh4.package_family().to_owned();
        assert_eq!(kinds(&o), [K::LoopbackBlocked { family }]);
    }

    #[test]
    fn packets_on_another_port_prove_nothing() {
        let mut o = silent(game(Title::Fh6, Some(false), false), 25);
        o.packets_seen = 500;
        o.last_packet_age = Some(secs(40));
        o.self_test = Some(false);
        assert!(kinds(&o).contains(&K::SelfTestFailed));
        assert!(!kinds(&o).contains(&K::StreamPaused));
    }

    #[test]
    fn notices_that_the_game_was_closed() {
        let o = Observed {
            listening_for: secs(3600),
            packets_seen: 500,
            last_packet_age: Some(secs(5)),
            // It worked without one, so there is no need to ask for a rule.
            firewall: Some(FirewallState::default()),
            ..Default::default()
        };
        assert_eq!(kinds(&o), [K::GameNotRunning]);
    }

    #[test]
    fn waits_for_a_game_that_has_just_been_started() {
        let mut o = silent(game(Title::Fh6, Some(false), false), 600);
        let waiting = [K::WaitingForPackets, K::CheckDataOut { port: 8000 }];
        for age in [2, 50] {
            o.game.as_mut().unwrap().started = ago(age);
            assert_eq!(kinds(&o), waiting, "{age}");
        }
        o.game.as_mut().unwrap().started = ago(100);
        assert_eq!(kinds(&o), waiting[1..]);
        o.game.as_mut().unwrap().started = ago(600);
        assert!(kinds(&o).contains(&K::TryReflect));
        // Neither can it have sent anything before we were there.
        o.listening_for = secs(5);
        assert_eq!(kinds(&o), waiting);
    }

    #[test]
    fn recognises_forza_motorsport() {
        for (size, sender) in [
            (232, ForeignSender::MotorsportSled),
            (311, ForeignSender::MotorsportDash),
            (331, ForeignSender::MotorsportDash),
            (57, ForeignSender::Unknown),
        ] {
            let mut o = silent(game(Title::Fh6, Some(false), false), 30);
            o.wrong_size = Some(size);
            assert!(kinds(&o).contains(&K::WrongFormat { size, sender }));
        }
    }

    #[test]
    fn a_sandboxed_game_gets_the_loopback_fix_at_once() {
        let mut o = silent(game(Title::Fh4, Some(true), true), 0);
        o.loopback_exempt = Some(false);
        let family = Title::Fh4.package_family().to_owned();
        let kind = K::LoopbackBlocked { family: family.clone() };
        assert_eq!(kinds(&o), std::slice::from_ref(&kind));
        assert_eq!(fix_for(&o, &kind), Some(Fix::AllowLoopback { family }));
        assert_eq!(diagnose(&o)[0].severity, Severity::Error);

        // Windows would not tell, but the Store version of FH4 is known.
        o.game = Some(game(Title::Fh4, None, true));
        assert_eq!(kinds(&o), std::slice::from_ref(&kind));
        o.loopback_exempt = None;
        assert_eq!(kinds(&o), [kind]);
    }

    #[test]
    fn full_trust_games_never_get_the_loopback_fix() {
        for (title, container, store) in [
            (Title::Fh5, Some(false), true),
            (Title::Fh6, Some(false), true),
            (Title::Fh6, None, true),
            (Title::Fh4, Some(false), false),
            (Title::Fh4, None, false),
        ] {
            for seconds in [0, 30, 600] {
                let mut o = silent(game(title, container, store), seconds);
                o.loopback_exempt = store.then_some(false);
                let blocked = |k: &K| matches!(k, K::LoopbackBlocked { .. });
                assert!(!kinds(&o).iter().any(blocked), "{title:?} {container:?} {store}");
                assert!(kinds(&o).contains(&K::CheckDataOut { port: 8000 }));
            }
        }
    }

    #[test]
    fn a_new_exemption_needs_one_restart() {
        let mut o = silent(game(Title::Fh4, Some(true), true), 600);
        o.loopback_exempt = Some(true);
        o.exempted_at = ago(30);
        o.game.as_mut().unwrap().started = ago(300);
        assert_eq!(kinds(&o)[0], K::ExemptionNeedsRestart);
        assert_eq!(diagnose(&o)[0].severity, Severity::Warning);
        assert_eq!(fix_for(&o, &K::ExemptionNeedsRestart), Some(Fix::RestartGame));

        // The user has done so, and must not be sent back again.
        o.game.as_mut().unwrap().started = ago(5);
        assert_eq!(kinds(&o), [K::WaitingForPackets, K::CheckDataOut { port: 8000 }]);
        o.exempted_at = ago(500);
        o.game.as_mut().unwrap().started = ago(400);
        assert!(!kinds(&o).contains(&K::ExemptionNeedsRestart));
        assert_eq!(fix_for(&o, &K::TryReflect), Some(Fix::StartReflect));
    }

    #[test]
    fn an_old_exemption_may_need_a_restart() {
        let mut o = silent(game(Title::Fh4, Some(true), true), 5);
        o.loopback_exempt = Some(true);
        assert_eq!(kinds(&o), [K::WaitingForPackets, K::CheckDataOut { port: 8000 }]);
        o.listening_for = secs(30);
        assert_eq!(kinds(&o), [K::CheckDataOut { port: 8000 }]);
        o.listening_for = secs(90);
        assert_eq!(
            kinds(&o),
            [K::CheckDataOut { port: 8000 }, K::ExemptionNeedsRestart, K::TryReflect]
        );
    }

    #[test]
    fn reflect_is_left_where_the_exemption_cannot_be_added() {
        let mut o = silent(game(Title::Fh4, Some(true), true), 600);
        o.loopback_exempt = Some(false);
        let family = Title::Fh4.package_family().to_owned();
        assert_eq!(kinds(&o), [K::LoopbackBlocked { family }, K::TryReflect]);
    }

    #[test]
    fn a_silent_store_game_gets_both_experiments() {
        let mut o = silent(game(Title::Fh6, Some(false), true), 600);
        let family = Title::Fh6.package_family().to_owned();
        let experiment = K::TryExemption { family: family.clone() };
        for exempt in [Some(false), None] {
            o.loopback_exempt = exempt;
            let check = K::CheckDataOut { port: 8000 };
            assert_eq!(kinds(&o), [check, experiment.clone(), K::TryReflect]);
            let fix = Fix::AllowLoopback { family: family.clone() };
            assert_eq!(fix_for(&o, &experiment), Some(fix));
        }
        o.loopback_exempt = Some(true);
        assert_eq!(kinds(&o), [K::CheckDataOut { port: 8000 }, K::TryReflect]);
        o.loopback_exempt = Some(false);
        o.listening_for = secs(30);
        assert_eq!(kinds(&o), [K::CheckDataOut { port: 8000 }]);
    }

    #[test]
    fn silence_becomes_a_warning_with_time() {
        let mut o = silent(game(Title::Fh6, Some(false), false), 5);
        o.vpn_adapters = vec!["WireGuard Tunnel".into()];
        assert!(diagnose(&o).iter().all(|f| f.severity == Severity::Info));
        o.listening_for = secs(25);
        let check = K::CheckDataOut { port: 8000 };
        assert_eq!(fix_for(&o, &check), Some(Fix::UsePort(8001)));
        assert_eq!(kinds(&o), [check, K::VpnActive { adapters: o.vpn_adapters.clone() }]);
    }

    #[test]
    fn faults_on_our_side_come_first() {
        let mut o = silent(game(Title::Fh6, Some(false), false), 25);
        o.self_test = Some(false);
        o.co_owners = vec![ProcessInfo { pid: 3, name: "other.exe".into() }];
        let kinds = kinds(&o);
        assert_eq!(kinds[0], K::SelfTestFailed);
        assert_eq!(kinds[1], K::PortShared { owners: o.co_owners.clone() });
    }

    #[test]
    fn without_a_game_it_may_be_an_xbox() {
        let state =
            |blocked, allowed| FirewallState { blocked, allowed, ..FirewallState::default() };
        let mut o = Observed { listening_for: secs(90), ..Default::default() };
        assert_eq!(kinds(&o), [K::GameNotRunning]);
        o.firewall = Some(state(true, true));
        assert_eq!(fix_for(&o, &K::FirewallBlocks), Some(Fix::AddFirewallRule { port: 8000 }));
        o.firewall = Some(state(false, false));
        assert!(kinds(&o).contains(&K::OtherDeviceNeedsRule));
        o.firewall = Some(state(false, true));
        assert_eq!(kinds(&o), [K::GameNotRunning]);
        // A game on this PC does not need any rule.
        let mut o = silent(game(Title::Fh6, Some(false), false), 90);
        o.firewall = Some(state(true, false));
        assert!(!kinds(&o).contains(&K::FirewallBlocks));
    }

    #[test]
    fn no_firewall_rule_helps_a_local_listener() {
        let mut o = Observed { scope: Scope::LocalOnly, ..Default::default() };
        o.firewall = Some(FirewallState { blocked: true, ..Default::default() });
        assert_eq!(kinds(&o), [K::GameNotRunning, K::ListeningLocallyOnly]);
        assert_eq!(fix_for(&o, &K::ListeningLocallyOnly), Some(Fix::ListenOnAll));
        o.reflect = Some(ReflectCounters { diverted: 900, reinjected: 900 });
        assert_eq!(kinds(&o), [K::ListeningLocallyOnly]);
        // A game on this PC does not mind.
        let mut o = silent(game(Title::Fh6, Some(false), false), 30);
        o.scope = Scope::LocalOnly;
        assert_eq!(kinds(&o), [K::CheckDataOut { port: 8000 }]);
    }

    #[test]
    fn reflect_counters_tell_the_sides_apart() {
        for (diverted, reinjected, seconds, expected) in [
            (0, 0, 5, K::WaitingForPackets),
            (0, 0, 30, K::ReflectSeesNothing),
            // Too early to call them lost.
            (1, 0, 30, K::WaitingForPackets),
            (1, 1, 0, K::WaitingForPackets),
            (59, 59, 30, K::WaitingForPackets),
            (90, 90, 0, K::ReflectedPacketsLost),
            (9, 0, 0, K::ReflectInjectionFailed),
            (500, 0, 30, K::ReflectInjectionFailed),
        ] {
            let mut o = silent(game(Title::Fh4, Some(true), true), seconds);
            o.reflect = Some(ReflectCounters { diverted, reinjected });
            assert_eq!(kinds(&o), [expected], "{diverted}/{reinjected} after {seconds} s");
        }
        let o = Observed {
            listening_for: secs(30),
            reflect: Some(ReflectCounters::default()),
            ..Default::default()
        };
        assert_eq!(kinds(&o), [K::GameNotRunning]);
    }

    #[test]
    fn shift_problems_are_reported_alongside() {
        let mut o = silent(game(Title::Fh6, Some(false), false), 0);
        o.packets_seen = 1;
        o.last_packet_age = Some(Duration::ZERO);
        o.output = Some(Health::Ready);
        assert_eq!(kinds(&o), [K::Receiving]);

        o.shift_fault = Some(ShiftFault::Swapped);
        assert_eq!(fix_for(&o, &K::ShiftsSwapped), Some(Fix::SwapShiftKeys));
        o.shift_fault = Some(ShiftFault::NoResponse);
        assert_eq!(kinds(&o), [K::ShiftsIgnored, K::Receiving]);
        o.shift_fault = None;

        o.game.as_mut().unwrap().elevated_above_us = true;
        assert_eq!(fix_for(&o, &K::GameIsElevated), Some(Fix::RunAsAdmin));
        o.are_we_admin = true;
        assert_eq!(fix_for(&o, &K::GameIsElevated), None);
        o.output_is_keyboard = false;
        o.vjoy_has_force_feedback = true;
        o.output = Some(Health::DriverMissing);
        assert_eq!(
            kinds(&o),
            [K::OutputNotReady(Health::DriverMissing), K::VJoyHasForceFeedback, K::Receiving]
        );
        o.vjoy_has_force_feedback = false;
        o.output = Some(Health::PadVisible { installed: true });
        assert_eq!(kinds(&o), [K::PadVisible { installed: true }, K::Receiving]);
    }
}
