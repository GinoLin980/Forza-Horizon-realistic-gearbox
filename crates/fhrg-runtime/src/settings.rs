use fhrg_core::{Config, DriveMode};
use fhrg_platform::keys::Key;
use fhrg_platform::net::{DEFAULT_PORT, Scope, validate_port};
use fhrg_platform::output::{HOLD_MS, OutputConfig};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Whatever the system uses.
    #[default]
    System,
    English,
    TraditionalChinese,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    #[default]
    Metric,
    Imperial,
}

/// Keys that work while the game is in front. `None` switches one off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub normal: Option<Key>,
    pub sport: Option<Key>,
    pub eco: Option<Key>,
    pub manual: Option<Key>,
    /// Starts and stops shifting.
    pub toggle: Option<Key>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        let key = |name: &str| name.parse().ok();
        Self { normal: key("7"), sport: key("8"), eco: key("9"), manual: key("0"), toggle: None }
    }
}

/// A key the player can assign.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeySlot {
    ShiftUp,
    ShiftDown,
    Mode(DriveMode),
    Toggle,
}

/// Everything that is remembered between sessions, except for the cars.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub port: u16,
    pub scope: Scope,
    /// Other telemetry programs that get a copy of every packet.
    pub forward_to: Vec<SocketAddr>,
    pub shifting: Config,
    pub output: OutputConfig,
    pub hotkeys: Hotkeys,
    pub language: Language,
    pub units: Units,
    pub always_on_top: bool,
    pub check_for_updates: bool,
    /// Another program to accept as the game.
    pub game_exe: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            scope: Scope::default(),
            forward_to: Vec::new(),
            shifting: Config::default(),
            output: OutputConfig::default(),
            hotkeys: Hotkeys::default(),
            language: Language::default(),
            units: Units::default(),
            always_on_top: false,
            check_for_updates: true,
            game_exe: None,
        }
    }
}

impl Settings {
    /// Repairs values that may come from a file edited by hand.
    pub fn sanitized(mut self) -> Self {
        if validate_port(self.port).is_err() {
            self.port = DEFAULT_PORT;
        }
        self.shifting = self.shifting.sanitized();
        self.output.hold_ms = self.output.hold_ms.clamp(*HOLD_MS.start(), *HOLD_MS.end());
        self.output.vjoy_device = self.output.vjoy_device.clamp(1, 16);
        if self.output.key_up == self.output.key_down {
            (self.output.key_up, self.output.key_down) = Key::DEFAULT_SHIFT;
        }
        self.game_exe = self.game_exe.filter(|s| !s.trim().is_empty());
        self
    }

    pub fn key(&self, slot: KeySlot) -> Option<Key> {
        match slot {
            KeySlot::ShiftUp => Some(self.output.key_up),
            KeySlot::ShiftDown => Some(self.output.key_down),
            KeySlot::Toggle => self.hotkeys.toggle,
            KeySlot::Mode(DriveMode::Normal) => self.hotkeys.normal,
            KeySlot::Mode(DriveMode::Sport) => self.hotkeys.sport,
            KeySlot::Mode(DriveMode::Eco) => self.hotkeys.eco,
            KeySlot::Mode(DriveMode::Manual) => self.hotkeys.manual,
        }
    }

    /// Assigns a key. A key does one thing only, so whoever had it before
    /// loses it, or gets the old one in exchange if it cannot do without.
    pub fn assign(&mut self, slot: KeySlot, key: Option<Key>) {
        let old = self.key(slot);
        let all = DriveMode::ALL.map(KeySlot::Mode);
        for other in [KeySlot::ShiftUp, KeySlot::ShiftDown, KeySlot::Toggle].into_iter().chain(all)
        {
            if other != slot && key.is_some() && self.key(other) == key {
                self.set_key(other, old.filter(|_| Self::is_shift(other)));
            }
        }
        self.set_key(slot, key);
        // A shift key was taken by a slot that had nothing to give back.
        for (taken, spare) in [(KeySlot::ShiftUp, Key::E), (KeySlot::ShiftDown, Key::Q)] {
            if taken != slot && self.key(taken) == key {
                let used = |k: Key| self.is_used(k);
                let free = [spare, Key::E, Key::Q].into_iter().chain(Key::ALL.iter().copied());
                let free = free.into_iter().find(|k| !used(*k));
                self.set_key(taken, free);
            }
        }
    }

    fn is_used(&self, key: Key) -> bool {
        [self.output.key_up, self.output.key_down].contains(&key)
            || self.bindings().iter().any(|(k, _)| *k == key)
    }

    fn is_shift(slot: KeySlot) -> bool {
        matches!(slot, KeySlot::ShiftUp | KeySlot::ShiftDown)
    }

    fn set_key(&mut self, slot: KeySlot, key: Option<Key>) {
        let h = &mut self.hotkeys;
        match (slot, key) {
            (KeySlot::ShiftUp, Some(k)) => self.output.key_up = k,
            (KeySlot::ShiftDown, Some(k)) => self.output.key_down = k,
            // Shifting cannot do without a key.
            (KeySlot::ShiftUp | KeySlot::ShiftDown, None) => {}
            (KeySlot::Toggle, k) => h.toggle = k,
            (KeySlot::Mode(DriveMode::Normal), k) => h.normal = k,
            (KeySlot::Mode(DriveMode::Sport), k) => h.sport = k,
            (KeySlot::Mode(DriveMode::Eco), k) => h.eco = k,
            (KeySlot::Mode(DriveMode::Manual), k) => h.manual = k,
        }
    }

    pub(crate) fn bindings(&self) -> Vec<(Key, KeySlot)> {
        std::iter::once(KeySlot::Toggle)
            .chain(DriveMode::ALL.map(KeySlot::Mode))
            .filter_map(|slot| Some((self.key(slot)?, slot)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> Key {
        name.parse().unwrap()
    }

    #[test]
    fn default_hotkeys_exist() {
        let h = Hotkeys::default();
        assert!([h.normal, h.sport, h.eco, h.manual].iter().all(Option::is_some));
    }

    #[test]
    fn a_key_does_one_thing() {
        let mut s = Settings::default();
        s.assign(KeySlot::ShiftUp, Some(Key::Q));
        assert_eq!((s.output.key_up, s.output.key_down), (Key::Q, Key::E), "swapped");
        s.assign(KeySlot::Toggle, Some(key("8")));
        assert_eq!((s.hotkeys.toggle, s.hotkeys.sport), (Some(key("8")), None));
        s.assign(KeySlot::ShiftUp, Some(key("7")));
        assert_eq!((s.output.key_up, s.hotkeys.normal), (key("7"), None));
        // Taking a shift key for a hotkey that had none leaves it no exchange.
        s.assign(KeySlot::Mode(DriveMode::Sport), Some(key("7")));
        assert_eq!(s.hotkeys.sport, Some(key("7")));
        assert_ne!(s.output.key_up, s.output.key_down);
        assert_ne!(s.output.key_up, key("7"));
    }

    #[test]
    fn survives_nonsense() {
        let json = r#"{"port": 5300, "shifting": {"shift_bias": 99.0}, "output": {"hold_ms": 9,
            "vjoy_device": 0, "key_up": "E", "key_down": "E"}, "unknown": 1}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        let s = s.sanitized();
        assert_eq!((s.port, s.output.hold_ms, s.output.vjoy_device), (DEFAULT_PORT, 20, 1));
        assert_eq!(s.shifting.shift_bias, 1.0);
        assert_ne!(s.output.key_up, s.output.key_down);
    }
}
