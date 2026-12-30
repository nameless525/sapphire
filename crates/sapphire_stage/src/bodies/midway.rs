//! Whether this thread is part of the way through a frame, for debug builds to catch who reads a pose then.
//!
//! What everyone's drawn with is the last frame's until the frame's finished, or some of it is and some isn't. A
//! [`Finished`](super::Finished) frame is there to be read instead, and there's none while one is being posed.

#[cfg(debug_assertions)]
use std::cell::Cell;

#[cfg(debug_assertions)]
thread_local! {
    static MIDWAY: Cell<bool> = const { Cell::new(false) };
}

/// A frame being listed or posed on this thread, until it's dropped. It costs nothing in a release build.
pub(crate) struct Midway(());

impl Midway {
    pub(crate) fn start() -> Self {
        #[cfg(debug_assertions)]
        MIDWAY.set(true);
        Self(())
    }
}

impl Drop for Midway {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        MIDWAY.set(false);
    }
}

/// Holds, in a debug build, that nobody on this thread is part of the way through a frame.
#[track_caller]
pub(super) fn assert_settled() {
    #[cfg(debug_assertions)]
    assert!(!MIDWAY.get(), "a pose read while others are listed or posed: read it from a `Finished` frame");
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "a pose read while others are listed or posed")]
    fn a_pose_read_midway_is_caught() {
        let _midway = Midway::start();
        assert_settled();
    }

    #[test]
    fn a_pose_can_be_read_once_a_frame_is_through() {
        drop(Midway::start());
        assert_settled();
    }
}
