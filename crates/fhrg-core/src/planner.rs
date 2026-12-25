use crate::engine::EngineMap;
use crate::ratios::{GearRatios, MAX_GEARS};
use crate::traits::Behaviour;

/// Why the planner prefers a gear, or why the controller is not following it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reason {
    /// The current gear is the best one.
    #[default]
    Steady,
    // Upshifts
    /// A higher gear covers the demand at lower rpm.
    Economy,
    /// The next gear makes more power at this speed.
    MorePowerAbove,
    /// The engine is about to hit the limiter.
    Limiter,
    // Downshifts
    /// The driver asks for more power than this gear can make.
    Kickdown,
    /// The engine is turning too slowly for the load.
    Lugging,
    /// Preparing the exit while braking.
    Braking,
    /// Engine braking on a descent.
    Descent,
    /// Rolling to a stop.
    Launch,
    // Holds
    Cornering,
    Coasting,
    WheelSlip,
    Airborne,
    Handbrake,
    /// A gear change just happened; let it settle.
    Settling,
    /// The driver shifted by hand.
    ManualHold,
}

impl Reason {
    /// `true` when the controller is deliberately not following the planner.
    pub fn is_hold(self) -> bool {
        matches!(
            self,
            Self::Cornering
                | Self::Coasting
                | Self::WheelSlip
                | Self::Airborne
                | Self::Handbrake
                | Self::Settling
                | Self::ManualHold
        )
    }
}

/// The situation a gear is chosen for.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Situation {
    pub gear: u8,
    /// Rotation of the driven wheels without slip, rad/s.
    pub wheel_speed: f32,
    /// Accelerator pedal, 0..=1.
    pub pedal: f32,
    /// Share of peak power that is any use, 1 unless the wheels spin.
    pub traction: f32,
    /// 0..=1
    pub sport: f32,
    /// 0..=1
    pub brake: f32,
    /// Share of peak power needed to hold the speed.
    pub hold: f32,
    /// Throttle closed.
    pub coasting: bool,
    /// Extra engine braking wanted, 0..=1.
    pub descent: f32,
    /// How often the upshift from this gear had to be taken back lately, 0..=3.
    pub regret: f32,
    /// Growth of road speed, 1/s.
    pub growth: f32,
    /// Seconds of lead: the wheel speed is extrapolated by this much.
    pub lead: f32,
    /// rad/s²
    pub wheel_accel: f32,
}

/// What a gear would mean right now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GearEstimate {
    pub rpm: f32,
    /// Share of peak power available at full throttle.
    pub power: f32,
    /// Lower is better; infinite when the gear is not allowed.
    pub cost: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Plan {
    pub gear: u8,
    pub reason: Reason,
    /// How much better the chosen gear is than the current one.
    pub gain: f32,
    pub estimates: [GearEstimate; MAX_GEARS],
}

/// Cost of one full unit of missing power, in the same units as one full rev
/// range away from the preferred rpm.
const POWER_WEIGHT: f32 = 3.0;
const LUG_WEIGHT: f32 = 8.0;

/// Picks the gear with the lowest cost.
///
/// Every gear gets a price made of four terms:
///
/// 1. **Power** – how far it falls short of what the driver asks for (or, on a
///    climb, of what it takes to hold the speed).
/// 2. **Revs** – distance from the rpm that suits the driver's mood. Fades out
///    as the demand approaches full power, where only power counts.
/// 3. **Lugging** – steep penalty below the engine's comfortable range.
/// 4. **Shifting** – every change has to be worth it.
///
/// At full throttle this reduces to the classic tractive force crossover, at
/// light throttle to the lowest rpm that still covers the demand. There is no
/// per-car shift table, and skipping gears needs no special case.
pub(crate) fn plan(s: &Situation, e: &EngineMap, r: &GearRatios, b: &Behaviour) -> Plan {
    let mut out = Plan { gear: s.gear, ..Plan::default() };
    let top = r.top().unwrap_or(MAX_GEARS as u8).min(MAX_GEARS as u8);
    if s.gear == 0 || s.gear > top || r.ratio(s.gear).is_none() {
        return out;
    }

    let lowest = s.gear.saturating_sub(b.skip_down.max(1)).max(1);
    // Do not plan further than one gear into the unknown.
    let highest = (s.gear + b.skip_up.max(1)).min(top);
    let peak = e.peak_power().max(1e-3);
    let wheel_now = s.wheel_speed.max(0.0);
    let wheel = (wheel_now + s.wheel_accel * s.lead).max(0.0);

    let mut feasible = [false; MAX_GEARS];
    let mut best_power = 0.0_f32;
    for g in 1..=top {
        let i = usize::from(g - 1);
        let Some(k) = r.ratio(g) else { continue };
        let rpm = (k * wheel).max(e.idle());
        out.estimates[i] = GearEstimate { rpm, power: e.power(rpm) / peak, cost: f32::INFINITY };
        if g < lowest || g > highest {
            continue;
        }
        feasible[i] = if g > s.gear {
            // Skipping two gears up needs both ratios to be measured.
            g == s.gear + 1 || r.is_known(g)
        } else if g == s.gear {
            k * wheel < e.upshift_ceiling() || g == top
        } else {
            // The faster of now and then: braking lowers the wheel speed, but
            // the shift may complete before it has.
            let rpm = k * wheel.max(wheel_now);
            let margin = if r.is_known(g) { 1.0 } else { 0.85 };
            // Under power the revs go on rising: a gear that would run out
            // within moments is not worth two shifts.
            let powered = if s.pedal > 0.3 {
                0.95 / (1.0 + 1.5 * s.growth.max(0.0))
            } else {
                0.86 + 0.08 * s.sport
            };
            rpm < e.downshift_ceiling() * margin * powered
        };
        if feasible[i] {
            best_power = best_power.max(out.estimates[i].power);
        }
    }

    // Demand beyond what any gear offers is meaningless.
    let demand = |gamma: f32| {
        if s.coasting { 0.0 } else { pedal_to_demand(s.pedal, gamma).min(s.traction).max(s.hold) }
    };
    let want = demand(b.gamma);
    // Pressing the pedal a little further is the driver's first answer to a
    // lack of power; it takes a clear statement to get a lower gear.
    let kick_gamma = b.gamma + b.kick * (1.0 - 0.6 * s.sport);
    let insist = demand(kick_gamma);
    let full = want.clamp(0.0, 1.0);
    let load_lug = b.lug * (1.0 + 0.9 * full);
    let rev_target = {
        let mood = b.rev_calm + (b.rev_sport - b.rev_calm) * s.sport * (0.35 + 0.65 * full);
        let braking = b.rev_calm
            + (b.rev_brake - b.rev_calm).max(0.0)
                * (s.brake * 1.3).min(1.0)
                * (0.35 + 0.65 * s.sport);
        let base = if s.brake > 0.03 { braking } else { mood };
        (base.max(b.lug * 1.08)).max(s.descent * 0.55)
    };
    // Full demand: only power matters.
    let rev_weight = (1.0 - full * full).max(0.0);

    let stopping = r.ratio(b.launch_gear).is_some_and(|k| k * wheel < e.idle() * 0.9);

    let price = |g: u8| -> f32 {
        let i = usize::from(g - 1);
        if !feasible[i] {
            return f32::INFINITY;
        }
        let est = out.estimates[i];
        // Unclamped, so that a stalling gear reads as worse than an idling one.
        let locked_rpm = r.ratio(g).unwrap_or(0.0) * wheel;
        let x = e.position(locked_rpm);
        // The current gear gets the benefit of the doubt, a higher one has to
        // bring a margin. The gap between the two is the hysteresis.
        let (need, lug) = match g.cmp(&s.gear) {
            std::cmp::Ordering::Equal => (insist * (1.0 - b.tolerance), load_lug * 0.82),
            std::cmp::Ordering::Greater => {
                let reserve = b.reserve * (1.0 - full) * (1.0 + s.regret) + 0.03;
                // To hold a speed takes `hold`, whatever the gear, but the
                // pedal gets less effective in a higher one. The driver ends up
                // at pedal = hold / power, which reads as a demand of
                // pedal^kick_gamma; if that exceeds what the gear has to offer, the
                // downshift is already programmed. Solved for power:
                let hold = s.hold.powf(kick_gamma / (1.0 + kick_gamma)) * (1.03 + 0.08 * s.regret);
                // The pedal it takes up there also raises the lugging limit.
                let pressed = (s.hold / est.power.max(0.02)).min(1.0).powf(b.gamma).max(full);
                ((want * (1.0 + reserve)).max(hold), b.lug * (1.0 + 0.9 * pressed) * 1.15)
            }
            std::cmp::Ordering::Less => (insist, load_lug),
        };
        let short = (need.min(best_power) - est.power).max(0.0);
        let mut cost = POWER_WEIGHT * short + LUG_WEIGHT * (lug - x).max(0.0);
        let dist = x - rev_target;
        cost += rev_weight * if dist > 0.0 { dist } else { -0.7 * dist };
        // Close to standstill every gear is far below idle and they all look
        // alike; get ready to pull away.
        if stopping && g > b.launch_gear {
            cost += 0.5 * f32::from(g - b.launch_gear);
        }
        // Starting in a higher gear than first, if the gearbox does so.
        if g < b.launch_gear && s.gear != g && full < 0.8 {
            cost += 1.0;
        }
        if g != s.gear {
            let steps = f32::from(g.abs_diff(s.gear));
            let doubt = if g > s.gear { 1.0 + 1.5 * s.regret } else { 1.0 };
            let fixed = b.shift_cost * doubt;
            // At full throttle even a small gain is worth taking.
            cost += fixed * (1.0 + 0.4 * (steps - 1.0)) * (1.0 - 0.6 * full);
        }
        cost
    };

    let costs: [f32; MAX_GEARS] = std::array::from_fn(|i| {
        let g = i as u8 + 1;
        if g < lowest || g > highest { f32::INFINITY } else { price(g) }
    });
    for (est, c) in out.estimates.iter_mut().zip(costs) {
        est.cost = c;
    }

    let current = costs[usize::from(s.gear - 1)];
    let mut best = s.gear;
    let mut best_cost = current;
    for g in lowest..=highest {
        let c = costs[usize::from(g - 1)];
        if c < best_cost {
            best = g;
            best_cost = c;
        }
    }
    out.gear = best;
    out.gain = if best_cost.is_finite() { (current - best_cost).min(10.0) } else { 0.0 };
    out.reason = explain(s, e, &out, load_lug, insist);
    out
}

/// The pedal is not a power lever: the first half asks for much less than half.
pub(crate) fn pedal_to_demand(pedal: f32, gamma: f32) -> f32 {
    if pedal > 0.97 { 1.0 } else { pedal.max(0.0).powf(gamma) }
}

fn explain(s: &Situation, e: &EngineMap, p: &Plan, lug: f32, demand: f32) -> Reason {
    let now = p.estimates[usize::from(s.gear - 1)];
    if p.gear > s.gear {
        if now.cost.is_infinite() {
            Reason::Limiter
        } else if demand > 0.8 {
            Reason::MorePowerAbove
        } else {
            Reason::Economy
        }
    } else if p.gear < s.gear {
        if now.rpm <= e.idle() * 1.02 && demand < 0.1 {
            Reason::Launch
        } else if s.brake > 0.03 {
            Reason::Braking
        } else if s.descent > 0.0 && s.coasting {
            Reason::Descent
        } else if now.power < demand * 0.97 && demand > 0.25 {
            Reason::Kickdown
        } else if e.position(now.rpm) < lug {
            Reason::Lugging
        } else {
            Reason::Kickdown
        }
    } else {
        Reason::Steady
    }
}

/// One row of the shift map: speeds in m/s for a fixed pedal position.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShiftMapRow {
    /// Pedal position, 0..=1.
    pub pedal: f32,
    /// `up[g - 1]`: speed at which gear g shifts up.
    pub up: Vec<Option<f32>>,
    /// `down[g - 1]`: speed at which gear g shifts down.
    pub down: Vec<Option<f32>>,
}

/// The planner's decisions on level road, tabulated like a workshop manual
/// would print them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShiftMap {
    pub rows: Vec<ShiftMapRow>,
    pub gears: u8,
}

pub(crate) fn shift_map(
    e: &EngineMap,
    r: &GearRatios,
    b: &Behaviour,
    sport: f32,
    radius: f32,
    rows: usize,
) -> ShiftMap {
    let gears = r
        .top()
        .unwrap_or_else(|| (1..=MAX_GEARS as u8).rev().find(|g| r.is_known(*g)).unwrap_or(0));
    let mut map = ShiftMap { rows: Vec::with_capacity(rows), gears };
    if gears < 2 {
        return map;
    }
    for i in 0..rows {
        let pedal = (i as f32 + 1.0) / rows as f32;
        let mut row = ShiftMapRow { pedal, up: vec![], down: vec![] };
        for g in 1..=gears {
            let Some(k) = r.ratio(g) else { break };
            let at = |wheel: f32| {
                let s = Situation {
                    gear: g,
                    wheel_speed: wheel,
                    pedal,
                    traction: 1.0,
                    sport: sport.max(pedal * pedal),
                    ..Situation::default()
                };
                plan(&s, e, r, b).gear
            };
            let max = e.max() / k;
            const STEPS: usize = 80;
            let speeds = |n: usize| max * n as f32 / STEPS as f32;
            let up = (1..=STEPS).map(speeds).find(|w| at(*w) > g);
            let down = (1..=STEPS).rev().map(speeds).find(|w| at(*w) < g);
            row.up.push(up.filter(|_| g < gears).map(|w| w * radius));
            row.down.push(down.map(|w| w * radius));
        }
        map.rows.push(row);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, DriveMode};
    use crate::traits::{EngineKind, GearboxKind};

    struct Car {
        engine: EngineMap,
        ratios: GearRatios,
        gears: u8,
    }

    fn car(kind: EngineKind, idle: f32, max: f32, gears: &[f32]) -> Car {
        let mut engine = EngineMap::new(kind, idle, max);
        let curve: Vec<_> = (0..40)
            .map(|i| {
                let x = i as f32 / 39.0;
                (idle + (max - idle) * x, 400.0 * kind.prior(x))
            })
            .collect();
        engine.import(&curve, Some(max * 0.94));
        let mut ratios = GearRatios::default();
        let table: Vec<_> = gears.iter().map(|k| Some(*k)).collect();
        ratios.import(&table, Some(gears.len() as u8), Some(0.33));
        Car { engine, ratios, gears: gears.len() as u8 }
    }

    fn fleet() -> Vec<Car> {
        let hz = 60.0 / std::f32::consts::TAU;
        let r = |v: &[f32]| v.iter().map(|g| g * hz).collect::<Vec<_>>();
        vec![
            car(EngineKind::Turbo, 750.0, 6500.0, &r(&[15.0, 9.4, 6.3, 5.0, 3.9, 3.0, 2.5, 1.95])),
            car(
                EngineKind::NaturallyAspirated,
                900.0,
                9000.0,
                &r(&[14.0, 9.5, 7.2, 5.8, 4.8, 4.0, 3.4]),
            ),
            car(EngineKind::LowRev, 700.0, 5200.0, &r(&[9.5, 5.6, 3.7])),
            car(
                EngineKind::HeavyDiesel,
                600.0,
                2500.0,
                &r(&[26.0, 18.0, 13.0, 9.6, 7.1, 5.4, 4.2, 3.3]),
            ),
            car(
                EngineKind::NaturallyAspirated,
                1500.0,
                12000.0,
                &r(&[17.0, 13.0, 10.5, 8.8, 7.6, 6.6]),
            ),
        ]
    }

    fn situations(c: &Car) -> impl Iterator<Item = Situation> + '_ {
        let max_wheel = c.engine.max() / c.ratios.ratio(c.gears).unwrap();
        (1..=c.gears).flat_map(move |gear| {
            (0..60).flat_map(move |v| {
                (0..=10).flat_map(move |d| {
                    [0.0, 0.5, 1.0].into_iter().map(move |sport| Situation {
                        gear,
                        wheel_speed: max_wheel * v as f32 / 60.0,
                        pedal: d as f32 / 10.0,
                        traction: 1.0,
                        sport,
                        ..Situation::default()
                    })
                })
            })
        })
    }

    /// In an unchanged situation a decision must be final: following the plan
    /// has to lead to a gear the planner is content with.
    #[test]
    fn never_oscillates_in_a_steady_situation() {
        for mode in DriveMode::ALL {
            for gearbox in GearboxKind::ALL {
                for c in fleet() {
                    let cfg = Config { mode, ..Config::default() };
                    let b = Behaviour::new(&cfg, gearbox, c.engine.kind());
                    for start in situations(&c) {
                        let mut s = start;
                        let mut direction = 0;
                        for _ in 0..12 {
                            let p = plan(&s, &c.engine, &c.ratios, &b);
                            if p.gear == s.gear {
                                break;
                            }
                            let d = i32::from(p.gear > s.gear) * 2 - 1;
                            assert!(
                                direction == 0 || d == direction,
                                "{mode:?} {gearbox:?} reversed from {start:?} at gear {} → {}",
                                s.gear,
                                p.gear,
                            );
                            direction = d;
                            s.gear = p.gear;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn full_throttle_shifts_at_the_power_crossover() {
        for c in fleet() {
            let b = Behaviour::new(&Config::default(), GearboxKind::DualClutch, c.engine.kind());
            for g in 1..c.gears {
                let k = c.ratios.ratio(g).unwrap();
                let k2 = c.ratios.ratio(g + 1).unwrap();
                let shift = (0..4000).map(|i| i as f32 * 0.1).find(|w| {
                    let s = Situation {
                        gear: g,
                        wheel_speed: *w,
                        pedal: 1.0,
                        traction: 1.0,
                        sport: 1.0,
                        ..Situation::default()
                    };
                    plan(&s, &c.engine, &c.ratios, &b).gear > g
                });
                let w = shift.expect("must shift up eventually");
                assert!(k * w <= c.engine.limit());
                // Either the next gear already makes as much power, or we are
                // out of revs.
                let (now, next) = (c.engine.power(k * w), c.engine.power(k2 * w));
                let at_limit = k * w >= c.engine.upshift_ceiling() * 0.995;
                assert!(at_limit || next >= now * 0.98, "gear {g}: {now} vs {next}");
            }
        }
    }

    #[test]
    fn upshift_speed_rises_with_the_pedal() {
        for c in fleet() {
            let b =
                Behaviour::new(&Config::default(), GearboxKind::TorqueConverter, c.engine.kind());
            let map = shift_map(&c.engine, &c.ratios, &b, 0.0, 0.33, 10);
            assert_eq!(map.gears, c.gears);
            for g in 0..usize::from(c.gears) - 1 {
                let ups: Vec<_> = map.rows.iter().map(|r| r.up[g].expect("upshift")).collect();
                assert!(ups[9] > ups[0] * 1.2, "gear {}: {ups:?}", g + 1);
                for row in &map.rows {
                    if let (Some(up), Some(down)) = (row.up[g], row.down[g + 1]) {
                        assert!(down < up, "no hysteresis at {}: {down} !< {up}", row.pedal);
                    }
                }
            }
        }
    }

    #[test]
    fn standstill_wants_the_launch_gear() {
        for c in fleet() {
            let b =
                Behaviour::new(&Config::default(), GearboxKind::TorqueConverter, c.engine.kind());
            for gear in 1..=c.gears {
                let mut s = Situation { gear, coasting: true, ..Situation::default() };
                for _ in 0..10 {
                    s.gear = plan(&s, &c.engine, &c.ratios, &b).gear;
                }
                assert_eq!(s.gear, 1);
            }
        }
    }
}
