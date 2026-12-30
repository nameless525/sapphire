//! Which capsules come near each other, and what keeps them apart.
//!
//! **A list first.** Eight people have some ten thousand pairs of capsules, and nearly all are far apart. Those that
//! could meet soon are listed once, and measured again only when their capsules have moved as far as lay between them.
//! When something has gone farther than the list allowed for, it's made anew.
//!
//! **How deep one may be in the other.** Two capsules keep off each other, but for how deep their flesh gives. Two of one
//! body may also be as deep in each other as their clip has them. A keep-out goal says it for all pairs of its two
//! segments. Capsules of one body that lie a joint or two apart always touch, and are no pair.
//!
//! **A contact says itself how near two capsules come.** The one that acts and those on or beside the touched place
//! aren't kept apart, as far as the contact's weight goes.

use std::ops::Range;

use sapphire_body::ProxyId;
use sapphire_contact::{ContactKind, ContactLoad};

use crate::capsule::{Balls, Between, Bounds, CAPSULES, Capsule, Line, RIDDEN, Roll, touched};
use crate::figure::{Figure, PARENT};
use crate::maths::Vector;
use crate::problem::{Goal, Problem, Site};
use crate::real::Real;
use crate::report::Room;
use crate::rows::MEMBERS;
use crate::tuning::{BESIDE, CLOSE, CLOSE_STILL, ENDS_APART, JOINED, LISTED_BY};

/// A capsule of the problem: `CAPSULES` for each member, by member.
pub(crate) type Name = u8;

const fn name(member: usize, capsule: usize) -> Name {
    (member * CAPSULES + capsule) as Name
}

/// Whose it is, and which.
pub(crate) const fn whose(name: Name) -> (usize, usize) {
    (name as usize / CAPSULES, name as usize % CAPSULES)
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

/// What a contact joins: the capsule that acts at each end, and those of the other end's member that are on or beside
/// the place it touches.
#[derive(Clone, Copy, Debug)]
struct Joined<R> {
    acts: [Name; 2],
    near: [u32; 2],
    weight: R,
}

/// How near a goal lets two segments come.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Kept<R> {
    /// Its goal's place in the problem.
    pub goal: usize,
    /// By member and number.
    segments: [(u8, u8); 2],
    gap: R,
    weight: R,
}

impl<R: Real> Kept<R> {
    /// How much nearer than asked the two are.
    pub fn missed(&self, figures: &[Figure<R>]) -> R {
        let capsules = |(member, segment): (u8, u8)| {
            let own = (0..CAPSULES).filter(move |&c| RIDDEN[c] == usize::from(segment));
            own.map(move |c| (&figures[usize::from(member)], c))
        };
        let [a, b] = self.segments;
        let pairs = capsules(a).flat_map(|a| capsules(b).map(move |b| [a, b]));
        pairs.fold(R::ZERO, |most, pair| {
            let lines = pair.map(|(figure, c)| Line::of(figure, c));
            let between = Between::new(pair.map(|(figure, c)| &figure.capsules[c]), [&lines[0], &lines[1]]);
            most.max(self.gap - between.nearest().gap)
        })
    }
}

/// One place at which a pair is near.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Near<R> {
    pub pair: [Name; 2],
    /// Which of the pair's places it is: where they are nearest, or either end of the stretch they lie side by side for.
    pub place: u8,
    pub balls: Balls<R>,
    /// How much room is left there: below zero they are too near.
    pub room: R,
    /// How far a contact joins them, from 0 to 1.
    pub joined: R,
    /// How that place runs along the two, where they are nearest.
    pub rolls: [Option<Roll<R>>; 2],
}

/// How many pairs a body's own capsules make.
const OWN_PAIRS: usize = CAPSULES * (CAPSULES - 1) / 2;

/// The place of a body's own pair among those, the lower number first.
const fn own_pair([low, high]: [usize; 2]) -> usize {
    high * (high - 1) / 2 + low
}

/// Whether two segments are at most two joints apart: they always touch, or nearly, and their joints' limits say how.
const fn beside(a: usize, b: usize) -> bool {
    joined_by_a_joint(a, b)
        || (a > 0 && b > 0 && PARENT[a] == PARENT[b])
        || PARENT[PARENT[a]] == b
        || PARENT[PARENT[b]] == a
}

/// Whether a segment has a capsule of its own.
pub(crate) fn has_capsule(segment: usize) -> bool {
    RIDDEN.contains(&segment)
}

/// Whether two are one, or meet at a joint.
pub(crate) const fn joined_by_a_joint(a: usize, b: usize) -> bool {
    a == b || PARENT[a] == b || PARENT[b] == a
}

/// A number for each capsule of each member.
type Each<T> = Vec<[T; CAPSULES]>;

#[derive(Clone, Debug, Default)]
pub(crate) struct Pairs<R> {
    /// Whether anything is kept apart.
    keep_out: bool,
    joined: Vec<Joined<R>>,
    /// Which capsules of each member act for a contact: a bit each.
    acting: [u32; MEMBERS],
    pub kept: Vec<Kept<R>>,
    /// The capsules of each member's hands, left and right. One that holds or touches is as long as its palm: its
    /// fingers bend round what they meet, and that isn't this solver's.
    hands: Vec<[Capsule<R>; 2]>,
    /// How near each own pair may come, for its flesh and as its target has it.
    own_room: Vec<[R; OWN_PAIRS]>,
    /// Where the pose has the capsules, and where the step takes them.
    lines: Each<Line<R>>,
    next: Each<Line<R>>,
    /// The boxes round them where the pose has them, once [`Self::begin`] has begun with it.
    boxes: Each<Bounds<R>>,
    /// How far each has gone at most since the list was made, and how far the step takes it.
    moved: Each<R>,
    step: Each<R>,
    /// Each member's own pairs, in the order of their names, and after them those between two.
    list: Vec<Listed>,
    /// Those that the step takes through each other, by their places there.
    found: Vec<u16>,
    own: [Range<usize>; MEMBERS],
    shared: Range<usize>,
    /// How far from being too near the list goes, and the rows.
    reach: R,
    close: R,
    /// How many pairs there was no room for on the list.
    pub left_out: usize,
    /// How much too near the nearest two are that no contact joins.
    pub deepest: R,
}

impl<R: Real> Pairs<R> {
    pub fn with_room(room: Room) -> Self {
        Self {
            joined: Vec::with_capacity(room.goals),
            kept: Vec::with_capacity(room.goals),
            hands: Vec::with_capacity(room.members),
            own_room: Vec::with_capacity(room.members),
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

    /// Takes a problem in, with `figures` as their targets have them.
    pub fn take(&mut self, problem: &Problem<'_>, figures: &[Figure<R>]) {
        let count = figures.len();
        self.keep_out = problem.keep_out;
        self.joined.clear();
        self.acting = [0; MEMBERS];
        self.kept.clear();
        self.hands.clear();
        self.hands.extend(figures.iter().map(|figure| HANDS.map(|hand| figure.capsules[hand])));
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
        for (at, goal) in
            problem.goals.iter().enumerate().filter(|(_, goal)| goal.kind == ContactKind::KeepOut)
        {
            if let [Some(a), Some(b)] = goal.ends.map(|site| on(&site)) {
                let (gap, weight) = (R::of(goal.gap), R::of(goal.weight.share()));
                self.kept.push(Kept { goal: at, segments: [a, b], gap, weight });
            }
        }
        self.list.clear();
        (self.own, self.shared) = (std::array::from_fn(|_| 0..0), 0..0);
        (self.left_out, self.deepest, self.close) = (0, R::ZERO, R::of(CLOSE));
        self.own_room.clear();
        self.own_room.resize(count, [R::ZERO; OWN_PAIRS]);
        if !self.keep_out {
            return;
        }
        place(figures, &self.hands, &mut self.lines);
        let touches = |goal: &&Goal| goal.kind != ContactKind::KeepOut && goal.weight != ContactLoad::ZERO;
        for goal in problem.goals.iter().filter(touches) {
            self.join(goal, R::of(goal.weight.share()), figures);
        }
        // The hands are as long as they'll stay.
        place(figures, &self.hands, &mut self.lines);
        for m in 0..count {
            let boxes = boxes_of(figures, &self.hands, &self.lines, m);
            let own_room = &mut self.own_room[m];
            let capsules = |c| capsule(figures, &self.hands, m, c);
            for (high, low) in (1..CAPSULES).flat_map(|high| (0..high).map(move |low| (high, low))) {
                let pair = [capsules(low), capsules(high)];
                let gives = -(pair[0].gives + pair[1].gives);
                let lines = [&self.lines[m][low], &self.lines[m][high]];
                let no_pair = self.kept.is_empty() && beside(RIDDEN[low], RIDDEN[high]);
                let clear = no_pair || !boxes[low].meets(&boxes[high]);
                own_room[own_pair([low, high])] =
                    if clear { gives } else { gives.min(Between::new(pair, lines).nearest().gap) };
            }
        }
    }

    /// Lists what's near, with everybody where the solve begins.
    pub fn set_out(&mut self, figures: &[Figure<R>]) {
        if self.keep_out {
            place(figures, &self.hands, &mut self.lines);
            self.list(figures, R::of(CLOSE + LISTED_BY));
        }
    }

    /// Takes in what `goal` joins: which capsules touch, and which others are on or beside the place.
    fn join(&mut self, goal: &Goal, weight: R, figures: &[Figure<R>]) {
        let acts = goal.ends.map(|site| {
            let Site::On { member, segment, place } = site else { return None };
            let member = usize::from(member);
            let (c, _) = touched(&figures[member].capsules, segment.index(), Vector::of(place.point))?;
            if let Some(hand) = HANDS.iter().position(|&hand| hand == c) {
                // Up to the palm, as far as the contact counts.
                let whole = &figures[member].capsules[c];
                let palm = whole.nearest(&Line::own(whole), Vector::of(place.point)).share;
                let holds = whole.up_to(R::ONE - (R::ONE - palm) * weight);
                let held = &mut self.hands[member][hand];
                if holds.squared() < held.squared() {
                    *held = holds;
                }
            }
            Some(name(member, c))
        });
        let near = [1, 0].map(|other| {
            let Site::On { member, segment, place } = &goal.ends[other] else { return 0 };
            let figure = &figures[usize::from(*member)];
            let point = figure.point(segment.index(), Vector::of(place.point));
            let mut near = 0u32;
            for (c, capsule) in figure.capsules.iter().enumerate() {
                let line = Line::of(figure, c);
                let is_it = acts[other] == Some(name(usize::from(*member), c));
                if is_it || capsule.nearest(&line, point).gap < R::of(BESIDE) {
                    near |= 1 << c;
                }
            }
            near
        });
        // One with the world joins no two.
        if let [Some(a), Some(b)] = acts {
            for (member, c) in [a, b].map(whose) {
                self.acting[member] |= 1 << c;
            }
            self.joined.push(Joined { acts: [a, b], near, weight });
        }
    }

    /// How far a contact joins `pair`: nothing keeps it apart at 1.
    fn joined(&self, pair: [Name; 2]) -> R {
        let acts = |(member, c): (usize, usize)| self.acting[member] >> c & 1 != 0;
        if !pair.map(whose).into_iter().any(acts) {
            return R::ZERO;
        }
        let mut most = R::ZERO;
        for joined in &self.joined {
            for (end, acts) in joined.acts.into_iter().enumerate() {
                let on = whose(joined.acts[1 - end]).0;
                for (hand, other) in [(pair[0], pair[1]), (pair[1], pair[0])] {
                    let (member, c) = whose(other);
                    if acts == hand && on == member && joined.near[end] >> c & 1 != 0 {
                        most = most.max(joined.weight);
                    }
                }
            }
        }
        // What's asked to keep a gap keeps it, whatever touches there.
        most * (R::ONE - self.kept(pair).fold(R::ZERO, |most, kept| most.max(kept.weight)))
    }

    /// The goals that say how near `pair` may come.
    fn kept(&self, pair: [Name; 2]) -> impl Iterator<Item = &Kept<R>> {
        let [a, b] = pair.map(|name| {
            let (member, c) = whose(name);
            (member as u8, RIDDEN[c] as u8)
        });
        let counts = self.kept.iter().filter(|kept| kept.weight > R::ZERO);
        counts.filter(move |kept| kept.segments == [a, b] || kept.segments == [b, a])
    }

    /// How far off each other `pair` has to be: below zero that's how deep one may be in the other.
    fn wanted(&self, pair: [Name; 2], figures: &[Figure<R>], asked: bool) -> R {
        let [(m, a), (n, b)] = pair.map(whose);
        let own = if m == n {
            self.own_room[m][own_pair([a.min(b), a.max(b)])]
        } else {
            -(figures[m].capsules[a].gives + figures[n].capsules[b].gives)
        };
        if !asked {
            return own;
        }
        // Of two goals the one that keeps them farther apart.
        let kept = self.kept(pair).map(|kept| own + (kept.gap - own) * kept.weight);
        kept.reduce(R::max).unwrap_or(own)
    }

    /// Lists every pair that has less than `reach` between it and being too near, from where the capsules are. With no
    /// room for so many it goes less far, and the farthest are taken off again.
    fn list(&mut self, figures: &[Figure<R>], reach: R) {
        self.reach = reach;
        self.list.clear();
        let mut left_out = 0;
        // A box round each capsule and one round each member, and what moves each capsule.
        let mut boxes = [[Bounds::default(); CAPSULES]; MEMBERS];
        let mut whole = [Bounds::default(); MEMBERS];
        let mut movers = [[None; CAPSULES]; MEMBERS];
        for (m, figure) in figures.iter().enumerate() {
            boxes[m] = boxes_of(figures, &self.hands, &self.lines, m);
            whole[m] = boxes[m].iter().skip(1).fold(boxes[m][0], |whole, bounds| whole.with(bounds));
            movers[m] = RIDDEN.map(|segment| figure.moved_by(segment).map(|s| (m, s)));
        }
        // A goal may ask for more room than the list goes.
        let most_asked = self.kept.iter().fold(R::ZERO, |most, kept| most.max(kept.gap));
        let mut add = |this: &mut Self, m: usize, a: usize, n: usize, b: usize| {
            let pair = [name(m, a), name(n, b)];
            if movers[m][a] == movers[n][b] {
                return;
            }
            // First what's far, which most are. No contact makes a pair's room less.
            let kept = this.kept(pair).next().is_some();
            let room = boxes[m][a].apart(&boxes[n][b]) - this.wanted(pair, figures, kept);
            if room >= this.reach || (m == n && beside(RIDDEN[a], RIDDEN[b]) && !kept) {
                return;
            }
            let joined = this.joined(pair);
            if joined > R::of(JOINED) {
                return;
            }
            while this.list.len() == this.list.capacity() && this.reach > R::of(CLOSE) {
                this.reach = (this.reach * R::of(0.7)).max(R::of(CLOSE));
                let reach = this.reach;
                this.list.retain(|listed| listed.room(R::ZERO) < reach);
            }
            if room >= this.reach {
                return;
            }
            if this.list.len() == this.list.capacity() {
                left_out += 1;
            } else {
                this.list.push(Listed::new(pair, room, R::ZERO, kept || joined > R::ZERO));
            }
        };
        for (m, boxes) in boxes.iter().enumerate().take(figures.len()) {
            for a in 0..CAPSULES {
                let near = boxes[a].widened(self.reach + most_asked);
                for b in (a + 1..CAPSULES).filter(|&b| near.meets(&boxes[b])) {
                    add(self, m, a, m, b);
                }
            }
        }
        for m in 0..figures.len() {
            for n in m + 1..figures.len() {
                // Nothing that this doesn't meet is as near as the list goes.
                let wide = whole[n].widened(self.reach + most_asked);
                if !wide.meets(&whole[m]) {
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
            let is_own = |listed: &&Listed| listed.pair.iter().all(|&name| whose(name).0 == m);
            let count = self.list[from..].iter().take_while(is_own).count();
            *own = from..from + count;
            from += count;
        }
        self.shared = from..self.list.len();
        self.left_out = self.left_out.max(left_out);
        self.moved.fill([R::ZERO; CAPSULES]);
    }

    /// Makes ready to measure, as the capsules are now. Whatever is asked after is by the same pose.
    pub fn begin(&mut self, figures: &[Figure<R>]) {
        self.deepest = R::ZERO;
        if !self.keep_out {
            return;
        }
        for (m, boxes) in self.boxes.iter_mut().enumerate() {
            *boxes = boxes_of(figures, &self.hands, &self.lines, m);
        }
        let gone = self.farthest(|m, c| self.moved[m][c]);
        if gone + gone > self.reach - R::of(CLOSE) {
            self.list(figures, R::of(CLOSE + LISTED_BY));
        }
    }

    /// Calls `each` with every place where a pair is near: `member`'s own pairs, or with none those between two.
    pub fn near(&mut self, member: Option<usize>, figures: &[Figure<R>], mut each: impl FnMut(Near<R>)) {
        let listed = member.map_or(self.shared.clone(), |m| self.own[m].clone());
        for at in listed {
            let listed = self.list[at];
            let pair = listed.pair;
            let gone = self.gone(pair);
            if listed.room(gone) >= self.close {
                continue;
            }
            let wanted = self.wanted(pair, figures, listed.asked());
            let [a, b] = pair.map(whose).map(|(m, c)| &self.boxes[m][c]);
            let room = a.apart(b) - wanted;
            if room >= self.close {
                self.list[at] = Listed::new(pair, room, gone, listed.asked());
                continue;
            }
            let between = self.between(pair, figures);
            let nearest = between.nearest();
            let room = nearest.gap - wanted;
            if room >= self.close {
                self.list[at] = Listed::new(pair, room, gone, listed.asked());
                continue;
            }
            let ends = between.stretch().map(|end| (end, between.along(end.shares[0], nearest.shares[0])));
            let rolls = between.rolls(&nearest);
            let joined = if listed.asked() { self.joined(pair) } else { R::ZERO };
            if joined == R::ZERO {
                self.deepest = self.deepest.max(-room);
            }
            each(Near { pair, place: 0, balls: nearest, room, joined, rolls });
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
        place(figures, &self.hands, &mut self.next);
        for ((step, from), to) in self.step.iter_mut().zip(&self.lines).zip(&self.next) {
            for (c, step) in step.iter_mut().enumerate() {
                let begins = to[c].from - from[c].from;
                let ends = begins + (to[c].along - from[c].along);
                *step = begins.squared().max(ends.squared()).sqrt();
            }
        }
    }

    /// Finds every pair that the step would take through each other, or into each other from outside what
    /// [`Self::near`] gave: from its room to less than none, by as much as the two go. Those that somebody `knows` don't
    /// count. False if there's none.
    pub fn find_crossed(&mut self, figures: &[Figure<R>], knows: impl Fn([Name; 2]) -> bool) -> bool {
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
            *ways = boxes_of(figures, &self.hands, &self.next, m);
            for (way, before) in ways.iter_mut().zip(&self.boxes[m]) {
                *way = way.with(before);
            }
        }
        for (at, &listed) in self.list.iter().enumerate() {
            let pair = listed.pair;
            let [(m, a), (n, b)] = pair.map(whose);
            let go = self.step[m][a] + self.step[n][b];
            if go < self.close || listed.room(self.gone(pair)) >= go {
                continue;
            }
            let wanted = self.wanted(pair, figures, listed.asked());
            if ways[m][a].apart(&ways[n][b]) >= wanted.max(R::ZERO) {
                continue;
            }
            let balls = self.between(pair, figures).nearest();
            let room = balls.gap - wanted;
            if room < self.close || room >= go {
                continue;
            }
            // Where the two nearest places are after the step, along the way they lay apart before it.
            let [x, y] = [self.next[m][a].at(balls.shares[0]), self.next[n][b].at(balls.shares[1])];
            let left = room + balls.apart.dot((x - y) - (balls.at[0] - balls.at[1]));
            // More than there are rows for can't be told apart from more by one.
            if left < R::ZERO && !knows(pair) && self.found.len() < self.found.capacity() {
                self.found.push(at as u16);
            }
        }
        !self.found.is_empty()
    }

    /// What [`Self::find_crossed`] found, as it was before the step.
    pub fn crossed(&self, figures: &[Figure<R>]) -> impl Iterator<Item = Near<R>> {
        self.found.iter().map(|&at| {
            let listed = self.list[usize::from(at)];
            let pair = listed.pair;
            let balls = self.between(pair, figures).nearest();
            let room = balls.gap - self.wanted(pair, figures, listed.asked());
            let joined = if listed.asked() { self.joined(pair) } else { R::ZERO };
            Near { pair, place: 0, balls, room, joined, rolls: [None; 2] }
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

    /// How far the two of `pair` have gone together since the list was made.
    fn gone(&self, pair: [Name; 2]) -> R {
        let [a, b] = pair.map(whose).map(|(m, c)| self.moved[m][c]);
        a + b
    }

    fn between<'a>(&'a self, pair: [Name; 2], figures: &'a [Figure<R>]) -> Between<'a, R> {
        let [(m, a), (n, b)] = pair.map(whose);
        let capsules = [capsule(figures, &self.hands, m, a), capsule(figures, &self.hands, n, b)];
        Between::new(capsules, [&self.lines[m][a], &self.lines[n][b]])
    }
}

/// The two hands' capsules.
const HANDS: [usize; 2] = [ProxyId::LeftHand.index(), ProxyId::RightHand.index()];

/// Capsule `c` of member `m`, with a hand that holds something as long as its palm.
fn capsule<'a, R: Real>(
    figures: &'a [Figure<R>],
    hands: &'a [[Capsule<R>; 2]],
    m: usize,
    c: usize,
) -> &'a Capsule<R> {
    let hand = HANDS.iter().position(|&hand| hand == c);
    hand.map_or(&figures[m].capsules[c], |hand| &hands[m][hand])
}

/// The box round each capsule of member `m`, by their `lines`.
fn boxes_of<R: Real>(
    figures: &[Figure<R>],
    hands: &[[Capsule<R>; 2]],
    lines: &Each<Line<R>>,
    m: usize,
) -> [Bounds<R>; CAPSULES] {
    std::array::from_fn(|c| capsule(figures, hands, m, c).bounds(&lines[m][c]))
}

/// Works out where the poses have every capsule.
fn place<R: Real>(figures: &[Figure<R>], hands: &[[Capsule<R>; 2]], lines: &mut Each<Line<R>>) {
    for (m, (figure, lines)) in figures.iter().zip(lines).enumerate() {
        for (c, line) in lines.iter_mut().enumerate() {
            *line = Line::placed(capsule(figures, hands, m, c), figure, RIDDEN[c]);
        }
    }
}

/// The segment a goal's end is on, by member and number.
fn on(site: &Site) -> Option<(u8, u8)> {
    match site {
        Site::On { member, segment, .. } => Some((*member, segment.number())),
        Site::At(_) => None,
    }
}
