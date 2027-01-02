//! How fast a free arm that lies against an obstacle may go round its own body.
//!
//! **Why it jumps.** Between a wall and the belly or the thigh an arm has two places to rest, ahead of the widest part and
//! behind it. Both sides are round, so it takes little to have one of them be a place no more: the clip sways by half a
//! degree, and the nearest pose that keeps out of both is the other one, 6 to 25 cm away. The solve is right to go there, and
//! at the pace of any answer ([`Member::pace`](crate::Member::pace)) it's a jump.
//!
//! **What's done.** A solve that would take such an arm farther than [`ARM_JUMPS`] has it pulled back to where it was as the
//! solve began, more and more past [`ARM_ROUND`], so that it goes round at a pace one can watch. It's a pull as its clip's
//! is. What keeps it out of the wall and off the body is as firm as ever. An arm that isn't there yet leaves its solve
//! unsettled, so the group solves on.
//!
//! **Nothing is kept** from one solve to the next: whether an arm lay against an obstacle is in what its
//! [`Start`](crate::Start) has of the last solve's pushes anyway.
//!
//! **Whom it leaves alone,** to the bit: every arm that goes no farther than [`ARM_JUMPS`] in any step of its solve, one that
//! lies against no obstacle, and one that holds somebody or is held, which goes where that takes it. And everybody of whom no
//! hold asks anything yet: as a group begins, all of its people come apart at once, and an arm that lagged behind stayed
//! deeper in somebody else.
//!
//! # What stays
//!
//! Counted in 189 handshakes of three pairs of shipped bodies, 10 s each, with arms that swing by 4° to 26° and a wall 0.18 to
//! 0.40 m from their pelvises (`figures` in `sapphire_interaction`'s `beside_a_wall` prints them):
//!
//! - **Jumps from 0.25 m on.** 28 of 151 are left, 27 of them with arms that swing by 17° and more.
//! - **Jumps under 0.25 m.** 261 of 492 are left. There the whole body gives way, as a foot meets the wall and leaves it, and an arm
//!   goes along.
//! - **A foot's kick at the wall.** For a tick an ankle is up to 4° past its limit there, with or without this. In two of the
//!   189 the worst of it is farther than without, for a tick more: 2.86° for 2.20° with arms that swing by 17° and the wall at
//!   0.18 m, and 3.41° for 2.76° with 9° and 0.20 m.
//! - **Arms deeper in the wall.** An arm that goes round slowly is between the two for longer. In five of the 189 its worst
//!   tick is deeper than without, by 0.4 to 3.4 mm, and 3.6 mm deep at most. One of them is at 0.25 m, the others are nearer.
//! - **Embraces.** Their arms hold, so nothing of this is for them. Two of the three pairs jump in one with no wall near, too.

use sapphire_body::{ProxyId, SegmentId};
use sapphire_contact::ContactKind;

use crate::capsule::{Line, RIDDEN};
use crate::figure::{Eases, Figure, Joint, Moves, PARENT};
use crate::maths::Vector;
use crate::pace::Began;
use crate::pairs::{self, Name};
use crate::problem::{Goal, Site};
use crate::real::Real;
use crate::tuning::{ARM_FIRM, ARM_JUMPS, ARM_ROUND};

/// An arm's segments, from the trunk on. Its hand hangs on them and turns as it likes.
const ARMS: [[SegmentId; 4]; 2] = [
    [SegmentId::LeftClavicle, SegmentId::LeftUpperArm, SegmentId::LeftForearm, SegmentId::LeftHand],
    [SegmentId::RightClavicle, SegmentId::RightUpperArm, SegmentId::RightForearm, SegmentId::RightHand],
];
/// What of it can lie against something.
const CAPSULES: [[ProxyId; 3]; 2] = [
    [ProxyId::LeftUpperArm, ProxyId::LeftForearm, ProxyId::LeftHand],
    [ProxyId::RightUpperArm, ProxyId::RightForearm, ProxyId::RightHand],
];

/// The arms of a member that this has to do with, a bit each, the left one first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Swings {
    /// Those that are free and lay against an obstacle as the solve began.
    against: u8,
    /// Those of them that it would have jump. They're held back from then on till it ends.
    jump: u8,
}

impl Swings {
    /// The free arms of `member` that lay against an obstacle in the last solve: `pushed` is what pushed in it. None of
    /// somebody of whom no hold asks anything.
    pub fn of(member: usize, pushed: impl Iterator<Item = [Name; 2]>, goals: &[Goal]) -> Self {
        let holds = |goal: &&Goal| !matches!(goal.kind, ContactKind::KeepOut | ContactKind::Support);
        let ends = goals.iter().filter(holds).flat_map(|goal| goal.ends);
        let mut held = ends.filter_map(|site| match site {
            Site::On { member: who, segment, .. } => (usize::from(who) == member).then_some(segment),
            Site::At(_) => None,
        });
        let Some(first) = held.next() else { return Self::default() };
        let of_arm = |segment| ARMS.iter().position(|arm| arm.contains(&segment));
        let busy =
            std::iter::once(first).chain(held).filter_map(of_arm).fold(0, |arms, side| arms | 1 << side);

        let mut against = 0;
        // An obstacle comes second in its pairs.
        for [a, _] in pushed.filter(|&[_, b]| pairs::obstacle(b).is_some()) {
            let (who, capsule) = pairs::whose(a);
            for (side, arm) in CAPSULES.iter().enumerate() {
                let is_on_it = who == member && arm.iter().any(|one| one.index() == capsule);
                against |= u8::from(is_on_it) << side;
            }
        }
        Self { against: against & !busy, jump: 0 }
    }

    /// Those of `arms` that have gone farther than `most` since the solve began, with how far past it, as a share of the way.
    fn past<R: Real>(
        arms: u8,
        figure: &Figure<R>,
        began: &Began<R>,
        most: R,
    ) -> impl Iterator<Item = (usize, R)> {
        (0..ARMS.len()).filter(move |side| arms >> side & 1 != 0).filter_map(move |side| {
            let far = gone(figure, began, side);
            (far > most).then(|| (side, R::ONE - most / far))
        })
    }

    /// Those that jump, with any that do as `figure` is now.
    fn jumping<R: Real>(self, figure: &Figure<R>, began: &Began<R>, pace: R) -> u8 {
        let new = Self::past(self.against & !self.jump, figure, began, pace * R::of(ARM_JUMPS));
        new.fold(self.jump, |arms, (side, _)| arms | 1 << side)
    }

    /// Whether any is held back and on its way still, so that the pose isn't the one that it stays in.
    pub fn go_on<R: Real>(self, figure: &Figure<R>, began: &Began<R>, pace: R) -> bool {
        let arms = self.jumping(figure, began, pace);
        Self::past(arms, figure, began, pace * R::of(ARM_ROUND)).next().is_some()
    }

    /// Has the joints of those that go too far pulled back to where they were as the solve began, besides to their clip:
    /// `eases` are how easily the joints turn and `back` is the way they'd go, both as `offset` and the clip have them.
    pub fn hold_back<R: Real>(
        &mut self,
        figure: &Figure<R>,
        began: &Began<R>,
        pace: R,
        offset: &Moves<R>,
        eases: &mut Eases<R>,
        back: &mut Moves<R>,
    ) {
        self.jump = self.jumping(figure, began, pace);
        for (side, past) in Self::past(self.jump, figure, began, pace * R::of(ARM_ROUND)) {
            let firm = R::of(ARM_FIRM);
            for s in ARMS[side][..3].iter().map(|segment| segment.index()) {
                if figure.turning >> s & 1 == 0 {
                    continue;
                }
                let turned = began.turned(figure, s) - began.turned(figure, PARENT[s]);
                let turned = match figure.joints[s] {
                    Joint::Held => continue,
                    Joint::Ball => turned,
                    Joint::Hinge { axis, along, .. } => {
                        let [axis, along] = figure.hinge_axes(s, axis, along);
                        Vector([turned.dot(axis), turned.dot(along), R::ZERO])
                    }
                };
                // Two springs on one joint: its own, as stiff as it has become, and this. It pulls by what's `past` alone, and a
                // little more way makes that much more, so it counts as stiff as it is there. With less the steps overshoot.
                let own = eases.turns[s] / figure.eases.turns[s];
                let share = own / (R::ONE + firm * own);
                eases.turns[s] = figure.eases.turns[s] * share;
                back.turns[s] = (offset.turns[s] + turned.times(firm * past)).times(-share);
            }
        }
    }
}

/// How far the arm has gone since the solve began, as its chest sees it: the lower end of the capsule that went farthest.
fn gone<R: Real>(figure: &Figure<R>, began: &Began<R>, side: usize) -> R {
    let chest = SegmentId::Chest.index();
    let ends = CAPSULES[side].map(|capsule| {
        let (capsule, segment) = (capsule.index(), RIDDEN[capsule.index()]);
        let own = Line::own(&figure.capsules[capsule]).at(R::ONE);
        let now = Line::of(figure, capsule).at(R::ONE) - figure.at[chest];
        let then = began.at[segment] + began.axes[segment].out(own) - began.at[chest];
        (figure.axes[chest].own(now) - began.axes[chest].own(then)).squared()
    });
    ends.into_iter().fold(R::ZERO, |most, far| most.max(far)).sqrt()
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use sapphire_body::{AnchorId, Body};
    use sapphire_math::Vec3;
    use sapphire_math::det::sin;

    use super::*;
    use crate::common::{Scene, Side, block, goal, handshake, moved, on, turn};
    use crate::kept_bodies;
    use crate::problem::{Free, Member, Place, Problem};
    use crate::report::Room;
    use crate::solve::Work;

    /// How far a solve may take anybody in a tick of 60, in metres.
    const PACE: f32 = 0.05;

    /// What two did who shake hands for 5 s.
    struct Seen {
        /// The most that the solve moved the second's left hand in a tick of 60 beyond its clip, in metres, after a second.
        most: f32,
        /// Where everybody's segments were, as bits.
        poses: Vec<[u32; 3]>,
        /// In how many solves that arm lay against the wall from the start.
        against: usize,
    }

    /// Two who shake hands, their left arms swinging by `swing` radians at 0.7 Hz, and a wall so far to the second's left,
    /// if there's one.
    fn beside_a_wall(wall: Option<f32>, swing: f32, rate: f32, lets_arms_jump: bool) -> Seen {
        let still = handshake(0.75, 1.0);
        let (arm, hand) = (SegmentId::LeftUpperArm, SegmentId::LeftHand.index());
        let mut work = Work::<f32>::new(Room::EIGHT);
        work.lets_arms_jump = lets_arms_jump;
        let mut seen = Seen { most: 0.0, poses: Vec::new(), against: 0 };
        let (mut starts, mut was) = (Vec::new(), None::<Vec3>);
        for frame in 0..(rate * 5.0) as usize {
            let seconds = frame as f32 / rate;
            let mut scene = Scene { starts, pace: Some(PACE * 60.0 / rate), ..still.clone() };
            let wall = wall.map(|wall| block(Vec3::new(-wall - 0.5, 1.0, 0.3), Vec3::new(0.5, 1.5, 3.0)));
            scene.obstacles.extend(wall);
            for (n, target) in scene.targets.iter_mut().enumerate() {
                let wave = sin(seconds * 0.7 * 2.0 * PI + n as f32);
                turn(target, arm, Vec3::X, swing * seconds.min(1.0) * wave);
            }
            scene.problem(8, |problem| work.solve(problem)).expect("it's solved");
            starts = (0..2).map(|member| Some(work.start(member))).collect();
            seen.against += usize::from(work.swings[1].against != 0);
            let places = work.figures.iter().flat_map(|figure| figure.at);
            seen.poses.extend(places.map(|at| at.get().to_array().map(f32::to_bits)));
            let added = work.figures[1].at[hand].get() - Body::in_model(&scene.targets[1])[hand].translation;
            if let Some(was) = was.filter(|_| seconds > 1.0) {
                seen.most = seen.most.max(added.distance(was) * rate / 60.0);
            }
            was = Some(added);
        }
        seen
    }

    /// The same two, at the same wall: without this the arm goes round at the pace of any answer, and with it at one to watch.
    #[test]
    fn an_arm_that_would_jump_goes_round_slowly() {
        for (wall, swing, rate) in
            [(0.20, 0.1, 60.0), (0.22, 0.3, 60.0), (0.20, 0.3, 30.0), (0.20, 0.3, 144.0), (0.16, 0.3, 60.0)]
        {
            let [jumps, goes] =
                [true, false].map(|lets| beside_a_wall(Some(wall), swing, rate, lets).most * 1e3);
            eprintln!("{wall} m, {swing} rad, {rate} fps: {jumps:.1} mm a tick without, {goes:.1} with");
            assert!(jumps > 30.0, "{wall} m, {swing} rad, {rate} fps: nothing jumps, {jumps} mm");
            assert!(goes < 20.0, "{wall} m, {swing} rad, {rate} fps: {goes} mm a tick");
        }
    }

    /// An arm that lies against a wall and goes no faster than it may is where it was without this, to the bit.
    #[test]
    fn a_quiet_arm_keeps_every_bit() {
        for (wall, swing, rate) in
            [(0.30, 0.0, 60.0), (0.30, 0.3, 60.0), (0.35, 0.3, 60.0), (0.35, 0.3, 30.0), (0.30, 0.3, 144.0)]
        {
            let [without, with] = [true, false].map(|lets| beside_a_wall(Some(wall), swing, rate, lets));
            assert!(with.against > 60, "{wall} m: against the wall in {} solves", with.against);
            assert!(with.poses == without.poses, "{wall} m, {swing} rad, {rate} fps: somebody moved");
        }
        let [without, with] = [true, false].map(|lets| beside_a_wall(None, 0.3, 60.0, lets));
        assert_eq!(with.against, 0, "there's nothing to lie against");
        assert!(with.poses == without.poses, "somebody moved who was told of nothing");
    }

    /// Lady and porter, two shipped bodies, in an embrace with the wall 18 cm away while their arms swing by 17°. As their
    /// group begins nobody holds anybody yet, and all come apart and out of the wall at once: gives where everybody's segments
    /// were in the 4 s from then, as bits, and in how many solves a free arm lay against the wall.
    fn an_embrace_begins(lets_arms_jump: bool) -> (Vec<[u32; 3]>, usize) {
        let kept =
            kept_bodies::read(include_str!("../../../tools/sapphire_pipeline/tests/contact_bodies.txt"));
        let people: Vec<_> = kept.into_iter().skip(4).map(|(_, body, stands)| (body, stands)).collect();
        let goals: Vec<Goal> = [
            (0, "palm_l", 1, "waist_r"),
            (0, "palm_r", 1, "waist_l"),
            (1, "palm_l", 0, "shoulder_top_r"),
            (1, "palm_r", 0, "shoulder_top_l"),
        ]
        .into_iter()
        .zip(0..)
        .map(|((from, hand, to, place), key)| {
            let ends = [(from, hand), (to, place)].map(|(who, name): (usize, _)| {
                let anchor = people[who].0.anchor(AnchorId::named(name).unwrap()).unwrap();
                let [point, normal, tangent] = [anchor.point, anchor.normal, anchor.tangent].map(Vec3::from);
                Site::On {
                    member: who as u8,
                    segment: anchor.segment,
                    place: Place { point, normal, tangent },
                }
            });
            Goal { slide: 0.05, key, ..goal(ContactKind::Touch, ends) }
        })
        .collect();
        let obstacles = [block(Vec3::new(-0.68, 1.5, 0.3), Vec3::new(0.5, 1.5, 3.0))];

        let mut work = Work::<f32>::new(Room::EIGHT);
        work.lets_arms_jump = lets_arms_jump;
        let (mut poses, mut against, mut starts) = (Vec::new(), 0, [None, None]);
        for frame in 0..240 {
            let seconds = frame as f32 / 60.0;
            let targets = [0, 1].map(|n| {
                let mut clip = people[n].1;
                let wave = |after: f32| 0.3 * seconds.min(1.0) * sin(1.4 * PI * seconds + after + n as f32);
                turn(&mut clip, SegmentId::LeftUpperArm, Vec3::X, wave(0.0));
                turn(&mut clip, SegmentId::RightUpperArm, Vec3::X, wave(2.0));
                moved(&clip, 0.0, 0.32 * n as f32, PI * n as f32)
            });
            let members = [0, 1].map(|n| Member {
                body: &people[n].0,
                target: &targets[n],
                free: Free::ALL,
                solid: true,
                start: starts[n].as_ref(),
                pace: Some(PACE),
            });
            let goals = if frame < 2 { &[] } else { &goals[..] };
            let problem =
                Problem { members: &members, goals, obstacles: &obstacles, keep_out: true, iterations: 8 };
            work.solve(&problem).expect("it's solved");
            starts = [0, 1].map(|member| Some(work.start(member)));
            against += work.swings.iter().filter(|swings| swings.against != 0).count();
            let places = work.figures.iter().flat_map(|figure| figure.at);
            poses.extend(places.map(|at| at.get().to_array().map(f32::to_bits)));
        }
        (poses, against)
    }

    /// An arm that lagged behind there had one 5 mm deep in the other where it's 3 mm.
    #[test]
    fn an_embrace_by_a_wall_keeps_every_bit() {
        let [(without, _), (with, against)] = [true, false].map(an_embrace_begins);
        assert!(with == without, "somebody moved");
        assert_eq!(against, 0, "an arm that no hold asks for counts as free, or one that holds does");
    }

    /// It's for the arm that lies there, on the one it belongs to, and for none that a hold has.
    #[test]
    fn only_a_free_arm_is_held_back() {
        let wall = pairs::OBSTACLES as Name;
        let capsule = |member, id: ProxyId| pairs::name(member, id.index());
        let of =
            |pushed: &[[Name; 2]], scene: &Scene| Swings::of(1, pushed.iter().copied(), &scene.goals).against;
        // They have each other by the right hand, and stand on their feet.
        let mut scene = handshake(0.75, 1.0);
        assert_eq!(of(&[[capsule(1, ProxyId::LeftForearm), wall]], &scene), 0b01);
        assert_eq!(of(&[[capsule(1, ProxyId::LeftHand), wall + 3]], &scene), 0b01);
        assert_eq!(of(&[[capsule(1, ProxyId::RightForearm), wall]], &scene), 0, "it holds");
        assert_eq!(of(&[[capsule(0, ProxyId::LeftForearm), wall]], &scene), 0, "somebody else's");
        assert_eq!(of(&[[capsule(1, ProxyId::Abdomen), wall]], &scene), 0, "not an arm");
        let own = [capsule(1, ProxyId::Abdomen), capsule(1, ProxyId::LeftUpperArm)];
        assert_eq!(of(&[own], &scene), 0, "no obstacle");

        let left = [[capsule(1, ProxyId::LeftForearm), wall]];
        assert_eq!(of(&left, &Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)])), 0, "nobody holds yet");
        let ends = [on(0, 1.0, "palm", Side::Left), on(1, 1.0, "elbow", Side::Left)];
        scene.add(goal(ContactKind::KeepOut, ends));
        assert_eq!(of(&left, &scene), 0b01, "a keep-out holds nobody");
        scene.add(goal(ContactKind::Touch, ends));
        assert_eq!(of(&left, &scene), 0, "the other has them by the elbow");
    }
}
