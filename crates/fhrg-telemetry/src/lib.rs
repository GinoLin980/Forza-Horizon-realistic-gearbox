//! Codec for the Forza "Data Out" UDP packet.
//!
//! Every Forza title shares the 232 byte "sled" block. Titles differ in what
//! follows it, which is why the packet length alone identifies the layout:
//!
//! | bytes | layout |
//! |------:|--------|
//! | 232 | Forza Motorsport 7 / 2023 "Sled" |
//! | 311 | Forza Motorsport 7 "Car Dash" |
//! | 324 | Forza Horizon 4 / 5 / 6 – 12 extra bytes sit *between* sled and dash |
//! | 331 | Forza Motorsport (2023) "Car Dash" |
//!
//! The crate has no dependencies and performs no I/O, so that the simulator and
//! the real network listener use exactly the same bytes.

mod frame;
mod recording;

pub use frame::{Drivetrain, Frame, GEAR_NEUTRAL, GEAR_REVERSE, Layout, ParseError, Wheels};
pub use recording::{RecordingReader, RecordingWriter};
