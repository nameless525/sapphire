//! Who joins whom, and how near two capsules may come.
//!
//! **How deep one may be in the other.** Two capsules keep off each other, but for how deep their flesh gives. Two of one
//! body may also be as deep in each other as their clip has them. A keep-out goal says it for all pairs of its two
//! segments. Capsules of one body that lie a joint or two apart always touch, and are no pair.
//!
//! **A contact says itself how near two capsules come.** The one that acts and those on or beside the touched place
//! aren't kept apart, as far as the contact's weight goes.

use sapphire_body::ProxyId;
use sapphire_contact::{ContactKind, ContactLoad};

use crate::capsule::{Between, Bounds, CAPSULES, Capsule, Line, RIDDEN, touched};
use crate::figure::{Figure, PARENT};
use crate::maths::Vector;
use crate::obstacles::Standing;
use crate::pairs::{Name, OBSTACLES, name, obstacle, whose};
use crate::problem::{Goal, Problem, Site};
use crate::real::Real;
use crate::report::Room;
use crate::rows::MEMBERS;
use crate::tuning::BESIDE;

/// What a contact joins, and how far.
#[derive(Clone, Copy, Debug)]
struct Joined<R> {
    what: Touch,
    weight: R,
}

#[derive(Clone, Copy, Debug)]
enum Touch {
    /// The capsule that acts at each end, and those of the other end's member that are on or beside the place it touches.
    Two { acts: [Name; 2], near: [u32; 2] },
    /// The capsule that acts, and the obstacles on or beside the place in the world that it touches, in two halves.
    World { acts: Name, near: [u32; 2] },
}

/// How near a goal lets two segments come.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Kept<R> {
    /// Its goal's place in the problem.
    pub goal: usize,
    /// By member and number.
    segments: [(u8, u8); 2],
    pub gap: R,
    weight: R,
}

/// How many pairs a body's own capsules make.
const OWN_PAIRS: usize = CAPSULES * (CAPSULES - 1) / 2;

/// The place of a body's own pair among those, the lower number first.
const fn own_pair([low, high]: [usize; 2]) -> usize {
    high * (high - 1) / 2 + low
}

/// Whether two segments are at most two joints apart: they always touch, or nearly, and their joints' limits say how.
pub(crate) const fn beside(a: usize, b: usize) -> bool {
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
pub(crate) type Each<T> = Vec<[T; CAPSULES]>;

/// What a problem says about who may be near whom.
#[derive(Clone, Debug, Default)]
pub(crate) struct Joins<R> {
    /// Who has a body to keep out of: a bit each.
    solid: u8,
    joined: Vec<Joined<R>>,
    /// Which capsules of each member act for a contact: a bit each.
    acting: [u32; MEMBERS],
    pub kept: Vec<Kept<R>>,
    pub obstacles: Vec<Standing<R>>,
    /// The capsules of each member's hands, left and right. One that holds or touches is as long as its palm: its
    /// fingers bend round what they meet, and that isn't this solver's.
    pub hands: Vec<[Capsule<R>; 2]>,
    /// How near each own pair may come, for its flesh and as its target has it.
    own_room: Vec<[R; OWN_PAIRS]>,
}

impl<R: Real> Joins<R> {
    pub fn with_room(room: Room) -> Self {
        Self {
            joined: Vec::with_capacity(room.goals),
            kept: Vec::with_capacity(room.goals),
            obstacles: Vec::with_capacity(room.obstacles),
            hands: Vec::with_capacity(room.members),
            own_room: Vec::with_capacity(room.members),
            ..Self::default()
        }
    }

    /// What [`Self::with_room`] allocates.
    pub const fn bytes(room: Room) -> usize {
        room.members * (size_of::<[Capsule<R>; 2]>() + size_of::<[R; OWN_PAIRS]>())
            + room.goals * (size_of::<Joined<R>>() + size_of::<Kept<R>>())
            + room.obstacles * size_of::<Standing<R>>()
    }

    /// Takes a problem in, with `figures` as their targets have them.
    pub fn take(&mut self, problem: &Problem<'_>, figures: &[Figure<R>]) {
        self.solid =
            problem.members.iter().rev().fold(0, |solid, member| solid << 1 | u8::from(member.solid));
        self.joined.clear();
        self.acting = [0; MEMBERS];
        self.kept.clear();
        self.hands.clear();
        self.hands.extend(figures.iter().map(|figure| HANDS.map(|hand| figure.capsules[hand])));
        for (at, goal) in
            problem.goals.iter().enumerate().filter(|(_, goal)| goal.kind == ContactKind::KeepOut)
        {
            if let [Some(a), Some(b)] = goal.ends.map(|site| on(&site)) {
                let (gap, weight) = (R::of(goal.gap), R::of(goal.weight.share()));
                self.kept.push(Kept { goal: at, segments: [a, b], gap, weight });
            }
        }
        self.obstacles.clear();
        self.obstacles.extend(problem.obstacles.iter().map(Standing::new));
        self.obstacles.sort_unstable_by_key(Standing::key);
        self.own_room.clear();
        self.own_room.resize(figures.len(), [R::ZERO; OWN_PAIRS]);
        if !problem.keep_out {
            return;
        }
        let touches = |goal: &&Goal| goal.kind != ContactKind::KeepOut && goal.weight != ContactLoad::ZERO;
        for goal in problem.goals.iter().filter(touches) {
            self.join(goal, R::of(goal.weight.share()), figures);
        }
    }

    /// Takes in how deep the targets have each body in itself, by the `lines` of its capsules there.
    pub fn take_own(&mut self, figures: &[Figure<R>], lines: &Each<Line<R>>) {
        for m in 0..figures.len() {
            if !self.is_solid(m) {
                continue;
            }
            let boxes = boxes_of(figures, &self.hands, lines, m);
            let own_room = &mut self.own_room[m];
            let capsules = |c| capsule(figures, &self.hands, m, c);
            for (high, low) in (1..CAPSULES).flat_map(|high| (0..high).map(move |low| (high, low))) {
                let pair = [capsules(low), capsules(high)];
                let gives = -(pair[0].gives + pair[1].gives);
                let lines = [&lines[m][low], &lines[m][high]];
                let no_pair = self.kept.is_empty() && beside(RIDDEN[low], RIDDEN[high]);
                let clear = no_pair || !boxes[low].meets(&boxes[high]);
                own_room[own_pair([low, high])] =
                    if clear { gives } else { gives.min(Between::new(pair, lines).nearest().gap) };
            }
        }
    }

    /// Whether member `m` has a body to keep out of.
    pub fn is_solid(&self, m: usize) -> bool {
        self.solid >> m & 1 != 0
    }

    /// The key of an obstacle, by its place in a [`Name`], and the other way round.
    pub fn obstacle_key(&self, at: usize) -> u64 {
        self.obstacles[at].key()
    }

    pub fn obstacle_with(&self, key: u64) -> Option<Name> {
        let at = self.obstacles.binary_search_by_key(&key, Standing::key).ok()?;
        Some((OBSTACLES + at) as Name)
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
        let what = match (acts, &goal.ends) {
            ([Some(a), Some(b)], _) => Touch::Two { acts: [a, b], near },
            ([Some(acts), None], [_, Site::At(place)]) | ([None, Some(acts)], [Site::At(place), _]) => {
                let mut near = [0; 2];
                for (at, obstacle) in self.obstacles.iter().enumerate() {
                    if obstacle.is_near(Vector::of(place.point), R::of(BESIDE)) {
                        near[at / 32] |= 1 << (at % 32);
                    }
                }
                if near == [0; 2] {
                    return;
                }
                Touch::World { acts, near }
            }
            _ => return,
        };
        for (member, c) in acts.into_iter().flatten().map(whose) {
            self.acting[member] |= 1 << c;
        }
        self.joined.push(Joined { what, weight });
    }

    /// How far a contact joins `pair`: nothing keeps it apart at 1.
    pub fn joined(&self, pair: [Name; 2]) -> R {
        let acting = |name| {
            let (member, c) = whose(name);
            self.acting[member] >> c & 1 != 0
        };
        if let Some(at) = obstacle(pair[1]) {
            let mut most = R::ZERO;
            for joined in self.joined.iter().filter(|_| acting(pair[0])) {
                if let Touch::World { acts, near } = joined.what
                    && acts == pair[0]
                    && near[at / 32] >> (at % 32) & 1 != 0
                {
                    most = most.max(joined.weight);
                }
            }
            return most;
        }
        if !pair.into_iter().any(acting) {
            return R::ZERO;
        }
        let mut most = R::ZERO;
        for joined in &self.joined {
            let Touch::Two { acts: both, near } = joined.what else { continue };
            for (end, acts) in both.into_iter().enumerate() {
                let on = whose(both[1 - end]).0;
                for (hand, other) in [(pair[0], pair[1]), (pair[1], pair[0])] {
                    let (member, c) = whose(other);
                    if acts == hand && on == member && near[end] >> c & 1 != 0 {
                        most = most.max(joined.weight);
                    }
                }
            }
        }
        // What's asked to keep a gap keeps it, whatever touches there.
        most * (R::ONE - self.kept(pair).fold(R::ZERO, |most, kept| most.max(kept.weight)))
    }

    /// How much nearer than `kept` asks its two segments are, each hand as long as the solve has it.
    pub fn missed(&self, kept: &Kept<R>, figures: &[Figure<R>]) -> R {
        let capsules = |(member, segment): (u8, u8)| {
            let own = (0..CAPSULES).filter(move |&c| RIDDEN[c] == usize::from(segment));
            own.map(move |c| (usize::from(member), c))
        };
        let [a, b] = kept.segments;
        let pairs = capsules(a).flat_map(|a| capsules(b).map(move |b| [a, b]));
        pairs.fold(R::ZERO, |most, pair| {
            let shapes = pair.map(|(m, c)| capsule(figures, &self.hands, m, c));
            let lines = [0, 1].map(|k| Line::placed(shapes[k], &figures[pair[k].0], RIDDEN[pair[k].1]));
            most.max(kept.gap - Between::new(shapes, [&lines[0], &lines[1]]).nearest().gap)
        })
    }

    /// The goals that say how near `pair` may come.
    pub fn kept(&self, pair: [Name; 2]) -> impl Iterator<Item = &Kept<R>> {
        let [a, b] = pair.map(|name| {
            let (member, c) = whose(name);
            (member as u8, RIDDEN[c] as u8)
        });
        let counts = self.kept.iter().filter(|kept| kept.weight > R::ZERO);
        counts.filter(move |kept| kept.segments == [a, b] || kept.segments == [b, a])
    }

    /// How far off each other `pair` has to be: below zero that's how deep one may be in the other.
    pub fn wanted(&self, pair: [Name; 2], figures: &[Figure<R>], asked: bool) -> R {
        if obstacle(pair[1]).is_some() {
            let (m, c) = whose(pair[0]);
            return -figures[m].capsules[c].gives;
        }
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
}

/// The two hands' capsules.
const HANDS: [usize; 2] = [ProxyId::LeftHand.index(), ProxyId::RightHand.index()];

/// Capsule `c` of member `m`, with a hand that holds something as long as its palm.
pub(crate) fn capsule<'a, R: Real>(
    figures: &'a [Figure<R>],
    hands: &'a [[Capsule<R>; 2]],
    m: usize,
    c: usize,
) -> &'a Capsule<R> {
    let hand = HANDS.iter().position(|&hand| hand == c);
    hand.map_or(&figures[m].capsules[c], |hand| &hands[m][hand])
}

/// The box round each capsule of member `m`, by their `lines`.
pub(crate) fn boxes_of<R: Real>(
    figures: &[Figure<R>],
    hands: &[[Capsule<R>; 2]],
    lines: &Each<Line<R>>,
    m: usize,
) -> [Bounds<R>; CAPSULES] {
    std::array::from_fn(|c| capsule(figures, hands, m, c).bounds(&lines[m][c]))
}

/// Works out where the poses have every capsule.
pub(crate) fn place<R: Real>(figures: &[Figure<R>], hands: &[[Capsule<R>; 2]], lines: &mut Each<Line<R>>) {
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
