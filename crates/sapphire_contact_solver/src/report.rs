//! What a solve needs to work in, and what it gives back.

use std::fmt;

use sapphire_body::Frame;
use sapphire_contact::ContactSet;
use sapphire_math::Vec3;

use crate::figure::SEGMENTS;
use crate::maths::Vector;
use crate::matrix::TOUCH;
use crate::real::Real;
use crate::rows::Aim;
use crate::solve::{Ended, Work};

/// How much a [`Scratch`] and a [`Solution`] have room for.
///
/// The matrix's numbers grow with how much a problem hangs together: a planted foot takes 15, and a hand that holds
/// another's three for each earlier row of the two bodies'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    /// Eight at most.
    pub members: usize,
    pub goals: usize,
    /// Three a goal, or four where it may slide, two more for facing or three for a whole frame, one for each limit that a
    /// joint is near, and up to five for each two capsules, or one and an obstacle, that are near each other.
    pub rows: usize,
    /// The numbers in the matrix.
    pub numbers: usize,
    /// 64 at most.
    pub obstacles: usize,
    /// Pairs of capsules, or of one and an obstacle, that are near each other, four bytes each. With fewer the list goes
    /// less far, and is made more often.
    pub pairs: usize,
}

impl Room {
    /// For the largest group. It takes as many goals as a [`ContactSet`] has contacts, but not each with a facing: the
    /// matrix is full first. With every heel and ball planted it holds some 26 more goals between two members whose
    /// normals should meet, and the limits of joints and what keeps bodies apart share it: from the 20th on some limits are
    /// left out (see [`Report::left_out`]).
    ///
    /// Each room has every row of the closest huddles and rows that six shipped bodies make of its size, an arm round both
    /// neighbours. Broader people, or arms that hang where the next one stands, can ask for more.
    pub const EIGHT: Self = Self {
        members: 8,
        goals: ContactSet::MAX_ROWS,
        rows: 340,
        numbers: 9_000,
        obstacles: 16,
        pairs: 1_150,
    };
    /// For up to six: with every heel and ball planted, some 25 more goals of that kind, from the 20th on without all limits.
    ///
    /// Five who each lay both hands on others fill a matrix of 5,400 numbers, and could then stand in each other for
    /// 172 ticks. With 8,000 the longest was 10.
    pub const SIX: Self =
        Self { members: 6, goals: 72, rows: 260, numbers: 8_000, obstacles: 16, pairs: 800 };
    /// For up to four, the most in a group on a phone, with some 22 more goals of that kind, from the 17th on without
    /// all limits.
    ///
    /// The closest groups that shipped bodies stood in fit it. Four who each lay both hands on others don't always, and do no
    /// better in a larger one: some limits wait, and nobody stands in anybody for longer.
    pub const FOUR: Self =
        Self { members: 4, goals: 40, rows: 210, numbers: 6_500, obstacles: 16, pairs: 600 };

    /// How many rows ([`Goal::rows`](crate::Goal::rows)) all goals may have beside the soles of `planted` people, for a
    /// solve never to be [refused](Unsolved::NoRoom) for its rows or its numbers, whatever the goals join.
    #[must_use]
    pub const fn rows_beside_soles(&self, planted: usize) -> usize {
        let mut rows = 0;
        while self.takes(planted, rows + 1) {
            rows += 1;
        }
        rows
    }

    /// Whether the soles of `planted` people and any goals with `rows` rows fit.
    const fn takes(&self, planted: usize, rows: usize) -> bool {
        /// A heel's and a ball's, each a pin.
        const OF_A_FOOT: usize = 6;
        const fn each_with_those_before(rows: usize) -> usize {
            rows * rows.saturating_sub(1) / 2
        }
        // The matrix counts what a leg has to itself by the leg, and every other row with all those before it and with all
        // on the legs that it touches. The worst is one leg that has `folded` of the rows, and that each other has both
        // ends on.
        let mut folded = 0;
        while folded <= rows {
            let rest = rows - folded;
            let on_legs = 2 * planted * each_with_those_before(OF_A_FOOT)
                + folded * OF_A_FOOT
                + each_with_those_before(folded);
            let on_an_end = 2 * OF_A_FOOT + folded + TOUCH;
            if on_legs + each_with_those_before(rest) + rest * 2 * on_an_end > self.numbers {
                return false;
            }
            folded += 1;
        }
        rows + 2 * planted * OF_A_FOOT <= self.rows
    }
}

/// All the memory a solve uses, made once. A solve leaves nothing in it that the next one reads.
#[derive(Clone, Debug)]
pub struct Scratch {
    pub(crate) work: Work<f32>,
}

impl Scratch {
    #[must_use]
    pub fn new(room: Room) -> Self {
        Self { work: Work::new(room) }
    }
}

/// How a goal came out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Met {
    /// How far its first end is from where it should be, in metres: from its place, or for one that may slide from the
    /// surface or from the edge of its room, whichever is more. Of a keep-out: how much nearer than asked its two are.
    pub gap: f32,
    /// How far it has slid from the place it was asked at, in metres. Nothing for one that's pinned.
    pub slid: f32,
    /// How far its facing is off, in radians: 0 where it asks for none, and for a whole frame the one turn that would
    /// bring both directions round.
    pub turn_left: f32,
    /// How hard its place pulls, in the unit that moves a pelvis of pose weight 1 by a metre. A grip or a touch pulls
    /// with 3 at most, and a support with 30, both times the goal's weight.
    pub pull: f32,
}

/// The poses and the goals of the last solve.
#[derive(Clone, Debug)]
pub struct Solution {
    poses: Vec<[Frame; SEGMENTS]>,
    offsets: Vec<[Frame; SEGMENTS]>,
    root_wants: Vec<Vec3>,
    goals: Vec<Met>,
}

impl Solution {
    /// An empty one. It never grows within `room`.
    #[must_use]
    pub fn new(room: Room) -> Self {
        Self {
            poses: Vec::with_capacity(room.members),
            offsets: Vec::with_capacity(room.members),
            root_wants: Vec::with_capacity(room.members),
            goals: Vec::with_capacity(room.goals),
        }
    }

    /// A member's pose, as its target was given: a frame a segment under its parent, the pelvis's in the group's frame.
    #[must_use]
    pub fn pose(&self, member: usize) -> &[Frame] {
        &self.poses[member]
    }

    /// What the pose adds to the target: the pelvis's move in its translation, and for each segment the turn that goes
    /// before the target's own, in the parent's axes. So a caller fades a hold out by these, over whatever its clip does.
    #[must_use]
    pub fn offsets(&self, member: usize) -> &[Frame] {
        &self.offsets[member]
    }

    /// Where a member's root would go to meet its widest contact, from where its target has it: as far as it has moved,
    /// and that contact's gap. An estimate, for whoever may move the member by more than the solve does.
    #[must_use]
    pub fn root_wants(&self, member: usize) -> Vec3 {
        self.root_wants[member]
    }

    /// How a goal came out, by its place in [`Problem::goals`](crate::Problem::goals).
    #[must_use]
    pub fn goal(&self, goal: usize) -> Met {
        self.goals[goal]
    }

    /// Takes the answer out of `work`.
    pub(crate) fn fill<R: Real>(&mut self, work: &Work<R>) {
        let (figures, list) = (&work.figures, &work.rows.list);
        self.poses.clear();
        self.offsets.clear();
        self.root_wants.clear();
        self.goals.clear();
        self.goals.resize(work.rows.aims.len() + work.pairs.kept.len(), Met::default());
        for kept in &work.pairs.kept {
            self.goals[kept.goal].gap = work.pairs.missed(kept, figures).get();
        }
        for aim in &work.rows.aims {
            let miss = aim.miss(figures);
            self.goals[aim.goal] = Met {
                gap: miss.way.length().get(),
                slid: miss.slid.get(),
                turn_left: miss.turn.get(),
                pull: aim.pull(list).get(),
            };
        }
        for (m, figure) in figures.iter().enumerate() {
            self.poses.push(figure.frames());
            self.offsets.push(figure.offsets());
            let mut widest = (R::ZERO, Vector::default());
            for aim in work.rows.aims.iter().filter(|aim| aim.weight() > R::ZERO) {
                let Some(way) = way_for(aim, m, aim.miss(figures).way) else { continue };
                let gap = way.length();
                if gap > widest.0 {
                    widest = (gap, way);
                }
            }
            self.root_wants.push((figure.root_moved() + widest.1).get());
        }
    }
}

/// The way that member `m` would go to close a gap: none where it isn't one of the ends, or is both.
fn way_for<R: Real>(aim: &Aim<R>, m: usize, way: Vector<R>) -> Option<Vector<R>> {
    match aim.members().map(|member| member == Some(m)) {
        [true, false] => Some(-way),
        [false, true] => Some(way),
        _ => None,
    }
}

/// How a solve went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    pub iterations: u8,
    /// Whether the pose stands still with every row met within 0.05 mm and 0.05°: the last step was under 0.2 mm, and
    /// the way that's left is under a millimetre if the next ones go on shrinking as that one did. A contact that pulls
    /// as hard as it may counts as met, however wide its [`Met::gap`] or its [`Met::turn_left`]. It says "balanced here",
    /// not "the best there is": a body has more than one way to hold another. With nothing to solve it's true.
    pub settled: bool,
    /// What was made least: how far every pose is from its target, and what the goals leave open. It compares two
    /// answers to one problem, and nothing else, and only while every goal has its full weight: one that's under way is
    /// in it by about what it costs.
    pub cost: f32,
    /// How deep one capsule is in another or in an obstacle at most, in metres, past what their flesh gives, what the
    /// clips have of one body and what a [`KeepOut`](sapphire_contact::ContactKind::KeepOut) asks. A pair that
    /// a contact joins counts as far as it doesn't: not at all at full weight. Nor do two that nothing in the problem can
    /// move, as both are wholly held or one is an obstacle.
    pub deepest: f32,
    /// The most any joint is past its limit, in radians, whether there was room to hold it or not. The limits reach to
    /// wherever the target has a joint.
    pub past_limit: f32,
    /// A bit a member whose root stands within half a percent of its limit, 0.25 m or 20° from its target.
    /// [`Solution::root_wants`] says where it would go.
    pub root_stopped: u8,
    /// Whether a step still took two into or through each other after it had been worked out again as often as it may be. A
    /// limb can then be on the wrong side of another, and going on from there doesn't bring it back.
    pub crossing: bool,
    /// The most limits and pairs that a step left out for want of room: those with the most room left before they press.
    /// What a step would then have taken through each other gets the place of another, so a limb is on the wrong side of
    /// one only with [`Self::crossing`] or [`Self::gave_up`]. It can still end past a limit or in somebody, which
    /// [`Self::past_limit`] and [`Self::deepest`] tell.
    pub left_out: u16,
    /// Whether it ended because it couldn't find which limits and pairs press, or had a step that was none. People who
    /// stand deep in each other or on one spot come to that, and now and then a crowd that has more rows than room. What
    /// it hands out is as finite as any other pose and not one to show, and the same solve again would end there too.
    pub gave_up: bool,
}

impl Report {
    pub(crate) fn of<R: Real>(ended: &Ended, work: &Work<R>) -> Self {
        let (figures, rows) = (&work.figures, &work.rows);
        let mut cost = R::ZERO;
        for aim in &rows.aims {
            cost = cost + aim.cost(&rows.list);
        }
        let (mut past_limit, mut root_stopped) = (R::ZERO, 0);
        for (m, figure) in figures.iter().enumerate() {
            cost = cost + figure.cost();
            past_limit = past_limit.max(work.limits[m].past(figure));
            root_stopped |= u8::from(figure.root_stopped()) << m;
        }
        Self {
            iterations: ended.iterations,
            settled: ended.settled,
            cost: cost.get(),
            deepest: work.pairs.deepest.get(),
            past_limit: past_limit.get(),
            root_stopped,
            crossing: ended.crossing,
            left_out: u16::try_from(ended.left_out + work.pairs.left_out).unwrap_or(u16::MAX),
            gave_up: ended.gave_up,
        }
    }
}

/// Why nothing was solved. Nothing has moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsolved {
    /// A target, a goal or an obstacle has a number that isn't one.
    NotFinite,
    /// A target's or an obstacle's rotation isn't a unit turn, or a goal's normal or tangent no unit vector, or the two
    /// aren't at right angles where its facing goes by both, or something is more than 256 m from the group's origin along
    /// an axis.
    Malformed,
    /// There are more members, goals or obstacles than room, or the goals' rows or their numbers in the matrix are.
    NoRoom,
    /// A target isn't a body's 19 segments, or a goal is on a member that isn't there, or a keep-out isn't between two
    /// segments on members that have capsules and share no joint.
    Mismatched,
}

impl fmt::Display for Unsolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotFinite => "a target, a goal or an obstacle has a number that isn't one",
            Self::Malformed => "a target, a goal or an obstacle has a turn, a direction or a place that can't be one",
            Self::NoRoom => "there are more members, contacts or obstacles than room",
            Self::Mismatched => {
                "a target isn't a body's 19 segments, or a goal is on a member that isn't there, or a keep-out is \
                 between two that can't keep apart"
            }
        })
    }
}

impl std::error::Error for Unsolved {}
