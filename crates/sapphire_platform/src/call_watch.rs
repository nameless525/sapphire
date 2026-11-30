//! Android's calls, as the audio mode says them (M6 U15): the game takes no audio focus, so it mixes with the
//! player's own audio as iOS's ambient session does, and a call suspends it as iOS's interruption does. The JNI that
//! listens and reads is `audio_session`'s; this is the state it moves, which a desktop test can drive.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};

/// `AudioManager`'s modes a call puts the device in: ringing, in a call, screening one, and (API 33) redirecting one.
/// Not `MODE_IN_COMMUNICATION` or `MODE_COMMUNICATION_REDIRECT`: voice chat (Discord and the like) mixes with the
/// game, as it does on iOS.
mod mode {
    pub(super) const RINGTONE: i32 = 1;
    pub(super) const IN_CALL: i32 = 2;
    pub(super) const CALL_SCREENING: i32 = 4;
    pub(super) const CALL_REDIRECT: i32 = 5;
}

/// Whether the audio mode `mode` is a call's, which suspends the game's mix.
pub(crate) const fn in_call(mode: i32) -> bool {
    matches!(mode, mode::RINGTONE | mode::IN_CALL | mode::CALL_SCREENING | mode::CALL_REDIRECT)
}

/// How often the mode is read where the system has no listener for it (API 29 and 30), in nanoseconds: about twice
/// a second, so a call is heard within half a second of its ring, with the JNI call not on every frame but on one
/// frame each half second.
pub(crate) const POLL_EVERY_NS: u64 = 500_000_000;

/// No read made yet, or the next due at once.
const NEVER: u64 = u64::MAX;

/// The audio mode as last heard or read, and how it's kept: by the system's listener, or read now and then.
pub(crate) struct CallWatch {
    mode: AtomicI32,
    listened: AtomicBool,
    /// When the mode was last read, in `SDL_GetTicksNS()`'s nanoseconds, or [`NEVER`].
    last_read_ns: AtomicU64,
}

impl CallWatch {
    pub(crate) const fn new() -> Self {
        Self {
            mode: AtomicI32::new(0),
            listened: AtomicBool::new(false),
            last_read_ns: AtomicU64::new(NEVER),
        }
    }

    /// The system tells a listener each change from now (API 31 and later): nothing need read it as the app polls.
    pub(crate) fn listening(&self) {
        self.listened.store(true, Ordering::Relaxed);
    }

    /// Whether the system tells a listener, so the mode needn't be polled: checked before any clock is read.
    pub(crate) fn listened(&self) -> bool {
        self.listened.load(Ordering::Relaxed)
    }

    /// A mode heard or read: whether it moved the watch into or out of a call.
    pub(crate) fn heard(&self, mode: i32) -> bool {
        in_call(self.mode.swap(mode, Ordering::Relaxed)) != in_call(mode)
    }

    /// Whether the mode should be polled at `now_ns`, `SDL_GetTicksNS()`'s nanoseconds: never with a listener, else
    /// once per [`POLL_EVERY_NS`], the first at once. Counts the read as made. Called on SDL's thread alone.
    pub(crate) fn read_due(&self, now_ns: u64) -> bool {
        if self.listened() {
            return false;
        }
        let last = self.last_read_ns.load(Ordering::Relaxed);
        let due = last == NEVER || now_ns.saturating_sub(last) >= POLL_EVERY_NS;
        if due {
            self.last_read_ns.store(now_ns, Ordering::Relaxed);
        }
        due
    }

    /// A read made at `now_ns` outside the poll (a return to the foreground), which counts as the poll's, so the
    /// next poll is [`POLL_EVERY_NS`] after it. Called on SDL's thread alone.
    pub(crate) fn read_made(&self, now_ns: u64) {
        self.last_read_ns.store(now_ns, Ordering::Relaxed);
    }

    /// Whether a call holds the device now.
    pub(crate) fn in_call(&self) -> bool {
        in_call(self.mode.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ring, a call, screening and redirecting one suspend the mix; normal and voice chat
    /// (`MODE_IN_COMMUNICATION`, `MODE_COMMUNICATION_REDIRECT`) don't.
    #[test]
    fn a_calls_modes_interrupt_and_voice_chat_and_normal_dont() {
        let interrupts: Vec<i32> = (-2..=7).filter(|&mode| in_call(mode)).collect();
        assert_eq!(interrupts, [1, 2, 4, 5]);
        let watch = CallWatch::new();
        assert!(!watch.in_call());
        assert!(watch.heard(mode::RINGTONE), "a ring starts the call");
        assert!(!watch.heard(mode::IN_CALL), "answered, still a call");
        assert!(watch.in_call());
        assert!(watch.heard(3), "voice chat isn't a call");
        assert!(!watch.in_call());
    }

    /// Polled at most once per [`POLL_EVERY_NS`], the first at once, a return's read counted as one, and never with
    /// the system's listener.
    #[test]
    fn the_mode_is_polled_twice_a_second_and_never_with_a_listener() {
        const MS: u64 = 1_000_000;
        let watch = CallWatch::new();
        let start = 7_000 * MS;
        let reads: Vec<u64> = (0..=1500).step_by(16).filter(|&ms| watch.read_due(start + ms * MS)).collect();
        assert_eq!(reads, [0, 512, 1024], "every frame asked, about twice a second read");
        assert!(watch.read_due(start + 1536 * MS), "half a second on");
        assert!(!watch.read_due(start + 2000 * MS), "and not again sooner");
        // Back from the background long after: the return reads, and the overdue poll doesn't read again.
        watch.read_made(start + 4000 * MS);
        assert!(!watch.read_due(start + 4016 * MS), "one read on a return");
        assert!(watch.read_due(start + 4500 * MS));
        watch.listening();
        assert!(!watch.read_due(start + 5000 * MS), "the system tells the listener");
    }
}
