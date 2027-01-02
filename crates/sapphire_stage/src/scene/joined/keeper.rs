//! Whoever wants holds says with each frame which ones, and is told how each stands.
//!
//! The group says what's on. What's kept here is what the asker wants, and the key of what came of it, so that a hold is
//! begun once, asked for again while it can't be had, and ended when nobody wants it any more.
//!
//! **The order in which they're asked for** is the asker's, with two exceptions, since two groups never become one:
//! - What shares somebody with a hold that's on goes first. Else a b, c d, b c would have c and d begin a group of their own,
//!   and b and c never meet.
//! - Nothing overtakes a hold that waits for room or for one of its people to leave another group, if it's for one of the same
//!   people: it would keep them where the other can't have them. One that waits for somebody to be drawn keeps nobody waiting.
//!
//! Neither helps if the people of a hold stay in two groups for as long as it's wanted. It waits, and its asker is told.

use std::ops::Deref;

use sapphire_core::Name;
use sapphire_ecs::WorldClock;
use sapphire_ecs::prelude::*;
use sapphire_timeline::MAX_HOLDS_ON;

use super::{Ending, HoldError, HoldKey, HoldNews, Never, NotNow, Source};
use crate::LOG_TARGET;
use crate::bodies::MOST_PEOPLE;
use crate::scene::Scene;

/// After how many of the world's ticks it's said of a hold that it doesn't come.
const LONG: u64 = 60;

/// A hold that somebody wants in this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WantedHold<'a> {
    /// Its name in the book.
    pub hold: Name,
    /// Who takes part, in the order that the book names them.
    pub who: &'a [Entity],
    /// What tells it from the same hold of the same people before or after it: when it began, say. 0 if there's only one.
    pub number: u64,
}

/// How a hold stands that somebody wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    /// It has been begun, and lasts until it isn't wanted any more. The hands may still be on their way.
    On,
    /// It can't be had yet, and is asked for again with the next frame. One that waits behind another has the other's reason.
    Waits(NotNow),
    /// It can't be had, and isn't asked for again while it's wanted.
    Never(Never),
    /// It was on, and the last frame ended it. Whoever still wants it with the next one has it asked for again.
    Ended(Ending),
}

/// How each of the wanted holds stands, in the asker's order.
#[derive(Clone, Copy, Debug)]
pub struct Wishes {
    all: [Wish; MAX_HOLDS_ON],
    count: usize,
}

impl Deref for Wishes {
    type Target = [Wish];

    fn deref(&self) -> &[Wish] {
        &self.all[..self.count]
    }
}

/// A hold that was wanted with the last frame.
#[derive(Clone, Debug)]
struct Kept {
    hold: Name,
    /// The first of its people, and how many it has. One of more than that is refused.
    who: [Option<Entity>; MOST_PEOPLE],
    people: usize,
    number: u64,
    stands: Stands,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    /// Nobody has been asked for it yet.
    New,
    Waits(Waiting),
    On(HoldKey),
    Never(Never),
    Ended(Ending),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Waiting {
    /// Whoever began to wait earlier has a lower one.
    turn: u64,
    /// The world's tick at which it began.
    since: u64,
    why: NotNow,
    is_said: bool,
}

impl Kept {
    fn new(wanted: &WantedHold<'_>) -> Self {
        let who = std::array::from_fn(|at| wanted.who.get(at).copied());
        Self { hold: wanted.hold, who, people: wanted.who.len(), number: wanted.number, stands: Stands::New }
    }

    fn is(&self, wanted: &WantedHold<'_>) -> bool {
        (self.hold, self.people, self.number) == (wanted.hold, wanted.who.len(), wanted.number)
            && self.who.iter().flatten().zip(wanted.who).all(|(one, other)| one == other)
    }

    fn shares_somebody_with(&self, other: &Self) -> bool {
        self.who.iter().flatten().any(|one| other.who.contains(&Some(*one)))
    }

    /// After all that wait if it doesn't.
    fn turn(&self) -> u64 {
        if let Stands::Waits(waiting) = self.stands { waiting.turn } else { u64::MAX }
    }

    /// Whether it's to be asked for.
    fn is_open(&self) -> bool {
        matches!(self.stands, Stands::New | Stands::Waits(_))
    }
}

/// Somebody's holds, from frame to frame: see the [module's page](self).
#[derive(Debug)]
pub struct HoldKeeper {
    by: Source,
    /// Those of the last frame, in the asker's order, each once.
    kept: Vec<Kept>,
    /// How many have had to wait.
    turns: u64,
}

impl HoldKeeper {
    /// One that wants nothing yet, for the game ([`Source::Runtime`]) or for a scene ([`Source::Authored`]).
    #[must_use]
    pub fn new(by: Source) -> Self {
        Self { by, kept: Vec::with_capacity(MAX_HOLDS_ON), turns: 0 }
    }

    /// Has `wanted` be what's held from the next frame on, and says how each stands. What was wanted before and isn't now is
    /// let go of.
    ///
    /// **Once a frame, and between frames,** as [`Scene::hold_events`] is read once. There's room for [`MAX_HOLDS_ON`], as in
    /// a timeline: what's past those isn't asked for and has no answer.
    ///
    /// Allocates only as a hold begins, and the first time for somebody who isn't drawn at their mesh's size.
    pub fn follow(&mut self, wanted: &[WantedHold<'_>], scene: &mut Scene) -> Wishes {
        let wanted = &wanted[..wanted.len().min(MAX_HOLDS_ON)];
        let now = scene.world().resource::<WorldClock>().0.ticks();
        self.hear(scene);
        self.take(wanted, scene);
        self.ask(wanted, scene, now);
        self.say_who_waits(now);
        let mut wishes = Wishes { all: [Wish::Waits(NotNow::Midway); MAX_HOLDS_ON], count: wanted.len() };
        for (wish, wanted) in wishes.all.iter_mut().zip(wanted) {
            let Some(kept) = self.kept.iter().find(|kept| kept.is(wanted)) else { continue };
            *wish = match kept.stands {
                // All that was new has been asked for by now, or waits behind another.
                Stands::New => continue,
                Stands::Waits(waiting) => Wish::Waits(waiting.why),
                Stands::On(_) => Wish::On,
                Stands::Never(why) => Wish::Never(why),
                Stands::Ended(how) => Wish::Ended(how),
            };
            #[cfg(feature = "dev")]
            crate::hold_views::draw_wish(scene, wanted.hold, wanted.who, *wish);
        }
        wishes
    }

    /// Every hold is over and nobody has said so, as after [`Scene::start_run_over`] or a trip to another zone. What's still
    /// wanted is asked for anew.
    pub fn forget(&mut self) {
        self.kept.clear();
    }

    /// Takes in what the last frame ended.
    fn hear(&mut self, scene: &Scene) {
        for kept in &mut self.kept {
            match kept.stands {
                // That was said a frame ago.
                Stands::Ended(_) => kept.stands = Stands::New,
                Stands::On(key) => {
                    for event in scene.hold_events().iter().filter(|event| event.hold == key) {
                        if let HoldNews::Ended(how) = event.what {
                            kept.stands = Stands::Ended(how);
                        }
                    }
                }
                Stands::New | Stands::Waits(_) | Stands::Never(_) => {}
            }
        }
    }

    /// Lets go of what isn't wanted any more, and takes in what's new.
    fn take(&mut self, wanted: &[WantedHold<'_>], scene: &mut Scene) {
        self.kept.retain(|kept| {
            let is_wanted = wanted.iter().any(|wanted| kept.is(wanted));
            if let Stands::On(key) = kept.stands
                && !is_wanted
            {
                scene.let_go(key);
            }
            is_wanted
        });
        for wanted in wanted {
            if !self.kept.iter().any(|kept| kept.is(wanted)) {
                self.kept.push(Kept::new(wanted));
            }
        }
        self.kept.sort_unstable_by_key(|kept| wanted.iter().position(|wanted| kept.is(wanted)));
    }

    /// Asks for what isn't on, each once, in the order that the [module's page](self) has.
    fn ask(&mut self, wanted: &[WantedHold<'_>], scene: &mut Scene, now: u64) {
        let mut is_asked = [false; MAX_HOLDS_ON];
        loop {
            for (at, _) in
                is_asked.iter().enumerate().take(self.kept.len()).filter(|(_, is_asked)| !**is_asked)
            {
                // It waits from here on, and so goes before the next ones that share somebody with it.
                if let Some(why) = self.ahead_of(at) {
                    self.wait(at, now, why);
                }
            }
            let joins = |kept: &Kept| {
                let on = |other: &&Kept| matches!(other.stands, Stands::On(_));
                self.kept.iter().filter(on).any(|on| on.shares_somebody_with(kept))
            };
            let may_be_asked =
                |at: &usize| !is_asked[*at] && self.kept[*at].is_open() && self.ahead_of(*at).is_none();
            let order = |at: &usize| (!joins(&self.kept[*at]), self.kept[*at].turn(), *at);
            let Some(at) = (0..self.kept.len()).filter(may_be_asked).min_by_key(order) else { break };
            is_asked[at] = true;
            let Some(wanted) = wanted.iter().find(|wanted| self.kept[at].is(wanted)) else { continue };
            match scene.hold(wanted.hold, wanted.who, self.by) {
                Ok(key) => self.kept[at].stands = Stands::On(key),
                Err(HoldError::NotNow(why)) => self.wait(at, now, why),
                Err(HoldError::Never(why)) => {
                    tracing::warn!(target: LOG_TARGET, hold = %wanted.hold, %why, "a hold can't be had");
                    self.kept[at].stands = Stands::Never(why);
                }
            }
        }
    }

    /// The reason of the one that the one at `at` has to wait behind, if there is one: it has waited for longer, for one of
    /// the same people, and for what they could take from it. Whoever isn't drawn is in no group, and may not be for long.
    fn ahead_of(&self, at: usize) -> Option<NotNow> {
        let kept = &self.kept[at];
        if !kept.is_open() {
            return None;
        }
        self.kept.iter().find_map(|other| match other.stands {
            Stands::Waits(first)
                if matches!(first.why, NotNow::NoRoom | NotNow::TwoGroups)
                    && first.turn < kept.turn()
                    && other.shares_somebody_with(kept) =>
            {
                Some(first.why)
            }
            _ => None,
        })
    }

    fn wait(&mut self, at: usize, now: u64, why: NotNow) {
        let stands = &mut self.kept[at].stands;
        if let Stands::Waits(waiting) = stands {
            waiting.why = why;
        } else {
            *stands = Stands::Waits(Waiting { turn: self.turns, since: now, why, is_said: false });
            self.turns += 1;
        }
    }

    /// Says once of each that it has waited for long.
    fn say_who_waits(&mut self, now: u64) {
        for kept in &mut self.kept {
            if let Stands::Waits(waiting) = &mut kept.stands
                && !waiting.is_said
                && now.saturating_sub(waiting.since) >= LONG
            {
                waiting.is_said = true;
                tracing::info!(target: LOG_TARGET, hold = %kept.hold, why = %waiting.why, "a hold still waits");
            }
        }
    }
}
