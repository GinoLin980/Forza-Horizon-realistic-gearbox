//! Runs a car through a scenario with the controller at the wheel... of the
//! shift key.

use crate::fleet::Vehicle;
use crate::metrics::Metrics;
use crate::scenario::{Driver, Incident, Scenario};
use crate::vehicle::Body;
use fhrg_core::{CarProfile, Config, Controller, Reason, Request};
use fhrg_telemetry::{Frame, GEAR_REVERSE};
use std::collections::VecDeque;

/// How well the game cooperates.
#[derive(Clone, Copy, Debug)]
pub struct Game {
    /// Packets per second; follows the frame rate.
    pub rate: f32,
    /// Seconds from a request to the game acting on it.
    pub input_delay: f32,
    /// Seconds from the game's state to the packet arriving.
    pub telemetry_delay: f32,
    /// Share of packets that never arrive.
    pub loss: f32,
    /// Variation of the packet interval, as a share of it.
    pub jitter: f32,
    /// FH6 reports neutral between gears, FH4 never does.
    pub show_neutral: bool,
    pub seed: u64,
}

impl Default for Game {
    fn default() -> Self {
        Self {
            rate: 60.0,
            input_delay: 0.03,
            telemetry_delay: 0.015,
            loss: 0.0,
            jitter: 0.1,
            show_neutral: true,
            seed: 1,
        }
    }
}

/// SplitMix64: small, seedable, good enough.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// One line of the trace.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub time: f32,
    pub speed: f32,
    pub rpm: f32,
    pub gear: u8,
    pub target: u8,
    pub throttle: f32,
    pub brake: f32,
    pub lateral_g: f32,
    pub grade: f32,
    pub accel: f32,
    pub sport: f32,
    pub demand: f32,
    pub reason: Reason,
}

/// A gear change as it happened in the game.
#[derive(Clone, Copy, Debug)]
pub struct Shift {
    pub time: f32,
    pub from: u8,
    pub to: u8,
    pub speed: f32,
    /// Engine speed the new gear means at this road speed.
    pub rpm_after: f32,
    pub throttle: f32,
    pub brake: f32,
    pub lateral_g: f32,
    /// The request was made in mid-air.
    pub airborne: bool,
    /// How far throttle and brake moved since the shift before.
    pub pedal_travel: f32,
    pub reason: Reason,
    pub by_driver: bool,
}

pub struct Outcome {
    pub metrics: Metrics,
    pub samples: Vec<Sample>,
    pub shifts: Vec<Shift>,
    pub profile: Option<CarProfile>,
    pub final_gear: u8,
}

/// Physics time step of the outer loop.
const TICK: f32 = 0.002;

/// A running scenario. [`Simulation::advance`] moves it on by one tick, so it
/// can be run flat out by the tests or in real time by the demo mode.
pub struct Simulation {
    pub body: Body,
    scenario: Scenario,
    pub driver: Driver,
    pub incidents: Vec<Incident>,
    game: Game,
    rng: Rng,
    clock: f64,
    next_packet: f64,
    in_flight: VecDeque<(f64, [u8; Frame::HORIZON_LEN])>,
    keys: VecDeque<(f64, bool)>,
}

impl Simulation {
    pub fn new(vehicle: &Vehicle, scenario: Scenario, game: Game) -> Self {
        let (speed, gear) = (scenario.start)(vehicle);
        let mut body = Body::new(vehicle.clone(), speed, gear);
        body.show_neutral = game.show_neutral;
        Self {
            driver: (scenario.driver)(vehicle),
            incidents: (scenario.incidents)(vehicle),
            body,
            scenario,
            game,
            rng: Rng(game.seed),
            clock: 0.0,
            next_packet: 0.0,
            in_flight: VecDeque::new(),
            keys: VecDeque::new(),
        }
    }

    pub fn clock(&self) -> f64 {
        self.clock
    }

    pub fn is_over(&self) -> bool {
        self.clock >= f64::from(self.scenario.duration)
    }

    pub fn in_menu(&self) -> bool {
        self.incidents.iter().any(|i| match i {
            Incident::Menu { at, lasting } => self.within(*at, *lasting),
            _ => false,
        })
    }

    fn within(&self, at: f32, lasting: f32) -> bool {
        (f64::from(at)..f64::from(at + lasting)).contains(&self.clock)
    }

    /// Presses a shift key; the game sees it after the input delay.
    pub fn press(&mut self, up: bool) {
        let lost = self.incidents.iter().any(|i| match i {
            Incident::KeysLost { at, lasting } => self.within(*at, *lasting),
            _ => false,
        });
        if !lost {
            self.keys.push_back((self.clock + f64::from(self.game.input_delay), up));
        }
    }

    /// Advances by [`TICK`]. Returns `true` if the player shifted by hand.
    pub fn advance(&mut self) -> bool {
        let menu = self.in_menu();
        let mut by_hand = false;
        let frozen = self.incidents.iter().any(|i| match i {
            Incident::Freeze { at, lasting } => self.within(*at, *lasting),
            _ => false,
        });
        if frozen {
            self.clock += f64::from(TICK);
            return false;
        }
        if !menu {
            self.body.env = (self.driver)(&self.body, TICK);
            self.body.advance(TICK);
        }
        self.clock += f64::from(TICK);

        let due = |at: f32, clock: f64| {
            let at = f64::from(at);
            clock >= at && clock - f64::from(TICK) < at
        };
        for i in &self.incidents {
            match *i {
                Incident::ManualShift { at, up } if due(at, self.clock) => {
                    self.body.shift(up);
                    by_hand = true;
                }
                Incident::Rewind { at, speed, gear } if due(at, self.clock) => {
                    let mut body = Body::new(self.body.spec.clone(), speed, gear);
                    body.time = self.body.time;
                    body.show_neutral = self.body.show_neutral;
                    self.body = body;
                }
                _ => {}
            }
        }
        while self.keys.front().is_some_and(|(at, _)| *at <= self.clock) {
            if let Some((_, up)) = self.keys.pop_front()
                && !menu
            {
                self.body.shift(up);
            }
        }

        if self.clock >= self.next_packet {
            let wobble = 1.0 + self.game.jitter * (self.rng.unit() * 2.0 - 1.0);
            self.next_packet = self.clock + f64::from(wobble / self.game.rate);
            if self.rng.unit() >= self.game.loss {
                let frame = if menu { Frame::default() } else { self.body.frame() };
                let at = self.clock + f64::from(self.game.telemetry_delay);
                self.in_flight.push_back((at, frame.encode_horizon()));
            }
        }
        by_hand
    }

    /// The next packet that has arrived by now.
    pub fn receive(&mut self) -> Option<[u8; Frame::HORIZON_LEN]> {
        self.in_flight.pop_front_if(|(at, _)| *at <= self.clock).map(|(_, p)| p)
    }
}

/// Runs a scenario from start to end as fast as possible.
pub fn simulate(
    vehicle: &Vehicle,
    scenario: Scenario,
    game: Game,
    cfg: Config,
    known: Option<CarProfile>,
) -> Outcome {
    let mut controller = Controller::new(cfg);
    controller.import_profiles(known);
    let mut sim = Simulation::new(vehicle, scenario, game);
    let mut metrics = Metrics::new(vehicle);
    let (mut samples, mut shifts) = (Vec::new(), Vec::<Shift>::new());
    let mut gear = sim.body.gear();
    let mut requested: Option<Reason> = None;
    let mut by_hand = false;
    let mut in_air = false;
    let mut pedals = [f32::INFINITY, f32::NEG_INFINITY];

    while !sim.is_over() {
        let before = sim.body.distance;
        by_hand |= sim.advance();
        let pedal = sim.body.env.throttle - sim.body.env.brake;
        pedals = [pedals[0].min(pedal), pedals[1].max(pedal)];
        if sim.body.distance < before {
            // A rewind moved the car; whatever gear it has now is no shift.
            gear = sim.body.gear();
        }
        if sim.body.gear() != gear {
            let to = sim.body.gear();
            let env = sim.body.env;
            shifts.push(Shift {
                time: sim.clock() as f32,
                from: gear,
                to,
                speed: sim.body.speed,
                rpm_after: if to == GEAR_REVERSE { 0.0 } else { vehicle.rpm(to, sim.body.speed) },
                throttle: env.throttle,
                brake: env.brake,
                lateral_g: env.lateral_g,
                airborne: std::mem::take(&mut in_air),
                pedal_travel: pedals[1] - pedals[0],
                reason: requested.take().unwrap_or_default(),
                by_driver: by_hand,
            });
            by_hand = false;
            pedals = [pedal, pedal];
            gear = to;
        }
        if !sim.in_menu() {
            metrics.observe(&sim.body, TICK);
        }

        while let Some(packet) = sim.receive() {
            let Ok(frame) = Frame::parse(&packet) else { continue };
            if let Some(r) = controller.step(&frame, sim.clock()) {
                requested = Some(controller.status().reason);
                // Nobody can tell a jump from a bump in the first instant.
                in_air = sim.body.air_time > 0.12;
                sim.press(r == Request::Up);
            }
            if frame.is_race_on {
                let s = controller.status();
                samples.push(Sample {
                    time: sim.clock() as f32,
                    speed: frame.speed,
                    rpm: frame.engine_rpm,
                    gear: frame.gear,
                    target: s.target,
                    throttle: frame.throttle,
                    brake: frame.brake,
                    lateral_g: s.signals.lateral_g,
                    grade: s.signals.grade,
                    accel: s.signals.accel,
                    sport: s.sport,
                    demand: s.demand,
                    reason: s.reason,
                });
            }
        }
    }
    metrics.finish(&sim.body, &shifts);
    Outcome {
        metrics,
        samples,
        shifts,
        profile: controller.current_profile(),
        final_gear: sim.body.gear(),
    }
}

/// Lets the controller get to know a car: a full-throttle run and a few laps.
pub fn familiarise(vehicle: &Vehicle, game: Game, cfg: Config) -> Option<CarProfile> {
    let mut known = None;
    for id in ["launch", "track"] {
        let scenario = crate::scenario::find(id)?;
        known = simulate(vehicle, scenario, game, cfg, known).profile;
    }
    known
}

/// Distance covered at full throttle by a driver who knows the torque curve
/// and shifts at the exact crossover: the yardstick for the launch scenario.
pub fn perfect_launch(vehicle: &Vehicle, duration: f32) -> f32 {
    // With spinning wheels it is not obvious whether to shift by the engine or
    // by road speed, so try both.
    [0.0, 0.5, 0.98]
        .map(|grip| launch_by_hand(vehicle, duration, grip))
        .into_iter()
        .fold(0.0, f32::max)
}

/// `grip`: share of the shift rpm the road speed must correspond to.
fn launch_by_hand(vehicle: &Vehicle, duration: f32, grip: f32) -> f32 {
    let mut body = Body::new(vehicle.clone(), 0.0, 1);
    body.env.throttle = 1.0;
    while body.time < f64::from(duration) {
        body.advance(TICK);
        let g = body.gear();
        if !body.is_shifting()
            && g < vehicle.top()
            && vehicle.rpm(g, body.speed) >= vehicle.best_upshift_rpm(g) * grip
            && body.rpm() >= vehicle.best_upshift_rpm(g)
        {
            body.shift(true);
        }
    }
    body.distance
}
