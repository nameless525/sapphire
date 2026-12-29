//! The body's 18 capsules, fitted to its skin.
//!
//! **Together.** What a contact feels is the surface that all 18 make, so a point another capsule holds costs this one
//! nothing: a foot doesn't swell to hold the boot's shaft that the shin already has. Each starts at the ragdoll's
//! ratios ([`ratios`]) and moves by a pattern search, one number at a time or a few together, by a step that halves,
//! keeping what lowers `Search::cost`; then the next, and round again. One price of skin left outside serves the
//! whole body, and of those that leave 90% inside the fit keeps the one whose surface lies nearest the skin. Fixed
//! steps in a fixed order give the same capsules on every system, which a solver that stops on a tolerance need not.
//!
//! **Hands** aren't in it (`hand`), and the 90% is judged without them: one round capsule can't be both as wide and
//! as thin as a palm.
//!
//! **At a joint** a limb's capsule ends within `OVER` of it, and is no thicker than its own skin (`THICK`): when a
//! knee bends, what stuck out past it would touch things where there is no leg.
//!
//! A limb's capsule is fitted to both sides at once, the right mirrored onto the left, unless the document says
//! the body isn't alike on both. The torso's lie across it, so their ends mirror each other.

use glam::DVec3;
use sapphire_assets::physique::{LEAST_RADIUS, ProxyId, SegmentId};

use super::rig::{Body, segment_distance};
use super::skin::Skin;

/// How many capsules a body has.
pub const PROXIES: usize = ProxyId::ALL.len();
/// The most of the skin's vertices the fit looks at, and of its samples: more are thinned evenly.
const MOST_POINTS: usize = 3000;
/// The step a search starts at and the one it ends at, in metres on a body the ratios are for.
const FIRST_STEP: f64 = 0.032;
const LEAST_STEP: f64 = 0.000_25;
/// How often the fit goes round all the capsules for one price of skin left outside.
const ROUNDS: usize = 3;
/// The share of the body's vertices the capsules are to hold, a little over the plan's 90% so that rounding and the
/// thinned points can't take it under.
const HOLD: f64 = 0.902;
/// What a metre outside costs against a metre inside, least and most, and how often the range between is halved.
const PRICES: [f64; 2] = [1.0, 1024.0];
const HALVINGS: usize = 9;
/// The price the fit starts at, before a point far outside costs less than its distance.
const FIRST_PRICE: f64 = 6.0;
/// How far outside a point costs half of what its distance alone would: a little skin far out, a skirt's hem or a
/// hat's brim, isn't worth swelling a capsule for. Both are tried, for which does better depends on the body.
const FAR: [f64; 2] = [0.008, 0.02];
/// What a metre between an end and where the skeleton puts it costs, so that skin that says nothing of a capsule's
/// length leaves it at the joints.
const STRAY: f64 = 0.004;
/// What a metre of a foot's or a shin's capsule under the sole costs, or of a foot's farther past its heel or its toes
/// than [`SPARE`] of its length: more than the skin it could hold by that is worth.
const PAST: f64 = 20.0;
const SPARE: f64 = 0.1;
/// How far a limb's capsule may leave its bones, as a share of its length and its ends, before each metre costs a
/// metre.
const LEASH: f64 = 0.2;
/// How far past its joints the end of an arm's or a leg's capsule may lie before each metre costs [`PAST`], in metres
/// on a body the ratios are for. When the knee bends, an end further on stands where there is no leg. Of 10,
/// 15, 20, 25 and 30 mm, the shipped bodies' capsules lie nearest the skin with this.
const OVER: f64 = 0.02;
/// How thick an arm's or a leg's capsule may be, against how far from its bone its own skin reaches, before each metre
/// costs [`PAST`]. A boot's corners stay outside every capsule, and a thigh would swell to make up for them.
const THICK: f64 = 1.1;
/// How thin an end may be, as a share of what it started with, before each metre costs a metre. In a T-pose the
/// upper arm holds the elbow's skin and the forearm may come to a point there, and a bent elbow would then have none.
const THIN: f64 = 0.8;
/// The most a capsule's radii may differ, as a share of its length: past it one end swallows the other.
const TAPER: f64 = 0.35;
/// How far off its capsule an anchor lies for nothing, where it's one that a body stands or holds on and where it
/// isn't, and what a metre past that costs.
const TOUCH: [f64; 2] = [0.008, 0.012];
const AMISS: [f64; 2] = [0.5, 0.15];
/// How far along a hand its skin has to reach for a capsule of its own, in metres on a body the ratios are for.
const LEAST_HAND: f64 = 0.02;
/// How far out a point counts as on the surface, in metres: its own coordinates are rounded to a tenth of it.
const ROUNDING: f64 = 1e-6;

/// A capsule with a radius at each end, in the model's space: the hull of its two spheres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Capsule {
    pub a: DVec3,
    pub b: DVec3,
    pub radius_a: f64,
    pub radius_b: f64,
}

impl Capsule {
    /// How far `point` is outside, below zero inside.
    pub fn distance(&self, point: DVec3) -> f64 {
        let axis = self.b - self.a;
        let length = axis.length_squared();
        let taper = self.radius_a - self.radius_b;
        let slant = length - taper * taper;
        // One end's sphere holds the other's.
        if slant <= 1e-12 {
            let from = |end: DVec3, radius: f64| (point - end).length() - radius;
            return from(self.a, self.radius_a).min(from(self.b, self.radius_b));
        }
        let from = point - self.a;
        let y = from.dot(axis);
        let z = y - length;
        let x2 = (from * length - axis * y).length_squared();
        let (y2, z2) = (y * y * length, z * z * length);
        let k = taper.signum() * taper * taper * x2;
        if z.signum() * slant * z2 > k {
            (x2 + z2).sqrt() / length - self.radius_b
        } else if y.signum() * slant * y2 < k {
            (x2 + y2).sqrt() / length - self.radius_a
        } else {
            ((x2 * slant / length).sqrt() + y * taper) / length - self.radius_a
        }
    }

    /// It, no thinner than a body's may be: a small one's ratios are.
    #[must_use]
    fn thick_enough(self) -> Self {
        let least = f64::from(LEAST_RADIUS);
        Self { radius_a: self.radius_a.max(least), radius_b: self.radius_b.max(least), ..self }
    }

    /// The same capsule on the body's other side, whose middle is at `x`.
    #[must_use]
    pub fn mirrored(self, x: f64) -> Self {
        Self { a: mirror(self.a, x), b: mirror(self.b, x), ..self }
    }

    /// How thick it is `share` of the way along.
    pub fn radius(&self, share: f64) -> f64 {
        self.radius_a + (self.radius_b - self.radius_a) * share
    }
}

/// `point` on the other side of the plane at `x`.
pub fn mirror(point: DVec3, x: f64) -> DVec3 {
    DVec3::new(2.0 * x - point.x, point.y, point.z)
}

/// The capsules a skeleton's proportions alone give: where each fit starts, and what a mesh with too little skin
/// keeps.
pub fn ratios(body: &Body) -> [Capsule; PROXIES] {
    let size = body.landmarks.size;
    let middle = body.landmarks.sockets.x;
    let across = |at: DVec3, half: f64, radius: f64| Capsule {
        a: DVec3::new(middle + half, at.y, at.z),
        b: DVec3::new(middle - half, at.y, at.z),
        radius_a: radius,
        radius_b: radius,
    };
    let half = |left: SegmentId, right: SegmentId| (body.pivot(left) - body.pivot(right)).length() * 0.5;
    let hips = half(SegmentId::LeftThigh, SegmentId::RightThigh);
    let shoulders = half(SegmentId::LeftUpperArm, SegmentId::RightUpperArm);
    let between = |id: SegmentId, share: f64| {
        let (from, to) = body.bone(id);
        from + (to - from) * share
    };
    let limb = |id: SegmentId, radius_a: f64, radius_b: f64| Capsule {
        a: between(id, 0.0),
        b: between(id, 1.0),
        radius_a: radius_a * size,
        radius_b: radius_b * size,
    };
    std::array::from_fn(|index| {
        let id = ProxyId::ALL[index];
        let segment = id.segment();
        let capsule = match id {
            ProxyId::Pelvis => across(between(segment, 0.3), hips * 0.7, 0.1 * size),
            ProxyId::Abdomen => across(between(segment, 0.5), 0.04 * size, 0.1 * size),
            ProxyId::LowerChest => across(between(segment, 0.2), 0.05 * size, 0.1 * size),
            ProxyId::UpperChest => across(between(segment, 0.7), shoulders * 0.6, 0.09 * size),
            ProxyId::Neck => limb(segment, 0.05, 0.05),
            ProxyId::Head => Capsule {
                a: between(segment, 0.3),
                b: between(segment, 0.6),
                radius_a: 0.09 * size,
                radius_b: 0.1 * size,
            },
            ProxyId::LeftUpperArm | ProxyId::RightUpperArm => limb(segment, 0.045, 0.04),
            ProxyId::LeftForearm | ProxyId::RightForearm => limb(segment, 0.04, 0.03),
            ProxyId::LeftHand | ProxyId::RightHand => limb(segment, 0.03, 0.02),
            ProxyId::LeftThigh | ProxyId::RightThigh => limb(segment, 0.075, 0.055),
            ProxyId::LeftShin | ProxyId::RightShin => limb(segment, 0.055, 0.04),
            // A foot stands on its sole, under its ankle and its toes.
            ProxyId::LeftFoot | ProxyId::RightFoot => {
                let (ankle, tip) = body.bone(segment);
                let sole = tip.y - 0.015 * size;
                Capsule {
                    a: DVec3::new(ankle.x, sole + 0.04 * size, ankle.z),
                    b: DVec3::new(tip.x, sole + 0.03 * size, tip.z),
                    radius_a: 0.04 * size,
                    radius_b: 0.03 * size,
                }
            }
        };
        capsule.thick_enough()
    })
}

/// Whose skin each capsule is fitted to. A clavicle has none of its own, so the chest's take its skin.
pub fn fitted_to(id: SegmentId) -> SegmentId {
    match id {
        SegmentId::LeftClavicle | SegmentId::RightClavicle => SegmentId::Chest,
        id => id,
    }
}

pub const fn is_hand(id: SegmentId) -> bool {
    matches!(id, SegmentId::LeftHand | SegmentId::RightHand)
}

/// Whether a capsule is an arm's or a leg's, between two joints.
const fn is_limb(id: ProxyId) -> bool {
    use ProxyId as P;
    matches!(
        id,
        P::LeftUpperArm
            | P::RightUpperArm
            | P::LeftForearm
            | P::RightForearm
            | P::LeftThigh
            | P::RightThigh
            | P::LeftShin
            | P::RightShin
    )
}

/// The capsules of `body` in `skin`. `alike` fits both sides as one, the right folded onto the left. Those a document
/// `set` stay as they are, and the others are fitted around them.
pub fn fit(body: &Body, skin: &Skin, alike: bool, set: &[Option<Capsule>; PROXIES]) -> [Capsule; PROXIES] {
    let middle = body.landmarks.sockets.x;
    let mut start = scaled(body, skin);
    let hands = [ProxyId::LeftHand, ProxyId::RightHand].map(|id| Some((id, hand(body, skin, id)?)));
    for (id, hand) in hands.into_iter().flatten() {
        start[id.index()] = hand;
    }
    // Then so that the palm and the back of the hand lie on them, where a hand is thicker or thinner than its middle.
    for (at, [id, _], touch) in super::anchors::aimed(body, skin, &start, false) {
        if touch && hands.iter().flatten().any(|(hand, _)| *hand == id) {
            let hand = &mut start[id.index()];
            let toward = super::anchors::across(at - hand.a, (hand.b - hand.a).normalize());
            let half = hand.distance(at) * 0.5;
            hand.a += toward * half;
            hand.b += toward * half;
            hand.radius_a += half;
            hand.radius_b += half;
            *hand = hand.thick_enough();
        }
    }
    for (capsule, set) in start.iter_mut().zip(set) {
        *capsule = set.unwrap_or(*capsule);
    }
    if alike {
        for &id in ProxyId::ALL {
            if id.mirror() > id {
                let (one, other) = (start[id.index()], start[id.mirror().index()].mirrored(middle));
                start[id.index()] = Capsule {
                    a: (one.a + other.a) * 0.5,
                    b: (one.b + other.b) * 0.5,
                    radius_a: (one.radius_a + other.radius_a) * 0.5,
                    radius_b: (one.radius_b + other.radius_b) * 0.5,
                };
            }
        }
    }
    let side = |at: DVec3| if alike && at.x < middle { mirror(at, middle) } else { at };
    let own = |segment: SegmentId| !is_hand(segment);
    let vertices: Vec<DVec3> = skin
        .points
        .iter()
        .filter(|point| point.near && own(point.segment))
        .map(|point| side(point.at))
        .collect();
    let spread: Vec<DVec3> =
        skin.samples.iter().filter(|(_, segment)| own(*segment)).map(|&(at, _)| side(at)).collect();
    if vertices.is_empty() || spread.is_empty() {
        return start;
    }
    let mut points = Vec::new();
    for all in [vertices, spread] {
        let some = thinned(all, MOST_POINTS);
        let weight = 1.0 / some.len() as f64;
        points.extend(some.into_iter().map(|at| (at, weight)));
    }
    // The right's capsules are the left's.
    let parts: Vec<ProxyId> =
        ProxyId::ALL.iter().copied().filter(|&id| !alike || id <= id.mirror()).collect();
    let shoes = [SegmentId::LeftFoot, SegmentId::RightFoot].map(|id| {
        let own: Vec<DVec3> = skin.of(&[id]).map(|point| point.at).collect();
        if own.is_empty() {
            return [f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY];
        }
        let least = own.iter().copied().fold(DVec3::INFINITY, DVec3::min);
        let most = own.iter().copied().fold(DVec3::NEG_INFINITY, DVec3::max);
        let spare = (most.z - least.z) * SPARE;
        [least.y, least.z - spare, most.z + spare]
    });
    let mut shapes: Vec<Shape> = parts
        .iter()
        .map(|&id| {
            let capsule = &start[id.index()];
            match id {
                ProxyId::Pelvis | ProxyId::Abdomen | ProxyId::LowerChest | ProxyId::UpperChest => {
                    Shape::across(capsule)
                }
                ProxyId::Neck | ProxyId::Head => Shape::upright(capsule),
                _ => Shape::Free(*capsule),
            }
        })
        .collect();
    let thick = std::array::from_fn(|index| {
        let id = ProxyId::ALL[index];
        let own = id.segment();
        let far = skin
            .samples
            .iter()
            .filter(|(_, segment)| *segment == own || alike && *segment == own.mirror())
            .map(|&(at, segment)| {
                let (from, to) = body.bone(segment);
                segment_distance(at, from, to)
            })
            .fold(0.0, f64::max);
        if is_limb(id) && far > 0.0 { far * THICK } else { f64::INFINITY }
    });
    let mut search = Search {
        body,
        skin,
        alike,
        middle,
        size: body.landmarks.size,
        price: FIRST_PRICE,
        far: f64::INFINITY,
        points,
        held: parts.iter().map(|id| set[id.index()].is_some() || is_hand(id.segment())).collect(),
        parts,
        start,
        shoes,
        thick,
        anchors: Vec::new(),
    };
    search.run(&mut shapes);
    // The dearer the skin left outside, the more of it is held: of the prices that hold enough, the one whose
    // surface lies nearest.
    let mut best: Option<(f64, [Capsule; PROXIES])> = None;
    let mut capsules = search.capsules(&shapes);
    let own = search.own();
    for far in FAR {
        search.far = far * search.size;
        let mut now = shapes.clone();
        let [mut low, mut high] = PRICES;
        for _ in 0..HALVINGS {
            search.price = (low * high).sqrt();
            search.run(&mut now);
            capsules = search.capsules(&now);
            let fitted = Fitted::of(skin, &own, &capsules);
            if fitted.vertices.share() < HOLD {
                low = search.price;
                continue;
            }
            high = search.price;
            let missed: f64 = super::anchors::aimed(body, skin, &capsules, alike)
                .iter()
                .map(|(at, ids, touch)| {
                    let off = ids.map(|id| capsules[id.index()].distance(*at).abs());
                    amiss(off[0].min(off[1]), *touch)
                })
                .sum();
            let score = fitted.vertices.median + fitted.area.median + missed;
            if best.is_none_or(|(least, _)| score < least) {
                best = Some((score, capsules));
            }
        }
    }
    best.map_or(capsules, |(_, capsules)| capsules)
}

/// The capsule of a hand: as thick as its palm and its fingers, along their middle. A round one that held a flat
/// hand from side to side would stand as far off the palm, and nothing could lie in it.
///
/// It is fitted to the hand's outline from the side, over the middle of its width. None where there is too little of
/// that: a cuff's rim at the wrist is no hand.
fn hand(body: &Body, skin: &Skin, id: ProxyId) -> Option<Capsule> {
    let (wrist, tips) = body.bone(id.segment());
    let along = (tips - wrist).normalize();
    let palm = body.palm(id.segment());
    let across = along.cross(palm);
    let points: Vec<[f64; 3]> = skin
        .samples
        .iter()
        .filter(|(_, segment)| *segment == id.segment())
        .map(|&(at, _)| [along, palm, across].map(|axis| (at - wrist).dot(axis)))
        .collect();
    if points.is_empty() {
        return None;
    }
    let part = |of: usize, share: f64| {
        let mut all: Vec<f64> = points.iter().map(|point| point[of]).collect();
        let nth = ((all.len() - 1) as f64 * share) as usize;
        *all.select_nth_unstable_by(nth, f64::total_cmp).1
    };
    let (least, most) = (part(0, 0.0), part(0, 1.0));
    if most - least < LEAST_HAND * body.landmarks.size {
        return None;
    }
    let (near, far) = (part(2, 0.2), part(2, 0.8));
    let (middle, wide) = ((near + far) * 0.5, (far - near) * 0.35);
    const SLICES: usize = 24;
    let mut outline: Vec<Option<[f64; 2]>> = vec![None; SLICES];
    for [x, y, z] in points {
        if (z - middle).abs() <= wide {
            let slice = (((x - least) / (most - least)) * SLICES as f64) as usize;
            let slice = &mut outline[slice.min(SLICES - 1)];
            let [low, high] = slice.unwrap_or([y, y]);
            *slice = Some([low.min(y), high.max(y)]);
        }
    }
    let thick = most - least;
    // Two lines through the outline's middle and its half thickness, by the slices' halves: no slice at an end, where
    // the outline closes.
    let mean = |from: usize, to: usize| {
        let mut sum = [0.0; 3];
        for (slice, side) in outline.iter().enumerate().take(to).skip(from) {
            if let Some([low, high]) = side {
                let x = least + (slice as f64 + 0.5) / SLICES as f64 * thick;
                for (sum, value) in sum.iter_mut().zip([x, (low + high) * 0.5, (high - low) * 0.5]) {
                    *sum += value;
                }
            }
        }
        let count = outline[from..to].iter().flatten().count();
        (count > 0).then(|| sum.map(|sum| sum / count as f64))
    };
    let (one, other) = (mean(1, SLICES / 2)?, mean(SLICES / 2, SLICES - 2)?);
    let at = |x: f64, of: usize| one[of] + (other[of] - one[of]) * (x - one[0]) / (other[0] - one[0]);
    let radius = |x: f64| at(x, 2).max(f64::from(LEAST_RADIUS));
    let end = |x: f64| wrist + along * x + palm * at(x, 1) + across * middle;
    let last = most - radius(most);
    Some(Capsule { a: end(0.0), b: end(last), radius_a: radius(0.0), radius_b: radius(last) })
}

/// [`ratios`], each as thick as its own skin is far from its bone in the middle: a stocky body's search starts
/// stocky.
fn scaled(body: &Body, skin: &Skin) -> [Capsule; PROXIES] {
    let mut capsules = ratios(body);
    for &id in ProxyId::ALL {
        let segment = id.segment();
        let (from, to) = body.bone(segment);
        let mut far: Vec<f64> = skin
            .samples
            .iter()
            .filter(|(_, own)| *own == segment || *own == segment.mirror())
            .map(|&(at, own)| {
                let at = if own == segment { at } else { mirror(at, body.landmarks.sockets.x) };
                segment_distance(at, from, to)
            })
            .collect();
        if far.is_empty() {
            continue;
        }
        let middle = far.len() / 2;
        let far = *far.select_nth_unstable_by(middle, f64::total_cmp).1;
        let capsule = &mut capsules[id.index()];
        let scale = (far / capsule.radius_a.max(capsule.radius_b)).clamp(1.0, 4.0);
        capsule.radius_a *= scale;
        capsule.radius_b *= scale;
    }
    capsules
}

/// Every so many of `points`, so that at most `most` are left.
fn thinned<T>(points: Vec<T>, most: usize) -> Vec<T> {
    let every = points.len().div_ceil(most).max(1);
    points.into_iter().step_by(every).collect()
}

/// A capsule under search, with the numbers that may move.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// Across the body: its height, depth, half length and radius.
    Across([f64; 4]),
    /// On the middle line: each end's height and depth, and the radii.
    Upright([f64; 6]),
    /// Anywhere.
    Free(Capsule),
}

impl Shape {
    fn across(capsule: &Capsule) -> Self {
        Self::Across([capsule.a.y, capsule.a.z, (capsule.a - capsule.b).length() * 0.5, capsule.radius_a])
    }

    fn upright(capsule: &Capsule) -> Self {
        let Capsule { a, b, radius_a, radius_b } = *capsule;
        Self::Upright([a.y, a.z, b.y, b.z, radius_a, radius_b])
    }

    fn capsule(self, middle: f64) -> Capsule {
        match self {
            Self::Across([y, z, half, radius]) => Capsule {
                a: DVec3::new(middle + half, y, z),
                b: DVec3::new(middle - half, y, z),
                radius_a: radius,
                radius_b: radius,
            },
            Self::Upright([ay, az, by, bz, radius_a, radius_b]) => {
                Capsule { a: DVec3::new(middle, ay, az), b: DVec3::new(middle, by, bz), radius_a, radius_b }
            }
            Self::Free(capsule) => capsule,
        }
    }

    /// The moves a search tries, by number.
    fn moves(self) -> usize {
        match self {
            Self::Across(_) => 4,
            Self::Upright(_) => 11,
            Self::Free(_) => 14,
        }
    }

    /// This, `step` along move `which`.
    fn moved(self, which: usize, step: f64) -> Self {
        let least = f64::from(LEAST_RADIUS);
        match self {
            Self::Across(mut numbers) => {
                numbers[which] += step;
                numbers[2] = numbers[2].max(0.0);
                numbers[3] = numbers[3].max(least);
                Self::Across(numbers)
            }
            Self::Upright(mut numbers) => {
                match which {
                    0..6 => numbers[which] += step,
                    // Both ends, up and forward, and both radii.
                    6 | 7 => {
                        numbers[which - 6] += step;
                        numbers[which - 4] += step;
                    }
                    8 => {
                        numbers[4] += step;
                        numbers[5] += step;
                    }
                    // One end's radius, its tip staying where it is.
                    _ => {
                        let up = numbers[2] - numbers[0];
                        let (end, back) = if which == 9 { (0, 1.0) } else { (1, -1.0) };
                        numbers[end * 2] += step * back * up.signum();
                        numbers[4 + end] += step;
                    }
                }
                numbers[4] = numbers[4].max(least);
                numbers[5] = numbers[5].max(least);
                Self::Upright(numbers)
            }
            Self::Free(mut capsule) => {
                let along = DVec3::AXES[which % 3] * step;
                match which {
                    0..3 => capsule.a += along,
                    3..6 => capsule.b += along,
                    6..9 => {
                        capsule.a += along;
                        capsule.b += along;
                    }
                    9 => capsule.radius_a += step,
                    10 => capsule.radius_b += step,
                    11 => {
                        capsule.radius_a += step;
                        capsule.radius_b += step;
                    }
                    // One end's radius, its tip staying where it is.
                    _ => {
                        let back = (capsule.b - capsule.a).normalize_or_zero() * step;
                        if which == 12 {
                            capsule.a += back;
                            capsule.radius_a += step;
                        } else {
                            capsule.b -= back;
                            capsule.radius_b += step;
                        }
                    }
                }
                capsule.radius_a = capsule.radius_a.max(least);
                capsule.radius_b = capsule.radius_b.max(least);
                Self::Free(capsule)
            }
        }
    }
}

/// What an anchor costs that lies `off` its capsule, and is for touching or not.
fn amiss(off: f64, touch: bool) -> f64 {
    let which = usize::from(!touch);
    (off - TOUCH[which]).max(0.0) * AMISS[which]
}

/// The capsules under search and what they're fitted to.
struct Search<'a> {
    body: &'a Body,
    skin: &'a Skin,
    alike: bool,
    middle: f64,
    size: f64,
    /// What a metre outside costs against one inside.
    price: f64,
    /// How far outside a point costs half as much as that.
    far: f64,
    /// The skin but for the hands', and what each point weighs.
    points: Vec<(DVec3, f64)>,
    /// Which capsules move, or stand for both sides.
    parts: Vec<ProxyId>,
    /// Those that stay as they are.
    held: Vec<bool>,
    start: [Capsule; PROXIES],
    /// How low, how far back and how far forward each foot's capsule may go.
    shoes: [[f64; 3]; 2],
    /// How thick each may be.
    thick: [f64; PROXIES],
    /// Where the anchors lie, whose they are, and whether they're for touching.
    anchors: Vec<(DVec3, [ProxyId; 2], bool)>,
}

impl Search<'_> {
    /// The segments whose skin counts.
    fn own(&self) -> Vec<SegmentId> {
        SegmentId::ALL.iter().copied().filter(|&id| !is_hand(id)).collect()
    }

    fn capsules(&self, shapes: &[Shape]) -> [Capsule; PROXIES] {
        let mut capsules = self.start;
        for (id, shape) in self.parts.iter().zip(shapes) {
            let capsule = shape.capsule(self.middle);
            capsules[id.index()] = capsule;
            if self.alike && id.mirror() != *id {
                capsules[id.mirror().index()] = capsule.mirrored(self.middle);
            }
        }
        capsules
    }

    /// Moves `shapes`, one after another and round again, to where they cost least.
    fn run(&mut self, shapes: &mut [Shape]) {
        // How far each point is from each capsule, a column a capsule: only the one that moved is worked out again.
        let column = |shape: &Shape| -> Vec<f64> {
            let capsule = shape.capsule(self.middle);
            self.points.iter().map(|&(at, _)| capsule.distance(at)).collect()
        };
        let mut distances: Vec<Vec<f64>> = shapes.iter().map(column).collect();
        for round in 0..ROUNDS {
            self.anchors = super::anchors::aimed(self.body, self.skin, &self.capsules(shapes), self.alike);
            let mut moved = false;
            for index in 0..shapes.len() {
                if !self.held[index] {
                    let was = shapes[index].capsule(self.middle);
                    let step = if round == 0 { FIRST_STEP } else { FIRST_STEP * 0.25 };
                    self.fit(shapes, index, &distances, step);
                    if was != shapes[index].capsule(self.middle) {
                        moved = true;
                        distances[index] = column(&shapes[index]);
                    }
                }
            }
            if !moved {
                break;
            }
        }
    }

    /// Moves one of them, the others standing still at `distances` from the points.
    fn fit(&self, shapes: &mut [Shape], index: usize, distances: &[Vec<f64>], first: f64) {
        let id = self.parts[index];
        let mut others = vec![f64::INFINITY; self.points.len()];
        for (_, column) in distances.iter().enumerate().filter(|(other, _)| *other != index) {
            for (least, distance) in others.iter_mut().zip(column) {
                *least = least.min(*distance);
            }
        }
        // What another capsule holds, or is far nearer to, this one has nothing to do with.
        let reach = 0.12 * self.size;
        let near: Vec<(DVec3, f64, f64)> = self
            .points
            .iter()
            .zip(others.iter().zip(&distances[index]))
            .filter(|(_, (other, own))| **own < **other + reach)
            .map(|(&(at, weight), (&other, _))| (at, weight, other))
            .collect();
        let anchors: Vec<(DVec3, f64, bool)> = self
            .anchors
            .iter()
            .filter(|(_, proxies, _)| proxies.contains(&id))
            .map(|&(at, [one, two], touch)| {
                let other = if one == id { two } else { one };
                let other = self.parts.iter().position(|part| *part == other && other != id);
                let other = other
                    .map_or(f64::INFINITY, |other| shapes[other].capsule(self.middle).distance(at).abs());
                (at, other, touch)
            })
            .collect();
        let cost =
            |shape: Shape, best: f64| self.cost(id, &shape.capsule(self.middle), &near, &anchors, best);
        let mut best = cost(shapes[index], f64::INFINITY);
        let mut step = first * self.size;
        while step > LEAST_STEP * self.size {
            // A sweep that helps is followed by another at the same step, up to a bound no fit here reaches.
            for _ in 0..32 {
                let before = best;
                for which in 0..shapes[index].moves() {
                    for step in [step, -step] {
                        let moved = shapes[index].moved(which, step);
                        let cost = cost(moved, best);
                        if cost < best {
                            best = cost;
                            shapes[index] = moved;
                        }
                    }
                }
                if best >= before {
                    break;
                }
            }
            step *= 0.5;
        }
    }

    /// What a capsule is bad by, in metres: how far the skin lies from the surface that it and the others make
    /// together, where a point outside costs [`Self::price`] times one inside; how far off it its anchors are; and
    /// how far it left where the skeleton puts it. Nothing takes from it, so one no better than `best` ends there.
    fn cost(
        &self,
        id: ProxyId,
        capsule: &Capsule,
        near: &[(DVec3, f64, f64)],
        anchors: &[(DVec3, f64, bool)],
        best: f64,
    ) -> f64 {
        let (a, b) = (capsule.radius_a, capsule.radius_b);
        let start = &self.start[id.index()];
        let mut sum = ((capsule.a - start.a).length() + (capsule.b - start.b).length()) * STRAY;
        let leash = ((start.b - start.a).length() + start.radius_a + start.radius_b) * LEASH;
        // The trunk's and the head's lie where the skin is, whatever the bones do.
        if id >= ProxyId::LeftUpperArm || id == ProxyId::Neck {
            for (end, from) in [(capsule.a, start.a), (capsule.b, start.b)] {
                sum += ((end - from).length() - leash).max(0.0);
            }
        }
        if is_limb(id) {
            let (from, to) = self.body.bone(id.segment());
            let along = (to - from).normalize();
            for past in [(from - capsule.a).dot(along), (capsule.b - to).dot(along)] {
                sum += (past - OVER * self.size).max(0.0) * PAST;
            }
        }
        for radius in [a, b] {
            sum += (radius - self.thick[id.index()]).max(0.0) * PAST;
        }
        for (radius, from) in [(a, start.radius_a), (b, start.radius_b)] {
            sum += (from * THIN - radius).max(0.0);
        }
        sum += ((a - b).abs() - (capsule.b - capsule.a).length() * TAPER).max(0.0);
        if matches!(id, ProxyId::LeftFoot | ProxyId::RightFoot) {
            let [sole, heel, toes] = self.shoes[usize::from(id == ProxyId::RightFoot)];
            for (end, radius) in [(capsule.a, a), (capsule.b, b)] {
                let under = sole - (end.y - radius);
                let behind = heel - (end.z - radius);
                let before = end.z + radius - toes;
                sum += (under.max(0.0) + behind.max(0.0) + before.max(0.0)) * PAST;
            }
        }
        if matches!(id, ProxyId::LeftShin | ProxyId::RightShin) {
            let [sole, ..] = self.shoes[usize::from(id == ProxyId::RightShin)];
            sum += (sole - (capsule.b.y - b)).max(0.0) * PAST;
        }
        for &(at, other, touch) in anchors {
            sum += amiss(capsule.distance(at).abs().min(other), touch);
        }
        for &(at, weight, other) in near {
            if sum >= best {
                break;
            }
            let distance = capsule.distance(at).min(other);
            sum += weight
                * if distance > 0.0 {
                    self.price * distance / (1.0 + distance / self.far)
                } else {
                    -distance
                };
        }
        sum
    }
}

/// How far `point` is outside the nearest of `capsules`.
pub fn nearest(capsules: &[Capsule], point: DVec3) -> f64 {
    capsules.iter().map(|capsule| capsule.distance(point)).fold(f64::INFINITY, f64::min)
}

/// How well capsules hold the skin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coverage {
    pub points: usize,
    /// How many are inside any of the capsules.
    pub inside: usize,
    /// How far, in or out, the middle one is from the surface the capsules make together, in metres: what a contact
    /// there feels.
    pub median: f64,
}

/// How well capsules hold it, by its vertices and by its area.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fitted {
    pub vertices: Coverage,
    pub area: Coverage,
}

impl Fitted {
    /// Of `skin`'s part on `segments` in `capsules`.
    pub fn of(skin: &Skin, segments: &[SegmentId], capsules: &[Capsule; PROXIES]) -> Self {
        let samples =
            skin.samples.iter().filter(|(_, segment)| segments.contains(segment)).map(|&(at, _)| at);
        Self {
            vertices: Coverage::of(skin.of(segments).map(|point| point.at), capsules),
            area: Coverage::of(samples, capsules),
        }
    }
}

impl Coverage {
    fn of(points: impl Iterator<Item = DVec3>, capsules: &[Capsule; PROXIES]) -> Self {
        let mut distances: Vec<f64> = Vec::new();
        let mut inside = 0;
        for at in points {
            let distance = nearest(capsules, at);
            inside += usize::from(distance <= ROUNDING);
            distances.push(distance.abs());
        }
        if distances.is_empty() {
            return Self::default();
        }
        let points = distances.len();
        let median = *distances.select_nth_unstable_by(points / 2, f64::total_cmp).1;
        Self { points, inside, median }
    }

    /// The share inside.
    pub fn share(&self) -> f64 {
        if self.points == 0 { 0.0 } else { self.inside as f64 / self.points as f64 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physique::figure::{Figure, Shape, figure, figure_of};
    use crate::physique::skin::Choice;

    /// No capsule set by a document.
    const NONE: [Option<Capsule>; PROXIES] = [None; PROXIES];

    fn skin(figure: &Figure, choice: &Choice) -> Skin {
        Skin::new(&figure.mesh, &figure.body, &figure.rest, choice)
    }

    #[test]
    fn a_capsules_distance_is_to_the_hull_of_its_balls() {
        let capsule = Capsule { a: DVec3::ZERO, b: DVec3::new(0.0, 0.3, 0.0), radius_a: 0.1, radius_b: 0.05 };
        // The hull is every ball between the two, so the distance is the least of theirs.
        for x in -4..=4 {
            for y in -4..=8 {
                let point = DVec3::new(f64::from(x) * 0.05, f64::from(y) * 0.05, 0.02);
                let least = (0..=20_000)
                    .map(|step| {
                        let share = f64::from(step) / 20_000.0;
                        (point - capsule.a.lerp(capsule.b, share)).length() - capsule.radius(share)
                    })
                    .fold(f64::INFINITY, f64::min);
                assert!((capsule.distance(point) - least).abs() < 1e-6, "{point}");
            }
        }
        let swallowed = Capsule { b: DVec3::new(0.0, 0.02, 0.0), ..capsule };
        assert!((swallowed.distance(DVec3::new(0.0, 0.5, 0.0)) - 0.4).abs() < 1e-12);
    }

    /// A body made of capsules is found again, to the plan's targets and the same on both sides.
    #[test]
    fn capsules_are_found_in_their_own_skin() {
        let figure = figure();
        let skin = skin(&figure, &Choice::default());
        assert_eq!(skin.left_out, 0);
        let capsules = fit(&figure.body, &skin, true, &NONE);
        assert_eq!(capsules, fit(&figure.body, &skin, true, &NONE), "twice the same");
        let fitted = Fitted::of(&skin, SegmentId::ALL, &capsules);
        for coverage in [fitted.vertices, fitted.area] {
            assert!(coverage.share() >= 0.9 && coverage.median <= 0.005, "{fitted:?}");
        }
        for &id in ProxyId::ALL {
            let capsule = capsules[id.index()];
            assert_eq!(capsule.mirrored(0.0).radius_a, capsules[id.mirror().index()].radius_a, "{id:?}");
            if id.mirror() != id {
                assert_eq!(capsule.mirrored(0.0), capsules[id.mirror().index()], "{id:?}");
            }
        }
    }

    /// Neither hair, nor a coat over skin, nor a skirt past the document's reach, moves a capsule.
    #[test]
    fn what_hangs_on_a_body_leaves_its_capsules_alone() {
        let bare = figure();
        let found = fit(&bare.body, &skin(&bare, &Choice::default()), true, &NONE);
        let vertices = bare.mesh.vertices.len();

        let mut dressed = figure();
        let around = |capsule: Capsule, more: f64| Capsule {
            radius_a: capsule.radius_a + more,
            radius_b: capsule.radius_b + more,
            ..capsule
        };
        let capsules = dressed.capsules;
        dressed.cover("Hair_00_HAIR", SegmentId::Head, &around(capsules[ProxyId::Head.index()], 0.1));
        dressed.cover("Coat", SegmentId::LeftForearm, &around(capsules[ProxyId::LeftForearm.index()], 0.05));
        dressed.cover(
            "Coat",
            SegmentId::RightForearm,
            &around(capsules[ProxyId::RightForearm.index()], 0.05),
        );
        dressed.cover("Coat", SegmentId::Pelvis, &around(capsules[ProxyId::Pelvis.index()], 0.3));
        let mut choice = Choice::default();
        choice.within[SegmentId::Pelvis.index()] = Some(0.3);
        let skin = skin(&dressed, &choice);
        assert!(skin.left_out > (dressed.mesh.vertices.len() - vertices) / 2);
        for (id, (a, b)) in ProxyId::ALL.iter().zip(found.iter().zip(&fit(&dressed.body, &skin, true, &NONE)))
        {
            // The skirt's triangles that reach the pelvis are cut where they pass it.
            assert!(
                (a.a - b.a).length() < 0.02 && (a.radius_a - b.radius_a).abs() < 0.02,
                "{id:?} {a:?} {b:?}"
            );
        }
    }

    /// A hand whose skin has no shape to fit keeps the ratios: a cuff's rim at the wrist, on one hand or on both, and
    /// one whose fingers' skin lies beside the middle of its width.
    #[test]
    fn a_hand_with_little_skin_keeps_its_ratios() {
        const HANDS: [ProxyId; 2] = [ProxyId::LeftHand, ProxyId::RightHand];
        for (bare, fingers) in [(&HANDS[..1], false), (&HANDS[..], false), (&HANDS[..], true)] {
            let mut figure = figure_of(Shape { bare, ..Shape::T_POSE });
            for id in bare {
                let (wrist, tips) = figure.body.bone(id.segment());
                figure.disc(id.segment(), wrist, DVec3::X, 0.05);
                if fingers {
                    figure.disc(id.segment(), tips + DVec3::Z * 0.045, DVec3::X, 0.004);
                }
            }
            for alike in [true, false] {
                let capsules = fit(&figure.body, &skin(&figure, &Choice::default()), alike, &NONE);
                for id in HANDS {
                    let (found, start) = (capsules[id.index()], figure.capsules[id.index()]);
                    let moved = (found.a - start.a).length().max((found.b - start.b).length());
                    let thick = found.radius_a.max(found.radius_b);
                    assert!(moved < 0.03 && thick < 0.06, "{bare:?} {fingers} {alike}: {id:?} {found:?}");
                }
            }
        }
    }

    /// Skin that isn't there leaves the ratios.
    #[test]
    fn a_body_with_no_skin_keeps_its_ratios() {
        let figure = figure();
        let choice = Choice { slots: vec!["Body_00_SKIN".into()], ..Choice::default() };
        let skin = skin(&figure, &choice);
        assert!(skin.points.is_empty());
        for (found, start) in fit(&figure.body, &skin, true, &NONE).iter().zip(ratios(&figure.body)) {
            let moved = (found.a - start.a).length() + (found.b - start.b).length();
            assert!(moved < 1e-6 && found.radius_a == start.radius_a && found.radius_b == start.radius_b);
        }
    }
}
