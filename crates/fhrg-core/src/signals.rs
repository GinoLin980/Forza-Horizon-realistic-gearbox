use fhrg_telemetry::Frame;

/// First order low-pass that is independent of the packet rate.
///
/// The telemetry rate follows the game's frame rate, so every filter in this
/// crate is expressed as a time constant, never as a per-packet factor.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LowPass {
    value: Option<f32>,
}

impl LowPass {
    pub fn update(&mut self, input: f32, dt: f32, tau: f32) -> f32 {
        let v = match self.value {
            None => input,
            Some(v) => v + (input - v) * (1.0 - (-dt / tau.max(1e-4)).exp()),
        };
        self.value = Some(v);
        v
    }

    pub fn get(&self) -> f32 {
        self.value.unwrap_or(0.0)
    }

    pub fn reset(&mut self) {
        self.value = None;
    }
}

/// Telemetry reduced to what the shift logic needs, filtered where necessary.
#[derive(Clone, Copy, Debug, Default)]
pub struct Signals {
    /// Seconds since the previous frame.
    pub dt: f32,
    pub gear: u8,
    pub rpm: f32,
    /// rpm/s
    pub rpm_rate: f32,
    pub idle_rpm: f32,
    pub max_rpm: f32,
    /// m/s, never negative.
    pub speed: f32,
    /// m/s², differentiated from speed.
    pub accel: f32,
    /// Mean rotation of the driven wheels, rad/s.
    pub wheel_speed: f32,
    /// Nm
    pub torque: f32,
    /// W
    pub power: f32,
    pub throttle: f32,
    pub brake: f32,
    pub clutch: f32,
    pub handbrake: f32,
    /// Lateral acceleration in g, magnitude.
    pub lateral_g: f32,
    /// Road grade as sin(angle), positive uphill, smoothed.
    pub grade: f32,
    /// Largest slip ratio of the driven wheels; above 1 grip is lost.
    pub drive_slip: f32,
    /// No wheel carries load.
    pub airborne: bool,
    pub boost: f32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SignalFilter {
    last: Option<(f32, f32)>,
    rpm_rate: LowPass,
    accel: LowPass,
    lateral: LowPass,
    grade: LowPass,
    slip: LowPass,
    airborne_for: f32,
}

impl SignalFilter {
    pub fn update(&mut self, f: &Frame, dt: f32) -> Signals {
        let speed = f.speed.max(0.0);
        let (last_rpm, last_speed) = self.last.unwrap_or((f.engine_rpm, speed));
        self.last = Some((f.engine_rpm, speed));
        let (rpm_rate, accel) = if dt > 0.0 {
            ((f.engine_rpm - last_rpm) / dt, (speed - last_speed) / dt)
        } else {
            (0.0, 0.0)
        };

        // Free fall reads about -1 g because gravity is not part of the
        // reported acceleration; fully extended suspension is the second hint.
        // Crests unload the car for a frame or two, hence the short timer.
        let extended = f.suspension_travel.as_array().iter().all(|t| *t < 0.02);
        let falling = f.acceleration[1] < if self.airborne_for > 0.0 { -4.0 } else { -6.0 };
        let in_air = speed > 5.0 && (falling || (extended && f.acceleration[1] < -2.0));
        self.airborne_for = if in_air { self.airborne_for + dt } else { 0.0 };

        // `pitch` is the angle of the body, positive nose down.
        let grade = (-f.pitch).sin();

        Signals {
            dt,
            gear: f.gear,
            rpm: f.engine_rpm.max(0.0),
            rpm_rate: self.rpm_rate.update(rpm_rate, dt, 0.05),
            idle_rpm: f.engine_idle_rpm,
            max_rpm: f.engine_max_rpm,
            speed,
            accel: self.accel.update(accel.clamp(-40.0, 40.0), dt, 0.15),
            wheel_speed: f.wheel_speed.driven_mean(f.drivetrain).abs(),
            torque: f.torque,
            power: f.power,
            throttle: f.throttle,
            brake: f.brake,
            clutch: f.clutch,
            handbrake: f.handbrake,
            lateral_g: self.lateral.update(f.acceleration[0].abs() / 9.81, dt, 0.15),
            grade: self.grade.update(grade, dt, 0.6),
            drive_slip: self.slip.update(
                f.tire_slip_ratio.driven_max_abs(f.drivetrain),
                dt,
                0.04,
            ),
            airborne: self.airborne_for > 0.04,
            boost: f.boost,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_pass_does_not_depend_on_the_frame_rate() {
        let run = |hz: usize| {
            let mut f = LowPass::default();
            f.update(0.0, 0.0, 0.5);
            for _ in 0..hz {
                f.update(1.0, 1.0 / hz as f32, 0.5);
            }
            f.get()
        };
        assert!((run(30) - run(144)).abs() < 1e-3);
    }

    #[test]
    fn uphill_grade_is_positive() {
        let mut s = SignalFilter::default();
        let f = Frame { pitch: -0.1, ..Frame::default() };
        assert!(s.update(&f, 0.016).grade > 0.09);
    }
}
