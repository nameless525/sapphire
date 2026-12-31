//! A step that somebody's [pace](crate::Member::pace) cuts short, where that would open a hand that holds.
//!
//! All of a part take the same share of their step, so whoever has gone as far as they may stops the others too. Two who hold
//! on to each other while their clips play need a bit of every step to stay closed, and don't get it because a third has
//! nowhere left to go. So such a step is taken in this order instead, each as far as the pace lets it:
//!
//! 1. what closes the contacts that hold two people together, by those two;
//! 2. what closes the others that hold, such as a planted sole, the limits, and what keeps two apart, which takes the whole
//!    part;
//! 3. the rest: back toward the targets, and what a contact that's still on its way pulls.
//!
//! The first two are the least steps that change their own rows as the whole one does, and nothing else that's in force. A
//! contact on its way doesn't go first, or a hand that has to come round somebody would go straight at them. Nor does a
//! sole: the ankle would pay for it, far past its limit, as somebody is pushed over.
//!
//! **A limit that's broken is in force here,** as far as there's room, also where it isn't in the whole step. There the rest of the step brings the
//! joint back, and here that may be cut off, tick after tick.

use super::{Taken, Work};
use crate::figure::{Moves, SEGMENTS};
use crate::maths::Motion;
use crate::matrix::Wanted;
use crate::pace::{Began, HARDLY};
use crate::parts::Parts;
use crate::real::Real;
use crate::rows::MEMBERS;
use crate::sweeps::{motions, pulled};
use crate::tuning::{HOLDS, MAY_OPEN, SETTLED_ARM, STEP_MOVE, STEP_TURN};

/// What goes first is done once it takes nobody farther than this, in metres.
const CLOSED: f32 = 0.0005;
/// How often a step is halved that went round and came out past the pace.
const HALVED: usize = 4;

/// Which rows a [least step](Work::least) changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum First {
    /// Those of the contacts that hold two people together.
    Holds,
    /// Those of the others that hold, the limits and what keeps two apart as well.
    AndApart,
}

impl<R: Real> Work<R> {
    /// Whether a contact that holds two people together would be left open by those `held` back, a bit each, who take
    /// `shares` of the step.
    pub(super) fn would_open(&self, held: u8, shares: &[R; MEMBERS]) -> bool {
        self.rows.holding(R::of(HOLDS)).filter(|(aim, _)| aim.joins_two()).any(|(aim, off)| {
            let on = aim.movers().into_iter().flatten().map(|on| on.member());
            let least = on.filter(|&m| held >> m & 1 != 0).fold(R::ONE, |least, m| least.min(shares[m]));
            off * (R::ONE - least) > R::of(MAY_OPEN)
        })
    }

    /// Takes a step of which some are `held_back`, in order. The others take their `shares` of it, and so much at most of the
    /// last the held ones as well. Gives how much of the last each took, and [`HARDLY`] at least while they aren't done with
    /// what goes first.
    pub(super) fn take_in_order(
        &mut self,
        parts: &Parts,
        mut shares: [R; MEMBERS],
        held_back: u8,
        began: &[Began<R>; MEMBERS],
    ) -> Taken<R> {
        let count = self.figures.len();
        let of = |members: u8| (0..count).filter(move |m| members >> m & 1 != 0);
        let asked = self.least(First::AndApart, parts);
        let mut whole = asked;
        for (m, step) in self.step.iter().enumerate() {
            whole[m] = if held_back >> m & 1 != 0 { asked[m].toward(step, shares[m]) } else { *step };
        }
        for m in of(!held_back) {
            self.move_by(m, &whole[m], shares[m]);
        }
        let joined = Parts::of(&self.rows.list[..self.rows.of_goals()]);
        let mut closing = None;
        for lead in (0..count).filter(|&m| parts.part(m) == m) {
            let those = held_back & parts.with(1 << lead);
            if those == 0 {
                continue;
            }
            let (mut first, mut then) = (asked, whole);
            if self.share_of(those, None, &asked, began) < R::ONE {
                let close = *closing.get_or_insert_with(|| self.least(First::Holds, parts));
                (first, then) = (close, asked);
                for m in of(those) {
                    let share = self.share_of(those & joined.with(1 << m), None, &close, began);
                    first[m] = close[m].times(share);
                }
            }
            let share = self.share_of(those, Some(&first), &then, began);
            for m in of(those) {
                shares[m] = shares[m] * share;
                if first[m].length(R::of(SETTLED_ARM)) > R::of(CLOSED) {
                    shares[m] = shares[m].max(R::of(HARDLY));
                }
                then[m] = first[m].toward(&then[m], share);
            }
            for m in of(those) {
                let together = those & joined.with(1 << m);
                if together.trailing_zeros() as usize == m {
                    self.move_within(together, &then, began);
                }
            }
        }
        Taken { shares, held_back }
    }

    /// Moves `members` by `steps`, a bit each. A step goes straight and a limb round, so it's looked at where they are, and
    /// halved for all of them while that's too far.
    fn move_within(&mut self, members: u8, steps: &[Moves<R>; MEMBERS], began: &[Began<R>; MEMBERS]) {
        let count = self.figures.len();
        let of = || (0..count).filter(|m| members >> m & 1 != 0);
        let mut most = [None; MEMBERS];
        for m in of() {
            most[m] = self.pace[m].map(|pace| pace.max(began[m].farthest(&self.figures[m])));
            self.move_by(m, &steps[m], R::ONE);
        }
        let mut share = R::ONE;
        for _ in 0..HALVED {
            let is_past = |m: usize| most[m].is_some_and(|most| began[m].farthest(&self.figures[m]) > most);
            if !of().any(is_past) {
                break;
            }
            share = share * R::of(0.5);
            for m in of() {
                self.figures[m].go_back(&self.before[m]);
                self.figures[m].step(&steps[m], share);
            }
        }
    }

    /// How much of the way from `first`, or from no step, to `then` all of `members` may go, a bit each.
    fn share_of(
        &self,
        members: u8,
        first: Option<&[Moves<R>; MEMBERS]>,
        then: &[Moves<R>; MEMBERS],
        began: &[Began<R>; MEMBERS],
    ) -> R {
        let mut share = R::ONE;
        for (m, figure) in self.figures.iter().enumerate().filter(|(m, _)| members >> m & 1 != 0) {
            let Some(pace) = self.pace[m] else { continue };
            let first = first.map(|first| motions(figure, &first[m], !0));
            share = began[m].within(figure, first.as_ref(), &motions(figure, &then[m], !0), pace, share);
        }
        share
    }

    /// The least step, no longer than any may be, that changes the `first` rows as the whole step does, and no other that's in
    /// force. The matrix has to be made anew after it.
    fn least(&mut self, first: First, parts: &Parts) -> [Moves<R>; MEMBERS] {
        let mut motion = [[Motion::default(); SEGMENTS]; MEMBERS];
        for (m, figure) in self.figures.iter().enumerate() {
            motion[m] = motions(figure, &self.step[m], self.rows.carrying[m]);
        }
        // The rows' pulls change places with what's wanted meanwhile, for which there's no other room.
        self.wanted.clear();
        self.wanted.extend(self.rows.list.iter().map(|row| row.push.change(&motion, &self.step)));
        self.rows.take_up_broken_limits(&mut self.wrong);
        self.rows.keep_wanted(&mut self.wanted, R::of(HOLDS), first == First::AndApart);
        for (row, wanted) in self.rows.list.iter_mut().zip(&mut self.wanted) {
            std::mem::swap(&mut row.pull, wanted);
        }
        self.matrix.forget();
        self.matrix.solve(&self.figures, &self.eases, &mut self.rows, Wanted::InPulls);
        let mut least = [Moves::default(); MEMBERS];
        for (m, figure) in self.figures.iter().enumerate() {
            least[m] = pulled(figure, m, &self.rows.list, &self.eases[m]);
        }
        for (row, pull) in self.rows.list.iter_mut().zip(self.wanted.drain(..)) {
            row.pull = pull;
        }
        for &at in &self.wrong {
            self.rows.list[usize::from(at)].on = false;
        }
        self.matrix.forget();
        let most = R::of(STEP_MOVE);
        let longest = parts.most(&least.each_ref().map(|moves| moves.length(R::of(STEP_MOVE / STEP_TURN))));
        std::array::from_fn(|m| if longest[m] > most { least[m].times(most / longest[m]) } else { least[m] })
    }
}
