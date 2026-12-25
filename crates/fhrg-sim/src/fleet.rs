use fhrg_telemetry::Drivetrain;

/// Everything the game knows about a car and the controller has to find out.
#[derive(Clone, Debug)]
pub struct Vehicle {
    pub id: &'static str,
    pub name: &'static str,
    pub idle: f32,
    /// End of the dial, sent as `EngineMaxRpm`.
    pub dial: f32,
    /// Where the fuel is actually cut. Not part of the telemetry.
    pub limiter: f32,
    /// Full-throttle torque at full boost, as (rpm, Nm).
    pub torque: &'static [(f32, f32)],
    /// Boost in psi and spool time constant in seconds; `None` without turbo.
    pub turbo: Option<(f32, f32)>,
    pub gears: &'static [f32],
    pub final_drive: f32,
    /// Rolling radius, m.
    pub radius: f32,
    pub mass: f32,
    /// ½·ρ·cd·A, N/(m/s)²
    pub drag: f32,
    pub rolling: f32,
    pub drivetrain: Drivetrain,
    /// Tyre friction coefficient on dry tarmac.
    pub grip: f32,
    pub engine_inertia: f32,
    /// Torque interruption: until the gear disengages, and until the next one
    /// is in, seconds.
    pub shift_time: (f32, f32),
    pub cylinders: i32,
    pub class: i32,
    pub performance_index: i32,
}

impl Vehicle {
    pub fn torque_at(&self, rpm: f32) -> f32 {
        let t = self.torque;
        if rpm <= t[0].0 {
            return t[0].1;
        }
        for w in t.windows(2) {
            let ((x0, y0), (x1, y1)) = (w[0], w[1]);
            if rpm <= x1 {
                return y0 + (y1 - y0) * (rpm - x0) / (x1 - x0);
            }
        }
        t[t.len() - 1].1
    }

    pub fn power_at(&self, rpm: f32) -> f32 {
        self.torque_at(rpm) * rpm * std::f32::consts::TAU / 60.0
    }

    /// Engine speed over wheel speed.
    pub fn ratio(&self, gear: u8) -> f32 {
        self.gears[usize::from(gear) - 1] * self.final_drive
    }

    pub fn top(&self) -> u8 {
        self.gears.len() as u8
    }

    /// rpm at a road speed in m/s without slip.
    pub fn rpm(&self, gear: u8, speed: f32) -> f32 {
        speed / self.radius * self.ratio(gear) * 60.0 / std::f32::consts::TAU
    }

    /// Rpm where the next gear makes as much power, or the limiter.
    pub fn best_upshift_rpm(&self, gear: u8) -> f32 {
        let step = self.ratio(gear + 1) / self.ratio(gear);
        let mut rpm = self.idle * 1.5;
        while rpm < self.limiter * 0.985 {
            if rpm > self.limiter * 0.4 && self.power_at(rpm * step) >= self.power_at(rpm) {
                return rpm;
            }
            rpm += 10.0;
        }
        self.limiter * 0.985
    }

    pub fn is_truck(&self) -> bool {
        self.mass > 6000.0
    }

    pub fn is_electric(&self) -> bool {
        self.cylinders == 0
    }
}

macro_rules! vehicle {
    ($($field:ident : $value:expr),+ $(,)?) => { Vehicle { $($field: $value),+ } };
}

/// From kei car to road train. The figures are typical for each kind of car,
/// not measurements of a particular one.
pub fn fleet() -> Vec<Vehicle> {
    use Drivetrain::{Awd, Fwd, Rwd};
    vec![
        vehicle! {
            id: "city", name: "City car, 1.0 NA, 5-speed",
            idle: 800.0, dial: 7000.0, limiter: 6300.0,
            torque: &[(800.0, 62.0), (2000.0, 84.0), (3600.0, 95.0), (5000.0, 90.0), (6300.0, 74.0)],
            turbo: None, gears: &[3.55, 1.95, 1.28, 0.93, 0.74], final_drive: 4.1,
            radius: 0.29, mass: 950.0, drag: 0.40, rolling: 0.012, drivetrain: Fwd, grip: 0.95,
            engine_inertia: 0.09, shift_time: (0.10, 0.18), cylinders: 3, class: 0, performance_index: 250,
        },
        vehicle! {
            id: "sedan", name: "Family sedan, 2.0 turbo, 8-speed auto",
            idle: 750.0, dial: 7000.0, limiter: 6500.0,
            torque: &[(750.0, 150.0), (1400.0, 320.0), (1800.0, 400.0), (4400.0, 400.0), (5500.0, 330.0), (6500.0, 255.0)],
            turbo: Some((18.0, 0.45)), gears: &[5.25, 3.36, 2.17, 1.72, 1.32, 1.0, 0.82, 0.64], final_drive: 2.81,
            radius: 0.33, mass: 1650.0, drag: 0.38, rolling: 0.011, drivetrain: Rwd, grip: 1.05,
            engine_inertia: 0.16, shift_time: (0.06, 0.14), cylinders: 4, class: 2, performance_index: 620,
        },
        vehicle! {
            id: "hothatch", name: "Hot hatch, 2.0 turbo, 6-speed, front drive",
            idle: 850.0, dial: 8000.0, limiter: 7000.0,
            torque: &[(850.0, 130.0), (2000.0, 300.0), (2600.0, 420.0), (4500.0, 420.0), (6500.0, 340.0), (7000.0, 300.0)],
            turbo: Some((22.0, 0.7)), gears: &[3.63, 2.12, 1.53, 1.13, 0.91, 0.74], final_drive: 4.11,
            radius: 0.32, mass: 1420.0, drag: 0.42, rolling: 0.012, drivetrain: Fwd, grip: 1.1,
            engine_inertia: 0.14, shift_time: (0.08, 0.14), cylinders: 4, class: 3, performance_index: 700,
        },
        vehicle! {
            id: "roadster", name: "Classic roadster, 1.6 NA, 4-speed",
            idle: 900.0, dial: 7000.0, limiter: 6200.0,
            torque: &[(900.0, 90.0), (2500.0, 122.0), (4000.0, 130.0), (5500.0, 118.0), (6200.0, 100.0)],
            turbo: None, gears: &[3.20, 1.92, 1.33, 1.0], final_drive: 4.3,
            radius: 0.29, mass: 980.0, drag: 0.42, rolling: 0.014, drivetrain: Rwd, grip: 0.9,
            engine_inertia: 0.13, shift_time: (0.12, 0.25), cylinders: 4, class: 0, performance_index: 300,
        },
        vehicle! {
            id: "muscle", name: "Muscle car, 7.0 V8, 3-speed auto",
            idle: 700.0, dial: 6000.0, limiter: 5200.0,
            torque: &[(700.0, 520.0), (2000.0, 640.0), (3000.0, 660.0), (4200.0, 600.0), (5200.0, 470.0)],
            turbo: None, gears: &[2.48, 1.48, 1.0], final_drive: 3.55,
            radius: 0.34, mass: 1780.0, drag: 0.55, rolling: 0.014, drivetrain: Rwd, grip: 0.95,
            engine_inertia: 0.35, shift_time: (0.12, 0.28), cylinders: 8, class: 1, performance_index: 540,
        },
        vehicle! {
            id: "sports", name: "Sports car, 4.0 flat six, 7-speed dual clutch",
            idle: 900.0, dial: 9500.0, limiter: 9000.0,
            torque: &[(900.0, 230.0), (3000.0, 360.0), (5000.0, 430.0), (6250.0, 465.0), (8000.0, 430.0), (9000.0, 385.0)],
            turbo: None, gears: &[3.75, 2.38, 1.72, 1.34, 1.11, 0.96, 0.84], final_drive: 4.05,
            radius: 0.34, mass: 1430.0, drag: 0.52, rolling: 0.011, drivetrain: Rwd, grip: 1.35,
            engine_inertia: 0.12, shift_time: (0.0, 0.03), cylinders: 6, class: 4, performance_index: 830,
        },
        vehicle! {
            id: "supercar", name: "Supercar, 6.5 V12, 7-speed single clutch",
            idle: 950.0, dial: 9500.0, limiter: 8500.0,
            torque: &[(950.0, 380.0), (3000.0, 560.0), (5500.0, 690.0), (7000.0, 660.0), (8500.0, 600.0)],
            turbo: None, gears: &[3.91, 2.44, 1.81, 1.46, 1.19, 0.97, 0.84], final_drive: 3.54,
            radius: 0.35, mass: 1700.0, drag: 0.58, rolling: 0.011, drivetrain: Awd, grip: 1.45,
            engine_inertia: 0.22, shift_time: (0.05, 0.08), cylinders: 12, class: 5, performance_index: 920,
        },
        vehicle! {
            id: "hypercar", name: "Hypercar, 8.0 quad turbo W16, 7-speed",
            idle: 850.0, dial: 7500.0, limiter: 7000.0,
            torque: &[(850.0, 600.0), (2000.0, 1500.0), (2500.0, 1600.0), (6000.0, 1600.0), (6900.0, 1500.0), (7000.0, 1450.0)],
            turbo: Some((26.0, 0.8)), gears: &[3.10, 2.05, 1.52, 1.19, 0.95, 0.78, 0.65], final_drive: 3.0,
            radius: 0.36, mass: 1980.0, drag: 0.62, rolling: 0.011, drivetrain: Awd, grip: 1.5,
            engine_inertia: 0.40, shift_time: (0.0, 0.05), cylinders: 16, class: 6, performance_index: 980,
        },
        vehicle! {
            id: "racer", name: "Track car, 3.5 NA, 6-speed sequential",
            idle: 2000.0, dial: 12000.0, limiter: 11000.0,
            torque: &[(2000.0, 180.0), (5000.0, 320.0), (8500.0, 400.0), (10000.0, 385.0), (11000.0, 350.0)],
            turbo: None, gears: &[2.90, 2.12, 1.67, 1.38, 1.18, 1.03], final_drive: 4.2,
            radius: 0.33, mass: 900.0, drag: 0.95, rolling: 0.012, drivetrain: Rwd, grip: 1.8,
            engine_inertia: 0.06, shift_time: (0.0, 0.05), cylinders: 8, class: 6, performance_index: 998,
        },
        vehicle! {
            id: "tuned", name: "Overpowered street car, laggy single turbo, 10-speed",
            idle: 900.0, dial: 9000.0, limiter: 7300.0,
            torque: &[(900.0, 180.0), (2800.0, 420.0), (4200.0, 980.0), (6500.0, 1000.0), (7300.0, 880.0)],
            turbo: Some((34.0, 1.2)), gears: &[4.7, 2.99, 2.15, 1.77, 1.52, 1.27, 1.0, 0.85, 0.69, 0.64], final_drive: 3.3,
            radius: 0.34, mass: 1550.0, drag: 0.5, rolling: 0.012, drivetrain: Rwd, grip: 1.3,
            engine_inertia: 0.18, shift_time: (0.04, 0.1), cylinders: 6, class: 5, performance_index: 900,
        },
        vehicle! {
            id: "pickup", name: "Pickup, 6.7 diesel, 6-speed auto",
            idle: 650.0, dial: 4200.0, limiter: 3400.0,
            torque: &[(650.0, 550.0), (1300.0, 1000.0), (1700.0, 1250.0), (2400.0, 1200.0), (3000.0, 930.0), (3400.0, 640.0)],
            turbo: Some((25.0, 0.6)), gears: &[3.97, 2.32, 1.52, 1.15, 0.86, 0.67], final_drive: 3.55,
            radius: 0.41, mass: 3300.0, drag: 0.95, rolling: 0.016, drivetrain: Awd, grip: 0.9,
            engine_inertia: 0.9, shift_time: (0.12, 0.25), cylinders: 8, class: 0, performance_index: 400,
        },
        vehicle! {
            id: "truck", name: "Heavy truck, 13.0 diesel, 10-speed",
            idle: 600.0, dial: 2800.0, limiter: 2300.0,
            torque: &[(600.0, 1300.0), (950.0, 2500.0), (1400.0, 2500.0), (1800.0, 2050.0), (2100.0, 1600.0), (2300.0, 1000.0)],
            turbo: Some((30.0, 0.9)), gears: &[11.7, 8.6, 6.4, 4.7, 3.5, 2.7, 2.05, 1.55, 1.2, 0.92], final_drive: 3.1,
            radius: 0.5, mass: 12_000.0, drag: 3.2, rolling: 0.008, drivetrain: Rwd, grip: 0.8,
            engine_inertia: 3.5, shift_time: (0.25, 0.45), cylinders: 6, class: 0, performance_index: 100,
        },
        vehicle! {
            id: "roadtrain", name: "Loaded truck, 36 t, 10-speed",
            idle: 600.0, dial: 2500.0, limiter: 2150.0,
            torque: &[(600.0, 1500.0), (950.0, 2600.0), (1400.0, 2600.0), (1800.0, 2100.0), (2150.0, 1200.0)],
            turbo: Some((32.0, 0.9)), gears: &[12.5, 9.2, 6.8, 5.0, 3.7, 2.75, 2.05, 1.55, 1.2, 0.92], final_drive: 3.4,
            radius: 0.5, mass: 36_000.0, drag: 3.6, rolling: 0.007, drivetrain: Rwd, grip: 0.8,
            engine_inertia: 3.8, shift_time: (0.25, 0.5), cylinders: 6, class: 0, performance_index: 100,
        },
        vehicle! {
            id: "buggy", name: "Rally buggy, 2.0 turbo, 5-speed",
            idle: 1100.0, dial: 8500.0, limiter: 7800.0,
            torque: &[(1100.0, 180.0), (3000.0, 380.0), (4500.0, 480.0), (6500.0, 450.0), (7800.0, 370.0)],
            turbo: Some((20.0, 0.5)), gears: &[3.2, 2.2, 1.65, 1.3, 1.05], final_drive: 4.6,
            radius: 0.36, mass: 1250.0, drag: 0.8, rolling: 0.02, drivetrain: Awd, grip: 1.0,
            engine_inertia: 0.12, shift_time: (0.0, 0.08), cylinders: 4, class: 3, performance_index: 750,
        },
        vehicle! {
            id: "ev", name: "Electric sedan, single speed",
            idle: 0.0, dial: 18000.0, limiter: 18000.0,
            torque: &[(0.0, 660.0), (6000.0, 660.0), (9000.0, 440.0), (13000.0, 300.0), (18000.0, 205.0)],
            turbo: None, gears: &[9.0], final_drive: 1.0,
            radius: 0.35, mass: 2100.0, drag: 0.34, rolling: 0.010, drivetrain: Awd, grip: 1.1,
            engine_inertia: 0.05, shift_time: (0.0, 0.0), cylinders: 0, class: 4, performance_index: 800,
        },
        vehicle! {
            id: "ev2", name: "Electric sports car, 2-speed",
            idle: 0.0, dial: 16000.0, limiter: 16000.0,
            torque: &[(0.0, 850.0), (6000.0, 850.0), (9000.0, 600.0), (16000.0, 330.0)],
            turbo: None, gears: &[15.0, 8.05], final_drive: 1.0,
            radius: 0.35, mass: 2250.0, drag: 0.33, rolling: 0.010, drivetrain: Awd, grip: 1.25,
            engine_inertia: 0.05, shift_time: (0.03, 0.1), cylinders: 0, class: 5, performance_index: 860,
        },
    ]
}

/// Looks a vehicle up by id.
pub fn find(id: &str) -> Option<Vehicle> {
    fleet().into_iter().find(|v| v.id == id)
}
