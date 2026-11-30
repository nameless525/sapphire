//! How late what the mixer plays reaches the ear (M6 U15), and a line's playhead as it's heard.
//!
//! [`OutputLatency`] is the estimate: the master's look-ahead ([`AudioSystem::mix_latency`]), the device's own as
//! its callbacks last said ([`DeviceStatus::latency`]), and the player's audio delay, a figure they set for a
//! Bluetooth output the OS misreports, which is often. [`HeardPlayhead`] keeps a conversation line's playhead over
//! the last moments, so its mouth is read where the sound is heard: the playhead as it was the estimate ago, not the
//! playhead less the estimate, which would move a mouth a pause or a freeze holds before the sound stops.
//!
//! [`AudioSystem::mix_latency`]: crate::AudioSystem::mix_latency
//! [`DeviceStatus::latency`]: crate::DeviceStatus::latency

use std::time::Duration;

use sapphire_assets::AssetId;

/// The most the player's audio delay may be (M6 U15): a Bluetooth output's own figure is about 150 to 250 ms.
pub const MAX_OUTPUT_DELAY: Duration = Duration::from_millis(300);

/// The most a device's own latency is taken to be (M6 U15, after its review): a Bluetooth output's is about 150 to
/// 250 ms, and a figure past half a second is a callback's misreport, which would hold every mouth back as far.
pub const MAX_DEVICE_LATENCY: Duration = Duration::from_millis(500);

/// How late what the mixer plays reaches the ear (M6 U15), by its parts: [`Self::total`] is what a face's mouth
/// waits for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutputLatency {
    /// The master's look-ahead (M6 U10).
    pub mix: Duration,
    /// The device's, from a callback to its first frame heard, as the last callback said
    /// ([`DeviceStatus::latency`](crate::DeviceStatus::latency)), at most [`MAX_DEVICE_LATENCY`].
    pub device: Duration,
    /// The player's audio delay, at most [`MAX_OUTPUT_DELAY`]: what the OS doesn't count, as a Bluetooth output's
    /// own buffer often isn't.
    pub delay: Duration,
}

impl OutputLatency {
    /// Every part.
    #[must_use]
    pub fn total(&self) -> Duration {
        self.mix + self.device + self.delay
    }
}

/// How many of a line's playheads a [`HeardPlayhead`] keeps, at least [`SPACING`] apart.
const KEPT: usize = 128;

/// The largest latency a [`HeardPlayhead`] serves: the player's delay and the device's at their bounds, and the
/// master's look-ahead (a few milliseconds) with room to spare.
const SPAN: f64 = MAX_OUTPUT_DELAY.as_secs_f64() + MAX_DEVICE_LATENCY.as_secs_f64() + 0.02;

/// The least time between two kept playheads (M6 U15, after its review): [`KEPT`] of them span [`SPAN`], 0.82 s, at
/// any frame rate, so a hold is placed within the spacing, about 6.5 ms. A frame sooner replaces the newest.
const SPACING: f64 = SPAN / (KEPT - 1) as f64;

/// A conversation line's playheads over the last moments, each by the clock of real seconds the device has played,
/// so the line can be read as it's heard: where the playhead was the output's latency ago. Allocates nothing.
#[derive(Clone, Debug)]
pub(crate) struct HeardPlayhead {
    /// The line's sound: none until its voice has started.
    sound: Option<AssetId>,
    /// `(clock, playhead)` pairs, oldest first from `next` round, `len` of them.
    kept: [(f64, f64); KEPT],
    next: usize,
    len: usize,
    /// The clock its voice ended at, played out: it's heard on until the latency has passed it.
    ended: Option<f64>,
}

impl HeardPlayhead {
    pub(crate) const fn new() -> Self {
        Self { sound: None, kept: [(0.0, 0.0); KEPT], next: 0, len: 0, ended: None }
    }

    /// The voice of `sound` is `playhead` seconds into it at `clock`. While the newest is within [`SPACING`] of the
    /// one before it, this replaces the newest, so the kept span the latency at any frame rate.
    pub(crate) fn push(&mut self, clock: f64, sound: AssetId, playhead: f64) {
        self.sound = Some(sound);
        self.ended = None;
        if self.len >= 2 && self.kept(self.len - 1).0 - self.kept(self.len - 2).0 < SPACING {
            let newest = (self.next + KEPT - 1) % KEPT;
            self.kept[newest] = (clock, playhead);
            return;
        }
        self.kept[self.next] = (clock, playhead);
        self.next = (self.next + 1) % KEPT;
        self.len = (self.len + 1).min(KEPT);
    }

    /// Its voice played out by `clock`: what's left of it is heard for the latency yet.
    pub(crate) fn end(&mut self, clock: f64) {
        if self.sound.is_some() && self.ended.is_none() {
            self.ended = Some(clock);
        }
    }

    /// The `index`th playhead kept, oldest first.
    fn kept(&self, index: usize) -> (f64, f64) {
        self.kept[(self.next + KEPT - self.len + index) % KEPT]
    }

    /// The sound, and how far into it the ear is at `clock`, `latency` seconds after the mixer: where the playhead
    /// was at `clock - latency`, between the two kept either side of it. Before the first kept, and after the last
    /// once the voice has ended, it moves at the sound's own pace, so it's negative until the line's first frame is
    /// heard. None with no voice started, and once the ear is past where the voice ended.
    pub(crate) fn heard(&self, clock: f64, latency: f64) -> Option<(AssetId, f64)> {
        let sound = self.sound?;
        let at = clock - latency;
        if self.len == 0 || self.ended.is_some_and(|ended| at >= ended) {
            return None;
        }
        let first = self.kept(0);
        if at <= first.0 {
            return Some((sound, first.1 - (first.0 - at)));
        }
        let mut before = first;
        for index in 1..self.len {
            let after = self.kept(index);
            if at <= after.0 {
                let span = after.0 - before.0;
                let share = if span > 0.0 { (at - before.0) / span } else { 1.0 };
                return Some((sound, before.1 + (after.1 - before.1) * share));
            }
            before = after;
        }
        Some((sound, before.1 + (at - before.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOUND: AssetId = AssetId::from_text("5c0e0000-0000-4000-8000-0000000000d1");

    fn near(got: Option<(AssetId, f64)>, expected: f64) -> bool {
        got.is_some_and(|(sound, seconds)| sound == SOUND && (seconds - expected).abs() < 1e-9)
    }

    /// The ear is the latency behind the mixer: before the line's first frame reaches it, negative; through a hold,
    /// the hold heard as late as the sound's; played out, heard on for the latency and then gone.
    #[test]
    fn a_line_is_heard_where_its_playhead_was_the_latency_ago() {
        let mut heard = HeardPlayhead::new();
        assert_eq!(heard.heard(0.0, 0.05), None, "nothing started");
        let dt = 0.01;
        // Plays 0.1 s, holds 0.1 s, plays 0.1 s more.
        let playhead = |step: usize| dt * step.min(10) as f64 + dt * step.saturating_sub(20) as f64;
        for step in 0..=30 {
            heard.push(dt * step as f64, SOUND, playhead(step));
        }
        let latency = 0.035;
        assert!(near(heard.heard(0.0, latency), -0.035), "the first frame isn't heard yet");
        assert!(near(heard.heard(0.05, latency), 0.015));
        assert!(near(heard.heard(0.1 + latency, latency), 0.1), "held, as the sound is heard to hold");
        assert!(near(heard.heard(0.2 + latency - 0.001, latency), 0.1), "the hold heard as late");
        assert!(near(heard.heard(0.25, latency), 0.115), "and the line again after it");
        heard.end(0.3);
        assert!(near(heard.heard(0.32, latency), 0.185), "played out, it's heard for the latency yet");
        assert_eq!(heard.heard(0.34, latency), None, "and then it's done");
        heard.push(0.4, SOUND, 0.0);
        assert!(near(heard.heard(0.4, 0.0), 0.0), "a push takes the end back");
    }

    /// Past what it keeps, the oldest playhead is read on at the sound's pace, and the kept wrap round in order.
    /// M6 U15, after its review: at 500 frames a second, the ring still spans the largest latency, so a hold is
    /// heard to start and end where it does, the latency late, within the spacing.
    #[test]
    fn at_five_hundred_frames_a_second_a_hold_is_heard_the_largest_latency_late() {
        let mut heard = HeardPlayhead::new();
        let dt = 1.0 / 500.0;
        // Plays 1 s, holds 0.5 s, plays on.
        let playhead = |step: usize| {
            let at = dt * step as f64;
            if at < 1.0 {
                at
            } else if at < 1.5 {
                1.0
            } else {
                at - 0.5
            }
        };
        let latency = SPAN;
        let mut worst: f64 = 0.0;
        for step in 0..1500 {
            let clock = dt * step as f64;
            heard.push(clock, SOUND, playhead(step));
            if clock >= latency
                && let Some((_, seconds)) = heard.heard(clock, latency)
            {
                let at = clock - latency;
                let expected = if at < 1.0 {
                    at
                } else if at < 1.5 {
                    1.0
                } else {
                    at - 0.5
                };
                worst = worst.max((seconds - expected).abs());
            }
        }
        assert!(worst <= SPACING + 1e-9, "the heard playhead strays {worst} s from the hold");
    }

    #[test]
    fn past_the_kept_it_reads_on_from_the_oldest() {
        let mut heard = HeardPlayhead::new();
        for step in 0..KEPT * 2 {
            heard.push(step as f64, SOUND, step as f64 * 0.5);
        }
        let oldest = KEPT as f64;
        assert!(near(heard.heard(oldest - 2.0, 0.0), oldest * 0.5 - 2.0));
        assert!(near(heard.heard(oldest + 10.25, 0.0), (oldest + 10.25) * 0.5));
        assert!(near(heard.heard((KEPT * 2) as f64, 1.5), (KEPT * 2) as f64 * 0.5 - 0.75));
    }

    #[test]
    fn the_estimate_is_every_part() {
        let latency = OutputLatency {
            mix: Duration::from_micros(2_000),
            device: Duration::from_micros(23_500),
            delay: Duration::from_millis(120),
        };
        assert_eq!(latency.total(), Duration::from_micros(145_500));
        assert_eq!(OutputLatency::default().total(), Duration::ZERO);
    }
}
