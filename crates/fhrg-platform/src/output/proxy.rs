//! Experimental: a virtual gamepad that stands in for the real one.
//!
//! ```text
//!  real pad ──XInput──► proxy ──+ shift button──► ViGEm virtual pad ──► game
//!  real pad ◄──XInput── proxy ◄──────rumble────── ViGEm virtual pad ◄── game
//! ```
//!
//! The game sees one gamepad that is active all the time, so nothing makes it
//! switch devices and the rumble keeps running. What it costs: ViGEmBus (no
//! longer developed) has to be installed, the real pad must be hidden from the
//! game with HidHide or it counts twice, and an Xbox 360 pad has no impulse
//! triggers.

#[cfg(not(windows))]
use super::Unsupported;
use super::{OutputConfig, ShiftOutput};
use serde::{Deserialize, Serialize};
use std::array::from_fn;
use std::time::{Duration, Instant};

/// Buttons of an Xbox gamepad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PadButton {
    A,
    B,
    X,
    Y,
    LeftBumper,
    RightBumper,
    LeftStick,
    RightStick,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
    Menu,
    View,
}

impl PadButton {
    pub const ALL: [PadButton; 14] = [
        Self::A,
        Self::B,
        Self::X,
        Self::Y,
        Self::LeftBumper,
        Self::RightBumper,
        Self::LeftStick,
        Self::RightStick,
        Self::DpadUp,
        Self::DpadDown,
        Self::DpadLeft,
        Self::DpadRight,
        Self::Menu,
        Self::View,
    ];

    /// The bit in an XInput report.
    pub const fn mask(self) -> u16 {
        match self {
            Self::DpadUp => 0x0001,
            Self::DpadDown => 0x0002,
            Self::DpadLeft => 0x0004,
            Self::DpadRight => 0x0008,
            Self::Menu => 0x0010,
            Self::View => 0x0020,
            Self::LeftStick => 0x0040,
            Self::RightStick => 0x0080,
            Self::LeftBumper => 0x0100,
            Self::RightBumper => 0x0200,
            Self::A => 0x1000,
            Self::B => 0x2000,
            Self::X => 0x4000,
            Self::Y => 0x8000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyConfig {
    /// What the game has bound to "shift up".
    pub up: PadButton,
    pub down: PadButton,
    /// XInput slot (0 to 3) of the real pad, or `None` for the first one.
    pub slot: Option<u8>,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        // Forza's default layout for manual transmission.
        Self { up: PadButton::B, down: PadButton::X, slot: None }
    }
}

const SLOTS: usize = 4;

/// The slot to read from. `ours` holds the slots that may be our own virtual
/// pad: reading that one would feed the proxy its own output.
fn pick_pad(connected: [bool; SLOTS], ours: [bool; SLOTS], wanted: Option<u8>) -> Option<u8> {
    let usable = |slot: u8| {
        let i = usize::from(slot);
        i < SLOTS && connected[i] && !ours[i]
    };
    match wanted {
        Some(slot) => Some(slot).filter(|&s| usable(s)),
        None => (0..SLOTS as u8).find(|&s| usable(s)),
    }
}

/// How long to wait for the driver to announce the slot of the virtual pad.
const LED_WAIT: Duration = Duration::from_millis(500);

/// The slots that may be our own virtual pad, or `None` while it is too early
/// to tell. `led` is the slot the driver has announced, `before` the slots that
/// were taken before the virtual pad appeared.
///
/// Going by `before` is a makeshift for drivers that announce nothing. After a
/// change of settings the previous virtual pad may still have been there.
fn own_slots(led: Option<u8>, before: [bool; SLOTS], waited: Duration) -> Option<[bool; SLOTS]> {
    match led {
        Some(led) => Some(from_fn(|i| i == usize::from(led))),
        None if waited < LED_WAIT => None,
        None => Some(before.map(|b| !b)),
    }
}

/// Tells a driver that is gone from one that is busy.
///
/// A report is refused while the game's side has not asked for one, which
/// happens under load and after sleep. Giving up at the first refusal would
/// unplug the pad in the middle of a drive.
#[derive(Default)]
struct Refusals {
    since: Option<Instant>,
}

impl Refusals {
    const LIMIT: Duration = Duration::from_millis(500);

    /// Returns whether it is time to give up.
    fn add(&mut self, now: Instant) -> bool {
        now.saturating_duration_since(*self.since.get_or_insert(now)) >= Self::LIMIT
    }

    fn clear(&mut self) {
        self.since = None;
    }
}

#[cfg(not(windows))]
pub(super) fn open(_: &OutputConfig) -> Box<dyn ShiftOutput> {
    Box::new(Unsupported)
}

#[cfg(windows)]
pub(super) fn open(config: &OutputConfig) -> Box<dyn ShiftOutput> {
    Box::new(windows::GamepadProxy::new(config.proxy.clone()))
}

#[cfg(windows)]
mod windows {
    use super::super::hidhide::{Hidden, HideError, traces};
    use super::super::{Health, OutputError, Shift, ShiftOutput};
    use super::{ProxyConfig, Refusals, SLOTS, own_slots, pick_pad};
    use crate::sys::input::{device_chains, pad_state, set_rumble};
    use std::array::from_fn;
    use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering::Relaxed};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};
    use vigem_client::{Client, Error, TargetId, XGamepad, Xbox360Wired};

    /// 250 Hz, twice the rate of most wireless pads.
    const PERIOD: Duration = Duration::from_millis(4);
    /// Send even without a change now and then, in case one report got lost.
    const REFRESH: Duration = Duration::from_millis(100);
    /// Asking for an absent pad takes milliseconds, so look for it rarely.
    const SEARCH: Duration = Duration::from_millis(500);
    /// How often to look for gamepads to hide.
    const HIDE: Duration = Duration::from_secs(3);
    const NO_LED: u32 = u32::MAX;

    struct Shared {
        /// Shift buttons currently pressed by us.
        buttons: AtomicU16,
        /// The game's last rumble request, `large << 8 | small`.
        rumble: AtomicU32,
        /// Slot of the virtual pad as announced by the driver.
        led: AtomicU32,
        stop: AtomicBool,
        health: Mutex<Health>,
        /// Why the game can see the real pad as well, if it can.
        visible: Mutex<Option<HideError>>,
    }

    impl Shared {
        fn led(&self) -> Option<u8> {
            u8::try_from(self.led.load(Relaxed)).ok()
        }

        fn set_health(&self, health: Health) {
            *self.health.lock().unwrap_or_else(PoisonError::into_inner) = health;
        }

        fn health(&self) -> Health {
            let health = self.health.lock().unwrap_or_else(PoisonError::into_inner).clone();
            let visible = self.visible.lock().unwrap_or_else(PoisonError::into_inner);
            match &*visible {
                Some(why) if health == Health::Ready => {
                    Health::PadVisible { installed: *why != HideError::NotInstalled }
                }
                _ => health,
            }
        }

        fn hide_pads(&self, hidden: &mut Hidden) {
            let pads: Vec<_> = device_chains().iter().flat_map(|c| traces(c)).collect();
            let result = hidden.add(&pads);
            *self.visible.lock().unwrap_or_else(PoisonError::into_inner) = result.err();
        }
    }

    pub struct GamepadProxy {
        config: ProxyConfig,
        shared: Arc<Shared>,
        thread: Option<JoinHandle<()>>,
    }

    impl GamepadProxy {
        pub fn new(config: ProxyConfig) -> Self {
            let shared = Arc::new(Shared {
                buttons: AtomicU16::new(0),
                rumble: AtomicU32::new(0),
                led: AtomicU32::new(NO_LED),
                stop: AtomicBool::new(false),
                health: Mutex::new(Health::Starting),
                visible: Mutex::new(None),
            });
            let mut proxy = Self { config, shared, thread: None };
            proxy.start();
            proxy
        }

        fn start(&mut self) {
            let (config, shared) = (self.config.clone(), self.shared.clone());
            let thread = thread::Builder::new().name("gamepad proxy".into());
            match thread.spawn(move || run(&config, &shared)) {
                Ok(handle) => self.thread = Some(handle),
                Err(error) => self.shared.set_health(Health::Error(error.to_string())),
            }
        }
    }

    impl ShiftOutput for GamepadProxy {
        fn health(&mut self) -> Health {
            // The thread ends when the driver is missing or failing. Try again,
            // and keep reporting the last problem until that works.
            if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
                if let Some(thread) = self.thread.take()
                    && thread.join().is_err()
                {
                    self.shared.set_health(Health::Error("gamepad proxy crashed".into()));
                }
                self.start();
            }
            self.shared.health()
        }

        fn press(&mut self, shift: Shift) -> Result<(), OutputError> {
            let health = self.shared.health();
            if !health.can_press() {
                return Err(OutputError::NotReady(health));
            }
            let button = if shift.up { self.config.up } else { self.config.down };
            self.shared.buttons.store(button.mask(), Relaxed);
            Ok(())
        }

        fn release(&mut self) {
            self.shared.buttons.store(0, Relaxed);
        }

        fn is_joystick(&self) -> bool {
            true
        }
    }

    impl Drop for GamepadProxy {
        fn drop(&mut self) {
            self.shared.stop.store(true, Relaxed);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn connected() -> [bool; SLOTS] {
        from_fn(|slot| pad_state(slot as u8).is_some())
    }

    fn run(config: &ProxyConfig, shared: &Arc<Shared>) {
        if let Err(error) = try_run(config, shared) {
            shared.set_health(match error {
                Error::BusNotFound => Health::DriverMissing,
                other => Health::Error(format!("ViGEm: {other}")),
            });
        }
    }

    /// The real pad. Its motors stop no matter how the proxy ends.
    struct RealPad(u8);

    impl Drop for RealPad {
        fn drop(&mut self) {
            set_rumble(self.0, 0, 0);
        }
    }

    struct Finally<F: Fn()>(F);

    impl<F: Fn()> Drop for Finally<F> {
        fn drop(&mut self) {
            (self.0)();
        }
    }

    fn try_run(config: &ProxyConfig, shared: &Arc<Shared>) -> Result<(), Error> {
        // Whoever is there before the virtual pad appears is real, or at least
        // not ours.
        let before = connected();
        let client = Client::connect()?;
        // Dropped last, so that the real pad reappears after the virtual one
        // is gone. Hidden first, so that the game never sees both.
        let mut hidden = Hidden::default();
        shared.hide_pads(&mut hidden);

        let mut pad = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
        pad.plugin()?;
        pad.wait_ready()?;
        shared.led.store(NO_LED, Relaxed);
        shared.rumble.store(0, Relaxed);
        let notify = shared.clone();
        // Ends by itself when the virtual pad is unplugged.
        let rumble = pad.request_notification()?.spawn_thread(move |_, n| {
            notify.rumble.store(u32::from(n.large_motor) << 8 | u32::from(n.small_motor), Relaxed);
            if usize::from(n.led_number) < SLOTS {
                notify.led.store(n.led_number.into(), Relaxed);
            }
        });

        let done = AtomicBool::new(false);
        let result = thread::scope(|scope| {
            // On a thread of its own: HidHide takes a while to answer, and the
            // player's input must not wait for it.
            scope.spawn(|| {
                let mut looked = Instant::now();
                while !done.load(Relaxed) {
                    thread::sleep(Duration::from_millis(50));
                    if looked.elapsed() >= HIDE {
                        shared.hide_pads(&mut hidden);
                        looked = Instant::now();
                    }
                }
            });
            // Also after a panic, or the scope would wait forever.
            let _done = Finally(|| done.store(true, Relaxed));
            forward(config, shared, &mut pad, before)
        });
        drop(pad);
        let _ = rumble.join();
        result
    }

    fn forward(
        config: &ProxyConfig,
        shared: &Shared,
        pad: &mut Xbox360Wired<Client>,
        before: [bool; SLOTS],
    ) -> Result<(), Error> {
        let mut real: Option<RealPad> = None;
        let appeared = Instant::now();
        let mut search_at = appeared;
        let mut refusals = Refusals::default();
        let mut last_report: Option<(XGamepad, Instant)> = None;
        let mut last_rumble = 0;

        while !shared.stop.load(Relaxed) {
            let now = Instant::now();
            let led = shared.led();
            // The announcement may come late, or change. Reading our own pad
            // would keep the shift button down forever.
            if real.as_ref().is_some_and(|r| Some(r.0) == led) {
                real = None;
                search_at = now;
            }
            if real.is_none()
                && now >= search_at
                && let Some(ours) = own_slots(led, before, now - appeared)
            {
                search_at = now + SEARCH;
                real = pick_pad(connected(), ours, config.slot).map(RealPad);
                last_rumble = 0;
                shared.set_health(if real.is_some() {
                    Health::Ready
                } else {
                    Health::DeviceMissing
                });
            }

            let state = real.as_ref().and_then(|pad| pad_state(pad.0));
            if state.is_none() {
                // Let go of everything rather than freezing the last input.
                real = None;
            }
            let mut report = state.map_or_else(XGamepad::default, |(_, g)| XGamepad {
                buttons: g.wButtons.into(),
                left_trigger: g.bLeftTrigger,
                right_trigger: g.bRightTrigger,
                thumb_lx: g.sThumbLX,
                thumb_ly: g.sThumbLY,
                thumb_rx: g.sThumbRX,
                thumb_ry: g.sThumbRY,
            });
            report.buttons.raw |= shared.buttons.load(Relaxed);
            let is_news = last_report.is_none_or(|(r, at)| r != report || now - at >= REFRESH);
            if is_news {
                match pad.update(&report) {
                    Ok(()) => {
                        last_report = Some((report, now));
                        refusals.clear();
                    }
                    Err(error) if refusals.add(now) => return Err(error),
                    // Comes again in the next round.
                    Err(_) => {}
                }
            }

            if let Some(real) = &real {
                let rumble = shared.rumble.load(Relaxed);
                if rumble != last_rumble {
                    last_rumble = rumble;
                    // 0..=255 to 0..=65535
                    let scale = |motor: u32| (motor & 0xFF) as u16 * 257;
                    set_rumble(real.0, scale(rumble >> 8), scale(rumble));
                }
            }
            thread::sleep(PERIOD);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_are_single_and_distinct_bits() {
        let all = PadButton::ALL.iter().fold(0u16, |all, b| {
            assert_eq!(b.mask().count_ones(), 1);
            assert_eq!(all & b.mask(), 0);
            all | b.mask()
        });
        assert_eq!(all, 0xF3FF);
    }

    #[test]
    fn never_picks_its_own_pad() {
        let (y, n) = (true, false);
        assert_eq!(pick_pad([y, y, n, n], [y, n, n, n], None), Some(1));
        assert_eq!(pick_pad([y, n, n, n], [y, n, n, n], None), None);
        assert_eq!(pick_pad([y, y, n, n], [y, n, n, n], Some(0)), None);
        assert_eq!(pick_pad([y, y, n, y], [n, n, n, n], Some(3)), Some(3));
        assert_eq!(pick_pad([y, y, n, y], [n, n, n, n], Some(9)), None);
    }

    #[test]
    fn waits_to_learn_which_pad_is_its_own() {
        let (y, n) = (true, false);
        // The previous virtual pad was still in slot 0 when we looked, and the
        // new one takes its place. The real one is in slot 1.
        let before = [y, y, n, n];
        assert_eq!(own_slots(None, before, Duration::ZERO), None);
        let ours = own_slots(Some(0), before, Duration::ZERO).unwrap();
        assert_eq!(pick_pad([y, y, n, n], ours, None), Some(1));
        // A driver that says nothing: every newcomer is suspect.
        let ours = own_slots(None, [y, n, n, n], LED_WAIT).unwrap();
        assert_eq!(ours, [n, y, y, y]);
    }

    #[test]
    fn gives_up_only_after_a_series_of_refusals() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut refusals = Refusals::default();
        assert!(!refusals.add(at(0)));
        assert!(!refusals.add(at(499)));
        refusals.clear();
        assert!(!refusals.add(at(600)));
        assert!(!refusals.add(at(1099)));
        assert!(refusals.add(at(1100)));
    }
}
