use crate::config::{Config, DriveMode};
use crate::driver::DriverModel;
use crate::engine::EngineMap;
use crate::handshake::{Event, Fault, Handshake, PAUSE};
use crate::load::RoadLoad;
use crate::planner::{self, GearEstimate, Plan, Reason, ShiftMap, Situation};
use crate::profile::{CarKey, CarProfile};
use crate::ratios::{GearRatios, MAX_GEARS};
use crate::signals::{SignalFilter, Signals};
use crate::traits::{Behaviour, EngineKind, GearboxKind, resolve_gearbox};
use fhrg_telemetry::{Frame, GEAR_NEUTRAL, GEAR_REVERSE};
use std::collections::HashMap;

/// A shift the game should perform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Up,
    Down,
}

/// What the gearbox is doing, for display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// No telemetry, a menu, a loading screen or a rewind.
    #[default]
    Idle,
    Neutral,
    Reverse,
    Driving,
    /// A request is on its way to the game.
    Shifting,
    /// Manual mode: watching and learning only.
    Manual,
}

/// Snapshot of the controller's reasoning.
#[derive(Clone, Copy, Debug, Default)]
pub struct Status {
    pub phase: Phase,
    /// Last forward gear, 0 in reverse.
    pub gear: u8,
    /// Gear the planner is heading for.
    pub target: u8,
    /// Why the target was chosen, or why it is not being followed.
    pub reason: Reason,
    /// The most recent gear change this program made and why.
    pub last_shift: Option<LastShift>,
    pub signals: Signals,
    /// 0 = relaxed, 1 = attacking.
    pub sport: f32,
    /// Demanded share of peak power.
    pub demand: f32,
    pub estimates: [GearEstimate; MAX_GEARS],
    pub engine_kind: EngineKind,
    pub gearbox_kind: GearboxKind,
    /// Estimated mass in kg.
    pub mass: Option<f32>,
    /// Measured delay between request and gear change, seconds.
    pub latency: Option<f32>,
    pub fault: Option<Fault>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LastShift {
    pub from: u8,
    pub to: u8,
    pub reason: Reason,
    pub at: f64,
}

/// Telemetry gaps longer than this restart all filters.
const GAP: f64 = 0.5;
/// Longest time between two fuel cuts of the same visit to the limiter.
const BOUNCE: f32 = 0.4;
/// Seconds without wheelspin after which the road counts as grippy again.
const GRIPS: f32 = 2.0;

/// The shift program. Feed it every frame; it answers with at most one request.
pub struct Controller {
    cfg: Config,
    garage: HashMap<CarKey, CarProfile>,
    car: Option<CarKey>,

    filter: SignalFilter,
    ratios: GearRatios,
    engine: EngineMap,
    load: RoadLoad,
    driver: DriverModel,
    handshake: Handshake,
    behaviour: Behaviour,
    gearbox: GearboxKind,
    peak_boost: f32,

    now: Option<f64>,
    status: Status,
    sent_reason: Reason,

    shifted_up_at: f64,
    shifted_down_at: f64,
    /// Pedal when the last shift was made, to notice a change of mind.
    pedal_at_shift: f32,
    /// Per gear: grows when the upshift out of it had to be taken back soon
    /// after, on a hill or a winding road for instance, and fades again.
    regret: [f32; MAX_GEARS],
    hold_until: f64,
    hold_reason: Reason,
    manual_until: f64,
    descent: f32,
    descent_timer: f32,
    /// Consecutive failed upshifts per gear, to find the top gear.
    failed_up: (u8, u8),
    top_retry_at: f64,
    /// How often an upshift out of the presumed top gear has been refused.
    top_checks: u8,
    /// The top gear was concluded before any shift had ever worked, so it may
    /// just as well be a key that is not bound.
    top_doubtful: bool,
    /// Share of peak power the tyres can currently put down, 1 = all of it.
    traction: f32,
    /// Gear that ran out of revs last, and the road speed at that point.
    exhausted: (u8, f32),
    /// The driver has lifted since then.
    lifted: bool,
    /// Seconds since the driven wheels last spun.
    since_spin: f32,
    /// Seconds spent bouncing off the limiter.
    screaming: f32,
    /// Seconds since the revs last touched the limiter.
    since_limit: f32,
    /// How long the planner has wanted the same change.
    wanted: (u8, f32),
}

impl Default for Controller {
    fn default() -> Self {
        Self::new(Config::default())
    }
}

impl Controller {
    pub fn new(cfg: Config) -> Self {
        let cfg = cfg.sanitized();
        let engine = EngineMap::new(EngineKind::default(), 800.0, 7000.0);
        let gearbox = GearboxKind::default();
        Self {
            cfg,
            garage: HashMap::new(),
            car: None,
            filter: SignalFilter::default(),
            ratios: GearRatios::default(),
            behaviour: Behaviour::new(&cfg, gearbox, engine.kind()),
            engine,
            load: RoadLoad::default(),
            driver: DriverModel::default(),
            handshake: Handshake::default(),
            gearbox,
            peak_boost: 0.0,
            now: None,
            status: Status::default(),
            sent_reason: Reason::Steady,
            shifted_up_at: f64::NEG_INFINITY,
            shifted_down_at: f64::NEG_INFINITY,
            pedal_at_shift: 0.0,
            regret: [0.0; MAX_GEARS],
            hold_until: f64::NEG_INFINITY,
            hold_reason: Reason::Steady,
            manual_until: f64::NEG_INFINITY,
            descent: 0.0,
            descent_timer: 0.0,
            failed_up: (0, 0),
            top_retry_at: f64::NEG_INFINITY,
            top_doubtful: false,
            top_checks: 0,
            traction: 1.0,
            exhausted: (0, 0.0),
            lifted: false,
            since_spin: f32::INFINITY,
            screaming: 0.0,
            since_limit: f32::INFINITY,
            wanted: (0, 0.0),
        }
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    pub fn set_config(&mut self, cfg: Config) {
        self.cfg = cfg.sanitized();
        self.refresh_behaviour();
        self.manual_until = f64::NEG_INFINITY;
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn engine(&self) -> &EngineMap {
        &self.engine
    }

    pub fn ratios(&self) -> &GearRatios {
        &self.ratios
    }

    pub fn car(&self) -> Option<CarKey> {
        self.car
    }

    /// The shift points currently in force. Costs a few milliseconds, so ask
    /// for it when it is about to be shown, not on every frame.
    pub fn shift_map(&self, rows: usize) -> ShiftMap {
        planner::shift_map(
            &self.engine,
            &self.ratios,
            &self.behaviour,
            self.driver.sport(),
            self.radius(),
            rows,
        )
    }

    /// Hands over profiles learned in earlier sessions.
    pub fn import_profiles(&mut self, profiles: impl IntoIterator<Item = CarProfile>) {
        self.garage.extend(profiles.into_iter().map(|p| (p.key, p)));
    }

    /// The profile of the current car, if anything has been learned.
    pub fn current_profile(&self) -> Option<CarProfile> {
        let key = self.car?;
        let (ratios, top_gear, radius) = self.ratios.export();
        let top_gear = top_gear.filter(|_| !self.top_doubtful);
        let (curve, limiter) = self.engine.export();
        if ratios.is_empty() && curve.is_empty() {
            return None;
        }
        Some(CarProfile { key, ratios, top_gear, radius, curve, limiter })
    }

    /// Everything learned so far, for saving.
    pub fn profiles(&self) -> Vec<CarProfile> {
        let current = self.current_profile();
        let is_current = |p: &&CarProfile| current.as_ref().is_some_and(|c| c.key == p.key);
        let mut all: Vec<_> = self.garage.values().filter(|p| !is_current(p)).cloned().collect();
        all.extend(current);
        all.sort_by_key(|p| p.key);
        all
    }

    /// Forgets everything about the current car.
    pub fn relearn(&mut self) {
        if let Some(key) = self.car {
            self.garage.remove(&key);
            self.start_car(key, None);
        }
    }

    /// Processes one frame. `now` is a monotonic clock in seconds.
    ///
    /// The caller must perform the returned request, or call
    /// [`Controller::cancel`] if it could not.
    pub fn step(&mut self, f: &Frame, now: f64) -> Option<Request> {
        let gap = self.now.replace(now).map_or(f64::INFINITY, |t| now - t);
        // In menus the game sends zeroed frames whose gear byte reads
        // "reverse", so this check has to come first.
        if !f.is_race_on || f.engine_max_rpm <= 0.0 {
            self.doubt_top_gear();
            self.suspend();
            return None;
        }
        if gap > GAP {
            if gap > PAUSE {
                self.doubt_top_gear();
            }
            let mut handshake = self.handshake.clone();
            handshake.interrupted(gap);
            self.suspend();
            self.handshake = handshake;
        }
        let dt = if gap.is_finite() { gap.clamp(0.0, 0.1) as f32 } else { 0.0 };

        let key = CarKey::of(f);
        if self.car != Some(key) {
            if let Some(p) = self.current_profile() {
                self.garage.insert(p.key, p);
            }
            let profile = self.garage.get(&key).cloned();
            self.start_car(key, profile);
        }
        self.identify(f);

        let s = self.filter.update(f, dt);
        self.status.signals = s;
        let event = self.handshake.observe(f.gear, now);
        self.on_event(event, now, &s);

        let settled = self.handshake.settled(now);
        if !self.handshake.is_pending() && !s.airborne {
            self.ratios.observe(&s, settled);
            self.engine.observe(&s, settled);
            self.load.observe(&s, settled);
        }
        self.driver.update(&s, &self.behaviour);
        let fade = (-dt / 45.0).exp();
        self.regret.iter_mut().for_each(|r| *r *= fade);

        self.status.sport = self.driver.sport();
        self.status.demand = self.driver.demand(&self.behaviour);
        self.status.mass = self.load.mass();
        self.status.latency = self.handshake.measured_latency();
        self.status.fault = self.handshake.fault();

        match f.gear {
            GEAR_REVERSE => {
                self.status.phase = Phase::Reverse;
                self.status.gear = 0;
                self.idle_plan();
                None
            }
            GEAR_NEUTRAL => {
                if !self.handshake.is_pending() {
                    self.status.phase = Phase::Neutral;
                }
                None
            }
            gear => {
                self.status.gear = gear;
                if self.ratios.saw_gear(gear) {
                    self.top_checks = 0;
                }
                self.drive(&s, now)
            }
        }
    }

    /// The last request could not be delivered, for example because the game
    /// window was not in front. Forgets it without counting it as a failure.
    pub fn cancel(&mut self) {
        self.handshake.abandon();
        self.status.phase = Phase::Driving;
    }

    /// The keys were assigned anew: whatever was found out about them is void.
    pub fn keys_changed(&mut self) {
        self.doubt_top_gear();
        self.handshake = Handshake::default();
    }

    /// The player had the opportunity to assign the keys. If they never worked,
    /// neither did the search for the top gear: look again when it matters.
    fn doubt_top_gear(&mut self) {
        if self.top_doubtful || !self.handshake.has_worked() {
            self.top_retry_at = f64::NEG_INFINITY;
            self.top_checks = 0;
        }
    }

    fn drive(&mut self, s: &Signals, now: f64) -> Option<Request> {
        self.update_traction(s, now);
        let sit = self.situation(s);
        let mut plan = planner::plan(&sit, &self.engine, &self.ratios, &self.behaviour);
        // Judged by road speed there may be no need for another gear, but the
        // wheels are spinning and a longer gear is what tames them.
        if self.screaming > 0.25
            && plan.gear <= s.gear
            && s.gear < self.ratios.top().unwrap_or(MAX_GEARS as u8)
            && self.ratios.ratio(s.gear + 1).is_some_and(|k| k * sit.wheel_speed > 1.3 * s.idle_rpm)
        {
            plan.gear = s.gear + 1;
            plan.reason = Reason::Limiter;
        }
        self.status.estimates = plan.estimates;
        self.status.target = plan.gear;
        self.status.reason = plan.reason;

        if self.wanted.0 == plan.gear {
            self.wanted.1 += s.dt;
        } else {
            self.wanted = (plan.gear, 0.0);
        }

        if self.cfg.mode == DriveMode::Manual {
            self.status.phase = Phase::Manual;
            return None;
        }
        if self.handshake.is_pending() {
            self.status.phase = Phase::Shifting;
            self.status.reason = self.sent_reason;
            return None;
        }
        self.status.phase = Phase::Driving;

        // A single learned gear that is also the top one: an electric car.
        let up = plan.gear > s.gear;
        if plan.gear == s.gear {
            self.retry_top_gear(s, &sit, now);
            return None;
        }
        if let Some(hold) = self.veto(s, &plan, up, now) {
            self.status.reason = hold;
            return None;
        }
        if !self.handshake.is_ready(up, now) {
            return None;
        }
        // The last line of defence against landing in reverse.
        if !up && s.gear < 2 {
            return None;
        }

        self.handshake.sent(s.gear, up, now);
        self.sent_reason = plan.reason;
        self.status.phase = Phase::Shifting;
        Some(if up { Request::Up } else { Request::Down })
    }

    fn situation(&self, s: &Signals) -> Situation {
        // Spinning or locked wheels say nothing about where the revs will be
        // once they grip again; road speed does.
        let grip = s.drive_slip.abs() < 0.35 && s.brake < 0.3;
        let wheel_speed = if grip { s.wheel_speed } else { s.speed / self.radius() };
        let peak = self.engine.peak_power().max(1.0);
        let calibrated = self.engine.is_calibrated();
        let hold = if s.brake > 0.0 || !calibrated {
            0.0
        } else {
            // Until the car's weight is known: at constant speed, the power in
            // use is the power it takes.
            let steady = (s.accel.abs() < 0.3).then_some(s.power.max(0.0));
            (self.load.hold_power(s).or(steady).unwrap_or(0.0) / peak).min(1.0)
        };
        let lead = if s.rpm_rate > 0.0 { self.handshake.latency() + 0.02 } else { 0.0 };
        let per_wheel = self.ratios.ratio(s.gear).filter(|_| grip).unwrap_or(f32::INFINITY);
        Situation {
            gear: s.gear,
            wheel_speed,
            pedal: if s.brake > 0.1 { 0.0 } else { self.driver.pedal() },
            traction: self.traction,
            sport: self.driver.sport(),
            brake: s.brake,
            // With the throttle closed there is nothing to hold.
            hold: if s.throttle < 0.04 { 0.0 } else { hold },
            coasting: s.throttle < 0.04,
            descent: self.descent,
            regret: self.regret[usize::from(s.gear - 1).min(MAX_GEARS - 1)],
            growth: if s.speed > 5.0 { s.accel / s.speed } else { 0.0 },
            lead,
            wheel_accel: (s.rpm_rate / per_wheel).clamp(0.0, 400.0),
        }
    }

    /// Rolling radius of the driven wheels, a typical one until it is measured.
    pub fn radius(&self) -> f32 {
        let typical = if self.engine.kind() == EngineKind::HeavyDiesel { 0.5 } else { 0.33 };
        self.ratios.radius().unwrap_or(typical)
    }

    /// Power that only spins the wheels is not worth a lower gear.
    fn update_traction(&mut self, s: &Signals, now: f64) {
        let spinning = s.drive_slip > 1.0 && s.throttle > 0.3;
        // Every cut drops the revs by up to 12 % for up to a quarter of a second,
        // which still counts as time on the limiter once they are back.
        let since = self.since_limit + s.dt;
        let just_shifted = self.handshake.settled(now) < 0.2;
        if s.throttle < 0.3 || !self.engine.limit_known() || just_shifted || s.airborne {
            self.screaming = 0.0;
            self.since_limit = f32::INFINITY;
        } else if s.rpm > self.engine.upshift_ceiling() {
            self.screaming += if since < BOUNCE { since } else { s.dt };
            self.since_limit = 0.0;
        } else {
            self.since_limit = since;
            if since > BOUNCE {
                self.screaming = 0.0;
            }
        }
        // Spinning wheels use a gear up far below the speed it is good for. Once
        // the driver has lifted and the wheels grip, only the latter counts.
        self.since_spin = if spinning { 0.0 } else { self.since_spin + s.dt };
        self.lifted |= s.throttle < 0.3;
        if self.lifted
            && self.since_spin > GRIPS
            && let Some(k) = self.ratios.ratio(self.exhausted.0)
        {
            self.exhausted.1 = self.exhausted.1.max(self.engine.limit() / k * self.radius());
        }
        if spinning && self.engine.is_calibrated() {
            let rolling = (s.speed / (self.radius() * s.wheel_speed).max(0.1)).clamp(0.05, 1.0);
            let used = s.power.max(0.0) / self.engine.peak_power().max(1.0) * rolling;
            let share = (1.15 * used).clamp(0.05, 1.0);
            self.traction += (share - self.traction) * (1.0 - (-s.dt / 0.3).exp());
        } else {
            self.traction = (self.traction + s.dt * 0.35).min(1.0);
        }
    }

    /// Reasons not to follow the planner right now.
    fn veto(&mut self, s: &Signals, plan: &Plan, up: bool, now: f64) -> Option<Reason> {
        let b = self.behaviour;
        let sport = self.driver.sport();
        let current = plan.estimates[usize::from(s.gear - 1)];
        // The engine is at one of its two ends: nothing may delay the shift.
        let at_limit = up
            && self.engine.limit_known()
            && s.rpm >= self.engine.upshift_ceiling()
            && s.throttle > 0.05;
        let stalling = !up && s.rpm < self.engine.rpm_at(b.lug * 0.45);

        if s.airborne {
            self.hold(Reason::Airborne, now + 0.5);
            return Some(Reason::Airborne);
        }
        // Parked with the handbrake on: get ready to pull away.
        if s.handbrake > 0.1 && (up || s.speed > 1.0) {
            self.hold(Reason::Handbrake, now + 0.7);
            return Some(Reason::Handbrake);
        }

        // Cornering: a gear change upsets the balance.
        let corner_limit = 0.45 - 0.004 * s.speed.min(50.0);
        if self.cfg.hold_in_corners && s.lateral_g > corner_limit && s.speed > 6.0 {
            self.hold(Reason::Cornering, now + 0.4 + 0.5 * f64::from(sport));
        }

        if up {
            if at_limit {
                // Spinning wheels reach the limiter long before the car does.
                // Give them a moment to find grip before giving up the gear.
                let spinning = s.drive_slip > 1.0 && current.rpm < self.engine.rpm_at(0.7);
                return (spinning && self.screaming < 0.25).then_some(Reason::WheelSlip);
            }
            // Running away downhill: engine braking ends where the revs do.
            if s.throttle <= 0.05
                && s.clutch < 0.05
                && current.rpm.min(s.rpm) >= self.engine.upshift_ceiling().min(self.engine.limit())
                && self.wanted.1 > 0.3
            {
                return None;
            }
            if s.drive_slip > 1.0 {
                return Some(Reason::WheelSlip);
            }
            if s.brake > 0.03 {
                return Some(Reason::Braking);
            }
            // Lifting off after spirited driving, or right after the brakes:
            // the driver is about to need this gear again.
            let patience = 1.0 + 2.2 * sport;
            if s.throttle < 0.04 && (self.driver.coasting < patience || s.grade < -0.025) {
                return Some(Reason::Coasting);
            }
            // The foot is coming down: the plan still belongs to the lift before.
            if s.throttle > self.driver.pedal() + 0.05 {
                return Some(Reason::Settling);
            }
            if self.driver.since_brake < 0.6 + 1.2 * sport && s.throttle < 0.85 {
                return Some(Reason::Braking);
            }
        } else {
            // That gear was used up at this speed only moments ago.
            if plan.gear <= self.exhausted.0 && s.speed > 0.9 * self.exhausted.1 {
                return Some(Reason::Settling);
            }
            // A shorter gear only makes them spin more.
            if (s.drive_slip.abs() > 1.0 || self.traction < 0.8) && !stalling && s.speed > 1.0 {
                return Some(Reason::WheelSlip);
            }
            // Locked wheels under braking.
            if s.brake > 0.2 && s.wheel_speed * self.radius() < s.speed * 0.5 && s.speed > 5.0 {
                return Some(Reason::WheelSlip);
            }
        }

        if now < self.hold_until && !stalling {
            // Powering out of a corner in too high a gear is worse than the
            // disturbance of a downshift.
            let needed = self.hold_reason == Reason::Cornering
                && !up
                && (s.brake > 0.03 || (s.throttle > 0.8 && plan.gain > 0.25));
            if !needed {
                return Some(self.hold_reason);
            }
        }
        // Flooring the pedal afterwards is a new wish. After an upshift by hand
        // the foot is on its way back anyway, that does not count.
        let since_hand_up = now - self.shifted_up_at;
        if now < self.manual_until
            && self.shifted_up_at > self.shifted_down_at
            && since_hand_up < 1.0
        {
            self.pedal_at_shift = self.pedal_at_shift.max(s.throttle);
        }
        if !up && s.throttle > 0.9 && s.throttle - self.pedal_at_shift > 0.3 && plan.gain > 0.25 {
            self.manual_until = f64::NEG_INFINITY;
        }
        if now < self.manual_until && !at_limit && !stalling {
            return Some(Reason::ManualHold);
        }

        let since_up = (now - self.shifted_up_at) as f32;
        let since_down = (now - self.shifted_down_at) as f32;
        let last_was_up = self.shifted_up_at > self.shifted_down_at;
        let changed_mind = (s.throttle - self.pedal_at_shift).abs() > 0.3;
        let wait = match (last_was_up, up) {
            (true, true) => b.up_up,
            (false, true) => b.down_up,
            _ if s.brake > 0.03 => b.brake_down,
            // Carry on down to the gear a kickdown is heading for.
            (false, false) if plan.gain > 0.15 => 0.0,
            (false, false) => b.down_down,
            (true, false) if changed_mind => 0.25,
            (true, false) => b.up_down,
        };
        let since = since_up.min(since_down);
        if since < wait && !stalling {
            return Some(Reason::Settling);
        }
        // Debounce: one odd frame must not cause a shift.
        let debounce = if plan.gain > 0.2 { 0.03 } else { 0.1 };
        (self.wanted.1 < debounce && !stalling).then_some(Reason::Settling)
    }

    fn hold(&mut self, reason: Reason, until: f64) {
        if until > self.hold_until {
            self.hold_until = until;
            self.hold_reason = reason;
        }
    }

    /// The presumed top gear may have another one above it: a key press the
    /// game did not take looks just like the end of the gearbox. Try again
    /// whenever that gear would be wanted, ever more rarely.
    fn retry_top_gear(&mut self, s: &Signals, sit: &Situation, now: f64) {
        if self.ratios.top() != Some(s.gear)
            || s.gear >= MAX_GEARS as u8
            || now <= self.top_retry_at
            || s.throttle < 0.04
            || s.brake > 0.03
            || s.lateral_g > 0.3
        {
            return;
        }
        let mut open = self.ratios.clone();
        open.set_top(None);
        if planner::plan(sit, &self.engine, &open, &self.behaviour).gear > s.gear {
            self.failed_up = (s.gear, 1);
            self.ratios.set_top(None);
        }
    }

    fn on_event(&mut self, e: Option<Event>, now: f64, s: &Signals) {
        match e {
            Some(Event::Confirmed { from, to }) => {
                // Braking for a bend says nothing about a gear that is missing.
                if to > self.failed_up.0 {
                    self.failed_up = (0, 0);
                }
                if std::mem::take(&mut self.top_doubtful) {
                    self.ratios.set_top(None);
                }
                self.note_shift(from, to, now, s);
                self.status.last_shift =
                    Some(LastShift { from, to, reason: self.sent_reason, at: now });
            }
            Some(Event::ByDriver { from, to }) => {
                self.failed_up = (0, 0);
                if from >= 1 && to >= 1 {
                    self.manual_until = now + f64::from(self.cfg.manual_hold);
                }
                self.shifted_up_at = if to > from { now } else { self.shifted_up_at };
                self.shifted_down_at = if to < from { now } else { self.shifted_down_at };
                self.pedal_at_shift = s.throttle;
            }
            Some(Event::Missed { from, up: true }) => {
                self.failed_up =
                    if self.failed_up.0 == from { (from, self.failed_up.1 + 1) } else { (from, 1) };
                // A single-speed electric car can never prove that the keys work.
                let electric = self.engine.kind() == EngineKind::Electric;
                // A gear that has been driven before does not vanish: the key
                // presses are getting lost, unless the gearbox was swapped.
                let exists = self.ratios.is_known(from + 1);
                let proven = self.handshake.has_worked() || (electric && from == 1 && !exists);
                let needed = match (exists, proven) {
                    (true, _) => 6,
                    (_, true) => 2,
                    _ => 3,
                };
                if self.failed_up.1 >= needed {
                    self.ratios.set_top(Some(from));
                    self.top_doubtful |= !proven || exists;
                    // 8 s, 32 s, 2 min, 9 min, 34 min.
                    self.top_retry_at = now + 8.0 * f64::from(1u32 << (2 * self.top_checks.min(4)));
                    self.top_checks = self.top_checks.saturating_add(1);
                    if !self.top_doubtful {
                        self.handshake.forgive();
                    }
                    self.failed_up = (0, 0);
                }
            }
            _ => {}
        }
    }

    fn note_shift(&mut self, from: u8, to: u8, now: f64, s: &Signals) {
        if to > from {
            self.shifted_up_at = now;
            if self.sent_reason == Reason::Limiter {
                self.exhausted = (from, s.speed);
                self.lifted = false;
            }
        } else {
            // Back again already? Then the upshift was a mistake, unless the
            // car has simply slowed down for good.
            let after = (now - self.shifted_up_at) as f32;
            if after < 25.0 && s.brake < 0.03 && s.throttle > 0.04 {
                let r = &mut self.regret[usize::from(to.max(1) - 1).min(MAX_GEARS - 1)];
                *r = (*r + (1.6 - after / 25.0)).min(3.0);
            }
            self.shifted_down_at = now;
        }
        self.pedal_at_shift = s.throttle;
    }

    /// Rolling downhill with the throttle closed and gaining speed: ask for
    /// more engine braking, step by step.
    fn update_descent(&mut self, s: &Signals) {
        let running_away = self.cfg.engine_braking
            && s.throttle < 0.04
            && s.grade < -0.035
            && s.speed > 6.0
            && s.accel > if s.brake > 0.03 { -0.4 } else { 0.05 };
        if running_away {
            self.descent_timer += s.dt;
            if self.descent_timer > 1.0 {
                self.descent = (self.descent + 0.35).min(1.0);
                self.descent_timer = -1.0;
            }
        } else if s.throttle > 0.08 || s.grade > -0.01 {
            self.descent = (self.descent - s.dt * 0.5).max(0.0);
            self.descent_timer = 0.0;
        }
    }

    fn identify(&mut self, f: &Frame) {
        self.peak_boost = self.peak_boost.max(f.boost);
        let kind = EngineKind::detect(f, self.peak_boost);
        if kind != self.engine.kind() {
            self.engine.set_kind(kind);
            self.ratios.set_heavy(kind == EngineKind::HeavyDiesel);
        }
        let gearbox = resolve_gearbox(self.cfg.gearbox, f, self.engine.kind());
        if gearbox != self.gearbox {
            self.gearbox = gearbox;
        }
        self.refresh_behaviour();
        let s = self.status.signals;
        self.update_descent(&s);
        self.status.engine_kind = self.engine.kind();
        self.status.gearbox_kind = self.gearbox;
    }

    fn refresh_behaviour(&mut self) {
        self.behaviour = Behaviour::new(&self.cfg, self.gearbox, self.engine.kind());
    }

    fn start_car(&mut self, key: CarKey, profile: Option<CarProfile>) {
        self.car = Some(key);
        self.engine =
            EngineMap::new(EngineKind::default(), key.idle_rpm as f32, key.max_rpm as f32);
        self.ratios = GearRatios::new(false);
        self.load = RoadLoad::default();
        self.driver = DriverModel::default();
        self.peak_boost = 0.0;
        self.regret = [0.0; MAX_GEARS];
        self.top_retry_at = f64::NEG_INFINITY;
        self.top_doubtful = false;
        self.top_checks = 0;
        if let Some(p) = profile {
            // Known from before: one check when it matters, the next much later.
            self.top_checks = 2 * u8::from(p.top_gear.is_some());
            self.ratios.import(&p.ratios, p.top_gear, p.radius);
            self.engine.import(&p.curve, p.limiter);
        }
        self.suspend();
    }

    /// Drops everything tied to the present moment, keeps what was learned.
    fn suspend(&mut self) {
        self.filter.reset();
        self.driver.reset_inputs();
        self.handshake.abandon();
        self.hold_until = f64::NEG_INFINITY;
        self.manual_until = f64::NEG_INFINITY;
        self.shifted_up_at = f64::NEG_INFINITY;
        self.shifted_down_at = f64::NEG_INFINITY;
        self.descent = 0.0;
        self.descent_timer = 0.0;
        self.failed_up = (0, 0);
        self.traction = 1.0;
        self.exhausted = (0, 0.0);
        self.since_spin = f32::INFINITY;
        self.screaming = 0.0;
        self.since_limit = f32::INFINITY;
        self.wanted = (0, 0.0);
        self.status.phase = Phase::Idle;
        self.status.signals = Signals::default();
        self.idle_plan();
    }

    fn idle_plan(&mut self) {
        self.status.target = self.status.gear;
        self.status.reason = Reason::Steady;
        self.status.estimates = [GearEstimate::default(); MAX_GEARS];
    }
}
