use crate::fleet::Vehicle;
use crate::run::Shift;
use crate::vehicle::Body;
use fhrg_telemetry::GEAR_REVERSE;

/// Judgement of one run, taken from the game's side rather than from what the
/// controller believes.
#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub upshifts: u32,
    pub downshifts: u32,
    /// Shifts that were taken back although the driver had not done anything.
    pub hunting: u32,
    /// Times the car ended up in reverse.
    pub reversed: u32,
    /// Downshifts that pushed the engine past the limiter.
    pub over_revs: u32,
    /// Seconds spent bouncing off the limiter with a higher gear available.
    pub limiter_time: f32,
    /// Seconds of labouring: load on the engine far below its working range.
    pub lugging_time: f32,
    /// Gear changes while cornering hard, off the brakes.
    pub corner_shifts: u32,
    /// Gear changes with no wheel on the ground.
    pub airborne_shifts: u32,
    /// Requests the game swallowed.
    pub ignored: u32,
    pub distance: f32,
    pub top_speed: f32,
    pub stopped_in_gear: Option<u8>,
    touched: f32,
    limiter: f32,
    lug: f32,
    top: u8,
}

impl Metrics {
    pub fn new(v: &Vehicle) -> Self {
        // Electric motors cannot be lugged.
        let lug = if v.is_electric() { 0.0 } else { v.idle + 0.06 * (v.limiter - v.idle) };
        Self { limiter: v.limiter, lug, top: v.top(), ..Self::default() }
    }

    /// What no car may do in `scenario`, if it did.
    pub fn complaint(&self, scenario: &str) -> Option<&'static str> {
        // On snow the wheels spin at the limiter in any gear low enough to move.
        let on_limiter = if scenario == "ice" { 7.0 } else { 4.0 };
        if self.reversed > 0 {
            Some("reverse")
        } else if self.over_revs > 0 {
            Some("over the limiter")
        } else if self.hunting > 2 {
            Some("hunting")
        } else if self.limiter_time >= on_limiter {
            Some("stuck at the limiter")
        } else if self.lugging_time >= 1.5 {
            Some("lugging")
        } else {
            None
        }
    }

    pub fn observe(&mut self, b: &Body, dt: f32) {
        self.distance = self.distance.max(b.distance);
        self.top_speed = self.top_speed.max(b.speed);
        if b.gear() == GEAR_REVERSE || b.is_shifting() || b.env.airborne {
            return;
        }
        // The revs bounce; between two cuts the engine is still on the limiter.
        self.touched = if b.rpm() > self.limiter * 0.992 { 0.08 } else { self.touched - dt };
        if b.gear() < self.top && self.touched > 0.0 && b.env.throttle > 0.2 {
            self.limiter_time += dt;
        }
        // Pulling away in the launch gear is allowed to be slow.
        if b.gear() > 2 && b.rpm() < self.lug && b.env.throttle > 0.25 {
            self.lugging_time += dt;
        }
        if b.speed < 0.05 {
            self.stopped_in_gear = Some(b.gear());
        }
    }

    pub fn finish(&mut self, b: &Body, shifts: &[Shift]) {
        self.ignored = b.ignored;
        let own: Vec<_> = shifts.iter().filter(|s| !s.by_driver).collect();
        for s in &own {
            if s.to == GEAR_REVERSE {
                self.reversed += 1;
                continue;
            }
            if s.to > s.from {
                self.upshifts += 1;
            } else {
                self.downshifts += 1;
                if s.rpm_after > self.limiter * 1.005 {
                    self.over_revs += 1;
                }
            }
            self.airborne_shifts += u32::from(s.airborne);
            if s.lateral_g > 0.55 && s.brake == 0.0 && s.throttle < 0.7 {
                self.corner_shifts += 1;
            }
        }
        for w in own.windows(2) {
            let (a, b) = (w[0], w[1]);
            let opposite = (a.to > a.from) != (b.to > b.from);
            let apart = b.time - a.time;
            // Kicking down, using up the revs and shifting up again is what
            // overtaking looks like.
            let overtaking = a.to < a.from && a.throttle > 0.85 && apart > 1.5;
            if opposite && apart < 12.0 && b.pedal_travel < 0.25 && !overtaking {
                self.hunting += 1;
            }
        }
    }
}
