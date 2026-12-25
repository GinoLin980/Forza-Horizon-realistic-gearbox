//! The window. It draws [`Snapshot`]s and sends [`Command`]s, and knows
//! nothing about how the gearbox works.
//!
//! [`Snapshot`]: fhrg_runtime::Snapshot
//! [`Command`]: fhrg_runtime::Command

mod chart;
mod pages;
mod shell;
pub mod system;
pub mod text;
mod theme;
mod widgets;

pub use shell::{Page, Send, Shell};
pub use theme::init;
