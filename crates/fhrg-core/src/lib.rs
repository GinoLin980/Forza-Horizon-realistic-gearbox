//! Automatic gearbox logic for Forza Horizon.
//!
//! This crate is *pure*: telemetry frames and the time go in, shift requests
//! come out. It never touches a socket, a key or a clock, which is what makes
//! it possible to test it against simulated vehicles.
//!
//! ```text
//!  Frame ──► Signals ──► observers ───────────► Planner ──► Controller ──► Request
//!                        ├ GearRatios  (rpm per wheel rad/s, per gear)  (gates, dwell,
//!                        ├ EngineMap   (full-load torque, limiter)       handshake)
//!                        ├ RoadLoad    (mass, grade, drag)
//!                        └ DriverModel (demand, sportiness)
//! ```
//!
//! Forza transmits neither the gear ratios nor the torque curve, so nothing
//! about a car is hard coded: the observers learn it while driving, and the
//! planner compares what *every* gear could deliver right now with what the
//! driver is asking for. See `docs/shift-logic.md`.

mod config;
mod controller;
mod driver;
mod engine;
mod handshake;
mod load;
mod planner;
mod profile;
mod ratios;
mod signals;
mod traits;

pub use config::{Config, DriveMode, GearboxChoice};
pub use controller::{Controller, LastShift, Phase, Request, Status};
pub use engine::EngineMap;
pub use handshake::Fault;
pub use planner::{GearEstimate, Reason, ShiftMap, ShiftMapRow};
pub use profile::{CarKey, CarProfile};
pub use ratios::{GearRatios, MAX_GEARS};
pub use signals::Signals;
pub use traits::{EngineKind, GearboxKind};
