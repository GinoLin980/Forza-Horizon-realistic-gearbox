//! Roads and drivers.

use crate::fleet::Vehicle;
use crate::vehicle::{Body, Environment};

/// What the driver does and what the road is like at a given moment.
pub type Pedals = Environment;

/// Things that happen outside the car.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Incident {
    /// The player shifts by hand.
    ManualShift { at: f32, up: bool },
    /// Menu: the game sends zeroed frames for `lasting` seconds.
    Menu { at: f32, lasting: f32 },
    /// Rewind: the car is suddenly somewhere else, in another gear.
    Rewind { at: f32, speed: f32, gear: u8 },
    /// The alt-tab case: requests are produced but never reach the game.
    KeysLost { at: f32, lasting: f32 },
    /// The game hangs: no packets, and key presses wait until it goes on.
    Freeze { at: f32, lasting: f32 },
}

/// Sees the car and the time step.
pub type Driver = Box<dyn FnMut(&Body, f32) -> Pedals>;

pub struct Scenario {
    pub id: &'static str,
    pub name: &'static str,
    pub duration: f32,
    /// m/s, and the gear the car starts in.
    pub start: fn(&Vehicle) -> (f32, u8),
    /// Builds a driver. The driver sees the car and the time step.
    pub driver: fn(&Vehicle) -> Driver,
    pub incidents: fn(&Vehicle) -> Vec<Incident>,
}

fn no_incidents(_: &Vehicle) -> Vec<Incident> {
    Vec::new()
}

fn at_rest(_: &Vehicle) -> (f32, u8) {
    (0.0, 1)
}

/// Speeds scale with what the vehicle can do: 1.0 for an ordinary car.
fn pace(v: &Vehicle) -> f32 {
    if v.is_truck() { 0.75 } else { 1.0 }
}

fn kmh(v: f32) -> f32 {
    v / 3.6
}

/// A gear that puts the engine near the middle of its range at `speed`.
fn rolling(v: &Vehicle, speed: f32) -> (f32, u8) {
    let middle = v.idle + 0.35 * (v.limiter - v.idle);
    let gear =
        (1..=v.top()).find(|g| v.rpm(*g, speed) < middle.max(v.idle * 1.3)).unwrap_or(v.top());
    (speed, gear)
}

fn at_cruise(v: &Vehicle) -> (f32, u8) {
    rolling(v, kmh(100.0) * pace(v))
}

/// Keeps a target speed the way a person does: with some delay, without
/// hurry, and never with more pedal than `eagerness`.
struct Cruise {
    pedal: f32,
    trim: f32,
}

impl Cruise {
    fn new() -> Self {
        Self { pedal: 0.0, trim: 0.05 }
    }

    fn follow(&mut self, car: &Body, target: f32, eagerness: f32, dt: f32) -> Pedals {
        let error = target - car.speed;
        if error.abs() < 3.0 {
            self.trim = (self.trim + error * 0.025 * dt).clamp(0.0, 0.95);
        }
        let wish = (self.trim + 0.10 * error).clamp(0.0, eagerness.max(self.trim));
        self.pedal += (wish - self.pedal) * (dt / 0.35).min(1.0);
        if self.pedal < 0.01 && wish <= 0.0 {
            self.pedal = 0.0;
        }
        let brake = if error < -2.0 { (-error * 0.05).clamp(0.05, 0.35) } else { 0.0 };
        Pedals { throttle: if brake > 0.0 { 0.0 } else { self.pedal }, brake, ..Pedals::default() }
    }
}

fn full_throttle(_: &Vehicle) -> Driver {
    Box::new(|_, _| Pedals { throttle: 1.0, ..Pedals::default() })
}

/// Every scenario, in the order the report lists them.
pub fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            id: "launch",
            name: "Full throttle from standstill",
            duration: 40.0,
            start: at_rest,
            driver: full_throttle,
            incidents: no_incidents,
        },
        Scenario {
            id: "city",
            name: "Stop and go traffic",
            duration: 90.0,
            start: at_rest,
            driver: |v| {
                let pace = pace(v);
                let mut cruise = Cruise::new();
                Box::new(move |car, dt| {
                    let t = car.time as f32 % 45.0;
                    let target = match t {
                        t if t < 16.0 => 50.0,
                        t if t < 24.0 => 30.0,
                        t if t < 34.0 => 55.0,
                        _ => 0.0,
                    };
                    let mut p = cruise.follow(car, kmh(target) * pace, 0.45, dt);
                    if target == 0.0 {
                        cruise.pedal = 0.0;
                        p.throttle = 0.0;
                        p.brake = 0.22;
                    }
                    p
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "cruise",
            name: "Constant speed on a flat road",
            duration: 90.0,
            start: at_cruise,
            driver: |v| {
                let target = kmh(100.0) * pace(v);
                let mut cruise = Cruise::new();
                Box::new(move |car, dt| cruise.follow(car, target, 0.4, dt))
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "hills",
            name: "Constant speed over rolling hills",
            duration: 120.0,
            start: at_cruise,
            driver: |v| {
                let target = kmh(90.0) * pace(v);
                let slope = if v.is_truck() { 0.02 } else { 0.05 };
                let mut cruise = Cruise::new();
                Box::new(move |car, dt| {
                    let mut p = cruise.follow(car, target, 0.9, dt);
                    p.grade = slope * (car.distance / 90.0).sin();
                    p
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "kickdown",
            name: "Overtaking from a steady cruise",
            duration: 45.0,
            start: |v| rolling(v, kmh(80.0) * pace(v)),
            driver: |v| {
                let target = kmh(80.0) * pace(v);
                let mut cruise = Cruise::new();
                Box::new(move |car, dt| {
                    if car.time < 25.0 {
                        return cruise.follow(car, target, 0.4, dt);
                    }
                    let throttle = if car.time < 33.0 { 1.0 } else { 0.0 };
                    Pedals { throttle, ..Pedals::default() }
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "climb",
            name: "Long climb",
            duration: 80.0,
            start: |v| rolling(v, kmh(70.0) * pace(v)),
            driver: |v| {
                let target = kmh(70.0) * pace(v);
                let slope = if v.is_truck() { 0.05 } else { 0.10 };
                let mut cruise = Cruise::new();
                Box::new(move |car, dt| {
                    let mut p = cruise.follow(car, target, 1.0, dt);
                    p.grade = slope * ((car.time as f32 - 15.0) / 4.0).clamp(0.0, 1.0);
                    p
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "descent",
            name: "Long descent with the throttle closed",
            duration: 60.0,
            start: |v| rolling(v, kmh(60.0) * pace(v)),
            driver: |v| {
                let target = kmh(60.0) * pace(v);
                let mut cruise = Cruise::new();
                Box::new(move |car, dt| {
                    if car.time < 12.0 {
                        return cruise.follow(car, target, 0.4, dt);
                    }
                    Pedals {
                        grade: -0.09 * ((car.time as f32 - 12.0) / 3.0).clamp(0.0, 1.0),
                        ..Pedals::default()
                    }
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "stop",
            name: "Emergency stop, then pull away",
            duration: 50.0,
            start: |v| rolling(v, kmh(130.0) * pace(v)),
            driver: |_| {
                Box::new(|car, _| match car.time {
                    t if t < 8.0 => Pedals { throttle: 0.7, ..Pedals::default() },
                    t if t < 22.0 => Pedals { brake: 1.0, ..Pedals::default() },
                    _ => Pedals { throttle: 0.5, ..Pedals::default() },
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "coast",
            name: "Coasting to a standstill",
            duration: 150.0,
            start: |v| rolling(v, kmh(70.0) * pace(v)),
            driver: |_| {
                Box::new(|car, _| {
                    let throttle = if car.time < 4.0 { 0.25 } else { 0.0 };
                    // Real drivers help a little at the very end.
                    let brake = if car.time > 90.0 { 0.05 } else { 0.0 };
                    Pedals { throttle, brake, ..Pedals::default() }
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "track",
            name: "Fast laps: brake, corner, power out",
            duration: 90.0,
            start: |v| rolling(v, kmh(80.0) * pace(v)),
            driver: |v| {
                let grip = v.grip;
                let truck = v.is_truck();
                Box::new(move |car, _| {
                    let lap = car.time as f32 % 22.0;
                    let corner = if truck { 11.0 } else { 9.5 * grip.sqrt() + 8.0 };
                    match lap {
                        // Straight.
                        t if t < 11.0 => Pedals { throttle: 1.0, ..Pedals::default() },
                        // Brake down to corner speed, then hold it.
                        t if t < 18.5 => {
                            let braking = car.speed > corner;
                            Pedals {
                                throttle: if braking { 0.0 } else { 0.3 },
                                brake: if braking { 0.8 } else { 0.0 },
                                lateral_g: if braking { 0.15 } else { 0.8 * grip.min(1.5) },
                                ..Pedals::default()
                            }
                        }
                        // Feed the power in while unwinding the wheel.
                        t => {
                            let exit = ((t - 18.5) / 2.0).clamp(0.0, 1.0);
                            Pedals {
                                throttle: 0.35 + 0.65 * exit,
                                lateral_g: 0.8 * grip.min(1.5) * (1.0 - exit),
                                ..Pedals::default()
                            }
                        }
                    }
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "bends",
            name: "Country road, lifting for every bend",
            duration: 90.0,
            start: |v| rolling(v, kmh(80.0) * pace(v)),
            driver: |v| {
                let limit = if v.is_truck() { 0.25 } else { 0.55 };
                Box::new(move |car, _| {
                    let t = car.time as f32 % 9.0;
                    let bend =
                        ((t - 4.0) / 1.0).clamp(0.0, 1.0) * ((8.5 - t) / 1.0).clamp(0.0, 1.0);
                    Pedals {
                        throttle: if (3.6..6.0).contains(&t) { 0.0 } else { 0.55 },
                        brake: if car.speed > 33.0 && t > 3.6 { 0.25 } else { 0.0 },
                        lateral_g: limit * bend,
                        ..Pedals::default()
                    }
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "jumps",
            name: "Cross country with jumps",
            duration: 70.0,
            start: |v| rolling(v, kmh(70.0) * pace(v)),
            driver: |v| {
                let target = kmh(100.0) * pace(v);
                let mut cruise = Cruise::new();
                Box::new(move |car, dt| {
                    let mut p = cruise.follow(car, target, 1.0, dt);
                    let t = car.time as f32 % 7.0;
                    p.airborne = (4.0..4.9).contains(&t);
                    p.throttle = if p.airborne { 0.8 } else { p.throttle };
                    p.grip = 0.6;
                    p.soft_ground = 0.03;
                    p.grade = if p.airborne { 0.0 } else { 0.06 * (car.distance / 25.0).sin() };
                    p
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "ice",
            name: "Full throttle on snow",
            duration: 40.0,
            start: at_rest,
            driver: |_| Box::new(|_, _| Pedals { throttle: 1.0, grip: 0.3, ..Pedals::default() }),
            incidents: no_incidents,
        },
        Scenario {
            id: "handbrake",
            name: "Handbrake turns",
            duration: 50.0,
            start: |v| rolling(v, kmh(70.0) * pace(v)),
            driver: |_| {
                Box::new(|car, _| {
                    let t = car.time as f32 % 12.0;
                    let pulled = (7.0..8.2).contains(&t);
                    Pedals {
                        throttle: if pulled { 0.0 } else { 0.6 },
                        handbrake: if pulled { 1.0 } else { 0.0 },
                        lateral_g: if (7.0..9.0).contains(&t) { 0.7 } else { 0.0 },
                        ..Pedals::default()
                    }
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "nervous",
            name: "Restless pedal around part throttle",
            duration: 90.0,
            start: at_cruise,
            driver: |v| {
                let target = kmh(90.0) * pace(v);
                Box::new(move |car, _| {
                    let t = car.time as f32;
                    let wobble = 0.5 + 0.5 * (t * 1.3).sin() * (t * 0.37).cos();
                    let room = ((target * 1.15 - car.speed) / 6.0).clamp(0.0, 1.0);
                    Pedals { throttle: (0.12 + 0.35 * wobble) * room, ..Pedals::default() }
                })
            },
            incidents: no_incidents,
        },
        Scenario {
            id: "interrupted",
            name: "Pause menu, rewinds and lost key presses",
            duration: 70.0,
            start: at_rest,
            driver: |_| {
                Box::new(|car, _| {
                    let throttle = if car.time as f32 % 20.0 < 15.0 { 0.8 } else { 0.0 };
                    Pedals {
                        throttle,
                        brake: 0.3 * f32::from(throttle == 0.0),
                        ..Pedals::default()
                    }
                })
            },
            incidents: |v| {
                vec![
                    Incident::Menu { at: 6.0, lasting: 4.0 },
                    Incident::Rewind { at: 14.0, speed: 6.0, gear: 1 },
                    Incident::KeysLost { at: 22.0, lasting: 6.0 },
                    Incident::Menu { at: 34.0, lasting: 0.6 },
                    Incident::Rewind { at: 40.0, speed: 25.0 * pace(v), gear: v.top() },
                    Incident::Menu { at: 55.0, lasting: 2.0 },
                ]
            },
        },
        Scenario {
            id: "paddles",
            name: "The driver shifts by hand now and then",
            duration: 60.0,
            start: |v| rolling(v, kmh(80.0) * pace(v)),
            driver: |v| {
                let target = kmh(80.0) * pace(v);
                let mut cruise = Cruise::new();
                Box::new(move |car, dt| cruise.follow(car, target, 0.5, dt))
            },
            incidents: |_| {
                vec![
                    Incident::ManualShift { at: 20.0, up: false },
                    Incident::ManualShift { at: 40.0, up: false },
                ]
            },
        },
    ]
}

pub fn find(id: &str) -> Option<Scenario> {
    scenarios().into_iter().find(|s| s.id == id)
}
