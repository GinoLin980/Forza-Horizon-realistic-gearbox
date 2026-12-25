use super::{Health, OutputConfig, OutputError, Shift, ShiftOutput};
use crate::keys::{Key, injected};
use crate::sys::input;
use std::io;
use std::thread;
use std::time::Duration;

const PAD_SLOTS: u8 = 4;

/// The part of the system this needs.
pub(super) trait Input: Send {
    fn is_supported(&self) -> bool;
    fn send(&self, key: Key, down: bool) -> io::Result<()>;
    /// Counts state changes of the pad in this slot.
    fn pad_packet(&self, slot: u8) -> Option<u32>;
    fn stop_rumble(&self, slot: u8);
}

pub(super) struct System;

impl Input for System {
    fn is_supported(&self) -> bool {
        input::SUPPORTED
    }

    fn send(&self, key: Key, down: bool) -> io::Result<()> {
        input::send_key(key.scan(), key.is_extended(), down)
    }

    fn pad_packet(&self, slot: u8) -> Option<u32> {
        input::pad_packet(slot)
    }

    fn stop_rumble(&self, slot: u8) {
        input::set_rumble(slot, 0, 0);
    }
}

/// Presses a key, one per shift and nothing else.
pub(super) struct Keyboard<I: Input = System> {
    input: I,
    up: Key,
    down: Key,
    /// Down until Windows has accepted the opposite.
    held: Option<Key>,
    clear_stuck_rumble: bool,
    /// Occupied slots. Asking an empty one is slow, so do that rarely.
    pads: Vec<u8>,
    /// The pads' packet numbers at the time of the key press.
    before: Vec<(u8, u32)>,
}

impl<I: Input> Keyboard<I> {
    pub fn new(config: &OutputConfig, input: I) -> Self {
        Self {
            input,
            up: config.key_up,
            down: config.key_down,
            held: None,
            clear_stuck_rumble: config.clear_stuck_rumble,
            pads: Vec::new(),
            before: Vec::new(),
        }
    }
}

impl<I: Input> ShiftOutput for Keyboard<I> {
    fn health(&mut self) -> Health {
        if !self.input.is_supported() {
            return Health::Unsupported;
        }
        if self.clear_stuck_rumble {
            self.pads = (0..PAD_SLOTS).filter(|&s| self.input.pad_packet(s).is_some()).collect();
        }
        Health::Ready
    }

    fn press(&mut self, shift: Shift) -> Result<(), OutputError> {
        if !self.input.is_supported() {
            return Err(OutputError::NotReady(Health::Unsupported));
        }
        self.release();
        if self.held.is_some() {
            return Err(OutputError::System("the last key could not be released".into()));
        }
        let key = if shift.up { self.up } else { self.down };
        self.before =
            self.pads.iter().filter_map(|&s| Some((s, self.input.pad_packet(s)?))).collect();
        injected::pressed(key);
        if let Err(error) = self.input.send(key, true) {
            injected::released(key);
            return Err(OutputError::System(error.to_string()));
        }
        self.held = Some(key);
        Ok(())
    }

    /// Windows refuses keys while another desktop is in front: an administrator
    /// prompt, Ctrl+Alt+Del or the lock screen. The key then stays held, which
    /// [`is_stuck`](Self::is_stuck) tells the worker.
    fn release(&mut self) {
        let Some(key) = self.held else { return };
        if self.input.send(key, false).is_err() {
            return;
        }
        self.held = None;
        injected::released(key);
        for (slot, packet) in self.before.drain(..) {
            // An untouched pad has not become the active device again, so the
            // game will not send it a new rumble value either.
            if self.input.pad_packet(slot) == Some(packet) {
                self.input.stop_rumble(slot);
            }
        }
    }

    fn is_stuck(&self) -> bool {
        self.held.is_some()
    }
}

impl<I: Input> Drop for Keyboard<I> {
    /// A key that stays down is the worst outcome of all, so insist. But not
    /// forever: the user may be waiting for the program to close.
    fn drop(&mut self) {
        for _ in 0..10 {
            self.release();
            if self.held.is_none() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, MutexGuard};

    const UP: Shift = Shift { up: true, target_gear: 3 };
    const DOWN: Shift = Shift { up: false, target_gear: 2 };

    #[derive(Default)]
    struct State {
        log: Vec<String>,
        /// How many keys to refuse from now on.
        refuse: u32,
        /// Packet numbers of the pads in slots 0 and 1.
        packets: [u32; 2],
    }

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<State>>);

    impl Fake {
        fn state(&self) -> MutexGuard<'_, State> {
            self.0.lock().unwrap()
        }

        fn take_log(&self) -> Vec<String> {
            std::mem::take(&mut self.state().log)
        }
    }

    impl Input for Fake {
        fn is_supported(&self) -> bool {
            true
        }
        fn send(&self, key: Key, down: bool) -> io::Result<()> {
            let mut state = self.state();
            if state.refuse > 0 {
                state.refuse -= 1;
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            state.log.push(format!("{}{key}", if down { "+" } else { "-" }));
            Ok(())
        }
        fn pad_packet(&self, slot: u8) -> Option<u32> {
            self.state().packets.get(usize::from(slot)).copied()
        }
        fn stop_rumble(&self, slot: u8) {
            self.state().log.push(format!("stop {slot}"));
        }
    }

    /// Keys other than the defaults: the list of injected ones is shared with
    /// the other tests.
    fn keyboard(clear_stuck_rumble: bool) -> (Keyboard<Fake>, Fake) {
        let fake = Fake::default();
        let config = OutputConfig {
            key_up: "F7".parse().unwrap(),
            key_down: "F8".parse().unwrap(),
            clear_stuck_rumble,
            ..Default::default()
        };
        (Keyboard::new(&config, fake.clone()), fake)
    }

    #[test]
    fn presses_the_right_key_and_lets_go() {
        let (mut k, fake) = keyboard(false);
        assert_eq!(k.health(), Health::Ready);
        k.press(UP).unwrap();
        k.release();
        k.release();
        k.press(DOWN).unwrap();
        k.press(UP).unwrap();
        drop(k);
        assert_eq!(fake.take_log(), ["+F7", "-F7", "+F8", "-F8", "+F7", "-F7"]);
    }

    #[test]
    fn a_refused_press_leaves_nothing_to_release() {
        let (mut k, fake) = keyboard(false);
        fake.state().refuse = 1;
        assert!(matches!(k.press(UP), Err(OutputError::System(_))));
        assert!(!k.is_stuck());
        k.release();
        assert!(fake.take_log().is_empty());
    }

    #[test]
    fn a_key_counts_as_held_until_it_is_up() {
        let (mut k, fake) = keyboard(false);
        k.press(UP).unwrap();
        fake.state().refuse = 3;
        k.release();
        assert!(k.is_stuck());
        k.release();
        assert!(k.is_stuck());
        assert!(k.press(DOWN).is_err(), "never two keys at once");
        k.release();
        assert!(!k.is_stuck());
        assert_eq!(fake.take_log(), ["+F7", "-F7"]);
    }

    #[test]
    fn insists_when_dropped() {
        let (mut k, fake) = keyboard(false);
        k.press(UP).unwrap();
        fake.state().refuse = 2;
        drop(k);
        assert_eq!(fake.take_log(), ["+F7", "-F7"]);
    }

    #[test]
    fn stops_only_the_motors_of_an_untouched_pad() {
        let (mut k, fake) = keyboard(true);
        assert_eq!(k.health(), Health::Ready);
        k.press(UP).unwrap();
        // The player has moved the stick of the second one.
        fake.state().packets[1] += 1;
        k.release();
        assert_eq!(fake.take_log(), ["+F7", "-F7", "stop 0"]);
    }
}
