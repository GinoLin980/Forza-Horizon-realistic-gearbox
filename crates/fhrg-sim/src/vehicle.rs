//! Longitudinal vehicle dynamics and the game's side of a gear change.

use crate::fleet::Vehicle;
use fhrg_telemetry::{Drivetrain, Frame, GEAR_NEUTRAL, GEAR_REVERSE, Wheels};

const G: f32 = 9.81;
const RADS_TO_RPM: f32 = 60.0 / std::f32::consts::TAU;
/// Slip at which a tyre gives most of its grip.
const PEAK_SLIP: f32 = 0.09;
/// Integration step; the tyre model is stiff.
pub const STEP: f32 = 1.0 / 2000.0;

/// Conditions the car is exposed to at one instant.
#[derive(Clone, Copy, Debug)]
pub struct Environment {
    pub throttle: f32,
    pub brake: f32,
    pub handbrake: f32,
    /// sin of the slope, positive uphill.
    pub grade: f32,
    /// Multiplies tyre friction.
    pub grip: f32,
    pub lateral_g: f32,
    pub airborne: bool,
    /// Extra drag from soft ground, as a rolling resistance coefficient.
    pub soft_ground: f32,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            throttle: 0.0,
            brake: 0.0,
            handbrake: 0.0,
            grade: 0.0,
            grip: 1.0,
            lateral_g: 0.0,
            airborne: false,
            soft_ground: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Change {
    from: u8,
    to: u8,
    elapsed: f32,
}

/// The car as the game simulates it.
#[derive(Clone, Debug)]
pub struct Body {
    pub spec: Vehicle,
    pub speed: f32,
    pub accel: f32,
    /// Driven wheels, rad/s.
    pub wheel: f32,
    /// rad/s
    pub engine: f32,
    /// Torque at the crank, Nm.
    pub torque: f32,
    boost: f32,
    gear: u8,
    change: Option<Change>,
    fuel_cut: f32,
    pub distance: f32,
    pub time: f64,
    /// Seconds since the wheels left the ground.
    pub air_time: f32,
    /// Requests the game swallowed because it was busy.
    pub ignored: u32,
    pub env: Environment,
    /// Whether the game reports neutral between gears (FH6 does, FH4 does not).
    pub show_neutral: bool,
}

impl Body {
    pub fn new(spec: Vehicle, speed: f32, gear: u8) -> Self {
        let wheel = speed / spec.radius;
        let engine =
            (wheel * spec.ratio(gear)).max(spec.idle / RADS_TO_RPM).min(spec.limiter / RADS_TO_RPM);
        Self {
            speed,
            wheel,
            engine,
            gear,
            accel: 0.0,
            torque: 0.0,
            boost: 0.0,
            change: None,
            fuel_cut: 0.0,
            distance: 0.0,
            time: 0.0,
            air_time: 0.0,
            ignored: 0,
            env: Environment::default(),
            show_neutral: true,
            spec,
        }
    }

    /// Gear actually engaged or, mid-change, the one just left.
    pub fn gear(&self) -> u8 {
        self.gear
    }

    pub fn rpm(&self) -> f32 {
        self.engine * RADS_TO_RPM
    }

    pub fn is_shifting(&self) -> bool {
        self.change.is_some()
    }

    /// The player's shift key arrives.
    pub fn shift(&mut self, up: bool) {
        if self.change.is_some() {
            self.ignored += 1;
            return;
        }
        let to = match (up, self.gear) {
            (true, g) if g >= self.spec.top() => return,
            (true, g) => g + 1,
            // This is what makes a surplus downshift so nasty.
            (false, 0 | 1) => GEAR_REVERSE,
            (false, g) => g - 1,
        };
        if to != self.gear {
            self.change = Some(Change { from: self.gear, to, elapsed: 0.0 });
        }
    }

    /// Advances by `dt`, internally in steps of [`STEP`].
    pub fn advance(&mut self, dt: f32) {
        let steps = (dt / STEP).round().max(1.0) as usize;
        let h = dt / steps as f32;
        for _ in 0..steps {
            self.step(h);
        }
        self.time += f64::from(dt);
        self.air_time = if self.env.airborne { self.air_time + dt } else { 0.0 };
    }

    fn step(&mut self, h: f32) {
        let v = &self.spec;
        let (cut, engage) = v.shift_time;
        let mut connected = self.gear != GEAR_REVERSE;
        let mut torque_cut = false;
        if let Some(c) = &mut self.change {
            c.elapsed += h;
            connected = false;
            torque_cut = true;
            if c.elapsed >= cut + engage {
                self.gear = c.to;
                self.change = None;
            }
        }

        let rpm = self.engine * RADS_TO_RPM;
        let throttle = if torque_cut { 0.0 } else { self.env.throttle };

        // Forced induction follows the throttle with a lag that is shorter the
        // faster the engine turns.
        let mut spooled = 1.0;
        if let Some((_, tau)) = v.turbo {
            let drive = (rpm / (v.limiter * 0.45)).clamp(0.15, 1.0);
            self.boost += (throttle - self.boost) * h / (tau / drive);
            spooled = 0.62 + 0.38 * self.boost;
        }

        if rpm >= v.limiter && !v.is_electric() {
            self.fuel_cut = 0.04;
        }
        self.fuel_cut -= h;
        let friction = if v.is_electric() {
            0.04 * v.torque[0].1 * (rpm / 2000.0).min(1.0)
        } else {
            0.10 * v.torque_at(v.limiter * 0.5) * (0.4 + 0.9 * rpm / v.limiter)
        };
        let lit = self.fuel_cut <= 0.0 && rpm < v.dial;
        self.torque = if lit {
            throttle * v.torque_at(rpm) * spooled - (1.0 - throttle) * friction
        } else {
            -friction
        };

        // Tyre.
        let load = v.mass * G * (1.0 - self.env.grade * self.env.grade).max(0.0).sqrt();
        let share = match v.drivetrain {
            Drivetrain::Fwd => 0.58,
            Drivetrain::Rwd => 0.58,
            Drivetrain::Awd => 1.0,
        };
        let slip = self.slip_at(self.wheel);
        let peak = if self.env.airborne { 0.0 } else { load * share * v.grip * self.env.grip };
        let force = peak * slip / (1.0 + slip * slip).sqrt();

        // Driveline.
        let wheel_inertia = 0.55 * v.radius * v.radius * (v.mass / 60.0).clamp(12.0, 220.0) * 2.0;
        let idle = v.idle / RADS_TO_RPM;
        let ratio = if self.gear == GEAR_REVERSE { 1.0 } else { v.ratio(self.gear) };
        let coupled = self.wheel * ratio;
        if connected && (coupled >= idle * 1.02 || v.is_electric()) && self.synced(coupled) {
            let inertia = wheel_inertia + v.engine_inertia * ratio * ratio;
            self.wheel +=
                (self.torque * ratio * 0.9 - force * v.radius) / inertia * h;
            self.engine = self.wheel * ratio;
        } else if connected {
            // Clutch slipping: launch, crawling, or blending after a change.
            let grab = v.torque_at((v.limiter * 0.5).max(v.idle)) * 1.6;
            let difference = self.engine - coupled;
            let demand = if coupled < idle && self.env.throttle < 0.02 { 0.0 } else { grab };
            let clutch = demand * (difference / 6.0).clamp(-1.0, 1.0)
                * if coupled < idle { self.env.throttle.clamp(0.25, 1.0) } else { 1.0 };
            self.wheel += (clutch * ratio * 0.9 - force * v.radius) / wheel_inertia * h;
            self.engine += (self.torque - clutch) / v.engine_inertia.max(0.05) * h;
            self.engine = self.engine.max(idle);
        } else {
            self.wheel += -force * v.radius / wheel_inertia * h;
            // The game matches revs for the gear it is about to engage.
            let goal = match self.change {
                Some(c) if c.to != GEAR_REVERSE => (self.wheel * v.ratio(c.to)).max(idle),
                _ => idle.max(self.engine - 400.0 * h),
            };
            let left = self.change.map_or(0.2, |c| (cut + engage - c.elapsed).max(h));
            self.engine += (goal - self.engine) * (h / left).min(1.0);
        }
        self.engine = self.engine.max(idle);
        self.wheel = self.wheel.max(0.0);

        // Body.
        let braking = if self.env.airborne {
            0.0
        } else {
            (self.env.brake * 0.9 + self.env.handbrake * 0.3) * load * v.grip * self.env.grip
        };
        let rolling = if self.env.airborne {
            0.0
        } else {
            (v.rolling + self.env.soft_ground) * load
        };
        let slope = if self.env.airborne { 0.0 } else { v.mass * G * self.env.grade };
        let drag = v.drag * self.speed * self.speed;
        let mut net = force - drag - slope;
        let resist = braking + rolling;
        if self.speed > 0.01 {
            net -= resist;
        } else {
            net = if net.abs() <= resist { 0.0 } else { net - resist * net.signum() };
        }
        self.accel = net / v.mass;
        self.speed = (self.speed + self.accel * h).max(0.0);
        self.distance += self.speed * h;
    }

    fn synced(&self, coupled: f32) -> bool {
        (self.engine - coupled).abs() < 8.0 + 0.02 * coupled
    }

    fn slip_at(&self, wheel: f32) -> f32 {
        let reference = self.speed.max(2.5);
        (wheel * self.spec.radius - self.speed) / reference / PEAK_SLIP
    }

    /// What the game would send right now.
    pub fn frame(&self) -> Frame {
        let v = &self.spec;
        let gear = match self.change {
            Some(c) if c.elapsed >= v.shift_time.0 && self.show_neutral => GEAR_NEUTRAL,
            Some(c) => c.from,
            None => self.gear,
        };
        let slip = self.slip_at(self.wheel).clamp(-40.0, 40.0);
        let rolling = self.speed / v.radius;
        let driven = |d: f32, u: f32| match v.drivetrain {
            Drivetrain::Fwd => Wheels { fl: d, fr: d, rl: u, rr: u },
            Drivetrain::Rwd => Wheels { fl: u, fr: u, rl: d, rr: d },
            Drivetrain::Awd => Wheels::all(d),
        };
        let boost = v.turbo.map_or(0.0, |(psi, _)| self.boost * psi - 8.0 * (1.0 - self.boost));
        Frame {
            is_race_on: true,
            // The game's clock advances in steps of the system timer.
            timestamp_ms: ((self.time * 64.0).floor() * 15.625) as u32,
            engine_max_rpm: v.dial,
            engine_idle_rpm: v.idle,
            engine_rpm: self.rpm(),
            acceleration: [
                self.env.lateral_g * G,
                if self.env.airborne { -12.0 } else { 0.0 },
                self.accel,
            ],
            velocity: [0.0, 0.0, self.speed],
            pitch: -self.env.grade.asin() + 0.004 * self.accel,
            suspension_travel: Wheels::all(if self.env.airborne { 0.0 } else { 0.45 }),
            tire_slip_ratio: driven(slip, 0.0),
            wheel_speed: driven(self.wheel, rolling),
            car_ordinal: 9000 + i32::from(v.id.as_bytes()[0]) * 256 + v.performance_index,
            car_class: v.class,
            performance_index: v.performance_index,
            drivetrain: v.drivetrain,
            cylinders: v.cylinders,
            speed: self.speed,
            power: self.torque * self.engine,
            torque: self.torque,
            boost,
            fuel: 1.0,
            distance: self.distance,
            throttle: self.env.throttle,
            brake: self.env.brake,
            handbrake: self.env.handbrake,
            gear,
            steer: (self.env.lateral_g * 0.4).clamp(-1.0, 1.0),
            ..Frame::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::{find, fleet};

    fn accelerate(id: &str, target: f32) -> f64 {
        let spec = find(id).unwrap();
        let mut b = Body::new(spec.clone(), 0.0, 1);
        b.env.throttle = 1.0;
        while b.speed < target {
            b.advance(0.01);
            if !b.is_shifting()
                && b.gear() < spec.top()
                && b.rpm() >= spec.best_upshift_rpm(b.gear())
                && b.speed / spec.radius * spec.ratio(b.gear()) * RADS_TO_RPM
                    > spec.best_upshift_rpm(b.gear()) * 0.9
            {
                b.shift(true);
            }
            assert!(b.time < 120.0, "{id} never reaches {target}");
        }
        b.time
    }

    /// The bench is only worth something if its cars behave like cars.
    #[test]
    fn acceleration_is_plausible() {
        let hundred = 100.0 / 3.6;
        for (id, range) in [
            ("city", 9.0..16.0),
            ("sedan", 4.5..8.0),
            ("sports", 2.8..4.5),
            ("supercar", 2.3..3.8),
            ("hypercar", 2.0..3.2),
            ("pickup", 6.0..11.0),
            ("ev", 3.0..6.0),
        ] {
            let t = accelerate(id, hundred);
            assert!(range.contains(&(t as f32)), "{id}: 0-100 km/h in {t:.1} s");
        }
        let t = accelerate("truck", 60.0 / 3.6);
        assert!((8.0..30.0).contains(&t), "truck: 0-60 km/h in {t:.1} s");
    }

    #[test]
    fn downshift_from_first_selects_reverse() {
        let mut b = Body::new(find("sedan").unwrap(), 1.0, 1);
        b.shift(false);
        b.advance(0.5);
        assert_eq!(b.frame().gear, GEAR_REVERSE);
    }

    #[test]
    fn limiter_holds() {
        for spec in fleet().into_iter().filter(|v| !v.is_electric()) {
            let mut b = Body::new(spec.clone(), 2.0, 1);
            b.env.throttle = 1.0;
            for _ in 0..1000 {
                b.advance(0.01);
                assert!(b.rpm() < spec.limiter * 1.03, "{}: {}", spec.id, b.rpm());
            }
            assert!(b.rpm() > spec.limiter * 0.9, "{}: {}", spec.id, b.rpm());
        }
    }
}
