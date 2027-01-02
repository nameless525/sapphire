//! Characters who take hold of each other: all that the game, a scene or look-dev has to do with it.
//!
//! **[`Scene::hold`] begins a hold and [`Scene::let_go`] ends it.** What a hold is, the [`HoldBook`] says under its name;
//! who takes part, the call. Nobody out here sees a group or a contact. The poses are [`crate::bodies`]' own: whoever is in a
//! hold is posed, drawn and read as anybody is.
//!
//! A hold lasts until somebody ends it. If a hand can't reach, it opens, waits and is tried again by itself, and
//! [`Scene::hold_events`] says so. It's over, too, once one of its people falls, is stood somewhere else or is gone. As a
//! run starts over or another zone opens every hold is over and nothing is said: whoever has a [`HoldKey`] forgets it there.
//!
//! **Whoever wants holds for a while has a [`HoldKeeper`],** and says with each frame which: it begins, ends and asks again,
//! and answers how each stands.

use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_render::quality::TierId;

use super::Scene;
use crate::bodies::{Joins, assert_settled};

pub use sapphire_contact::Source;
pub use sapphire_interaction::{Ending, GroupCounts, HoldEvent, HoldKey, HoldNews, SolveCounts, SolveFor};

pub use self::keeper::{HoldKeeper, WantedHold, Wish, Wishes};
pub use super::book::{BookFault, EMBRACE, HANDSHAKE, HoldBook, HoldBookError};
pub use crate::bodies::{HoldError, Never, NotNow};
use crate::ragdolls::Blow;

mod keeper;

const ENDED_MIDWAY: &str = "a hold ended while others are listed or posed: end it between frames";

/// Where the stage's groups are.
#[derive(Default)]
pub(super) enum Joined {
    /// Nobody has held anybody yet, so there are none.
    #[default]
    None,
    Here(Box<Joins>),
    /// With the frame that's being posed.
    InAFrame,
}

impl Joined {
    /// Lends them to a frame.
    pub(super) fn lend(&mut self) -> Option<Box<Joins>> {
        match std::mem::replace(self, Self::InAFrame) {
            Self::Here(joins) => Some(joins),
            Self::None | Self::InAFrame => None,
        }
    }

    /// Takes them back once the frame's finished.
    pub(super) fn take_back(&mut self, joins: Option<Box<Joins>>) {
        *self = joins.map_or(Self::None, Self::Here);
    }

    fn here(&mut self) -> Option<&mut Joins> {
        match self {
            Self::Here(joins) => Some(joins),
            Self::None | Self::InAFrame => None,
        }
    }

    /// Those there are, or the first.
    fn made(&mut self, tier: TierId) -> Option<&mut Joins> {
        if matches!(self, Self::None) {
            *self = Self::Here(Box::new(Joins::new(tier)));
        }
        self.here()
    }
}

impl Scene {
    /// Has `who` take hold of each other as the hold `how` says, in the order that it names them. Whoever isn't in reach
    /// yet does so once they are.
    ///
    /// **Between frames:** it goes by who's drawn in the [last one](Self::finished), and is drawn with the next. The
    /// newest goes first where two holds need one hand, the game's ([`Source::Runtime`]) before a scene's
    /// ([`Source::Authored`]), and the other waits and comes back.
    ///
    /// **Each call is a hold of its own,** of the same people too: whoever wants to keep one keeps its key, and doesn't ask
    /// again while it lasts. Nor does it look at how they stand to each other. With the partner's back turned a handshake
    /// closes behind their back, so whoever offers a hand sees to that.
    ///
    /// With an error nothing has changed. It says whether to ask again.
    pub fn hold(&mut self, how: Name, who: &[Entity], by: Source) -> Result<HoldKey, HoldError> {
        let hold = self.book.find(how).ok_or(Never::NoSuchHold)?;
        let (Some(last), Some(joins)) = (&self.finished, self.joined.made(self.tier)) else {
            return Err(NotNow::Midway.into());
        };
        joins.hold(self.ecs.world_mut(), last, self.tier, hold, who, by)
    }

    /// Has everybody hold each other as `book` says from now on, but for those who do already: theirs ends as it began.
    pub fn set_holds(&mut self, book: HoldBook) {
        self.book = book;
        self.warn_of_greetings();
    }

    /// The holds there are.
    #[must_use]
    pub fn hold_book(&self) -> &HoldBook {
        &self.book
    }

    /// Ends a hold: the hands go home at the pace it says. False if it's over already.
    ///
    /// **Between frames,** which a debug build holds: while others are posed the frame has the groups, and the hold would
    /// go on.
    pub fn let_go(&mut self, hold: HoldKey) -> bool {
        assert_settled(ENDED_MIDWAY);
        self.joined.here().is_some_and(|joins| joins.let_go(hold))
    }

    /// Somebody in a hold is hit, `blow` in the world's space, and from the next frame on they give way to it and come back,
    /// still holding whom they hold, who gives way with them. False if no body answers for them: they're in no hold, aren't posed with the others
    /// yet, the tier has no bodies to spare ([`Groups::strike`](sapphire_interaction::Groups::strike)), or others are being
    /// posed. Then a hit is what it is for anybody else. So it is after a true one too, for whoever is out before their next
    /// tick.
    pub fn hit(&mut self, entity: Entity, blow: Blow) -> bool {
        self.joined.here().is_some_and(|joins| joins.strike(self.ecs.world(), entity, blow))
    }

    /// What became of the holds in the last frame, and in the calls before it. It's to be read once a frame: whoever reads it
    /// with every step misses some, or has it twice. **The simulation reads none of it** ([`HoldEvent`]).
    #[must_use]
    pub fn hold_events(&self) -> &[HoldEvent] {
        match &self.joined {
            Joined::Here(joins) => joins.groups().hold_events(),
            Joined::None | Joined::InAFrame => &[],
        }
    }

    /// What the last frame did for everybody who's in a hold, in numbers, with what was refused in the calls before it: this
    /// frame's from [`SceneShow::posed`](crate::SceneShow::posed) on, as with [`Self::hold_events`]. All 0 while nobody is in
    /// one, and while everybody is being posed. How deep a push has somebody in a wall
    /// ([`GroupCounts::pushed_in_um`]) is measured in `dev` builds alone, and 0 in others.
    #[must_use]
    pub fn hold_counts(&self) -> GroupCounts {
        match &self.joined {
            Joined::Here(joins) => joins.counts(),
            Joined::None | Joined::InAFrame => GroupCounts::default(),
        }
    }

    /// Those who hold each other, as the last frame has them, and nobody while others are posed.
    #[cfg(feature = "dev")]
    pub(crate) fn groups(&self) -> &[sapphire_interaction::Group] {
        match &self.joined {
            Joined::Here(joins) => joins.groups().all(),
            Joined::None | Joined::InAFrame => &[],
        }
    }

    /// Ends every hold, as everyone in them is somewhere else at once: another zone, or a run that starts over.
    /// Allocates nothing.
    pub(super) fn end_groups(&mut self) {
        assert_settled(ENDED_MIDWAY);
        if let Some(joins) = self.joined.here() {
            joins.start_over();
        }
        self.forget_handshake();
    }

    /// The groups themselves, once somebody has held somebody and between frames.
    #[cfg(test)]
    pub(crate) fn joins(&mut self) -> Option<&mut Joins> {
        self.joined.here()
    }
}
