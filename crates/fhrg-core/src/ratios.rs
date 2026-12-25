use crate::signals::{LowPass, Signals};

/// Highest forward gear the telemetry can express (11 is neutral).
pub const MAX_GEARS: usize = 10;

/// Clutch slip shows up as a drifting ratio; a locked driveline does not drift.
const STABLE_WINDOW: f32 = 0.20;
const STABLE_BAND: f32 = 0.012;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Entry {
    ratio: f32,
    /// Seconds of locked driveline observed, saturating.
    seen: f32,
}

/// Learns the overall ratio of each gear, in engine rpm per rad/s of the driven
/// wheels, by watching the driveline while it is locked.
///
/// Wheel rotation is used rather than road speed so that wheelspin does not
/// corrupt the measurement.
#[derive(Clone, Debug)]
pub struct GearRatios {
    entries: [Entry; MAX_GEARS],
    top: Option<u8>,
    /// Geometric step assumed between unknown neighbours (next / current).
    default_steps: [f32; MAX_GEARS],
    /// Rolling radius, m.
    radius: LowPass,
    window: Window,
    /// Seconds the measured ratio has contradicted the learned one.
    conflict: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Window {
    gear: u8,
    held: f32,
    min: f32,
    max: f32,
}

impl Default for GearRatios {
    fn default() -> Self {
        Self::new(false)
    }
}

impl GearRatios {
    pub fn new(heavy: bool) -> Self {
        let mut r = Self {
            entries: [Entry::default(); MAX_GEARS],
            top: None,
            default_steps: [0.8; MAX_GEARS],
            radius: LowPass::default(),
            window: Window::default(),
            conflict: 0.0,
        };
        r.set_heavy(heavy);
        r
    }

    /// Truck gearboxes are evenly and closely stepped, car gearboxes progressive.
    pub fn set_heavy(&mut self, heavy: bool) {
        self.default_steps = if heavy {
            [0.76; MAX_GEARS]
        } else {
            [0.62, 0.70, 0.76, 0.80, 0.83, 0.85, 0.86, 0.87, 0.88, 0.88]
        };
    }

    /// Feeds one frame. `settled` is the time since the last gear change.
    pub fn observe(&mut self, s: &Signals, settled: f32) {
        let gear = s.gear;
        if !(1..=MAX_GEARS as u8).contains(&gear) {
            self.window = Window::default();
            return;
        }
        if s.wheel_speed < 3.0 || s.clutch > 0.05 || s.handbrake > 0.05 || settled < 0.15 {
            self.window = Window::default();
            return;
        }
        // Near idle the game slips the clutch to keep the engine running.
        if s.rpm < s.idle_rpm * 1.12 {
            self.window = Window::default();
            return;
        }

        let ratio = s.rpm / s.wheel_speed;
        let w = &mut self.window;
        if w.gear != gear || w.held == 0.0 {
            *w = Window { gear, held: s.dt.max(1e-3), min: ratio, max: ratio };
            return;
        }
        w.min = w.min.min(ratio);
        w.max = w.max.max(ratio);
        w.held += s.dt;
        if w.max > w.min * (1.0 + STABLE_BAND) {
            *w = Window { gear, held: s.dt.max(1e-3), min: ratio, max: ratio };
            return;
        }
        if w.held < STABLE_WINDOW {
            return;
        }

        if s.drive_slip.abs() < 0.12 && s.lateral_g < 0.15 && s.speed > 5.0 {
            self.radius.update(s.speed / s.wheel_speed, s.dt, 3.0);
        }
        self.learn(gear, ratio, s.dt);
    }

    fn learn(&mut self, gear: u8, ratio: f32, dt: f32) {
        let i = usize::from(gear - 1);
        let e = self.entries[i];
        if e.seen > 0.5 && (ratio / e.ratio - 1.0).abs() > 0.03 {
            // The player retuned the car, or swapped the gearbox. A final drive
            // change scales every gear alike, so rescale the others with it
            // instead of forgetting them; if that turns out wrong they are
            // corrected one by one the same way.
            self.conflict += dt;
            if self.conflict > 0.6 {
                let k = ratio / e.ratio;
                for e in &mut self.entries {
                    e.ratio *= k;
                    e.seen = e.seen.min(0.5);
                }
                self.entries[i] = Entry { ratio, seen: 0.5 };
                self.conflict = 0.0;
            }
            return;
        }
        self.conflict = 0.0;
        let e = &mut self.entries[i];
        if e.seen == 0.0 {
            e.ratio = ratio;
        } else {
            let tau = 0.3 + e.seen.min(3.0) * 0.5;
            e.ratio += (ratio - e.ratio) * (1.0 - (-dt / tau).exp());
        }
        e.seen = (e.seen + dt).min(30.0);
    }

    /// The highest gear that exists, once an upshift out of it has failed.
    pub fn top(&self) -> Option<u8> {
        self.top
    }

    pub fn set_top(&mut self, top: Option<u8>) {
        self.top = top.filter(|t| (1..=MAX_GEARS as u8).contains(t));
        if let Some(t) = self.top {
            for e in &mut self.entries[usize::from(t)..] {
                *e = Entry::default();
            }
        }
    }

    /// Call when `gear` was actually engaged: it disproves a lower `top`.
    pub fn saw_gear(&mut self, gear: u8) -> bool {
        let wrong = self.top.is_some_and(|t| gear > t);
        if wrong {
            self.top = None;
        }
        wrong
    }

    pub fn is_known(&self, gear: u8) -> bool {
        gear >= 1 && self.entries.get(usize::from(gear) - 1).is_some_and(|e| e.seen > 0.0)
    }

    pub fn known_count(&self) -> usize {
        self.entries.iter().filter(|e| e.seen > 0.0).count()
    }

    /// Engine rpm per rad/s of the driven wheels. Interpolates or extrapolates
    /// gears that have not been driven yet; `None` until one gear is known.
    pub fn ratio(&self, gear: u8) -> Option<f32> {
        if gear == 0 || usize::from(gear) > MAX_GEARS || self.top.is_some_and(|t| gear > t) {
            return None;
        }
        let i = usize::from(gear - 1);
        if self.entries[i].seen > 0.0 {
            return Some(self.entries[i].ratio);
        }
        let below = (0..i).rev().find(|j| self.entries[*j].seen > 0.0);
        let above = (i + 1..MAX_GEARS).find(|j| self.entries[*j].seen > 0.0);
        let steps =
            |from: usize, to: usize| -> f32 { self.default_steps[from..to].iter().product() };
        match (below, above) {
            (Some(a), Some(b)) => {
                // Distribute the measured span like the default progression.
                let (ka, kb) = (self.entries[a].ratio, self.entries[b].ratio);
                let t = steps(a, i).ln() / steps(a, b).ln();
                Some(ka * (kb / ka).powf(t))
            }
            (Some(a), None) => Some(self.entries[a].ratio * steps(a, i)),
            (None, Some(b)) => Some(self.entries[b].ratio / steps(i, b)),
            (None, None) => None,
        }
    }

    /// Rolling radius in metres, once measured.
    pub fn radius(&self) -> Option<f32> {
        let r = self.radius.get();
        (r > 0.05).then_some(r)
    }

    pub(crate) fn export(&self) -> (Vec<Option<f32>>, Option<u8>, Option<f32>) {
        let n = self.entries.iter().rposition(|e| e.seen > 0.0).map_or(0, |i| i + 1);
        let ratios = self.entries[..n].iter().map(|e| (e.seen > 0.0).then_some(e.ratio)).collect();
        (ratios, self.top, self.radius())
    }

    pub(crate) fn import(&mut self, ratios: &[Option<f32>], top: Option<u8>, radius: Option<f32>) {
        for (e, r) in self.entries.iter_mut().zip(ratios) {
            // Imported values start with little weight, so a retuned car is
            // re-learned within moments.
            *e = match r {
                Some(r) if r.is_finite() && *r > 0.0 => Entry { ratio: *r, seen: 0.6 },
                _ => Entry::default(),
            };
        }
        self.radius.reset();
        if let Some(r) = radius.filter(|r| r.is_finite() && *r > 0.0) {
            self.radius.update(r, 0.0, 1.0);
        }
        self.set_top(top);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(r: &mut GearRatios, gear: u8, k: f32, secs: f32) {
        let n = (secs * 60.0) as usize;
        for i in 0..n {
            let wheel = 40.0 + i as f32 * 0.05;
            r.observe(
                &Signals {
                    dt: 1.0 / 60.0,
                    gear,
                    rpm: k * wheel,
                    idle_rpm: 800.0,
                    max_rpm: 7000.0,
                    speed: wheel * 0.33,
                    wheel_speed: wheel,
                    ..Signals::default()
                },
                1.0,
            );
        }
    }

    #[test]
    fn learns_and_extrapolates() {
        let mut r = GearRatios::default();
        assert_eq!(r.ratio(1), None);
        drive(&mut r, 3, 60.0, 0.5);
        assert!((r.ratio(3).unwrap() - 60.0).abs() < 0.1);
        assert!(r.ratio(2).unwrap() > 60.0 && r.ratio(4).unwrap() < 60.0);
        drive(&mut r, 5, 38.0, 0.5);
        let four = r.ratio(4).unwrap();
        assert!(four < 60.0 && four > 38.0);
        assert!((r.radius().unwrap() - 0.33).abs() < 0.01);
    }

    #[test]
    fn slipping_clutch_is_not_learned() {
        let mut r = GearRatios::default();
        for i in 0..60 {
            let wheel = 5.0 + i as f32 * 0.4;
            r.observe(
                &Signals {
                    dt: 1.0 / 60.0,
                    gear: 1,
                    rpm: 3000.0,
                    idle_rpm: 800.0,
                    wheel_speed: wheel,
                    speed: wheel * 0.33,
                    ..Signals::default()
                },
                1.0,
            );
        }
        assert_eq!(r.known_count(), 0);
    }

    #[test]
    fn follows_a_new_final_drive() {
        let mut r = GearRatios::default();
        drive(&mut r, 2, 90.0, 1.0);
        drive(&mut r, 3, 60.0, 1.0);
        drive(&mut r, 3, 72.0, 1.5);
        assert!((r.ratio(3).unwrap() - 72.0).abs() < 0.5);
        assert!((r.ratio(2).unwrap() - 108.0).abs() < 1.0);
    }

    #[test]
    fn top_gear_limits_the_table() {
        let mut r = GearRatios::default();
        drive(&mut r, 4, 40.0, 0.5);
        r.set_top(Some(4));
        assert_eq!(r.ratio(5), None);
        r.saw_gear(5);
        assert!(r.ratio(5).is_some());
    }
}
