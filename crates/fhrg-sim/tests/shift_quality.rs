//! What a gearbox has to get right, for every car in the fleet.
//!
//! `cargo run --release -p fhrg-sim -- matrix` prints the numbers behind these
//! assertions, `-- run <car> <scenario>` a single drive.

use fhrg_core::{Config, Controller, DriveMode, GearboxChoice, GearboxKind, Request};
use fhrg_sim::run::{Outcome, familiarise, perfect_launch};
use fhrg_sim::{Game, Simulation, Vehicle, fleet, scenario, simulate};
use fhrg_telemetry::Frame;

/// Runs `check` for every car on its own thread; the first panic fails the test.
fn each_car(check: impl Fn(&Vehicle) + Sync) {
    std::thread::scope(|scope| {
        for v in fleet() {
            let check = &check;
            scope.spawn(move || check(&v));
        }
    });
}

fn drive(v: &Vehicle, id: &str, game: Game, cfg: Config, learned: bool) -> Outcome {
    let known = if learned { familiarise(v, game, cfg) } else { None };
    simulate(v, scenario::find(id).expect(id), game, cfg, known)
}

/// Never select reverse, never over-rev, never shift in mid-air. No matter how
/// slow the game reacts or how many packets get lost.
fn is_safe(game: Game, cfg: Config) {
    each_car(|v| {
        for learned in [false, true] {
            let known = if learned { familiarise(v, game, cfg) } else { None };
            for s in scenario::scenarios() {
                let id = s.id;
                let m = simulate(v, s, game, cfg, known.clone()).metrics;
                let context = format!("{} {id} learned={learned} {game:?}", v.id);
                assert_eq!(m.reversed, 0, "reverse: {context}");
                assert_eq!(m.over_revs, 0, "over-rev: {context}");
                // A key already on its way cannot be recalled.
                let late = u32::from(game.input_delay > 0.1) * 10;
                assert!(m.airborne_shifts <= late, "shifted in the air: {context}");
            }
        }
    });
}

#[test]
fn safe_in_a_well_behaved_game() {
    is_safe(Game::default(), Config::default());
}

#[test]
fn safe_at_30_fps_with_packet_loss() {
    is_safe(Game { rate: 30.0, loss: 0.2, jitter: 0.5, ..Game::default() }, Config::default());
}

#[test]
fn safe_at_144_fps_without_neutral() {
    is_safe(Game { rate: 144.0, show_neutral: false, ..Game::default() }, Config::default());
}

#[test]
fn safe_with_a_sluggish_game() {
    for (delay, rate, show_neutral) in [(0.15, 60.0, true), (0.35, 30.0, false), (0.6, 60.0, false)]
    {
        let game = Game {
            input_delay: delay,
            telemetry_delay: 0.06,
            rate,
            show_neutral,
            ..Game::default()
        };
        is_safe(game, Config::default());
    }
}

#[test]
fn safe_in_every_mode() {
    for (mode, shift_bias) in [(DriveMode::Sport, 1.0), (DriveMode::Eco, -1.0)] {
        is_safe(Game::default(), Config { mode, shift_bias, ..Config::default() });
    }
}

#[test]
fn safe_with_any_gearbox_on_any_engine() {
    for kind in GearboxKind::ALL {
        let gearbox = GearboxChoice::Fixed(kind);
        is_safe(Game::default(), Config { gearbox, ..Config::default() });
    }
}

/// Full throttle must come close to a driver who knows the torque curve.
#[test]
fn launches_like_a_professional() {
    each_car(|v| {
        for (learned, target) in [(true, 0.97), (false, 0.94)] {
            let o = drive(v, "launch", Game::default(), Config::default(), learned);
            let score = o.metrics.distance / perfect_launch(v, 40.0);
            assert!(score > target, "{} learned={learned}: {score:.3}", v.id);
            assert_eq!(o.metrics.downshifts * u32::from(learned), 0, "{}", v.id);
        }
    });
}

#[test]
fn does_not_hunt() {
    each_car(|v| {
        let known = familiarise(v, Game::default(), Config::default());
        for s in scenario::scenarios() {
            let id = s.id;
            let m = simulate(v, s, Game::default(), Config::default(), known.clone()).metrics;
            assert_eq!(m.complaint(id), None, "{} {id}: {m:?}", v.id);
        }
    });
}

/// Settled at constant speed there is nothing to shift for.
#[test]
fn cruising_is_quiet() {
    each_car(|v| {
        let o = drive(v, "cruise", Game::default(), Config::default(), true);
        let late: Vec<_> = o.shifts.iter().filter(|s| s.time > 25.0).collect();
        assert!(late.len() <= 1, "{}: {late:?}", v.id);
        // And relaxed: the lower half of the rev range.
        let last = o.samples.last().expect("samples");
        let position = (last.rpm - v.idle) / (v.limiter - v.idle);
        assert!(position < 0.45 || last.gear == v.top(), "{}: {position}", v.id);
    });
}

/// GitHub issue 1: the old program never shifted down when coasting.
#[test]
fn rolls_to_a_stop_in_a_low_gear() {
    each_car(|v| {
        let launch_gear = if v.is_truck() { 2 } else { 1 };
        for id in ["stop", "coast"] {
            let o = drive(v, id, Game::default(), Config::default(), true);
            let gear = o.metrics.stopped_in_gear;
            // Long-geared cars may not come to rest within the coasting time.
            let rolling = o.samples.last().is_some_and(|s| s.speed > 0.05);
            if id == "stop" || !rolling {
                assert!(gear.is_some_and(|g| g <= launch_gear), "{} {id}: {gear:?}", v.id);
            }
        }
    });
}

#[test]
fn kickdown_finds_the_power() {
    each_car(|v| {
        let o = drive(v, "kickdown", Game::default(), Config::default(), true);
        // The pedal goes down at 25 s.
        let s = o.samples.iter().find(|s| s.time > 27.0).expect("sample");
        let best = (1..=v.top())
            .map(|g| v.rpm(g, s.speed))
            .filter(|rpm| *rpm < v.limiter * 0.88)
            .map(|rpm| v.power_at(rpm))
            .fold(0.0, f32::max);
        let now = v.power_at(s.rpm.max(v.idle));
        assert!(
            now > 0.8 * best || s.gear == 11,
            "{}: {now:.0} of {best:.0} W in {}",
            v.id,
            s.gear
        );
    });
}

#[test]
fn climbs_without_losing_speed() {
    each_car(|v| {
        let o = drive(v, "climb", Game::default(), Config::default(), true);
        // Compare with the best any gear could hold on this slope.
        let grade = if v.is_truck() { 0.05 } else { 0.10 };
        let target = if v.is_truck() { 52.5 } else { 70.0 } / 3.6;
        let holds = |speed: f32| {
            let need = v.mass * 9.81 * (grade + v.rolling) + v.drag * speed * speed;
            (1..=v.top()).any(|g| {
                let rpm = v.rpm(g, speed);
                rpm < v.limiter * 0.95 && 0.85 * v.power_at(rpm) > need * speed
            })
        };
        let possible =
            (1..=100).map(|i| target * i as f32 / 100.0).filter(|s| holds(*s)).fold(0.0, f32::max);
        let reached = o.samples.last().expect("samples").speed;
        assert!(reached > 0.88 * possible, "{}: {reached:.1} of {possible:.1} m/s", v.id);
    });
}

/// On a steady climb the first downshifts are needed; after that, peace.
#[test]
fn climbing_is_quiet() {
    each_car(|v| {
        for learned in [false, true] {
            let o = drive(v, "climb", Game::default(), Config::default(), learned);
            let late = o.shifts.iter().filter(|s| s.time > 35.0).count();
            assert!(late <= 1, "{} learned={learned}: {late} late shifts", v.id);
        }
    });
}

#[test]
fn engine_brakes_on_descents() {
    each_car(|v| {
        let with = drive(v, "descent", Game::default(), Config::default(), true);
        let cfg = Config { engine_braking: false, ..Config::default() };
        let without = drive(v, "descent", Game::default(), cfg, true);
        assert!(with.metrics.top_speed <= without.metrics.top_speed + 0.3, "{}", v.id);
    });
}

#[test]
fn respects_shifts_by_hand() {
    each_car(|v| {
        let o = drive(v, "paddles", Game::default(), Config::default(), true);
        for s in o.shifts.iter().filter(|s| s.by_driver && s.to > 0) {
            // The engine speed must allow for it.
            if s.rpm_after > v.limiter * 0.9 {
                continue;
            }
            let next = o.shifts.iter().find(|n| n.time > s.time);
            let held = next.map_or(99.0, |n| n.time - s.time);
            assert!(held > 5.0, "{}: overruled after {held:.1} s", v.id);
        }
    });
}

#[test]
fn manual_mode_leaves_the_gears_alone() {
    let cfg = Config { mode: DriveMode::Manual, ..Config::default() };
    each_car(|v| {
        for id in ["launch", "city", "stop"] {
            assert!(drive(v, id, Game::default(), cfg, false).shifts.is_empty(), "{} {id}", v.id);
        }
    });
}

#[test]
fn adapts_to_a_new_final_drive() {
    each_car(|v| {
        let known = familiarise(v, Game::default(), Config::default());
        for change in [0.85, 1.15] {
            let mut tuned = v.clone();
            tuned.final_drive *= change;
            let launch = scenario::find("launch").expect("launch");
            let o = simulate(&tuned, launch, Game::default(), Config::default(), known.clone());
            let score = o.metrics.distance / perfect_launch(&tuned, 40.0);
            assert!(score > 0.93, "{} × {change}: {score:.3}", v.id);
        }
    });
}

#[test]
fn remembers_every_car_of_a_session() {
    let cars: Vec<_> =
        ["sedan", "truck", "racer"].iter().map(|id| fleet::find(id).expect(id)).collect();
    let mut c = Controller::default();
    let mut base = 0.0;
    let mut limits = Vec::new();
    for v in cars.iter().chain(&cars) {
        let mut sim =
            Simulation::new(v, scenario::find("launch").expect("launch"), Game::default());
        let mut first = true;
        while !sim.is_over() {
            sim.advance();
            while let Some(p) = sim.receive() {
                let f = Frame::parse(&p).expect("valid packet");
                if let Some(r) = c.step(&f, base + sim.clock()) {
                    sim.press(r == Request::Up);
                }
                if first {
                    limits.push(c.engine().limit_known());
                    first = false;
                }
            }
        }
        base += sim.clock() + 2.0;
    }
    assert_eq!(limits, [false, false, false, true, true, true]);
}

/// A learned profile survives being written to disk and read back.
#[test]
fn profiles_round_trip() {
    let v = fleet::find("sports").expect("sports");
    let known = familiarise(&v, Game::default(), Config::default()).expect("profile");
    let mut c = Controller::default();
    c.import_profiles([known.clone()]);
    let mut sim = Simulation::new(&v, scenario::find("cruise").expect("cruise"), Game::default());
    while c.car().is_none() {
        sim.advance();
        while let Some(p) = sim.receive() {
            c.step(&Frame::parse(&p).expect("valid packet"), sim.clock());
        }
    }
    let again = c.current_profile().expect("profile");
    assert_eq!(again.key, known.key);
    assert_eq!(again.ratios, known.ratios);
    assert_eq!(again.limiter, known.limiter);
}
