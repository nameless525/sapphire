//! The timer's look at what's under the roots, made off the frame's thread (M6 T12g).
//!
//! A look walks every folder under the roots and reads every sidecar: about 20 ms each 5 s at the `budget` district's
//! 2,302 sidecars, a pass's hitch past the p95 when the poll made it (T12b's sitting). The poll now orders one
//! ([`sapphire_document::DocumentSet::look_order`]), a thread of its own walks it and compares what it found with the
//! set's look, and the first pass after it's done lands it ([`sapphire_document::DocumentSet::land`]): the frame never
//! waits for a walk. What the poll did with its own walk it does with a landed one: a copy of what's open is said,
//! nothing lands during a gesture or while something is typed, and the next look is [`RESCAN_SECONDS`] after it, or
//! longer for a look that took over 1% of that. A look the set's own moved past meanwhile (a sidecar an open wrote,
//! other roots) is dropped and another ordered at the next poll.
//!
//! A look that found nothing new leaves [`sapphire_document::DocumentSet::look_changes`] where it was, so the
//! browser's listing isn't made again ([`crate::timing::Work::listings_made`]). A test or a script that wants
//! the look a poll ordered waits for it with [`Editor::settle_roots`]; a pass never does.

use std::thread::{self, JoinHandle};
use std::time::Duration;

use sapphire_document::Look;
use sapphire_time::Stopwatch;

use super::{Editor, RESCAN_SECONDS};
use crate::timing::Span;

/// The look at the roots under way, if any.
#[derive(Debug, Default)]
pub(super) enum RootsLook {
    /// None ordered since the last landed.
    #[default]
    Idle,
    /// A thread walks it.
    Walking(JoinHandle<(Look, Duration)>),
    /// Walked, waiting for a poll that may land it: none does during a gesture or while something is typed.
    Done(Look, Duration),
}

impl Editor {
    /// Every pass's part, with a look under way: takes it from its thread once it's walked, and lands it unless a
    /// gesture is under way or something is typed. Never waits for the walk.
    pub(super) fn land_finished_roots(&mut self, now: f64) {
        if !self.looking_at_roots() {
            return;
        }
        let watch = Stopwatch::start();
        let taken = self.take_finished_look();
        let landed = self.land_roots(now, self.roots_quiet());
        if taken || landed {
            self.timings.span(Span::Roots, &watch);
        }
    }

    /// The poll's part, each second: orders the next look once it's time, none is under way and nothing is
    /// typed or dragged.
    pub(super) fn order_roots_look(&mut self, now: f64) {
        if now < self.next_rescan || self.looking_at_roots() || !self.roots_quiet() {
            return;
        }
        let watch = Stopwatch::start();
        self.order_look(now);
        self.timings.span(Span::Roots, &watch);
    }

    /// Waits for the look a poll ordered, if one is being walked, and lands it as the next pass would: for tests
    /// and scripts that check what a look finds, never a pass.
    pub fn settle_roots(&mut self) {
        if let RootsLook::Walking(walking) = std::mem::take(&mut self.roots_look) {
            self.roots_look = joined(walking);
        }
        self.land_roots(self.last_poll, self.roots_quiet());
    }

    /// Whether a look is ordered and not yet landed.
    #[must_use]
    pub fn looking_at_roots(&self) -> bool {
        !matches!(self.roots_look, RootsLook::Idle)
    }

    /// Takes a walk that's finished from its thread: says whether there was one.
    fn take_finished_look(&mut self) -> bool {
        if !matches!(&self.roots_look, RootsLook::Walking(walking) if walking.is_finished()) {
            return false;
        }
        if let RootsLook::Walking(walking) = std::mem::take(&mut self.roots_look) {
            self.roots_look = joined(walking);
        }
        true
    }

    /// Lands a walked look if `quiet`, and says whether it did.
    fn land_roots(&mut self, now: f64, quiet: bool) -> bool {
        if !quiet || !matches!(self.roots_look, RootsLook::Done(..)) {
            return false;
        }
        let RootsLook::Done(look, took) = std::mem::take(&mut self.roots_look) else { return false };
        // A look that took longer than a repository's costs a core more: looks never take over 1% of it.
        let next = now + RESCAN_SECONDS.max(took.as_secs_f64() * 100.0);
        match self.documents.land(look) {
            Ok(Some(noticed)) => {
                self.next_rescan = next;
                self.say_noticed(noticed);
            }
            // The set's look moved past its order: the next poll orders another.
            Ok(None) => self.next_rescan = now,
            Err(error) => {
                self.next_rescan = next;
                tracing::warn!(%error, "couldn't look at what's under the roots");
            }
        }
        true
    }

    /// Orders a look on a thread of its own. A thread that can't be started walks here, as the poll did before.
    fn order_look(&mut self, now: f64) {
        let order = self.documents.look_order();
        let walk = move || {
            let watch = Stopwatch::start();
            let look = order.make();
            (look, watch.elapsed())
        };
        self.roots_look = match thread::Builder::new().name("roots look".to_owned()).spawn(walk) {
            Ok(walking) => RootsLook::Walking(walking),
            Err(error) => {
                tracing::warn!(%error, "couldn't start a thread to look at the roots: looking here");
                let order = self.documents.look_order();
                let watch = Stopwatch::start();
                let look = order.make();
                RootsLook::Done(look, watch.elapsed())
            }
        };
        self.land_roots(now, true);
    }

    /// Whether a look may be ordered or landed: no gesture under way in the set or any document open, and
    /// nothing typed.
    fn roots_quiet(&self) -> bool {
        self.typed.is_none()
            && !self.documents.in_gesture()
            && !self.documents.ids().any(|id| self.documents.file(id).is_some_and(|file| file.in_gesture()))
    }
}

/// A walk's thread joined: what it found, or, if it panicked, nothing, so the timer orders another.
fn joined(walking: JoinHandle<(Look, Duration)>) -> RootsLook {
    match walking.join() {
        Ok((look, took)) => RootsLook::Done(look, took),
        Err(_) => {
            tracing::warn!("the look at the roots panicked: another comes at the next poll");
            RootsLook::Idle
        }
    }
}
