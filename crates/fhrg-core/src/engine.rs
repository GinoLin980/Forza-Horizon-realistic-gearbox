use crate::signals::Signals;
use crate::traits::EngineKind;

const BINS: usize = 48;
/// rpm → rad/s
pub(crate) const RPM_TO_RADS: f32 = std::f32::consts::TAU / 60.0;

/// Full-load torque curve and rev limit, learned from the telemetry.
///
/// Bins that have not been visited at full throttle are filled with a typical
/// curve for the engine family, scaled to fit the bins that have.
#[derive(Clone, Debug)]
pub struct EngineMap {
    kind: EngineKind,
    idle: f32,
    max: f32,
    limit: f32,
    limit_known: bool,
    torque: [f32; BINS],
    weight: [f32; BINS],
    /// Learned / prior; Nm per unit of the prior curve.
    scale: f32,
    peak_power: f32,
    peak_power_rpm: f32,
    peak_torque: f32,
    limiter: LimiterWatch,
}

/// Where the limiter usually is, as a share of the dial, until it is found.
const LIMIT_GUESS: f32 = 0.88;

/// Collects torque cuts at open throttle.
#[derive(Clone, Copy, Debug, Default)]
struct LimiterWatch {
    /// Highest rpm since the last cut.
    peak: f32,
    /// The rpm that led to the most recent cuts, newest last.
    peaks: [f32; 3],
    seen: u8,
    was_cut: bool,
    /// Length of the current cut, seconds.
    cut: f32,
}

impl EngineMap {
    pub fn new(kind: EngineKind, idle: f32, max: f32) -> Self {
        let max = max.max(1000.0);
        let mut e = Self {
            kind,
            idle: idle.clamp(0.0, max * 0.5),
            max,
            // `EngineMaxRpm` is the end of the dial, not the limiter. Recorded
            // cars cut fuel anywhere from 84 % to 98 % of it.
            limit: max * if kind == EngineKind::Electric { 1.0 } else { LIMIT_GUESS },
            limit_known: false,
            torque: [0.0; BINS],
            weight: [0.0; BINS],
            scale: 0.0,
            peak_power: 0.0,
            peak_power_rpm: 0.0,
            peak_torque: 0.0,
            limiter: LimiterWatch::default(),
        };
        e.refresh();
        e
    }

    pub fn kind(&self) -> EngineKind {
        self.kind
    }

    pub fn set_kind(&mut self, kind: EngineKind) {
        if kind != self.kind {
            self.kind = kind;
            self.refresh();
        }
    }

    pub fn idle(&self) -> f32 {
        self.idle
    }

    pub fn max(&self) -> f32 {
        self.max
    }

    /// Highest rpm the engine can hold: measured once the limiter has been
    /// touched, a conservative guess before that.
    pub fn limit(&self) -> f32 {
        self.limit
    }

    pub fn limit_known(&self) -> bool {
        self.limit_known
    }

    /// Rpm at which an upshift may no longer wait.
    ///
    /// While the limiter is unknown this is the end of the dial: shifting early
    /// on a guess would keep the engine from ever revealing its real limit. The
    /// first full-throttle run touches the limiter once; from then on we know.
    pub fn upshift_ceiling(&self) -> f32 {
        if self.limit_known { self.limit - (0.012 * self.max).max(40.0) } else { self.max }
    }

    /// Rpm a downshift may land on without risking an over-rev.
    pub fn downshift_ceiling(&self) -> f32 {
        if self.limit_known { self.limit * 0.96 } else { self.limit.min(self.max * 0.9) * 0.94 }
    }

    /// Position between idle (0) and limiter (1).
    pub fn position(&self, rpm: f32) -> f32 {
        (rpm - self.idle) / (self.limit - self.idle).max(1.0)
    }

    pub fn rpm_at(&self, position: f32) -> f32 {
        self.idle + position * (self.limit - self.idle)
    }

    /// `true` once torque values are in Nm instead of relative units.
    pub fn is_calibrated(&self) -> bool {
        self.scale > 0.0
    }

    /// Share of the usable rev range measured at full throttle.
    pub fn coverage(&self) -> f32 {
        let top = self.bin(self.limit) as usize;
        let from = self.bin(self.rpm_at(0.15)) as usize;
        let seen = self.weight[from..=top].iter().filter(|w| **w > 0.0).count();
        seen as f32 / (top - from + 1) as f32
    }

    /// Full-throttle torque at `rpm`: Nm when calibrated, else relative.
    pub fn torque(&self, rpm: f32) -> f32 {
        if self.limit_known && rpm > self.limit * 1.005 {
            return 0.0;
        }
        let b = self.bin(rpm);
        let i = (b as usize).min(BINS - 2);
        let t = b - i as f32;
        self.value(i) * (1.0 - t) + self.value(i + 1) * t
    }

    /// Full-throttle power at `rpm`, in W when calibrated.
    pub fn power(&self, rpm: f32) -> f32 {
        self.torque(rpm) * rpm.max(0.0) * RPM_TO_RADS
    }

    pub fn peak_power(&self) -> f32 {
        self.peak_power
    }

    pub fn peak_power_rpm(&self) -> f32 {
        self.peak_power_rpm
    }

    pub fn peak_torque(&self) -> f32 {
        self.peak_torque
    }

    /// Measured points as (rpm, Nm), for the dyno chart.
    pub fn measured(&self) -> impl Iterator<Item = (f32, f32)> + '_ {
        (0..BINS).filter(|i| self.weight[*i] > 0.0).map(|i| (self.bin_rpm(i), self.torque[i]))
    }

    pub fn observe(&mut self, s: &Signals, settled: f32) {
        self.watch_limiter(s, settled);

        if settled < 0.3 || s.clutch > 0.05 || s.throttle < 0.4 || s.torque <= 0.0 {
            return;
        }
        if s.rpm < self.idle || s.rpm > self.limit {
            return;
        }
        let full = s.torque / s.throttle;
        if s.throttle < 0.95 {
            // Part throttle does not reveal the shape of the curve, but until
            // the first full-throttle run it still tells how strong the car is.
            if self.weight.iter().all(|w| *w == 0.0) {
                let scale = full / self.kind.prior(self.position(s.rpm)).max(0.1);
                self.scale = if self.scale == 0.0 {
                    scale
                } else {
                    self.scale + (scale - self.scale) * (s.dt / 1.5).min(1.0)
                };
                self.refresh();
            }
            return;
        }

        let i = (self.bin(s.rpm).round() as usize).min(BINS - 1);
        if self.weight[i] == 0.0 {
            self.torque[i] = full;
        } else {
            // Torque below the known curve is usually turbo lag, traction
            // control or damage. Believe increases quickly, decreases slowly.
            let tau = if full > self.torque[i] { 0.05 } else { 1.5 };
            self.torque[i] += (full - self.torque[i]) * (1.0 - (-s.dt / tau).exp());
        }
        self.weight[i] = (self.weight[i] + s.dt).min(5.0);
        self.refresh();
    }

    /// At the limiter the game cuts the fuel five to twelve times a second, each
    /// time at the same rpm. Traction control and damage cut torque as well, but
    /// at rpm that keep moving.
    fn watch_limiter(&mut self, s: &Signals, settled: f32) {
        if settled > 0.15 && s.torque > 0.0 && s.rpm > self.limit * 1.01 {
            // There is no limiter here after all, or not yet.
            self.limit_known = false;
            self.limit = s.rpm.max(self.max * LIMIT_GUESS).min(self.max);
            self.refresh();
        }

        let open = settled > 0.25
            && s.throttle > 0.4
            && s.clutch < 0.05
            && s.rpm > self.max * 0.6
            && s.rpm > self.limiter.peak * 0.9;
        let w = &mut self.limiter;
        if !open {
            *w = LimiterWatch { peak: s.rpm, ..LimiterWatch::default() };
            return;
        }
        let cut = s.torque < 0.25 * s.throttle * self.peak_torque.max(1.0);
        w.cut = if cut { w.cut + s.dt } else { 0.0 };
        if cut && !w.was_cut {
            w.peaks = [w.peaks[1], w.peaks[2], w.peak.max(s.rpm)];
            w.seen = w.seen.saturating_add(1);
            w.peak = s.rpm;
        }
        w.peak = w.peak.max(s.rpm);
        w.was_cut = cut;

        let (low, high) =
            w.peaks.iter().fold((f32::MAX, 0.0_f32), |(l, h), p| (l.min(*p), h.max(*p)));
        let bouncing = w.seen >= 3 && high < low * 1.008;
        // Some cars hold the revs instead of bouncing.
        let held = w.cut > 0.5 && s.rpm_rate.abs() < 0.05 * self.max;
        if bouncing || held {
            self.limit = if bouncing { high } else { s.rpm }.min(self.max);
            self.limit_known = true;
            *w = LimiterWatch { peak: s.rpm, ..LimiterWatch::default() };
            self.refresh();
        }
    }

    fn bin(&self, rpm: f32) -> f32 {
        ((rpm - self.idle) / (self.max - self.idle).max(1.0) * (BINS - 1) as f32)
            .clamp(0.0, (BINS - 1) as f32)
    }

    fn bin_rpm(&self, i: usize) -> f32 {
        self.idle + (self.max - self.idle) * i as f32 / (BINS - 1) as f32
    }

    fn value(&self, i: usize) -> f32 {
        if self.weight[i] > 0.0 {
            return self.torque[i];
        }
        let prior = |j: usize| self.kind.prior(self.position(self.bin_rpm(j)));
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        // Follow the nearest measured neighbours, so that the filled part joins
        // the measured part without a step.
        let ratio = |j: usize| self.torque[j] / prior(j).max(0.1);
        let below = (0..i).rev().find(|j| self.weight[*j] > 0.0);
        let above = (i + 1..BINS).find(|j| self.weight[*j] > 0.0);
        let k = match (below, above) {
            (Some(a), Some(b)) => {
                let t = (i - a) as f32 / (b - a) as f32;
                ratio(a) * (1.0 - t) + ratio(b) * t
            }
            (Some(a), None) => ratio(a),
            (None, Some(b)) => ratio(b),
            (None, None) => scale,
        };
        prior(i) * k
    }

    fn refresh(&mut self) {
        let (mut sum, mut n) = (0.0, 0.0);
        for i in 0..BINS {
            if self.weight[i] > 0.0 {
                sum += self.torque[i] / self.kind.prior(self.position(self.bin_rpm(i))).max(0.1);
                n += 1.0;
            }
        }
        if n > 0.0 {
            self.scale = sum / n;
        }
        self.peak_power = 0.0;
        self.peak_torque = 0.0;
        for i in 0..BINS {
            let rpm = self.bin_rpm(i).min(self.limit);
            let t = self.torque(rpm);
            self.peak_torque = self.peak_torque.max(t);
            let p = t * rpm * RPM_TO_RADS;
            if p > self.peak_power {
                self.peak_power = p;
                self.peak_power_rpm = rpm;
            }
        }
    }

    pub fn forget_curve(&mut self) {
        self.torque = [0.0; BINS];
        self.weight = [0.0; BINS];
        self.scale = 0.0;
        self.refresh();
    }

    pub(crate) fn export(&self) -> (Vec<(f32, f32)>, Option<f32>) {
        (self.measured().collect(), self.limit_known.then_some(self.limit))
    }

    pub(crate) fn import(&mut self, curve: &[(f32, f32)], limit: Option<f32>) {
        for (rpm, nm) in curve {
            if rpm.is_finite() && nm.is_finite() && *nm > 0.0 {
                let i = (self.bin(*rpm).round() as usize).min(BINS - 1);
                self.torque[i] = *nm;
                self.weight[i] = 0.5;
            }
        }
        if let Some(l) = limit.filter(|l| *l > self.max * 0.5 && *l <= self.max) {
            self.limit = l;
            self.limit_known = true;
        }
        self.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wot(rpm: f32, torque: f32) -> Signals {
        Signals {
            dt: 1.0 / 60.0,
            rpm,
            torque,
            throttle: 1.0,
            rpm_rate: 2000.0,
            ..Signals::default()
        }
    }

    #[test]
    fn learns_curve_and_keeps_shape_elsewhere() {
        let mut e = EngineMap::new(EngineKind::NaturallyAspirated, 800.0, 7500.0);
        assert!(!e.is_calibrated());
        for rpm in (3000..5000).step_by(20) {
            e.observe(&wot(rpm as f32, 400.0), 1.0);
        }
        assert!(e.is_calibrated());
        assert!((e.torque(4000.0) - 400.0).abs() < 5.0);
        assert!(e.torque(6500.0) > 250.0 && e.torque(6500.0) < 420.0);
        assert!(e.peak_power_rpm() > 5000.0);
    }

    #[test]
    fn turbo_lag_barely_lowers_the_curve() {
        let mut e = EngineMap::new(EngineKind::Turbo, 800.0, 7000.0);
        for _ in 0..30 {
            e.observe(&wot(3000.0, 500.0), 1.0);
        }
        for _ in 0..12 {
            e.observe(&wot(3000.0, 200.0), 1.0);
        }
        assert!(e.torque(3000.0) > 440.0);
    }

    #[test]
    fn finds_the_limiter() {
        let mut e = EngineMap::new(EngineKind::NaturallyAspirated, 800.0, 8000.0);
        for i in 0..60 {
            let mut s = wot(6800.0 - (i % 3) as f32 * 20.0, if i % 3 == 0 { 0.0 } else { 300.0 });
            s.rpm_rate = 0.0;
            e.observe(&s, 2.0);
        }
        assert!(e.limit_known());
        assert!((e.limit() - 6800.0).abs() < 50.0);
    }

    #[test]
    fn drag_limited_top_speed_is_not_a_limiter() {
        let mut e = EngineMap::new(EngineKind::NaturallyAspirated, 800.0, 8000.0);
        for _ in 0..300 {
            let mut s = wot(6000.0, 300.0);
            s.rpm_rate = 0.0;
            e.observe(&s, 2.0);
        }
        assert!(!e.limit_known());
    }
}
