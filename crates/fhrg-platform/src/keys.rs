//! Keyboard keys, named by their position, and hotkeys.

use crate::sys;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A key, identified by its scan code (set 1) and the "extended" flag.
///
/// Scan codes name a *position*, virtual keys a *letter*. The old program sent
/// letters: on a French keyboard "E" is where it always is but "Q" is not,
/// which would explain cars that upshift and never downshift. The names below
/// are those of a US keyboard; use [`Key::label`] to show what is printed on
/// the user's own.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    scan: u8,
    extended: bool,
}

struct Entry {
    key: Key,
    name: &'static str,
    /// Virtual key, or 0 if it depends on the keyboard layout.
    vk: u8,
}

macro_rules! keys {
    ($($name:literal $scan:literal $(ext $ext:literal)? $(vk $vk:literal)?;)*) => {
        const TABLE: &[Entry] = &[$(Entry {
            key: Key { scan: $scan, extended: false $(|| $ext)? },
            name: $name,
            vk: 0 $(+ $vk)?,
        },)*];
    };
}

keys! {
    "Escape" 0x01 vk 0x1B;
    "1" 0x02; "2" 0x03; "3" 0x04; "4" 0x05; "5" 0x06;
    "6" 0x07; "7" 0x08; "8" 0x09; "9" 0x0A; "0" 0x0B;
    "-" 0x0C; "=" 0x0D;
    "Backspace" 0x0E vk 0x08;
    "Tab" 0x0F vk 0x09;
    "Q" 0x10; "W" 0x11; "E" 0x12; "R" 0x13; "T" 0x14;
    "Y" 0x15; "U" 0x16; "I" 0x17; "O" 0x18; "P" 0x19;
    "[" 0x1A; "]" 0x1B;
    "Enter" 0x1C vk 0x0D;
    "Left Ctrl" 0x1D vk 0xA2;
    "A" 0x1E; "S" 0x1F; "D" 0x20; "F" 0x21; "G" 0x22;
    "H" 0x23; "J" 0x24; "K" 0x25; "L" 0x26;
    ";" 0x27; "'" 0x28; "`" 0x29;
    "Left Shift" 0x2A vk 0xA0;
    "\\" 0x2B;
    "Z" 0x2C; "X" 0x2D; "C" 0x2E; "V" 0x2F; "B" 0x30; "N" 0x31; "M" 0x32;
    "," 0x33; "." 0x34; "/" 0x35;
    "Right Shift" 0x36 vk 0xA1;
    "Numpad *" 0x37 vk 0x6A;
    "Left Alt" 0x38 vk 0xA4;
    "Space" 0x39 vk 0x20;
    "Caps Lock" 0x3A vk 0x14;
    "F1" 0x3B vk 0x70; "F2" 0x3C vk 0x71; "F3" 0x3D vk 0x72; "F4" 0x3E vk 0x73;
    "F5" 0x3F vk 0x74; "F6" 0x40 vk 0x75; "F7" 0x41 vk 0x76; "F8" 0x42 vk 0x77;
    "F9" 0x43 vk 0x78; "F10" 0x44 vk 0x79; "F11" 0x57 vk 0x7A; "F12" 0x58 vk 0x7B;
    "Scroll Lock" 0x46 vk 0x91;
    "Numpad 7" 0x47 vk 0x67; "Numpad 8" 0x48 vk 0x68; "Numpad 9" 0x49 vk 0x69;
    "Numpad -" 0x4A vk 0x6D;
    "Numpad 4" 0x4B vk 0x64; "Numpad 5" 0x4C vk 0x65; "Numpad 6" 0x4D vk 0x66;
    "Numpad +" 0x4E vk 0x6B;
    "Numpad 1" 0x4F vk 0x61; "Numpad 2" 0x50 vk 0x62; "Numpad 3" 0x51 vk 0x63;
    "Numpad 0" 0x52 vk 0x60; "Numpad ." 0x53 vk 0x6E;
    "ISO \\" 0x56 vk 0xE2;
    "F13" 0x64 vk 0x7C; "F14" 0x65 vk 0x7D; "F15" 0x66 vk 0x7E; "F16" 0x67 vk 0x7F;
    "F17" 0x68 vk 0x80; "F18" 0x69 vk 0x81; "F19" 0x6A vk 0x82; "F20" 0x6B vk 0x83;
    "F21" 0x6C vk 0x84; "F22" 0x6D vk 0x85; "F23" 0x6E vk 0x86; "F24" 0x76 vk 0x87;
    "Numpad Enter" 0x1C ext true;
    "Right Ctrl" 0x1D ext true vk 0xA3;
    "Numpad /" 0x35 ext true vk 0x6F;
    "Right Alt" 0x38 ext true vk 0xA5;
    "Home" 0x47 ext true vk 0x24;
    "Up" 0x48 ext true vk 0x26;
    "Page Up" 0x49 ext true vk 0x21;
    "Left" 0x4B ext true vk 0x25;
    "Right" 0x4D ext true vk 0x27;
    "End" 0x4F ext true vk 0x23;
    "Down" 0x50 ext true vk 0x28;
    "Page Down" 0x51 ext true vk 0x22;
    "Insert" 0x52 ext true vk 0x2D;
    "Delete" 0x53 ext true vk 0x2E;
}

const fn collect() -> [Key; TABLE.len()] {
    let mut all = [Key::E; TABLE.len()];
    let mut i = 0;
    while i < all.len() {
        all[i] = TABLE[i].key;
        i += 1;
    }
    all
}

impl Key {
    /// Forza's default "shift up".
    pub const E: Key = Key { scan: 0x12, extended: false };
    /// Forza's default "shift down".
    pub const Q: Key = Key { scan: 0x10, extended: false };
    /// The default `(up, down)` pair of all Horizon games.
    pub const DEFAULT_SHIFT: (Key, Key) = (Key::E, Key::Q);
    /// Every key that can be bound.
    pub const ALL: &'static [Key] = &collect();

    /// `None` for codes that are not in [`Key::ALL`].
    pub fn from_scan(scan: u8, extended: bool) -> Option<Key> {
        let key = Key { scan, extended };
        Self::ALL.contains(&key).then_some(key)
    }

    pub fn scan(self) -> u8 {
        self.scan
    }

    pub fn is_extended(self) -> bool {
        self.extended
    }

    fn entry(self) -> &'static Entry {
        // Only listed keys can be constructed, so the fallback never shows.
        TABLE.iter().find(|e| e.key == self).unwrap_or(&TABLE[0])
    }

    /// The stable name, as stored in the settings.
    pub fn name(self) -> &'static str {
        self.entry().name
    }

    /// What is printed on the key with the current keyboard layout: "A" for
    /// [`Key::Q`] on a French keyboard. Same as the name where unknown.
    pub fn label(self) -> String {
        if self.entry().vk != 0 {
            return self.name().into();
        }
        sys::input::key_label(self.scan, self.extended).unwrap_or_else(|| self.name().into())
    }

    fn is_down(self) -> bool {
        let vk = self.entry().vk;
        if self == NUMPAD_ENTER {
            // Shares its virtual key with Enter, polling cannot tell them apart.
            return false;
        }
        sys::input::is_down(self.scan, vk)
    }
}

const NUMPAD_ENTER: Key = Key { scan: 0x1C, extended: true };

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({:?})", self.name())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownKey(pub String);

impl fmt::Display for UnknownKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown key {:?}", self.0)
    }
}

impl std::error::Error for UnknownKey {}

impl FromStr for Key {
    type Err = UnknownKey;

    fn from_str(s: &str) -> Result<Self, UnknownKey> {
        TABLE
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(s.trim()))
            .map(|e| e.key)
            .ok_or_else(|| UnknownKey(s.into()))
    }
}

impl Serialize for Key {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

/// Keys this program is pressing itself.
///
/// Polling sees injected keys like any other, and a hotkey on "E" would fire on
/// every automatic upshift. The output backend announces what it presses.
pub(crate) mod injected {
    use super::*;

    /// Windows may report the key as down for a moment after we let go.
    const SETTLE: Duration = Duration::from_millis(40);

    /// `None` while held, otherwise when to trust the key again.
    static KEYS: Mutex<Vec<(Key, Option<Instant>)>> = Mutex::new(Vec::new());

    fn with<T>(f: impl FnOnce(&mut Vec<(Key, Option<Instant>)>) -> T) -> T {
        f(&mut KEYS.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn pressed(key: Key) {
        with(|keys| {
            keys.retain(|(k, _)| *k != key);
            keys.push((key, None));
        });
    }

    pub fn released(key: Key) {
        with(|keys| {
            keys.retain(|(k, _)| *k != key);
            keys.push((key, Some(Instant::now() + SETTLE)));
        });
    }

    pub fn contains(key: Key) -> bool {
        with(|keys| {
            keys.retain(|(_, until)| until.is_none_or(|t| t > Instant::now()));
            keys.iter().any(|(k, _)| *k == key)
        })
    }
}

/// Reports the moment a bound key goes down, whatever window has the focus.
///
/// It polls instead of installing a keyboard hook. A global hook sees every
/// keystroke of the user, delays them all when we are slow, and is what
/// anti-cheat software looks for.
///
/// Limits: numpad digits work with Num Lock on, "Numpad Enter" does not work.
#[derive(Clone, Debug)]
pub struct HotkeyWatcher<Id = usize> {
    bindings: Vec<Binding<Id>>,
}

#[derive(Clone, Debug)]
struct Binding<Id> {
    key: Key,
    id: Id,
    /// `None` until the first look, so that a key held at startup is no press.
    down: Option<bool>,
}

impl<Id: Copy> HotkeyWatcher<Id> {
    pub fn new(bindings: impl IntoIterator<Item = (Key, Id)>) -> Self {
        let bindings =
            bindings.into_iter().map(|(key, id)| Binding { key, id, down: None }).collect();
        Self { bindings }
    }

    /// Ids of the hotkeys pressed since the last call. Call it 20 times a
    /// second or more, or short presses get lost.
    pub fn poll(&mut self) -> Vec<Id> {
        self.poll_with(Key::is_down, injected::contains)
    }

    fn poll_with(
        &mut self,
        is_down: impl Fn(Key) -> bool,
        is_injected: impl Fn(Key) -> bool,
    ) -> Vec<Id> {
        let mut pressed = Vec::new();
        for b in &mut self.bindings {
            // Keep the last honest state while our own press is in the way.
            if is_injected(b.key) {
                continue;
            }
            let down = is_down(b.key);
            if b.down.replace(down) == Some(false) && down {
                pressed.push(b.id);
            }
        }
        pressed
    }
}

/// A key that is down right now, for "press a key to bind".
///
/// The key that opened the dialog may still be held: wait for `None` first.
pub fn capture_pressed() -> Option<Key> {
    Key::ALL.iter().copied().find(|&k| k.is_down() && !injected::contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn table_is_consistent() {
        let codes: HashSet<_> = Key::ALL.iter().map(|k| (k.scan, k.extended)).collect();
        let names: HashSet<_> = Key::ALL.iter().map(|k| k.name().to_lowercase()).collect();
        assert_eq!(codes.len(), Key::ALL.len());
        assert_eq!(names.len(), Key::ALL.len());
        for &key in Key::ALL {
            assert_eq!(key.name().parse(), Ok(key));
            assert_eq!(Key::from_scan(key.scan, key.extended), Some(key));
        }
        assert_eq!(Key::from_scan(0xFF, false), None);
    }

    #[test]
    fn serialises_as_a_readable_name() {
        let up: Key = serde_json::from_str("\"numpad 4\"").unwrap();
        assert_eq!((up.scan(), up.is_extended()), (0x4B, false));
        assert_eq!(serde_json::to_string(&up).unwrap(), "\"Numpad 4\"");
        assert_eq!(serde_json::to_string(&Key::DEFAULT_SHIFT.0).unwrap(), "\"E\"");
        assert_eq!("up".parse::<Key>().map(Key::is_extended), Ok(true));
        assert!(serde_json::from_str::<Key>("\"Any\"").is_err());
    }

    #[test]
    fn hotkeys_fire_once_per_press() {
        let mut w = HotkeyWatcher::new([(Key::E, 1), (Key::Q, 2)]);
        let none = |_| false;
        // Held at startup: not a press.
        assert!(w.poll_with(|k| k == Key::E, none).is_empty());
        assert!(w.poll_with(none, none).is_empty());
        assert_eq!(w.poll_with(|_| true, none), [1, 2]);
        assert!(w.poll_with(|_| true, none).is_empty());
    }

    #[test]
    fn our_own_presses_are_not_hotkeys() {
        let mut w = HotkeyWatcher::new([(Key::E, 1)]);
        let (yes, no) = (|_| true, |_| false);
        assert!(w.poll_with(no, no).is_empty());
        assert!(w.poll_with(yes, yes).is_empty());
        assert!(w.poll_with(no, no).is_empty());
        assert_eq!(w.poll_with(yes, no), [1]);
    }

    #[test]
    fn injected_keys_settle_after_release() {
        let key = Key::from_scan(0x76, false).unwrap();
        assert!(!injected::contains(key));
        injected::pressed(key);
        assert!(injected::contains(key));
        injected::released(key);
        assert!(injected::contains(key));
        std::thread::sleep(Duration::from_millis(60));
        assert!(!injected::contains(key));
    }
}
