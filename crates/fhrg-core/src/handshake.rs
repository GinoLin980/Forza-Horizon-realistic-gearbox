use crate::signals::LowPass;
use fhrg_telemetry::{GEAR_NEUTRAL, GEAR_REVERSE};

/// Something is wrong with the way shifts reach the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Several shift requests in a row had no effect. Usually the key or button
    /// is not bound in the game, or the gearbox is not set to manual.
    NoResponse,
    /// The gearbox moved the other way: the two keys are swapped.
    Swapped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// The requested change arrived.
    Confirmed { from: u8, to: u8 },
    /// The gear changed although nothing was requested.
    ByDriver { from: u8, to: u8 },
    /// The requested change never arrived.
    Missed { from: u8, up: bool },
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    from: u8,
    up: bool,
    sent: f64,
    /// The game reported neutral, so it did react.
    acknowledged: bool,
}

/// Matches shift requests with the gear the game reports.
///
/// The old program fired and forgot. With a slow game the reported gear is
/// still "2" when the shift into 1st is already on its way, the next request
/// goes out, and the car ends up in reverse. Here only one request can be in
/// flight, and the next one waits until the game has answered.
#[derive(Clone, Debug)]
pub(crate) struct Handshake {
    pending: Option<Pending>,
    /// Last forward or reverse gear, ignoring neutral.
    gear: Option<u8>,
    changed_at: f64,
    /// The last request that timed out, in case the answer is merely late.
    late: Option<Pending>,
    /// Until then a request in the direction that failed is pointless.
    retry_at: f64,
    failed_up: bool,
    misses: u8,
    ever_confirmed: bool,
    latency: LowPass,
    fault: Option<Fault>,
    /// Times the gear went the wrong way before any request had worked.
    contradictions: u8,
    /// Every further request would do the opposite. Lifted when the keys change
    /// or the player has been in a menu.
    halted: bool,
}

/// Longest silence before a request counts as lost. The slowest gearbox in
/// recorded data takes about 330 ms.
const TIMEOUT: f64 = 0.7;
/// The same once the game has shown neutral.
const TIMEOUT_ACK: f64 = 1.5;
/// The same for the shift from second to first.
const TIMEOUT_RISKY: f64 = 2.5;
/// A reply this late is still ours.
const LATE: f64 = 3.0;
/// A longer silence is no hanging game but a menu, where keys can be assigned.
pub(crate) const PAUSE: f64 = 5.0;

impl Default for Handshake {
    fn default() -> Self {
        Self {
            pending: None,
            gear: None,
            changed_at: f64::NEG_INFINITY,
            late: None,
            retry_at: f64::NEG_INFINITY,
            failed_up: false,
            misses: 0,
            ever_confirmed: false,
            latency: LowPass::default(),
            fault: None,
            contradictions: 0,
            halted: false,
        }
    }
}

impl Handshake {
    /// Feeds the reported gear. `gear` may be neutral.
    pub fn observe(&mut self, gear: u8, now: f64) -> Option<Event> {
        if gear == GEAR_NEUTRAL {
            if let Some(p) = &mut self.pending {
                p.acknowledged = true;
            }
            return self.expire(now);
        }
        let Some(before) = self.gear.replace(gear) else {
            self.changed_at = now;
            // After an interruption: still in the gear the request came from, so
            // it may yet be carried out.
            self.pending = self.pending.filter(|p| p.from == gear);
            return None;
        };
        if gear == before {
            return self.expire(now);
        }

        self.changed_at = now;
        // Whatever failed, failed in the previous gear.
        self.retry_at = f64::NEG_INFINITY;
        let up = gear > before;
        let request =
            self.pending.take().or_else(|| self.late.take().filter(|p| now - p.sent < LATE));
        let Some(p) = request else {
            return Some(Event::ByDriver { from: before, to: gear });
        };
        if p.up != up || gear == GEAR_REVERSE {
            if p.up != up && !self.ever_confirmed {
                self.fault = Some(Fault::Swapped);
                // Once may be the driver shifting at the same moment.
                self.contradictions = self.contradictions.saturating_add(1);
                self.halted = gear == GEAR_REVERSE || self.contradictions > 1;
            }
            return Some(Event::ByDriver { from: before, to: gear });
        }
        self.latency.update((now - p.sent) as f32, 1.0, 3.0);
        self.misses = 0;
        self.ever_confirmed = true;
        self.fault = None;
        Some(Event::Confirmed { from: before, to: gear })
    }

    fn expire(&mut self, now: f64) -> Option<Event> {
        let p = self.pending?;
        // One surplus downshift out of second selects reverse, so be very sure
        // that the first one got lost.
        let risky = !p.up && p.from == 2;
        let limit = match (p.acknowledged, risky) {
            (_, true) => TIMEOUT_RISKY,
            (true, _) => TIMEOUT_ACK,
            (false, _) => TIMEOUT.max(3.0 * f64::from(self.latency.get())).min(TIMEOUT_ACK),
        };
        if now - p.sent < limit {
            return None;
        }
        self.pending = None;
        self.late = Some(p);
        self.misses = self.misses.saturating_add(1);
        self.failed_up = p.up;
        // Back off: 0.4 s, 0.8 s … 6.4 s.
        self.retry_at = now + 0.4 * f64::from(1u32 << u32::from(self.misses.min(5) - 1));
        if self.misses >= 3 && self.fault.is_none() {
            self.fault = Some(Fault::NoResponse);
        }
        Some(Event::Missed { from: p.from, up: p.up })
    }

    /// Whether a request may be sent now.
    pub fn is_ready(&self, up: bool, now: f64) -> bool {
        !self.halted && self.pending.is_none() && (now >= self.retry_at || up != self.failed_up)
    }

    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn sent(&mut self, from: u8, up: bool, now: f64) {
        self.pending = Some(Pending { from, up, sent: now, acknowledged: false });
        self.late = None;
    }

    /// Seconds since the gear last changed.
    pub fn settled(&self, now: f64) -> f32 {
        (now - self.changed_at).min(1e6) as f32
    }

    /// Typical delay between request and new gear, seconds.
    pub fn latency(&self) -> f32 {
        let l = self.latency.get();
        if l > 0.0 { l.clamp(0.02, 0.6) } else { 0.12 }
    }

    pub fn measured_latency(&self) -> Option<f32> {
        Some(self.latency.get()).filter(|l| *l > 0.0)
    }

    /// The request was refused for a good reason: that was the last gear.
    pub fn forgive(&mut self) {
        self.misses = 0;
        if self.fault == Some(Fault::NoResponse) {
            self.fault = None;
        }
    }

    pub fn has_worked(&self) -> bool {
        self.ever_confirmed
    }

    pub fn fault(&self) -> Option<Fault> {
        self.fault
    }

    /// The stream stopped for `gap` seconds. The game may have been stuck as
    /// well, with the key press still waiting in its queue.
    pub fn interrupted(&mut self, gap: f64) {
        let pending = self.pending.map(|p| Pending { sent: p.sent + gap, ..p });
        // A hanging game does not swap the keys back, a visit to a menu may.
        let halted = self.halted && gap < PAUSE;
        self.abandon();
        self.pending = pending;
        self.halted = halted;
    }

    /// After a pause, rewind or car change nothing in flight means anything.
    pub fn abandon(&mut self) {
        self.pending = None;
        self.late = None;
        self.gear = None;
        self.halted = false;
        self.retry_at = f64::NEG_INFINITY;
        self.misses = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirms_and_measures() {
        let mut h = Handshake::default();
        h.observe(3, 0.0);
        h.sent(3, true, 1.0);
        assert!(!h.is_ready(true, 1.05));
        assert_eq!(h.observe(3, 1.05), None);
        assert_eq!(h.observe(GEAR_NEUTRAL, 1.1), None);
        assert_eq!(h.observe(4, 1.2), Some(Event::Confirmed { from: 3, to: 4 }));
        assert!(h.is_ready(true, 1.2));
        assert!((h.latency() - 0.2).abs() < 1e-3);
    }

    #[test]
    fn late_answers_still_count_as_ours() {
        let mut h = Handshake::default();
        h.observe(2, 0.0);
        h.sent(2, false, 0.0);
        // A second request from here could end in reverse: wait much longer.
        assert_eq!(h.observe(2, 2.4), None);
        assert_eq!(h.observe(2, 2.6), Some(Event::Missed { from: 2, up: false }));
        assert!(!h.is_ready(false, 2.7), "must back off before retrying");
        assert!(h.is_ready(true, 2.7), "the other direction is not affected");
        assert_eq!(h.observe(1, 2.8), Some(Event::Confirmed { from: 2, to: 1 }));
    }

    #[test]
    fn recognises_the_driver() {
        let mut h = Handshake::default();
        h.observe(3, 0.0);
        assert_eq!(h.observe(2, 1.0), Some(Event::ByDriver { from: 3, to: 2 }));
    }

    #[test]
    fn reports_dead_and_swapped_keys() {
        let mut h = Handshake::default();
        h.observe(1, 0.0);
        let mut now = 0.0;
        while h.fault().is_none() {
            now += 0.05;
            assert!(now < 30.0);
            if h.is_ready(true, now) {
                h.sent(1, true, now);
            }
            h.observe(1, now);
        }
        assert_eq!(h.fault(), Some(Fault::NoResponse));

        let mut h = Handshake::default();
        h.observe(3, 0.0);
        h.sent(3, true, 0.0);
        h.observe(2, 0.1);
        assert_eq!(h.fault(), Some(Fault::Swapped));
    }
}
