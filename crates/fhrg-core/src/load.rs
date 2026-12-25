use crate::signals::Signals;

const G: f32 = 9.81;
/// Share of engine power that reaches the road.
const EFFICIENCY: f32 = 0.9;

/// Estimates vehicle mass and road load by recursive least squares on
/// `F = m·(a + g·sin θ) + c0 + c2·v²`.
///
/// It answers one question: how much power is needed merely to hold the current
/// speed? An upshift into a gear that cannot deliver that much would have to be
/// taken back at once, which is how a naive gearbox starts hunting on hills.
#[derive(Clone, Debug)]
pub(crate) struct RoadLoad {
    theta: [f32; 3],
    p: [[f32; 3]; 3],
    /// Seconds of usable data.
    seen: f32,
    seen_low: f32,
    seen_high: f32,
}

impl Default for RoadLoad {
    fn default() -> Self {
        // Units: t, kN, kN per (100 m/s)². Keeps the matrix well conditioned.
        Self {
            theta: [1.5, 0.25, 4.0],
            p: [[4.0, 0.0, 0.0], [0.0, 0.05, 0.0], [0.0, 0.0, 10.0]],
            seen: 0.0,
            seen_low: 0.0,
            seen_high: 0.0,
        }
    }
}

impl RoadLoad {
    pub fn observe(&mut self, s: &Signals, settled: f32) {
        if settled < 0.4
            || s.speed < 6.0
            || s.brake > 0.0
            || s.clutch > 0.05
            || s.handbrake > 0.0
            || s.throttle < 0.15
            || s.drive_slip.abs() > 0.7
            || s.lateral_g > 0.3
            || s.airborne
        {
            return;
        }
        let v2 = (s.speed / 100.0).powi(2);
        let x = [s.accel + G * s.grade, 1.0, v2];
        let y = s.power * EFFICIENCY / s.speed / 1000.0;

        // Forget slowly, about two minutes of driving.
        let lambda = 1.0 - s.dt / 120.0;
        let px: [f32; 3] =
            std::array::from_fn(|i| (0..3).map(|j| self.p[i][j] * x[j]).sum::<f32>());
        let denom = lambda * 4.0 + (0..3).map(|i| x[i] * px[i]).sum::<f32>();
        let err = y - (0..3).map(|i| self.theta[i] * x[i]).sum::<f32>();
        for i in 0..3 {
            self.theta[i] += px[i] / denom * err;
        }
        for (row, a) in self.p.iter_mut().zip(px) {
            for (cell, b) in row.iter_mut().zip(px) {
                *cell = (*cell - a * b / denom) / lambda;
            }
        }
        // Without excitation the covariance would grow without bound.
        for i in 0..3 {
            if self.p[i][i] > 50.0 {
                let k = (50.0 / self.p[i][i]).sqrt();
                for j in 0..3 {
                    self.p[i][j] *= k;
                    self.p[j][i] *= k;
                }
            }
        }
        self.theta[1] = self.theta[1].clamp(0.0, 20.0);
        self.theta[2] = self.theta[2].clamp(0.0, 60.0);
        self.seen += s.dt;
        if x[0] < 0.6 {
            self.seen_low += s.dt;
        } else if x[0] > 1.1 {
            self.seen_high += s.dt;
        }
    }

    /// Mass in kg, once the car has both cruised and accelerated.
    pub fn mass(&self) -> Option<f32> {
        let m = self.theta[0] * 1000.0;
        (self.seen > 4.0
            && self.seen_low.min(self.seen_high) > 0.5
            && (300.0..60_000.0).contains(&m))
        .then_some(m)
    }

    /// Engine power needed to hold the present speed on the present grade.
    pub fn hold_power(&self, s: &Signals) -> Option<f32> {
        if self.mass().is_some() {
            let kn = self.theta[0] * G * s.grade
                + self.theta[1]
                + self.theta[2] * (s.speed / 100.0).powi(2);
            return Some((kn * 1000.0 * s.speed / EFFICIENCY).max(0.0));
        }
        // At constant speed, whatever the engine delivers now is the road load.
        (s.accel.abs() < 0.25 && s.throttle > 0.05 && s.brake == 0.0).then_some(s.power.max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_mass_and_road_load() {
        let (m, c0, c2) = (1800.0_f32, 220.0_f32, 0.45_f32);
        let mut l = RoadLoad::default();
        let mut s = Signals { dt: 1.0 / 60.0, throttle: 0.8, ..Signals::default() };
        for i in 0..6000 {
            let t = i as f32 / 60.0;
            s.speed = 30.0 + 15.0 * (t * 0.2).sin();
            s.accel = 2.0 + 2.0 * (t * 0.7).sin();
            s.grade = 0.05 * (t * 0.13).sin();
            let f = m * (s.accel + G * s.grade) + c0 + c2 * s.speed * s.speed;
            s.power = f * s.speed / EFFICIENCY;
            l.observe(&s, 1.0);
        }
        assert!((l.mass().unwrap() - m).abs() < 60.0, "{:?}", l.mass());
        s.speed = 30.0;
        s.grade = 0.0;
        let want = (c0 + c2 * 900.0) * 30.0 / EFFICIENCY;
        assert!((l.hold_power(&s).unwrap() - want).abs() < want * 0.15);
    }
}
