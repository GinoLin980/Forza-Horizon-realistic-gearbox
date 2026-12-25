use fhrg_telemetry::Frame;
use serde::{Deserialize, Serialize};

/// What was learned about one car, so that the next session starts informed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CarProfile {
    pub key: CarKey,
    /// Engine rpm per rad/s of the driven wheels, first gear first.
    pub ratios: Vec<Option<f32>>,
    pub top_gear: Option<u8>,
    /// Rolling radius in metres.
    pub radius: Option<f32>,
    /// Full-throttle torque as (rpm, Nm).
    pub curve: Vec<(f32, f32)>,
    pub limiter: Option<f32>,
}

/// Identifies a car *in a certain state of tune*: an engine swap changes
/// cylinders or rev range and therefore gets its own profile. Changes the key
/// does not see, such as gearing, are noticed and re-learned while driving.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct CarKey {
    pub ordinal: i32,
    pub performance_index: i32,
    pub cylinders: i32,
    pub idle_rpm: i32,
    pub max_rpm: i32,
}

impl CarKey {
    pub fn of(f: &Frame) -> Self {
        Self {
            ordinal: f.car_ordinal,
            performance_index: f.performance_index,
            cylinders: f.cylinders,
            idle_rpm: f.engine_idle_rpm.round() as i32,
            max_rpm: f.engine_max_rpm.round() as i32,
        }
    }
}
