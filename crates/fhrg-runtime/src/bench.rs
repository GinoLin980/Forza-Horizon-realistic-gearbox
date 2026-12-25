//! The simulator as a source of telemetry, to try settings without the game.

use crate::snapshot::DemoView;
use fhrg_sim::{Game, Simulation, fleet, scenarios};

/// What to drive and where. Both are ids from the lists below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DemoChoice {
    pub vehicle: &'static str,
    pub scenario: &'static str,
}

impl Default for DemoChoice {
    fn default() -> Self {
        Self { vehicle: "sports", scenario: "track" }
    }
}

/// (id, English name)
pub fn demo_vehicles() -> Vec<(&'static str, &'static str)> {
    fleet().iter().map(|v| (v.id, v.name)).collect()
}

/// (id, English name)
pub fn demo_scenarios() -> Vec<(&'static str, &'static str)> {
    scenarios().iter().map(|s| (s.id, s.name)).collect()
}

pub(crate) struct Demo {
    choice: DemoChoice,
    duration: f32,
    sim: Simulation,
    /// When the current run began.
    since: f64,
}

/// A stalled thread must not make the simulation race to catch up.
const MAX_LAG: f64 = 0.25;

impl Demo {
    pub fn new(choice: DemoChoice, now: f64) -> Option<Self> {
        let vehicle = fhrg_sim::fleet::find(choice.vehicle)?;
        let scenario = fhrg_sim::scenario::find(choice.scenario)?;
        let duration = scenario.duration;
        let sim = Simulation::new(&vehicle, scenario, Game::default());
        Some(Self { choice, duration, sim, since: now })
    }

    pub fn press(&mut self, up: bool) {
        self.sim.press(up);
    }

    /// Catches up with the clock, starting over at the end, and hands every
    /// packet to `deliver`.
    pub fn run(&mut self, now: f64, mut deliver: impl FnMut(&[u8])) {
        if self.sim.is_over()
            && let Some(again) = Self::new(self.choice, now)
        {
            *self = again;
        }
        let lag = now - self.since - self.sim.clock();
        if lag > MAX_LAG {
            self.since += lag - MAX_LAG;
        }
        while self.sim.clock() < now - self.since && !self.sim.is_over() {
            self.sim.advance();
        }
        while let Some(packet) = self.sim.receive() {
            deliver(&packet);
        }
    }

    pub fn view(&self) -> DemoView {
        DemoView {
            vehicle: self.choice.vehicle,
            scenario: self.choice.scenario,
            progress: (self.sim.clock() as f32 / self.duration).clamp(0.0, 1.0),
        }
    }
}
