use crate::planner::pedal_to_demand;
use crate::signals::{LowPass, Signals};
use crate::traits::Behaviour;

/// Turns pedal work into "how much power" and "in what mood".
#[derive(Clone, Debug, Default)]
pub(crate) struct DriverModel {
    /// Pedal with a fast rise and a slow fall.
    pedal: LowPass,
    last_raw: f32,
    pedal_rate: LowPass,
    sport: f32,
    calm_for: f32,
    /// Seconds with the throttle closed.
    pub coasting: f32,
    /// Seconds since the brake was last pressed.
    pub since_brake: f32,
}

impl DriverModel {
    pub fn update(&mut self, s: &Signals, b: &Behaviour) {
        // Rising pedal: react at once. Falling pedal: a short lift, between
        // corners for instance, must not read as "wants to cruise".
        let tau = if s.throttle > self.pedal.get() { 0.06 } else { 0.35 + 0.9 * self.sport };
        self.pedal.update(s.throttle, s.dt, tau);
        let rate = if s.dt > 0.0 { (s.throttle - self.last_raw) / s.dt } else { 0.0 };
        self.pedal_rate.update(rate.max(0.0), s.dt, 0.12);
        self.last_raw = s.throttle;
        self.coasting = if s.throttle < 0.04 { self.coasting + s.dt } else { 0.0 };
        self.since_brake = if s.brake > 0.03 { 0.0 } else { self.since_brake + s.dt };

        // Each cue alone can make the driver look spirited.
        let moving = (s.speed / 5.0).min(1.0);
        let pedal_cue = ((s.throttle - 0.5) / 0.45).clamp(0.0, 1.0);
        let stab_cue = (self.pedal_rate.get() / 5.0).clamp(0.0, 1.0) * s.throttle;
        let brake_cue = ((s.brake - 0.35) / 0.5).clamp(0.0, 1.0) * moving;
        let corner_cue = ((s.lateral_g - 0.35) / 0.6).clamp(0.0, 1.0);
        let cue = pedal_cue.max(stab_cue).max(brake_cue).max(corner_cue);

        if cue > self.sport {
            self.calm_for = 0.0;
            self.sport += (cue - self.sport) * (1.0 - (-s.dt / b.sport_attack).exp());
        } else {
            // Hold the mood for a moment, then let it fade.
            self.calm_for += s.dt;
            if self.calm_for > 1.5 {
                self.sport += (cue - self.sport) * (1.0 - (-s.dt / b.sport_decay).exp());
            }
        }
        self.sport = self.sport.clamp(b.sport_floor, 1.0);
    }

    pub fn pedal(&self) -> f32 {
        self.pedal.get()
    }

    /// 0 = strolling, 1 = attacking.
    pub fn sport(&self) -> f32 {
        self.sport
    }

    /// Demanded share of the engine's peak power.
    pub fn demand(&self, b: &Behaviour) -> f32 {
        pedal_to_demand(self.pedal(), b.gamma)
    }

    pub fn reset_inputs(&mut self) {
        self.pedal.reset();
        self.pedal_rate.reset();
        self.coasting = 0.0;
    }
}
