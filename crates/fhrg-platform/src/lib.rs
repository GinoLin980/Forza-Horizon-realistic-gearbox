//! Everything the gearbox needs from the operating system.
//!
//! The gearbox logic is pure, so all the things that go wrong on a real PC end
//! up here: ports somebody else owns, a sandboxed game that cannot reach us, a
//! game that runs as administrator, a wheel that goes numb on every key press.
//!
//! | module | what it does |
//! |--------|--------------|
//! | [`net`] | receives telemetry, says *why* it cannot, forwards it to other apps |
//! | [`game`] | finds the game and tells whether it has the keyboard |
//! | [`keys`] | names keys by position, polls hotkeys |
//! | [`output`] | presses the shift key or button on its own thread |
//! | [`doctor`] | turns observations into findings and repairs what can be repaired |
//! | [`reflect`] | last resort for sandboxed games, needs a driver the user installs |
//! | [`paths`] | where settings live, and how to write them safely |
//!
//! Windows calls live in the private `sys` module and nowhere else. On other
//! systems the same functions answer "unsupported", so that the logic around
//! them can be tested anywhere.

pub mod doctor;
pub mod game;
pub mod keys;
pub mod net;
pub mod output;
pub mod paths;
// Without Windows, only the tests use the helper's half of it.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod reflect;
mod sys;
