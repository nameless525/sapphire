//! What the pose has in each other. An answer lets flesh give, so two who embrace overlap in it, and bodies as thick as the skin
//! would push each other out of the hold. So what the answer has in each other the bodies don't have:
//!
//! - **Of two people** the thicker of two capsules is thinner by what they overlap, and no more: a blow still runs from the one
//!   through to the other.
//! - **Of one's own** two parts don't meet at all once the pose had them in each other. A hand that a clip has in the trunk would
//!   be pressed out of it.
//!
//! Neither changes back until all bodies go: what got thicker again would throw whoever lies in it.
//!
//! # Who's in the way home
//!
//! While a hand still comes to somebody, a blow may put an arm on the wrong side of them. In an embrace it's mostly the hand that
//! comes, on the other's arm or between that and the chest. With a palm on a breastbone it's the struck one's free hand, on the
//! other's pelvis. Nothing took it out again. The pose went on, and the hand hung there, 3 to 28 cm off, until all bodies went
//! after 60 ticks. So from 3 ticks after a blow on, when all are on their way back, an arm goes through what keeps it from home
//! ([`let_home`]). It did that at the end as it was.
//!
//! Where two stand in a hold that's fully in, with a wall beside them or none, this changed no bit in 300 blows on the holds of
//! `contact_poses.rs`. That's since an arm has to have over 5 mm to go: from 1 mm on, some changed. What the pose has in each
//! other is off the bodies, so two that touch have little way left through each other. Nothing guarantees it: with other sizes
//! and hugs, and where they walk or others hold on to them, some blows do change.
//!
//! # Known limit: a capsule gets thinner all round
//!
//! What a hand on somebody's back takes off it, their front loses too, and there may be somebody in front. A hold that's firm
//! hides this, since its hand doesn't meet what it's on (`grip`). Where one isn't firm it shows: after a heavy blow trunks go up to
//! 38.9 mm deeper into each other on shipped people with their hands on each other's backs at 0.32 m, and up to 24.9 mm on
//! made-up people in an embrace.
//!
//! Four rules were tried, and none is kept. That only the hand gets thinner, or that it does as far as it can and then the other,
//! takes arms and hands deeper in a shipped embrace. That a firm hand meets nothing of whom it holds changes nothing there. That
//! a hand that isn't firm doesn't meet what it's on either leaves those trunks 12.0 and 1.0 mm. But no joint keeps such a hand
//! out: in shipped embraces whose hands are still coming they go deeper by 8.9 mm instead of 5.7 at 0.32 m, and by 6.3 instead of
//! 3.7 at 0.26 m, on average. What it takes is an allowance for each pair of capsules, where this has one radius for each capsule.

use sapphire_body::{Capsule, Nearest, SegmentId};
use sapphire_contact::MemberKey;
use sapphire_math::Vec3;
use sapphire_math::det::quat_rotate;
use sapphire_physics::dynamics::{Limb, PartState};

use crate::rig::{PARTS, SEGMENTS};

/// The thinnest that a capsule gets, in metres. Two of which one would have to be thinner don't meet instead.
pub(crate) const LEAST_RADIUS: f32 = 0.01;

/// Two bodies that are nearer than this touch, in metres: the figure's solver leaves them some of it.
const TOUCH: f32 = 0.002;

/// An arm that has farther to go than this is caught on what it touches even if it doesn't have to go through it, unless that
/// pushes it home, in metres.
const FAR: f32 = 0.05;

/// Pairs of a figure's parts.
#[derive(Clone, Debug)]
pub(crate) struct Pairs {
    /// For each part a word for each person, with a bit for each of their parts.
    of: Vec<[u32; MemberKey::SLOTS]>,
    has_news: bool,
}

impl Pairs {
    pub fn with_room(members: usize) -> Self {
        Self { of: vec![[0; MemberKey::SLOTS]; members * PARTS], has_news: false }
    }

    fn has(&self, a: usize, b: usize) -> bool {
        self.of[a][b / PARTS] >> (b % PARTS) & 1 != 0
    }

    pub fn insert(&mut self, a: usize, b: usize) {
        self.has_news |= !self.has(a, b);
        for (a, b) in [(a, b), (b, a)] {
            self.of[a][b / PARTS] |= 1 << (b % PARTS);
        }
    }

    /// Takes out every pair with a part of the person in this place.
    pub fn forget(&mut self, person: usize) {
        self.of[person * PARTS..][..PARTS].fill([0; MemberKey::SLOTS]);
        self.of.iter_mut().for_each(|others| others[person] = 0);
    }

    /// Whether some came since this was last asked.
    pub fn has_news(&mut self) -> bool {
        std::mem::take(&mut self.has_news)
    }

    /// Each once.
    pub fn iter(&self) -> impl Iterator<Item = [usize; 2]> + '_ {
        (0..self.of.len()).flat_map(move |b| (0..b).filter(move |&a| self.has(a, b)).map(move |a| [a, b]))
    }
}

/// A capsule of somebody, as thick as their skin, where the pose has it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Skin {
    /// Its part's place in the figure, and which of that part's it is.
    pub part: usize,
    pub which: usize,
    /// Whether a push moves them.
    is_free: bool,
    capsule: Capsule,
    /// The middle and the size of a ball that holds all of it.
    pub middle: Vec3,
    pub reach: f32,
    /// By how much its body is thinner by now, and by how much it has to be, in metres.
    lost: f32,
    pub over: f32,
}

impl Skin {
    pub fn new([part, which]: [usize; 2], limb: &Limb, at: &PartState, lost: f32, is_free: bool) -> Self {
        let [a, b] = limb.map(|ball| at.position + quat_rotate(at.rotation, ball.center));
        let [radius_a, radius_b] = limb.map(|ball| ball.radius);
        let middle = (a + b) / 2.0;
        Self {
            part,
            which,
            is_free,
            capsule: Capsule {
                a: a.as_dvec3(),
                b: b.as_dvec3(),
                radius_a: radius_a.into(),
                radius_b: radius_b.into(),
            },
            middle,
            reach: a.distance(middle) + radius_a.max(radius_b),
            lost,
            over: 0.0,
        }
    }

    /// Both of its balls.
    pub fn ends(&self) -> [(Vec3, f32); 2] {
        let Capsule { a, b, radius_a, radius_b } = self.capsule;
        [(a.as_vec3(), radius_a as f32), (b.as_vec3(), radius_b as f32)]
    }

    /// The radius of the smaller one.
    pub fn thinnest(&self) -> f32 {
        self.capsule.radius_a.min(self.capsule.radius_b) as f32
    }

    /// Whether it's of an arm.
    fn is_of_an_arm(&self) -> bool {
        use SegmentId::*;
        matches!(
            SEGMENTS[self.part % PARTS],
            LeftUpperArm | RightUpperArm | LeftForearm | RightForearm | LeftHand | RightHand
        )
    }

    /// Whether it's worth to look closely.
    fn may_meet(&self, other: &Self) -> bool {
        let far = self.reach + other.reach;
        self.part != other.part
            && (self.is_free || other.is_free)
            && self.middle.distance_squared(other.middle) < far * far
    }
}

/// Finds what `skins` have in each other: who of one's own doesn't meet any more goes into `apart`, and of two people one gets
/// how much thinner it has to be. Pairs that are in `apart` don't count.
pub(crate) fn find(skins: &mut [Skin], apart: &mut Pairs) {
    for b in 1..skins.len() {
        for a in 0..b {
            let two = [skins[a], skins[b]];
            let parts = two.map(|skin| skin.part);
            if !two[0].may_meet(&two[1]) || apart.has(parts[0], parts[1]) {
                continue;
            }
            let [one, other] = two.map(|skin| skin.capsule);
            let Nearest { gap, shares } = one.nearest(&other);
            if gap >= 0.0 {
                continue;
            }
            // The thicker where they touch.
            let is_first = one.radius(shares[0]) >= other.radius(shares[1]);
            let (thick, thin) = if is_first { (a, 1) } else { (b, 0) };
            // What the other has lost already counts.
            let over = -gap as f32 - two[thin].lost;
            let left = skins[thick].capsule.radius_a.min(skins[thick].capsule.radius_b) as f32 - over;
            if parts[0] / PARTS == parts[1] / PARTS || left < LEAST_RADIUS {
                apart.insert(parts[0], parts[1]);
            } else {
                skins[thick].over = skins[thick].over.max(over);
            }
        }
    }
}

/// Lets arms through what keeps them from home. `skins` are where the bodies are, and `home` is how far a part has to go from
/// there, by its place in the figure and a point of it. Two that touch don't meet any more, until all bodies go, if the one has
/// over `most` to go through the other. Nor do they if it's over [`FAR`] from home and that lies along the other: a forearm hung
/// so for 15 ticks beside a wall. But what pushes an arm toward home by over `most` stays there: without the chest that did so a
/// hand sank 92 mm into it.
pub(crate) fn let_home(skins: &[Skin], most: f32, home: impl Fn(usize, Vec3) -> Vec3, apart: &mut Pairs) {
    for (b, other) in skins.iter().enumerate() {
        for one in &skins[..b] {
            let parts = [one.part, other.part];
            let is_ones_own = parts[0] / PARTS == parts[1] / PARTS;
            if is_ones_own
                || !(one.is_of_an_arm() || other.is_of_an_arm())
                || !one.may_meet(other)
                || apart.has(parts[0], parts[1])
            {
                continue;
            }
            let Nearest { gap, shares } = one.capsule.nearest(&other.capsule);
            if gap as f32 + one.lost + other.lost > TOUCH {
                continue;
            }
            let on = |skin: &Skin, share: f64| skin.capsule.a.lerp(skin.capsule.b, share).as_vec3();
            let (here, there) = (on(one, shares[0]), on(other, shares[1]));
            let go = home(parts[0], here) - home(parts[1], there);
            let through = go.dot((there - here).normalize_or_zero());
            if through > most || through > -most && go.length_squared() > FAR * FAR {
                apart.insert(parts[0], parts[1]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_physics::dynamics::Ball;

    use super::*;

    #[test]
    fn pairs_are_there_from_both_sides_until_one_of_the_two_goes() {
        let mut pairs = Pairs::with_room(3);
        let last = 3 * PARTS - 1;
        for [a, b] in [[0, 5], [PARTS, 2], [last, PARTS], [last, 0]] {
            pairs.insert(a, b);
            assert!(pairs.has(a, b) && pairs.has(b, a) && pairs.has_news());
            pairs.insert(b, a);
            assert!(!pairs.has_news(), "it was there");
        }
        assert_eq!(pairs.iter().collect::<Vec<_>>(), [[0, 5], [2, PARTS], [0, last], [PARTS, last]]);
        pairs.forget(1);
        assert_eq!(pairs.iter().collect::<Vec<_>>(), [[0, 5], [0, last]]);
    }

    /// Upright, `x` along, of these radii below and above.
    fn upright(part: usize, x: f32, radii: [f32; 2], lost: f32) -> Skin {
        let ball = |y: f32, radius| Ball { center: Vec3::Y * y, radius };
        let at = PartState { position: Vec3::X * x, ..PartState::default() };
        Skin::new([part, 0], &[ball(-0.2, radii[0]), ball(0.2, radii[1])], &at, lost, true)
    }

    fn overs(mut skins: Vec<Skin>, apart: &mut Pairs) -> Vec<f32> {
        find(&mut skins, apart);
        skins.iter().map(|skin| (skin.over * 1e4).round() / 10.0).collect()
    }

    #[test]
    fn the_thicker_gets_thinner_by_the_most_that_somebody_is_in_it() {
        let mut apart = Pairs::with_room(3);
        let [trunk, arm, leg] = [0, PARTS, 2 * PARTS];
        // An arm 6 mm in a trunk and another 10 mm, from the other side.
        let three = |lost: f32| {
            vec![
                upright(trunk, 0.0, [0.12; 2], lost),
                upright(arm, 0.154, [0.04; 2], 0.0),
                upright(leg, -0.15, [0.04; 2], 0.0),
            ]
        };
        assert_eq!(overs(three(0.0), &mut apart), [10.0, 0.0, 0.0]);
        // What one of them has lost before is no more in the other.
        let mut thinner = three(0.0);
        thinner[2].lost = 0.007;
        assert_eq!(overs(thinner, &mut apart), [6.0, 0.0, 0.0]);
        assert_eq!(apart.iter().count(), 0);
        // The thicker where they touch, though it's thinner than the other elsewhere.
        let cone = vec![upright(trunk, 0.0, [0.1, 0.05], 0.0), upright(arm, 0.16, [0.07; 2], 0.0)];
        let [below, above] = overs(cone, &mut apart)[..] else { panic!("two") };
        assert!(below >= 10.0 && above == 0.0, "{below} {above}");
    }

    #[test]
    fn who_would_be_too_thin_doesnt_meet() {
        let mut apart = Pairs::with_room(2);
        let deep = vec![upright(0, 0.0, [0.05; 2], 0.0), upright(PARTS, 0.02, [0.04; 2], 0.0)];
        assert_eq!(overs(deep, &mut apart), [0.0, 0.0]);
        assert_eq!(apart.iter().collect::<Vec<_>>(), [[0, PARTS]]);
    }

    /// A hand in front of an arm, whose home is behind that, beside it or as far in front.
    #[test]
    fn a_hand_goes_through_what_keeps_it_from_home_and_through_nothing_else() {
        let place = |id| SEGMENTS.iter().position(|&it| it == id).expect("a part");
        let (arm, hand) = (place(SegmentId::LeftUpperArm), PARTS + place(SegmentId::RightHand));
        let trunk = place(SegmentId::Chest);
        let are_arms = (0..PARTS).filter(|&part| upright(part, 0.0, [0.05; 2], 0.0).is_of_an_arm());
        assert_eq!(are_arms.count(), 6, "two upper arms, two forearms and two hands");
        let goes = |on: usize, x: f32, lost: f32, way: Vec3| {
            let mut apart = Pairs::with_room(2);
            let skins = [upright(on, 0.0, [0.05; 2], lost), upright(hand, x, [0.03; 2], 0.0)];
            let_home(&skins, 0.005, |part, _| if part == hand { way } else { Vec3::ZERO }, &mut apart);
            apart.has(on, hand)
        };
        for on in [arm, trunk] {
            assert!(goes(on, 0.08, 0.0, Vec3::NEG_X * 0.02));
            assert!(!goes(on, 0.08, 0.0, Vec3::NEG_X * 0.004), "that's home");
            assert!(!goes(on, 0.08, 0.0, Vec3::X * 0.02) && !goes(on, 0.08, 0.0, Vec3::Z * 0.02));
            // From far off it goes along the other too, but not if the other pushes it home.
            assert!(!goes(on, 0.08, 0.0, Vec3::Z * 0.049) && goes(on, 0.08, 0.0, Vec3::Z * 0.06));
            assert!(goes(on, 0.08, 0.0, Vec3::new(0.004, 0.0, 0.06)));
            assert!(!goes(on, 0.08, 0.0, Vec3::new(0.006, 0.0, 0.06)));
            assert!(!goes(on, 0.09, 0.0, Vec3::NEG_X * 0.02), "they don't touch");
            // Where flesh gives the bodies are thinner than the skin.
            assert!(!goes(on, 0.08, 0.01, Vec3::NEG_X * 0.02) && goes(on, 0.07, 0.01, Vec3::NEG_X * 0.02));
        }
        // Both go the same way, and two trunks are on no wrong side of each other.
        let mut apart = Pairs::with_room(2);
        let skins = [upright(arm, 0.0, [0.05; 2], 0.0), upright(hand, 0.08, [0.03; 2], 0.0)];
        let_home(&skins, 0.005, |_, _| Vec3::NEG_X * 0.02, &mut apart);
        let skins = [upright(trunk, 0.0, [0.1; 2], 0.0), upright(PARTS + trunk, 0.2, [0.1; 2], 0.0)];
        let_home(&skins, 0.005, |part, _| Vec3::X * if part == trunk { 0.05 } else { -0.05 }, &mut apart);
        // Nor does an arm go through its own trunk.
        let skins = [upright(trunk, 0.0, [0.05; 2], 0.0), upright(hand - PARTS, 0.08, [0.03; 2], 0.0)];
        let_home(
            &skins,
            0.005,
            |part, _| if part == trunk { Vec3::ZERO } else { Vec3::NEG_X * 0.02 },
            &mut apart,
        );
        assert_eq!(apart.iter().count(), 0);
        // Whoever's hand it is, of the first or of the second.
        let skins =
            [upright(hand - PARTS, 0.08, [0.03; 2], 0.0), upright(PARTS + trunk, 0.0, [0.05; 2], 0.0)];
        let_home(
            &skins,
            0.005,
            |part, _| if part < PARTS { Vec3::NEG_X * 0.02 } else { Vec3::ZERO },
            &mut apart,
        );
        assert!(apart.has(hand - PARTS, PARTS + trunk));
        // And what pushes it home stays, too.
        let mut apart = Pairs::with_room(2);
        let way = Vec3::new(0.006, 0.0, 0.06);
        let_home(&skins, 0.005, |part, _| if part < PARTS { way } else { Vec3::ZERO }, &mut apart);
        assert_eq!(apart.iter().count(), 0);
    }

    #[test]
    fn ones_own_dont_meet_and_nobody_whom_nothing_moves_counts() {
        let mut apart = Pairs::with_room(2);
        let own = vec![upright(0, 0.0, [0.1; 2], 0.0), upright(4, 0.12, [0.04; 2], 0.0)];
        assert_eq!(overs(own, &mut apart), [0.0, 0.0]);
        assert!(apart.has(0, 4) && apart.has_news());
        let mut others = vec![upright(0, 0.0, [0.1; 2], 0.0), upright(PARTS, 0.12, [0.04; 2], 0.0)];
        others.iter_mut().for_each(|skin| skin.is_free = false);
        assert_eq!(overs(others, &mut apart), [0.0, 0.0]);
        assert!(!apart.has_news());
    }
}
