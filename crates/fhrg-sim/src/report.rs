//! Text and CSV output for people.

use crate::run::{Outcome, Sample, Shift};
use std::fmt::Write as _;

pub fn csv(samples: &[Sample]) -> String {
    let mut out = String::from(
        "time,speed_kmh,rpm,gear,target,throttle,brake,lateral_g,grade,accel,sport,demand,reason\n",
    );
    for s in samples {
        let _ = writeln!(
            out,
            "{:.3},{:.2},{:.0},{},{},{:.3},{:.3},{:.3},{:.4},{:.3},{:.3},{:.3},{:?}",
            s.time,
            s.speed * 3.6,
            s.rpm,
            s.gear,
            s.target,
            s.throttle,
            s.brake,
            s.lateral_g,
            s.grade,
            s.accel,
            s.sport,
            s.demand,
            s.reason
        );
    }
    out
}

pub fn shift_line(s: &Shift) -> String {
    format!(
        "{:7.2} s  {} -> {}  {:5.1} km/h  {:5.0} rpm after  throttle {:3.0} %  brake {:3.0} %  {}",
        s.time,
        s.from,
        if s.to == 0 { "R!".to_owned() } else { s.to.to_string() },
        s.speed * 3.6,
        s.rpm_after,
        s.throttle * 100.0,
        s.brake * 100.0,
        if s.by_driver { "by hand".to_owned() } else { format!("{:?}", s.reason) },
    )
}

pub const MATRIX_HEADER: &str =
    "car        scenario      up down hunt  rev over  limiter  lugging corner lost";

pub fn matrix_row(car: &str, scenario: &str, o: &Outcome) -> String {
    let m = &o.metrics;
    format!(
        "{car:<10} {scenario:<12} {:>3} {:>4} {:>4} {:>4} {:>4} {:>7.2}s {:>7.2}s {:>6} {:>4}",
        m.upshifts,
        m.downshifts,
        m.hunting,
        m.reversed,
        m.over_revs,
        m.limiter_time,
        m.lugging_time,
        m.corner_shifts,
        m.ignored
    )
}
