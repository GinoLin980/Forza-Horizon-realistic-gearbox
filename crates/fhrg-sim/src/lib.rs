//! Test bench for the shift logic.
//!
//! A simulated car drives a simulated road; the game model turns that into real
//! Data Out packets, with latency, jitter and packet loss, and reacts to shift
//! requests the way the game does, including selecting reverse if asked to
//! downshift from first. The controller under test sees nothing but packets.

pub mod fleet;
pub mod metrics;
pub mod recording;
pub mod report;
pub mod run;
pub mod scenario;
pub mod vehicle;

pub use fleet::{Vehicle, fleet};
pub use metrics::Metrics;
pub use run::{Game, Outcome, Sample, Shift, Simulation, simulate};
pub use scenario::{Pedals, Scenario, scenarios};
