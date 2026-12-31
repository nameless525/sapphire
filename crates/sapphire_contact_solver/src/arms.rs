//! Whoever reaches for somebody uses their arm.
//!
//! Every joint's turn is paid for by its square, so many joints a little are cheaper than one a lot: a chest would bend by
//! 20° for what the arm reaches alone. So the arm of a hand that holds somebody gives more than its pose weights say
//! ([`ARM_GIVES`]), and the belly and chest that carry it less ([`TRUNK_GIVES`]), both by the hold's weight.
//!
//! **Only as far as it reaches.** Past its own length ([`IN_REACH`]) an arm is stretched whatever it weighs, and the trunk
//! has to come along. There it's as stiff as ever: a soft one that pulls straight takes twice the steps to settle.
//!
//! **Only for somebody else.** Whoever plays a clip at a table or on a ledge has their hands there already, and what's left
//! is a little for the whole body. And a hand on one's own chest isn't brought nearer by bending that.
//!
//! **Whoever is held keeps their own weights.** Their arms giving more changes nothing. Their trunk giving less as well has
//! fewer of them bent by over 20°, 234 and not 303 of 900. But then a palm on a breastbone isn't flat any more, by 6°.
//!
//! How firmly the hand is held at its place doesn't change with it. A contact is as soft as a share of what its bodies give
//! (`Hold::softness`), and these arms' giving is taken out of that again ([`gives`]).

use sapphire_body::SegmentId;
use sapphire_contact::ContactKind;

use crate::figure::{Figure, PARENT, SEGMENTS};
use crate::maths::Vector;
use crate::problem::{Goal, Site};
use crate::real::Real;
use crate::rows::MEMBERS;
use crate::tuning::{ARM_GIVES, IN_REACH, TRUNK_GIVES};

/// What carries the arms. The collarbones give as they did.
const TRUNK: [SegmentId; 2] = [SegmentId::Abdomen, SegmentId::Chest];

/// Lets the arms of `figures`, who stand as their targets do, do what `goals` ask of their hands.
pub(crate) fn reach<R: Real>(figures: &mut [Figure<R>], goals: &[Goal]) {
    // By how much each segment serves a hold, for each member.
    let mut serves = [[0.0_f32; SEGMENTS]; MEMBERS];
    for goal in goals {
        let weight = goal.weight.share();
        for hand in hands(figures, goal) {
            let serves = &mut serves[hand.member];
            for s in [hand.segment, PARENT[hand.segment], PARENT[PARENT[hand.segment]]] {
                serves[s] = serves[s].max(weight * hand.near);
            }
            for s in TRUNK.map(SegmentId::index) {
                serves[s] = serves[s].max(weight);
            }
        }
    }
    for (figure, serves) in figures.iter_mut().zip(&serves) {
        for (s, &share) in serves.iter().enumerate().filter(|(_, share)| **share > 0.0) {
            let most = if TRUNK.contains(&SegmentId::ALL[s]) { TRUNK_GIVES } else { ARM_GIVES };
            let ease = &mut figure.eases.turns[s];
            *ease = *ease * R::of(times(most, share));
        }
    }
}

/// How many times as easily the arms that serve `goal` give as their pose weights say: the more so of two.
pub(crate) fn gives<R: Real>(figures: &[Figure<R>], goal: &Goal) -> f32 {
    let near = hands(figures, goal).map(|hand| hand.near).fold(0.0, f32::max);
    times(ARM_GIVES, near * goal.weight.share())
}

/// How many times as easily a joint turns that gives `most` times as easily at a share of 1: what goes from one to the other
/// evenly is what it weighs.
fn times(most: f32, share: f32) -> f32 {
    1.0 / (1.0 + (1.0 / most - 1.0) * share)
}

/// A hand that holds somebody else.
struct Hand {
    member: usize,
    segment: usize,
    /// 1 if the place is within the arm's reach, 0 if it's wholly out of it.
    near: f32,
}

/// The hands that `goal` has hold somebody else.
fn hands<R: Real>(figures: &[Figure<R>], goal: &Goal) -> impl Iterator<Item = Hand> {
    let holds = matches!(goal.kind, ContactKind::Grip | ContactKind::Touch);
    let ends = goal.ends;
    [[0, 1], [1, 0]].into_iter().filter(move |_| holds).filter_map(move |[own, other]| {
        let Site::On { member, segment, place: palm } = ends[own] else { return None };
        let Site::On { member: whom, segment: held, place } = ends[other] else { return None };
        if member == whom || !segment.is_hand() {
            return None;
        }
        let (figure, whom) = (&figures[usize::from(member)], &figures[usize::from(whom)]);
        let held = held.index();
        let place = (whom.at[held] + whom.axes[held].out(Vector::of(place.point))).get();
        let segment = segment.index();
        let [shoulder, elbow, wrist] =
            [PARENT[PARENT[segment]], PARENT[segment], segment].map(|s| figure.at[s].get());
        let arm = shoulder.distance(elbow) + elbow.distance(wrist) + palm.point.length();
        let [near, far] = IN_REACH;
        let left =
            ((far - shoulder.distance(place) / arm.max(f32::MIN_POSITIVE)) / (far - near)).clamp(0.0, 1.0);
        Some(Hand { member: member.into(), segment, near: left * left * (3.0 - 2.0 * left) })
    })
}

#[cfg(test)]
mod tests {
    use sapphire_contact::ContactLoad;

    use super::*;
    use crate::common::{Left, Right, Scene, at_a_table, goal, hand_on_heart, on};

    /// One whose right hand is to lie on the shoulder of another who faces them `apart`, at `weight`.
    fn on_a_shoulder(apart: f32, weight: f32) -> Scene {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, apart, std::f32::consts::PI)]);
        let hand = scene.grip((0, "palm", Right), (1, "shoulder", Left));
        scene.goals[hand].weight = ContactLoad::from_share(weight).expect("a share");
        scene
    }

    /// The members of `scene` as their targets stand, and as easy as their pose weights say.
    fn stand(scene: &Scene) -> Vec<Figure<f64>> {
        scene.problem(1, |problem| {
            (problem.members.iter())
                .map(|member| Figure::new(member, member.target.try_into().expect("a frame a segment")))
                .collect()
        })
    }

    /// How many times as easily as their pose weights say the right hand, elbow and shoulder of the first member give, their
    /// collarbone, chest, belly and pelvis. And how many times as firmly the last goal holds.
    fn eased(scene: &Scene) -> ([f32; 7], f32) {
        let (own, mut now) = (stand(scene), stand(scene));
        reach(&mut now, &scene.goals);
        let arm = [SegmentId::RightHand, SegmentId::RightForearm, SegmentId::RightUpperArm];
        let rest = [SegmentId::RightClavicle, SegmentId::Chest, SegmentId::Abdomen, SegmentId::Pelvis];
        let segments: [SegmentId; 7] =
            std::array::from_fn(|at| *arm.iter().chain(&rest).nth(at).expect("one"));
        let times =
            segments.map(|id| (now[0].eases.turns[id.index()] / own[0].eases.turns[id.index()]) as f32);
        (times, gives(&own, scene.goals.last().expect("a goal")))
    }

    fn assert_near((is, firm): ([f32; 7], f32), arm: f32, trunk: f32) {
        let wanted = [arm, arm, arm, 1.0, trunk, trunk, 1.0];
        assert!(
            is.iter().zip(wanted).all(|(is, wanted)| (is - wanted).abs() < 1e-4),
            "{is:?}, not {wanted:?}"
        );
        assert!((firm - arm).abs() < 1e-4, "{firm}, not {arm}");
    }

    /// Within reach the arm gives, out of it only the trunk holds back, and in between it's in between.
    #[test]
    fn an_arm_gives_as_far_as_it_reaches() {
        assert_near(eased(&on_a_shoulder(0.6, 1.0)), ARM_GIVES, TRUNK_GIVES);
        assert_near(eased(&on_a_shoulder(3.0, 1.0)), 1.0, TRUNK_GIVES);
        let mut last = ARM_GIVES;
        for step in 0..100 {
            let ([arm, ..], _) = eased(&on_a_shoulder(0.6 + 0.01 * step as f32, 1.0));
            assert!(arm <= last && last - arm < 0.3, "{arm} after {last}");
            last = arm;
        }
        assert!(last < 1.01, "{last}");
    }

    /// A hold that comes in has as much of it as of its weight, and of two on one hand the weightier counts, in any order.
    #[test]
    fn it_comes_with_the_weight_of_the_hold() {
        assert_near(eased(&on_a_shoulder(0.6, 0.5)), 1.6, 1.0 / 1.75);
        assert_near(eased(&on_a_shoulder(0.6, 0.0)), 1.0, 1.0);
        let mut two = on_a_shoulder(0.6, 0.5);
        let mut less = *two.goals.last().expect("the hand");
        less.weight = ContactLoad::from_share(0.2).expect("a share");
        two.goals.insert(0, less);
        assert_near(eased(&two), 1.6, 1.0 / 1.75);
        // The other way round the last goal is the lighter one, which holds as firmly as its own weight says.
        two.goals.reverse();
        let (times, firm) = eased(&two);
        assert_near((times, 1.6), 1.6, 1.0 / 1.75);
        assert!((firm - 1.0 / 0.85).abs() < 1e-4, "{firm}");
    }

    /// Each hand that holds somebody counts for its own arm: a left one as a right one, both of a handshake, and one that
    /// only touches.
    #[test]
    fn each_hand_eases_its_own_arm() {
        use SegmentId as S;
        let arms = [
            [S::LeftHand, S::LeftForearm, S::LeftUpperArm],
            [S::RightHand, S::RightForearm, S::RightUpperArm],
        ];
        let faced = || Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.4, std::f32::consts::PI)]);
        // Which arms give: the first one's left and right, the other's left and right.
        let ease = |ends: [Site; 2], kind: ContactKind| -> [bool; 4] {
            let mut scene = faced();
            scene.goals.push(goal(kind, ends));
            let (own, mut now) = (stand(&scene), stand(&scene));
            reach(&mut now, &scene.goals);
            let times = [0, 1].map(|m: usize| -> [f64; SEGMENTS] {
                std::array::from_fn(|s| now[m].eases.turns[s] / own[m].eases.turns[s])
            });
            [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(m, side)| {
                let arm = arms[side].map(|s| times[m][s.index()] > 1.1);
                assert!(arm == [arm[0]; 3], "{ends:?}: {times:?}");
                arm[0]
            })
        };
        let hand = |member, side| on(member, 1.0, "palm", side);
        for kind in [ContactKind::Grip, ContactKind::Touch] {
            assert_eq!(
                ease([hand(0, Left), on(1, 1.0, "shoulder", Right)], kind),
                [true, false, false, false]
            );
            assert_eq!(
                ease([hand(0, Right), on(1, 1.0, "shoulder", Left)], kind),
                [false, true, false, false]
            );
            assert_eq!(
                ease([on(0, 1.0, "shoulder", Left), hand(1, Right)], kind),
                [false, false, false, true]
            );
            assert_eq!(ease([hand(0, Right), hand(1, Right)], kind), [false, true, false, true]);
        }
    }

    /// A table, a ledge and one's own chest leave everybody as they were, and so does what only keeps two apart.
    #[test]
    fn only_a_hold_on_somebody_else_counts() {
        assert_near(eased(&at_a_table(0.9, 0.3)), 1.0, 1.0);
        assert_near(eased(&hand_on_heart()), 1.0, 1.0);
        let mut apart = on_a_shoulder(0.6, 1.0);
        apart.goals.last_mut().expect("the hand").kind = ContactKind::KeepOut;
        assert_near(eased(&apart), 1.0, 1.0);
        // Whoever is held reaches for nothing.
        let mut held = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.6, std::f32::consts::PI)]);
        held.goals.push(goal(ContactKind::Grip, [on(1, 1.0, "palm", Right), on(0, 1.0, "shoulder", Left)]));
        assert!(eased(&held).0.iter().all(|times| *times == 1.0));
    }
}
