//! Drives in which something goes wrong: lost key presses, a game that hangs,
//! swapped keys, ice. Each of these once left a car in the wrong gear.

use fhrg_core::{CarProfile, Config, Controller, Fault, Request};
use fhrg_sim::run::familiarise;
use fhrg_sim::scenario::Incident;
use fhrg_sim::vehicle::Body;
use fhrg_sim::{Game, Pedals, Scenario, Simulation, Vehicle, fleet};
use fhrg_telemetry::{Frame, GEAR_REVERSE};

type Foot = fn(f32, &Body) -> Pedals;

fn gas(throttle: f32) -> Pedals {
    Pedals { throttle, ..Pedals::default() }
}

/// Just enough pedal for `kmh`.
fn hold(car: &Body, kmh: f32) -> Pedals {
    gas(((kmh / 3.6 - car.speed) * 0.15 + 0.12).clamp(0.0, 0.6))
}

fn car(id: &str) -> Vehicle {
    fleet::find(id).expect(id)
}

fn known(v: &Vehicle) -> Option<CarProfile> {
    familiarise(v, Game::default(), Config::default())
}

struct Drive {
    sim: Simulation,
    controller: Controller,
    swapped: bool,
    /// When, from, to.
    shifts: Vec<(f32, u8, u8)>,
}

impl Drive {
    fn new(v: &Vehicle, known: Option<CarProfile>, game: Game, foot: Foot) -> Self {
        let road = Scenario {
            id: "mishap",
            name: "",
            duration: f32::INFINITY,
            start: |_| (0.0, 1),
            driver: |_| Box::new(|_, _| Pedals::default()),
            incidents: |_| Vec::new(),
        };
        let mut controller = Controller::new(Config::default());
        controller.import_profiles(known);
        let mut sim = Simulation::new(v, road, game);
        sim.driver = Box::new(move |car, _| foot(car.time as f32, car));
        Self { sim, controller, swapped: false, shifts: Vec::new() }
    }

    fn rolling(mut self, kmh: f32, gear: u8) -> Self {
        let neutral = self.sim.body.show_neutral;
        self.sim.body = Body::new(self.sim.body.spec.clone(), kmh / 3.6, gear);
        self.sim.body.show_neutral = neutral;
        self
    }

    fn with(mut self, incident: Incident) -> Self {
        self.sim.incidents.push(incident);
        self
    }

    fn until(&mut self, end: f32) -> &mut Self {
        while self.sim.clock() < f64::from(end) {
            let before = self.sim.body.gear();
            self.sim.advance();
            let after = self.sim.body.gear();
            if after != before {
                self.shifts.push((self.sim.clock() as f32, before, after));
            }
            while let Some(packet) = self.sim.receive() {
                let frame = Frame::parse(&packet).expect("a packet of our own");
                if let Some(r) = self.controller.step(&frame, self.sim.clock()) {
                    self.sim.press((r == Request::Up) != self.swapped);
                }
            }
        }
        self
    }

    fn gear(&self) -> u8 {
        self.sim.body.gear()
    }

    fn kmh(&self) -> f32 {
        self.sim.body.speed * 3.6
    }

    fn reversed(&self) -> usize {
        self.shifts.iter().filter(|s| s.2 == GEAR_REVERSE).count()
    }

    fn fault(&self) -> Option<Fault> {
        self.controller.status().fault
    }
}

/// Runs `check` for every car on its own thread; the first panic fails the test.
fn each_car(check: impl Fn(&Vehicle) + Sync) {
    std::thread::scope(|scope| {
        for v in fleet() {
            let check = &check;
            scope.spawn(move || check(&v));
        }
    });
}

/// The shift keys do nothing for a moment. That must not look like the end of
/// the gearbox, and least of all be remembered as such.
#[test]
fn lost_key_presses_do_not_shorten_the_gearbox() {
    each_car(|v| {
        let known = known(v);
        for profile in [None, known] {
            let drive =
                || Drive::new(v, profile.clone(), Game::default(), |_, car| hold(car, 80.0));
            let usual = drive().until(80.0).gear();
            for at in [1.0, 3.0, 5.0, 8.0, 12.0] {
                for lasting in [1.3, 2.5, 5.0] {
                    let mut d = drive().with(Incident::KeysLost { at, lasting });
                    d.until(80.0);
                    let context = format!("{} at {at} for {lasting} s", v.id);
                    assert!(d.gear() + 1 >= usual, "{context}: {} not {usual}", d.gear());
                    assert_eq!(d.fault(), None, "{context}");
                }
            }
        }
    });
}

/// But keys that never work again are reported.
#[test]
fn dead_keys_are_reported() {
    for id in ["sedan", "sports", "ev2"] {
        let v = car(id);
        let mut d = Drive::new(&v, known(&v), Game::default(), |t, _| gas(0.5 + 0.01 * t))
            .with(Incident::KeysLost { at: 0.0, lasting: 100.0 });
        assert_eq!(d.until(30.0).fault(), Some(Fault::NoResponse), "{id}");
    }
}

/// Second to first is on its way when the game hangs. Asking again afterwards
/// would select reverse.
#[test]
fn a_hanging_game_does_not_lead_to_reverse() {
    each_car(|v| {
        if v.top() < 3 {
            return;
        }
        for (input_delay, show_neutral) in [(0.03, true), (0.08, false), (0.15, false)] {
            let game = Game { input_delay, show_neutral, ..Game::default() };
            for i in 0..30 {
                let at = 3.0 + 0.2 * i as f32;
                let foot: Foot = |t, _| match t {
                    ..3.0 => gas(0.3),
                    _ => Pedals { brake: 0.6, ..Pedals::default() },
                };
                let mut d = Drive::new(v, None, game, foot)
                    .rolling(90.0, 3)
                    .with(Incident::Freeze { at, lasting: 0.6 });
                assert_eq!(d.until(12.0).reversed(), 0, "{} {game:?} hangs at {at}", v.id);
            }
        }
    });
}

#[test]
fn swapped_keys_select_reverse_once_at_most() {
    let foot: Foot = |t, _| match t % 10.0 {
        ..7.0 => gas(0.5),
        _ => Pedals { brake: 0.5, ..Pedals::default() },
    };
    let mut d = Drive::new(&car("sedan"), None, Game::default(), foot);
    d.swapped = true;
    for i in 0..4 {
        let at = 9.0 + 10.0 * i as f32;
        d.sim.incidents.push(Incident::ManualShift { at, up: true });
    }
    d.until(40.0);
    assert_eq!(d.fault(), Some(Fault::Swapped));
    assert!(d.reversed() <= 1, "{:?}", d.shifts);

    // Once they are assigned correctly, it goes on.
    d.swapped = false;
    d.controller.keys_changed();
    d.until(47.0);
    assert_eq!(d.fault(), None);
    assert!(d.gear() >= 2, "{:?}", d.shifts);
}

#[test]
fn a_hanging_game_does_not_swap_the_keys_back() {
    let foot: Foot = |t, _| match t % 10.0 {
        ..7.0 => gas(0.5),
        _ => Pedals { brake: 0.5, ..Pedals::default() },
    };
    let mut d = Drive::new(&car("sedan"), None, Game::default(), foot)
        .with(Incident::ManualShift { at: 9.0, up: true })
        .with(Incident::Freeze { at: 12.0, lasting: 0.6 });
    d.swapped = true;
    d.until(29.0);
    assert_eq!(d.reversed(), 1, "{:?}", d.shifts);

    // Fixed in a menu during which nothing arrives.
    d.sim.incidents.push(Incident::Freeze { at: 29.0, lasting: 8.0 });
    d.until(37.0);
    d.swapped = false;
    d.until(47.0);
    assert!(d.gear() >= 2, "{:?}", d.shifts);
}

/// The last gear is no broken key, not even in a car with a single one.
#[test]
fn top_speed_is_not_a_fault() {
    each_car(|v| {
        for profile in [None, known(v)] {
            let mut d = Drive::new(v, profile, Game::default(), |_, _| gas(1.0));
            for second in 1..=120 {
                let fault = d.until(second as f32).fault();
                // The first refused shift of an unknown car may still be either.
                assert!(second < 60 || fault.is_none(), "{} at {second} s: {fault:?}", v.id);
            }
        }
    });
}

/// A keyboard knows only full throttle and none.
#[test]
fn tapping_the_throttle_does_not_shift_all_the_time() {
    let foot: Foot = |t, car| {
        let limit = if car.spec.id == "hothatch" { 80.0 } else { 95.0 };
        gas(if t % 0.7 < 0.35 && car.speed * 3.6 < limit { 1.0 } else { 0.0 })
    };
    for id in ["sedan", "sports", "hothatch"] {
        let v = car(id);
        let mut d = Drive::new(&v, known(&v), Game::default(), foot).rolling(90.0, 4);
        d.until(60.0);
        assert!(d.shifts.len() <= 8, "{id}: {:?}", d.shifts);
    }
}

/// Wheelspin uses up a gear at a low road speed. On tarmac it is good again.
#[test]
fn kicks_down_after_snow() {
    let foot: Foot = |t, car| match t {
        ..8.0 => Pedals { grip: 0.35, ..gas(1.0) },
        ..40.0 if car.speed * 3.6 > 65.0 => Pedals { brake: 0.25, ..Pedals::default() },
        ..40.0 => hold(car, 60.0),
        _ => gas(1.0),
    };
    for (id, kmh) in [("sports", 145.0), ("tuned", 150.0), ("hothatch", 115.0)] {
        let v = car(id);
        let mut d = Drive::new(&v, known(&v), Game::default(), foot);
        d.until(46.0);
        assert!(d.kmh() > kmh, "{id}: {:.0} km/h, {:?}", d.kmh(), d.shifts);
    }
}

/// Lifting for a moment on a loose surface is no reason to try the gear again
/// that has just spun the wheels.
#[test]
fn lifting_on_dirt_does_not_shift_all_the_time() {
    let foot: Foot =
        |t, _| Pedals { grip: 0.55, lateral_g: 0.4, ..gas(if t % 2.0 < 1.5 { 1.0 } else { 0.1 }) };
    for id in ["tuned", "racer", "hothatch"] {
        let v = car(id);
        let mut d = Drive::new(&v, known(&v), Game::default(), foot);
        d.until(60.0);
        assert!(d.shifts.len() <= 12, "{id}: {:?}", d.shifts);
    }
}

#[test]
fn does_not_overrun_the_engine_downhill() {
    let foot: Foot = |t, car| match t {
        ..5.0 => hold(car, 45.0),
        _ => Pedals { grade: -0.18 * ((t - 5.0) / 3.0).min(1.0), ..Pedals::default() },
    };
    for id in ["city", "sedan", "sports", "hothatch"] {
        let v = car(id);
        let mut d = Drive::new(&v, known(&v), Game::default(), foot).rolling(45.0, 2);
        for i in 0..350 {
            d.until(5.0 + 0.1 * i as f32);
            let revs = d.sim.body.rpm() / v.limiter;
            assert!(revs < 1.04 || d.gear() == v.top(), "{id}: {revs:.2} {:?}", d.shifts);
        }
    }
}

/// The menu is where the player assigns the missing keys. Some games send
/// zeroed frames there, others nothing at all.
#[test]
fn goes_on_as_soon_as_the_keys_work() {
    let foot: Foot = |t, _| if t < 100.0 { gas(0.6) } else { gas(1.0) };
    each_car(|v| {
        if v.top() < 2 {
            return;
        }
        for profile in [None, known(v)] {
            for dead in [45.0, 120.0, 240.0] {
                let (at, lasting) = (dead - 8.0, 8.0);
                for menu in [Incident::Menu { at, lasting }, Incident::Freeze { at, lasting }] {
                    let mut d = Drive::new(v, profile.clone(), Game::default(), foot)
                        .with(Incident::KeysLost { at: 0.0, lasting: dead })
                        .with(menu);
                    d.until(dead + 15.0);
                    assert!(d.gear() > 1, "{} {menu:?}: {:?}", v.id, d.shifts);
                }
            }
        }
    });
}

#[test]
fn flooring_the_pedal_ends_the_hold_after_a_shift_by_hand() {
    let foot: Foot = |t, _| match t {
        ..3.0 => gas(0.3),
        ..6.0 => Pedals { brake: 0.6, ..Pedals::default() },
        _ => gas(1.0),
    };
    let v = car("sedan");
    let mut d = Drive::new(&v, known(&v), Game::default(), foot)
        .rolling(108.0, 5)
        .with(Incident::ManualShift { at: 5.3, up: false });
    d.until(7.0);
    let kickdown = d.shifts.iter().any(|(at, from, to)| *at > 6.0 && to < from);
    assert!(kickdown, "{:?}", d.shifts);
}

#[test]
fn is_in_first_before_the_handbrake_is_released() {
    let foot: Foot = |t, _| match t {
        ..3.0 => gas(0.3),
        _ => Pedals { handbrake: 1.0, ..Pedals::default() },
    };
    let v = car("sedan");
    let mut d = Drive::new(&v, known(&v), Game::default(), foot).rolling(90.0, 5);
    assert_eq!(d.until(12.0).gear(), 1, "{:?}", d.shifts);
}
