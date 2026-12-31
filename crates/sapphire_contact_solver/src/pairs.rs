//! Which capsules come near each other, and what keeps them apart.
//!
//! **A list first.** Eight people have some ten thousand pairs of capsules, and nearly all are far apart. Those that
//! could meet soon are listed once, and measured again only when their capsules have moved as far as lay between them.
//! When something has gone farther than the list allowed for, it's made anew.
//!
//! **How near two may come** is what [`joins`](crate::joins) says.
//!
//! **An obstacle is one of a pair as well** ([`obstacles`]). It's in the list of each member that it's near.

use std::ops::Range;

use crate::capsule::{Balls, Between, Bounds, CAPSULES, Line, RIDDEN, Roll};
use crate::figure::Figure;
use crate::joins::{Each, Joins, beside, boxes_of, capsule, place};
use crate::maths::Vector;
use crate::obstacles::{self, Meeting};
use crate::problem::Problem;
use crate::real::Real;
use crate::report::Room;
use crate::rows::MEMBERS;
use crate::tuning::{CLOSE, CLOSE_STILL, ENDS_APART, JOINED, LISTED_BY, LISTED_LESS};

/// A capsule of the problem: `CAPSULES` for each member, by member. And after those of the most members an obstacle, by
/// the order of their keys. A pair has it second.
pub(crate) type Name = u8;

pub(crate) const OBSTACLES: usize = MEMBERS * CAPSULES;
const _: () = assert!(OBSTACLES + obstacles::MOST <= Name::MAX as usize + 1);

pub(crate) const fn name(member: usize, capsule: usize) -> Name {
    (member * CAPSULES + capsule) as Name
}

/// Whose capsule it is, and which. Not for an obstacle.
pub(crate) const fn whose(name: Name) -> (usize, usize) {
    debug_assert!(obstacle(name).is_none());
    (name as usize / CAPSULES, name as usize % CAPSULES)
}

/// Which obstacle it is, if it's one.
pub(crate) const fn obstacle(name: Name) -> Option<usize> {
    (name as usize).checked_sub(OBSTACLES)
}

/// Two that could meet.
#[derive(Clone, Copy, Debug)]
struct Listed {
    pair: [Name; 2],
    /// How far they may both have gone, together, before they can be within nothing of each other, in tenths of a
    /// millimetre. The last bit says that a goal has to do with them.
    clear: u16,
}

const TENTHS: f32 = 1e4;
const ASKED: u16 = 1 << 15;

impl Listed {
    /// Two that are `room` from being too near after they have `gone` so far.
    fn new<R: Real>(pair: [Name; 2], room: R, gone: R, asked: bool) -> Self {
        // Rounded down, and never past what the bits hold.
        let clear = ((room + gone).get() * TENTHS).clamp(0.0, f32::from(ASKED - 1)) as u16;
        Self { pair, clear: if asked { clear | ASKED } else { clear } }
    }

    fn asked(self) -> bool {
        self.clear & ASKED != 0
    }

    /// The least they can be from being too near after they have `gone` so far.
    fn room<R: Real>(self, gone: R) -> R {
        R::of(f32::from(self.clear & !ASKED) / TENTHS) - gone
    }
}

/// One place at which a pair is near.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Near<R> {
    pub pair: [Name; 2],
    /// Which of the pair's places it is: where they are [nearest](NEAREST), either end of the stretch they lie side by side
    /// for, or the end that a step would take [past](PAST) an
    /// obstacle.
    pub place: u8,
    pub balls: Balls<R>,
    /// How much room is left there: below zero they are too near.
    pub room: R,
    /// How far a contact joins them, from 0 to 1.
    pub joined: R,
    /// How that place runs along the two, where they are nearest.
    pub rolls: [Option<Roll<R>>; 2],
}

/// The numbers of a [`Near::place`]. The two of the stretch lie between them.
pub(crate) const NEAREST: u8 = 0;
pub(crate) const PAST: u8 = 3;

#[derive(Clone, Debug, Default)]
pub(crate) struct Pairs<R> {
    /// Whether anything is kept apart.
    keep_out: bool,
    pub joins: Joins<R>,
    /// Where the pose has the capsules, and where the step takes them.
    lines: Each<Line<R>>,
    next: Each<Line<R>>,
    /// The boxes round them where the pose has them, once [`Self::begin`] has begun with it.
    boxes: Each<Bounds<R>>,
    /// How far each has gone at most since the list was made, and how far the step takes it.
    moved: Each<R>,
    step: Each<R>,
    /// Each member's own pairs and those with obstacles, in the order of their names, and after them those between two.
    list: Vec<Listed>,
    /// Those that the step takes through each other, and at which [`Near::place`].
    found: Vec<(Listed, u8)>,
    own: [Range<usize>; MEMBERS],
    shared: Range<usize>,
    /// How far from being too near the list goes, and the rows.
    reach: R,
    close: R,
    /// How many pairs there was no room for on the list.
    pub left_out: usize,
    /// How much too near the nearest two are, as far as no contact joins them.
    pub deepest: R,
    /// The same for each member, in anybody or anything.
    pub depths: [R; MEMBERS],
}

impl<R: Real> Pairs<R> {
    pub fn with_room(room: Room) -> Self {
        Self {
            joins: Joins::with_room(room),
            lines: Vec::with_capacity(room.members),
            next: Vec::with_capacity(room.members),
            boxes: Vec::with_capacity(room.members),
            moved: Vec::with_capacity(room.members),
            step: Vec::with_capacity(room.members),
            list: Vec::with_capacity(room.pairs),
            found: Vec::with_capacity(room.rows),
            ..Self::default()
        }
    }

    /// What [`Self::with_room`] allocates.
    pub const fn bytes(room: Room) -> usize {
        let capsule = 2 * size_of::<Line<R>>() + size_of::<Bounds<R>>() + 2 * size_of::<R>();
        Joins::<R>::bytes(room)
            + room.members * CAPSULES * capsule
            + room.pairs * size_of::<Listed>()
            + room.rows * size_of::<(Listed, u8)>()
    }

    /// Takes a problem in, with `figures` as their targets have them.
    pub fn take(&mut self, problem: &Problem<'_>, figures: &[Figure<R>]) {
        let count = figures.len();
        self.keep_out = problem.keep_out;
        self.joins.take(problem, figures);
        for lines in [&mut self.lines, &mut self.next] {
            lines.clear();
            lines.resize(count, [Line::default(); CAPSULES]);
        }
        self.boxes.clear();
        self.boxes.resize(count, [Bounds::default(); CAPSULES]);
        for numbers in [&mut self.moved, &mut self.step] {
            numbers.clear();
            numbers.resize(count, [R::ZERO; CAPSULES]);
        }
        self.list.clear();
        (self.own, self.shared) = (std::array::from_fn(|_| 0..0), 0..0);
        (self.left_out, self.close) = (0, R::of(CLOSE));
        (self.deepest, self.depths) = (R::ZERO, [R::ZERO; MEMBERS]);
        if self.keep_out {
            place(figures, &self.joins.hands, &mut self.lines);
            self.joins.take_own(figures, &self.lines);
        }
    }

    /// Lists what's near, with everybody where the solve begins.
    pub fn set_out(&mut self, figures: &[Figure<R>]) {
        if self.keep_out {
            place(figures, &self.joins.hands, &mut self.lines);
            self.list(figures, R::of(CLOSE + LISTED_BY));
        }
    }

    /// Lists every pair that has less than `reach` between it and being too near, from where the capsules are. With no
    /// room for so many it goes less far, and the farthest are taken off again.
    fn list(&mut self, figures: &[Figure<R>], reach: R) {
        self.reach = reach;
        self.list.clear();
        let (mut left_out, mut beyond) = (0, 0);
        // A box round each capsule and one round each member, and what moves each capsule.
        let mut boxes = [[Bounds::default(); CAPSULES]; MEMBERS];
        let mut whole = [Bounds::default(); MEMBERS];
        for (m, (own, whole)) in boxes.iter_mut().zip(&mut whole).enumerate().take(figures.len()) {
            *own = boxes_of(figures, &self.joins.hands, &self.lines, m);
            *whole = own.iter().skip(1).fold(own[0], |whole, bounds| whole.with(bounds));
        }
        let movers = movers(figures);
        let most_asked = self.most_asked();
        let mut add = |this: &mut Self, m: usize, a: usize, n: usize, b: usize| {
            let pair = [name(m, a), name(n, b)];
            let kept = this.joins.kept(pair).next().is_some();
            if can_meet(pair, &movers, kept) {
                left_out += this.enlist(pair, boxes[m][a].apart(&boxes[n][b]), kept, figures);
            }
        };
        for (m, own) in boxes.iter().enumerate().take(figures.len()) {
            if !self.joins.is_solid(m) {
                continue;
            }
            for a in 0..CAPSULES {
                let near = own[a].widened(self.reach + most_asked);
                for b in (a + 1..CAPSULES).filter(|&b| near.meets(&own[b])) {
                    add(self, m, a, m, b);
                }
                for at in 0..self.joins.obstacles.len() {
                    let bounds = &self.joins.obstacles[at].bounds;
                    let pair = [name(m, a), (OBSTACLES + at) as Name];
                    if near.meets(bounds) && can_meet(pair, &movers, false) {
                        beyond += self.enlist(pair, own[a].apart(bounds), false, figures);
                    }
                }
            }
        }
        for m in 0..figures.len() {
            if !self.joins.is_solid(m) {
                continue;
            }
            for n in m + 1..figures.len() {
                // Nothing that this doesn't meet is as near as the list goes.
                let wide = whole[n].widened(self.reach + most_asked);
                if !self.joins.is_solid(n) || !wide.meets(&whole[m]) {
                    continue;
                }
                for a in (0..CAPSULES).filter(|&a| wide.meets(&boxes[m][a])) {
                    let near = boxes[m][a].widened(self.reach + most_asked);
                    for b in (0..CAPSULES).filter(|&b| near.meets(&boxes[n][b])) {
                        add(self, m, a, n, b);
                    }
                }
            }
        }
        let mut from = 0;
        for (m, own) in self.own.iter_mut().enumerate().take(figures.len()) {
            let is_own = |listed: &&Listed| {
                let [a, b] = listed.pair;
                whose(a).0 == m && (obstacle(b).is_some() || whose(b).0 == m)
            };
            let count = self.list[from..].iter().take_while(is_own).count();
            *own = from..from + count;
            from += count;
        }
        self.shared = from..self.list.len();
        self.left_out = self.left_out.max(left_out + beyond);
        self.moved.fill([R::ZERO; CAPSULES]);
    }

    /// Lists a pair whose boxes are so far `apart`, unless it's farther off than the list goes or a contact joins it wholly.
    /// Gives 1 where there's no room for it.
    fn enlist(&mut self, pair: [Name; 2], apart: R, kept: bool, figures: &[Figure<R>]) -> usize {
        let room = apart - self.joins.wanted(pair, figures, kept);
        if room >= self.reach {
            return 0;
        }
        // No contact makes a pair's room less, so it's asked last.
        let joined = self.joins.joined(pair);
        if joined > R::of(JOINED) {
            return 0;
        }
        while self.list.len() == self.list.capacity() && self.reach > R::of(CLOSE) {
            self.reach = (self.reach * R::of(LISTED_LESS)).max(R::of(CLOSE));
            let reach = self.reach;
            self.list.retain(|listed| listed.room(R::ZERO) < reach);
        }
        if room >= self.reach {
            return 0;
        }
        if self.list.len() == self.list.capacity() {
            return 1;
        }
        self.list.push(Listed::new(pair, room, R::ZERO, kept || joined > R::ZERO));
        0
    }

    /// Makes ready to measure, as the capsules are now. Whatever is asked after is by the same pose.
    pub fn begin(&mut self, figures: &[Figure<R>]) {
        (self.deepest, self.depths) = (R::ZERO, [R::ZERO; MEMBERS]);
        if !self.keep_out {
            return;
        }
        for (m, boxes) in self.boxes.iter_mut().enumerate() {
            *boxes = boxes_of(figures, &self.joins.hands, &self.lines, m);
        }
        let gone = self.farthest(|m, c| self.moved[m][c]);
        if gone + gone > self.reach - R::of(CLOSE) {
            self.list(figures, R::of(CLOSE + LISTED_BY));
        }
    }

    /// Calls `each` with every place where a pair is near: `member`'s own pairs and those with obstacles, or with none those
    /// between two members.
    pub fn near(&mut self, member: Option<usize>, figures: &[Figure<R>], mut each: impl FnMut(Near<R>)) {
        let listed = member.map_or(self.shared.clone(), |m| self.own[m].clone());
        for at in listed {
            let listed = self.list[at];
            let pair = listed.pair;
            let gone = self.gone(pair);
            if listed.room(gone) >= self.close {
                continue;
            }
            let wanted = self.joins.wanted(pair, figures, listed.asked());
            let [a, b] = pair.map(|name| self.bounds(name, &self.boxes));
            let room = a.apart(b) - wanted;
            if room >= self.close {
                self.list[at] = Listed::new(pair, room, gone, listed.asked());
                continue;
            }
            let meeting = self.meeting(pair, figures, &self.lines);
            let nearest = meeting.nearest();
            let room = nearest.gap - wanted;
            if room >= self.close {
                self.list[at] = Listed::new(pair, room, gone, listed.asked());
                continue;
            }
            let (m, c) = whose(pair[0]);
            let run = |share| capsule(figures, &self.joins.hands, m, c).run(share, nearest.shares[0]);
            let ends = meeting.stretch(&nearest).map(|end| (end, run(end.shares[0])));
            let rolls = meeting.rolls(&nearest);
            let joined = if listed.asked() { self.joins.joined(pair) } else { R::ZERO };
            let depth = -room * (R::ONE - joined);
            self.deepest = self.deepest.max(depth);
            for name in pair.into_iter().filter(|&name| obstacle(name).is_none()) {
                let of = &mut self.depths[whose(name).0];
                *of = of.max(depth);
            }
            each(Near { pair, place: NEAREST, balls: nearest, room, joined, rolls });
            for (place, (balls, apart)) in (1..).zip(ends) {
                let room = balls.gap - wanted;
                if apart > R::of(ENDS_APART) && room < self.close {
                    each(Near { pair, place, balls, room, joined, rolls: [None; 2] });
                }
            }
            self.list[at] = Listed::new(pair, room, gone, listed.asked());
        }
    }

    /// Takes in where a step would leave everybody. What [`Self::near`] measured stays as it is until
    /// [`Self::arrive`].
    pub fn follow(&mut self, figures: &[Figure<R>]) {
        if !self.keep_out {
            return;
        }
        place(figures, &self.joins.hands, &mut self.next);
        for ((step, from), to) in self.step.iter_mut().zip(&self.lines).zip(&self.next) {
            for (c, step) in step.iter_mut().enumerate() {
                let begins = to[c].from - from[c].from;
                let ends = begins + (to[c].along - from[c].along);
                *step = begins.squared().max(ends.squared()).sqrt();
            }
        }
    }

    /// Finds every pair that the step would take through each other, or into each other: from its room to less than none, by
    /// as much as the two go. Those that somebody `knows` at that place don't count. False if there's none.
    ///
    /// Where they are nearest doesn't tell all: an arm that turns takes its hand over a bar that lay at its elbow. So its
    /// ends count too, against the plane between the two, but only if it's on the bar's other side afterwards. It isn't
    /// asked of two limbs, thick as they are: nothing went through that way in 1,200 groups, but see
    /// [`Report::left_out`](crate::Report::left_out) for heaps.
    pub fn find_crossed(&mut self, figures: &[Figure<R>], knows: impl Fn([Name; 2], u8) -> bool) -> bool {
        self.found.clear();
        let farthest = self.farthest(|m, c| self.step[m][c]);
        if !self.keep_out || farthest + farthest < self.close {
            return false;
        }
        let gone = self.farthest(|m, c| self.moved[m][c] + self.step[m][c]);
        if gone + gone > self.reach {
            self.list(figures, R::of(CLOSE) + R::of(LISTED_BY).max(farthest + farthest));
        }
        // The box round the way that each capsule goes.
        let mut ways = [[Bounds::default(); CAPSULES]; MEMBERS];
        for (m, ways) in ways.iter_mut().enumerate().take(figures.len()) {
            *ways = boxes_of(figures, &self.joins.hands, &self.next, m);
            for (way, before) in ways.iter_mut().zip(&self.boxes[m]) {
                *way = way.with(before);
            }
        }
        for at in 0..self.list.len() {
            self.look(self.list[at], figures, &ways, &knows);
        }
        self.look_beyond(figures, &ways, &knows);
        !self.found.is_empty()
    }

    /// Looks at the pairs that go farther together than the list does, which has no room for so many: whatever isn't on it
    /// was at least [`Self::reach`] from being too near when it was made.
    fn look_beyond(
        &mut self,
        figures: &[Figure<R>],
        ways: &[[Bounds<R>; CAPSULES]; MEMBERS],
        knows: &impl Fn([Name; 2], u8) -> bool,
    ) {
        // How far each has gone since then, with the step.
        let gone = |this: &Self, m: usize, c: usize| this.moved[m][c] + this.step[m][c];
        let farthest = self.farthest(|m, c| gone(self, m, c));
        let reach = self.reach;
        if farthest + farthest <= reach {
            return;
        }
        let (movers, most_asked) = (movers(figures), self.most_asked());
        for (m, a) in (0..figures.len()).flat_map(|m| (0..CAPSULES).map(move |a| (m, a))) {
            let own = gone(self, m, a);
            let way = ways[m][a].widened(most_asked);
            for at in (0..self.joins.obstacles.len()).filter(|_| own > reach) {
                if way.meets(&self.joins.obstacles[at].bounds) {
                    self.look_unlisted([name(m, a), (OBSTACLES + at) as Name], &movers, figures, ways, knows);
                }
            }
            if own + farthest <= reach {
                // No two with it do either.
                continue;
            }
            let later = (m..figures.len()).flat_map(|n| (0..CAPSULES).map(move |b| (n, b)));
            for (n, b) in later.filter(|&other| other > (m, a)) {
                if own + gone(self, n, b) > reach && way.meets(&ways[n][b]) {
                    self.look_unlisted([name(m, a), name(n, b)], &movers, figures, ways, knows);
                }
            }
        }
    }

    /// [Looks](Self::look) at `pair` if it isn't on the list, but could be if that went on.
    fn look_unlisted(
        &mut self,
        pair: [Name; 2],
        movers: &Movers,
        figures: &[Figure<R>],
        ways: &[[Bounds<R>; CAPSULES]; MEMBERS],
        knows: &impl Fn([Name; 2], u8) -> bool,
    ) {
        let kept = obstacle(pair[1]).is_none() && self.joins.kept(pair).next().is_some();
        let solid = |name| obstacle(name).is_some() || self.joins.is_solid(whose(name).0);
        if !pair.into_iter().all(solid) || !can_meet(pair, movers, kept) {
            return;
        }
        if self.is_listed(pair) {
            return;
        }
        let joined = self.joins.joined(pair);
        if joined <= R::of(JOINED) {
            self.look(Listed::new(pair, R::ZERO, R::ZERO, kept || joined > R::ZERO), figures, ways, knows);
        }
    }

    /// Whether `pair` is on the list. That's in the order in which [`Self::list`] looks at them, so it's found by halves:
    /// a solve can ask this of a hundred thousand far pairs, and the list has hundreds.
    fn is_listed(&self, pair: [Name; 2]) -> bool {
        // Each one's own come first, with the obstacles that they're near, and then by which two they're of.
        let order = |[a, b]: [Name; 2]| {
            let m = whose(a).0;
            (m, if obstacle(b).is_some() { m } else { whose(b).0 }, a, b)
        };
        let (m, n, ..) = order(pair);
        let among = if m == n { &self.own[m] } else { &self.shared };
        self.list[among.clone()].binary_search_by_key(&order(pair), |listed| order(listed.pair)).is_ok()
    }

    /// Whether the step takes `listed` through each other, or into each other, where nobody `knows` of it. Then it's found.
    fn look(
        &mut self,
        listed: Listed,
        figures: &[Figure<R>],
        ways: &[[Bounds<R>; CAPSULES]; MEMBERS],
        knows: &impl Fn([Name; 2], u8) -> bool,
    ) {
        let pair = listed.pair;
        let go = far(pair, &self.step);
        if go < self.close || listed.room(self.gone(pair)) >= go {
            return;
        }
        let wanted = self.joins.wanted(pair, figures, listed.asked());
        let [a, b] = pair.map(|name| self.bounds(name, ways));
        if a.apart(b) >= wanted.max(R::ZERO) {
            return;
        }
        let balls = self.meeting(pair, figures, &self.lines).nearest();
        let room = balls.gap - wanted;
        if room >= go {
            return;
        }
        // Where the two nearest places are after the step, along the way they lay apart before it.
        let moves = [0, 1].map(|k| {
            let own = obstacle(pair[k]).is_none().then(|| whose(pair[k]));
            own.map_or(Vector::default(), |(m, c)| self.next[m][c].at(balls.shares[k]) - balls.at[k])
        });
        // One that was near already counts as well: its row may wait, or have gone for want of room.
        let nearest = room + balls.apart.dot(moves[0] - moves[1]) < R::ZERO;
        let place = if nearest && !knows(pair, NEAREST) {
            NEAREST
        } else if obstacle(pair[1]).is_some()
            && !knows(pair, PAST)
            && self.past(pair, figures, &balls).1 < wanted
            && self.meeting(pair, figures, &self.next).nearest().apart.dot(balls.apart) < R::ZERO
        {
            PAST
        } else {
            return;
        };
        // More than there are rows for can't be told apart from more by one.
        if self.found.len() < self.found.capacity() {
            self.found.push((listed, place));
        }
    }

    /// The end of `pair`'s capsule that the step takes farthest behind its obstacle, by the way that the two lay apart at
    /// `nearest`: as it was before that, and how far it's apart that way after it.
    fn past(&self, pair: [Name; 2], figures: &[Figure<R>], nearest: &Balls<R>) -> (Balls<R>, R) {
        let (m, c) = whose(pair[0]);
        let (shape, out) = (capsule(figures, &self.joins.hands, m, c), nearest.apart);
        let far = |lines: &Each<Line<R>>, share: R| lines[m][c].at(share).dot(out) - shape.thick(share);
        // Nothing of the obstacle is farther that way than its nearest place.
        let surface = far(&self.lines, nearest.shares[0]) - nearest.gap;
        let ends = [R::ZERO, R::ONE].map(|share| (share, far(&self.next, share) - surface));
        let (share, left) = if ends[1].1 < ends[0].1 { ends[1] } else { ends[0] };
        let at = [self.lines[m][c].at(share), nearest.at[1]];
        let gap = far(&self.lines, share) - surface;
        (Balls { shares: [share, nearest.shares[1]], at, gap, ..*nearest }, left)
    }

    /// Whose are the pairs that [`Self::find_crossed`] found, a bit each.
    pub fn who_crossed(&self) -> u8 {
        let names = self.found.iter().flat_map(|(listed, _)| listed.pair);
        names.filter(|&name| obstacle(name).is_none()).fold(0, |who, name| who | 1 << whose(name).0)
    }

    /// What [`Self::find_crossed`] found, as it was before the step.
    pub fn crossed(&self, figures: &[Figure<R>]) -> impl Iterator<Item = Near<R>> {
        self.found.iter().map(|&(listed, place)| {
            let pair = listed.pair;
            let mut balls = self.meeting(pair, figures, &self.lines).nearest();
            if place == PAST {
                balls = self.past(pair, figures, &balls).0;
            }
            let room = balls.gap - self.joins.wanted(pair, figures, listed.asked());
            let joined = if listed.asked() { self.joins.joined(pair) } else { R::ZERO };
            Near { pair, place, balls, room, joined, rolls: [None; 2] }
        })
    }

    /// The step is taken.
    pub fn arrive(&mut self) {
        let farthest = self.farthest(|m, c| self.step[m][c]);
        for (moved, step) in self.moved.iter_mut().flatten().zip(self.step.iter().flatten()) {
            *moved = *moved + *step;
        }
        std::mem::swap(&mut self.lines, &mut self.next);
        // Rows are for what the next step could bring together, which goes less far than this one.
        self.close = (farthest + farthest + R::of(CLOSE_STILL)).min(R::of(CLOSE));
    }

    fn farthest(&self, far: impl Fn(usize, usize) -> R) -> R {
        let each = (0..self.lines.len()).flat_map(|m| (0..CAPSULES).map(move |c| (m, c)));
        each.fold(R::ZERO, |most, (m, c)| most.max(far(m, c)))
    }

    /// The widest gap that a goal asks for: more than the list goes, it may be.
    fn most_asked(&self) -> R {
        self.joins.kept.iter().fold(R::ZERO, |most, kept| most.max(kept.gap))
    }

    /// How far the two of `pair` have gone together since the list was made.
    fn gone(&self, pair: [Name; 2]) -> R {
        far(pair, &self.moved)
    }

    /// The box round it: one of `boxes`, or an obstacle's.
    fn bounds<'a>(&'a self, name: Name, boxes: &'a [[Bounds<R>; CAPSULES]]) -> &'a Bounds<R> {
        obstacle(name).map_or_else(
            || {
                let (m, c) = whose(name);
                &boxes[m][c]
            },
            |at| &self.joins.obstacles[at].bounds,
        )
    }

    /// How the two of `pair` lie to each other where their middle lines are `lines`.
    fn meeting<'a>(
        &'a self,
        pair: [Name; 2],
        figures: &'a [Figure<R>],
        lines: &'a Each<Line<R>>,
    ) -> Meeting<'a, R> {
        let of = |name| {
            let (m, c) = whose(name);
            (capsule(figures, &self.joins.hands, m, c), &lines[m][c])
        };
        let (own, line) = of(pair[0]);
        if let Some(at) = obstacle(pair[1]) {
            return self.joins.obstacles[at].against(own, line);
        }
        let (other, to) = of(pair[1]);
        Meeting::Two(Between::new([own, other], [line, to]))
    }
}

/// What moves each capsule: its member's segment, or nothing.
type Movers = [[Option<(usize, usize)>; CAPSULES]; MEMBERS];

fn movers<R: Real>(figures: &[Figure<R>]) -> Movers {
    let of = |m: usize| figures.get(m).map(|figure| RIDDEN.map(|s| figure.moved_by(s).map(|s| (m, s))));
    std::array::from_fn(|m| of(m).unwrap_or_default())
}

/// Whether the two of `pair` can go into each other: something moves them against each other, and they don't hang so near
/// on one body that they always touch, unless a goal says how near they may come.
fn can_meet(pair: [Name; 2], movers: &Movers, kept: bool) -> bool {
    let (m, a) = whose(pair[0]);
    if obstacle(pair[1]).is_some() {
        return movers[m][a].is_some();
    }
    let (n, b) = whose(pair[1]);
    movers[m][a] != movers[n][b] && (kept || m != n || !beside(RIDDEN[a], RIDDEN[b]))
}

/// How far the two of `pair` go together, by `each`. An obstacle goes nowhere.
fn far<R: Real>(pair: [Name; 2], each: &Each<R>) -> R {
    pair.into_iter()
        .filter(|&name| obstacle(name).is_none())
        .map(whose)
        .fold(R::ZERO, |sum, (m, c)| sum + each[m][c])
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec3;

    use super::*;
    use crate::common::{block, seven_hold_one};

    /// A pair is found on the list if it's there, and no other is: with room for all that's near, and with less.
    #[test]
    fn a_listed_pair_is_found_by_halves() {
        let mut scene = seven_hold_one();
        scene.obstacles.push(block(Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.2)));
        scene.obstacles.push(block(Vec3::new(0.6, 1.0, 0.2), Vec3::splat(0.3)));
        for room in [6000, 300] {
            let mut pairs = Pairs::<f32>::with_room(Room { pairs: room, ..Room::EIGHT });
            scene.problem(0, |problem| {
                let figures: Vec<_> = (problem.members.iter())
                    .map(|member| Figure::new(member, member.target.try_into().expect("a frame a segment")))
                    .collect();
                pairs.take(problem, &figures);
                pairs.set_out(&figures);
            });
            let capsules = || (0..8).flat_map(|m| (0..CAPSULES).map(move |c| name(m, c)));
            let obstacles = [OBSTACLES as Name, (OBSTACLES + 1) as Name];
            let mut found = 0;
            for a in capsules() {
                for b in capsules().filter(|&b| b > a).chain(obstacles) {
                    let there = pairs.list.iter().any(|listed| listed.pair == [a, b]);
                    assert_eq!(pairs.is_listed([a, b]), there, "{a} and {b}, with room for {room}");
                    found += usize::from(there);
                }
            }
            assert!(found == pairs.list.len() && found > 200, "{found} of {}", pairs.list.len());
        }
    }
}
