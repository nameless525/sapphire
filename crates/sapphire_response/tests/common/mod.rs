//! Somebody who plays a clip and takes blows, a frame at a time, as a group would have them.

#![allow(dead_code, reason = "each test binary uses its own part")]

use std::f32::consts::PI;
use std::sync::Arc;

use sapphire_body::{Blow, Body, ProxyId, SegmentId, Segments};
use sapphire_contact::{ContactId, ContactKey, GroupClock, GroupKey, MemberKey};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_math::Vec3;
use sapphire_math::det::{quat_angle_between, sin_cos};
use sapphire_response::{GroundPiece, Response, Tick, Tie};

#[path = "../../../sapphire_contact_solver/tests/common/mod.rs"]
pub mod people;
pub use people::Pose;

pub const TICK: u64 = GroupClock::SUBTICKS as u64;
/// 30, 60 and 144 frames a second.
pub const RATES: [u64; 3] = [2 * TICK, TICK, TICK * 60 / 144];

/// What a light, a medium and a heavy blow of the game give, in metres a second.
pub const WEIGHTS: [f32; 3] = [2.1, 3.35, 5.0];
/// From in front, from behind, and from the left with the turn that goes with it.
pub const WAYS: [(Vec3, f32); 3] = [(Vec3::NEG_Z, 0.0), (Vec3::Z, 0.0), (Vec3::NEG_X, -3.0)];

pub fn blow(weight: usize, way: usize) -> Blow {
    let (along, twist) = WAYS[way];
    Blow { velocity: along * WEIGHTS[weight], spin: Vec3::Y * twist }
}

pub fn feet() -> Segments {
    Segments::NONE.with(SegmentId::LeftFoot).with(SegmentId::RightFoot)
}

/// Stands, and swings `rate` times a second: hips, trunk and head turn and the arms go by turns, as in a lively idle. Both
/// feet stay where they are.
pub fn swinging(scale: f32, rate: f32, seconds: f32) -> Pose {
    let wave = |after: f32| sin_cos(2.0 * PI * rate * seconds + after).0;
    let (phase, other) = (wave(0.0), wave(1.0));
    let mut pose = people::standing(scale);
    let feet = [SegmentId::LeftFoot, SegmentId::RightFoot];
    let stood = Body::in_model(&pose)[feet[0].index()].translation;
    for (id, axis, angle) in [
        (SegmentId::LeftThigh, Vec3::X, 0.06 * phase),
        (SegmentId::RightThigh, Vec3::X, 0.06 * phase),
        (SegmentId::LeftFoot, Vec3::X, -0.06 * phase),
        (SegmentId::RightFoot, Vec3::X, -0.06 * phase),
        (SegmentId::Abdomen, Vec3::Y, 0.1 * other),
        (SegmentId::Chest, Vec3::Y, 0.1 * other),
        (SegmentId::Chest, Vec3::X, 0.1 * phase),
        (SegmentId::Head, Vec3::Y, -0.2 * other),
        (SegmentId::LeftUpperArm, Vec3::X, -0.7 + 0.6 * phase),
        (SegmentId::RightUpperArm, Vec3::X, -0.7 - 0.6 * phase),
        (SegmentId::LeftForearm, Vec3::X, -0.6 + 0.4 * other),
        (SegmentId::RightForearm, Vec3::X, -0.6 - 0.4 * other),
    ] {
        people::turn(&mut pose, id, axis, angle);
    }
    let slip = Body::in_model(&pose)[feet[0].index()].translation - stood;
    pose[0].translation -= slip;
    pose
}

pub const GROUP: GroupKey = GroupKey { run: 1, slot: 0, generation: 1 };

/// Has the first of `sites` lie on the second, wherever `poses` have it there.
pub fn tie(number: u16, sites: [Site; 2], poses: &[Pose]) -> Tie {
    let [hand, held] = sites.map(|site| match site {
        Site::On { member, segment, place } => (usize::from(member), segment, place.point),
        Site::At(_) => panic!("nobody's"),
    });
    let frame =
        |(member, segment, _): (usize, SegmentId, Vec3)| Body::in_model(&poses[member])[segment.index()];
    let on = frame(held).inverse().point(frame(hand).point(hand.2));
    let who = |member: usize| key(member as u8);
    Tie {
        key: ContactKey { group: GROUP, contact: ContactId::new(number).expect("a number"), generation: 0 },
        ends: [(who(held.0), held.1, on), (who(hand.0), hand.1, hand.2)],
        tolerance: 0.02,
        is_firm: true,
    }
}

pub fn key(slot: u8) -> MemberKey {
    MemberKey::new(slot, 1).expect("a slot")
}

/// How far any part of `body` is from one pose to another: by its capsules' middles in metres, and by its turn in degrees.
pub fn apart(body: &Body, one: &Pose, other: &Pose) -> (f32, f32) {
    let [one, other] = [one, other].map(Body::in_model);
    ProxyId::ALL.iter().fold((0.0, 0.0), |(way, turn): (f32, f32), &id| {
        let proxy = body.proxy(id);
        let [a, b] = [&one, &other].map(|pose| pose[proxy.segment.index()]);
        let middle = (Vec3::from_array(proxy.a) + Vec3::from_array(proxy.b)) / 2.0;
        let angle = quat_angle_between(a.rotation, b.rotation).to_degrees();
        (way.max(a.point(middle).distance(b.point(middle))), turn.max(angle))
    })
}

/// Somebody in the group.
pub struct Actor {
    pub key: MemberKey,
    pub body: Arc<Body>,
    /// Their pose in the group's space, by seconds.
    pub clip: Box<dyn Fn(f32) -> Pose>,
    pub led: Segments,
    /// Whether their time stands still.
    pub is_frozen: bool,
    /// Their own time, in subticks.
    time: u64,
    was: Pose,
    pub is: Pose,
    pub drawn: Pose,
    pub blow: Option<Blow>,
}

impl Actor {
    pub fn new(slot: u8, scale: f32, clip: impl Fn(f32) -> Pose + 'static) -> Self {
        let pose = clip(0.0);
        Self {
            key: key(slot),
            body: Arc::new(people::person(scale)),
            clip: Box::new(clip),
            led: feet(),
            is_frozen: false,
            time: 0,
            was: pose,
            is: pose,
            drawn: pose,
            blow: None,
        }
    }

    /// How far the push has any part of them from their pose as they're drawn.
    pub fn off(&self) -> (f32, f32) {
        apart(&self.body, &self.is, &self.drawn)
    }

    pub fn hips_off(&self) -> f32 {
        self.is[0].translation.distance(self.drawn[0].translation)
    }
}

/// A group that solves nothing: everybody is posed by their own clip.
pub struct Stage {
    pub response: Response,
    pub actors: Vec<Actor>,
    pub clock: GroupClock,
    pub origin: Vec3,
    pub ties: Vec<Tie>,
    /// In the world.
    pub ground: Vec<GroundPiece>,
    /// How far the first one's push has them from the pose of the frame as each tick ended ([`apart`]).
    pub offs: Vec<(f32, f32)>,
    /// The same push on somebody who stands: so two runs can be compared whose clips are elsewhere.
    pub ticks: Vec<Pose>,
    /// What the response said of each.
    pub went: Vec<sapphire_response::Went>,
    /// How deep each tick left anybody in what stands around.
    pub in_ground: Vec<f32>,
    stands: Pose,
}

impl Stage {
    pub fn new(actors: Vec<Actor>) -> Self {
        Self {
            response: Response::new(6).expect("a solver"),
            actors,
            clock: GroupClock::start(GROUP),
            origin: Vec3::ZERO,
            ties: Vec::new(),
            ground: Vec::new(),
            offs: Vec::new(),
            ticks: Vec::new(),
            went: Vec::new(),
            in_ground: Vec::new(),
            stands: people::standing(1.0),
        }
    }

    /// Everybody of `scene` as it settles, with whoever has a hand on somebody holding them there.
    pub fn of(scene: &people::Scene) -> Self {
        let mut bench = people::Bench::new();
        bench.solve(scene, 200);
        Self::posed(bench.poses(scene), scene)
    }

    /// Everybody of `scene` in these poses.
    pub fn posed(poses: Vec<Pose>, scene: &people::Scene) -> Self {
        let between = |goal: &&Goal| matches!(goal.ends, [Site::On { .. }, Site::On { .. }]);
        let ties = scene.goals.iter().filter(between).enumerate();
        let ties = ties.map(|(number, goal)| tie(number as u16, goal.ends, &poses)).collect();
        let actors = poses.into_iter().enumerate();
        let actors = actors.map(|(slot, pose)| Actor::new(slot as u8, 1.0, move |_| pose)).collect();
        Self { ties, ..Self::new(actors) }
    }

    /// Somebody of 1.7 m whose clip swings `rate` times a second.
    pub fn alone(rate: f32) -> Self {
        Self::new(vec![Actor::new(0, 1.0, move |seconds| swinging(1.0, rate, seconds))])
    }

    /// A frame of `span` subticks. Whoever has a blow takes it with its first tick.
    pub fn frame(&mut self, span: u64) {
        let Self { response, actors, clock, origin, ties, ground, offs, ticks, went, in_ground, stands } =
            self;
        for actor in &mut *actors {
            actor.time += if actor.is_frozen { 0 } else { span };
            actor.was = actor.is;
            actor.is = (actor.clip)((actor.time as f64 / TICK as f64 / 60.0) as f32);
        }
        let interval = clock.advance(&[span]).expect("a frame");
        for tick in interval.ticks() {
            let mut members = [None; MemberKey::SLOTS];
            for actor in &mut *actors {
                members[actor.key.slot()] = Some(sapphire_response::Member {
                    key: actor.key,
                    body: &actor.body,
                    was: &actor.was,
                    is: &actor.is,
                    led: actor.led,
                    is_frozen: actor.is_frozen,
                    blow: actor.blow.take(),
                });
            }
            let crossing = tick.crossing();
            went.push(response.step(&Tick {
                share: crossing.numerator as f32 / crossing.denominator as f32,
                epoch: tick.epoch(),
                origin: *origin,
                members: &members,
                ties,
                ground,
            }));
            in_ground.push(response.in_ground());
            let first = &actors[0];
            let on = |pose: &Pose| response.pushed(first.key, 1.0, pose).unwrap_or(*pose);
            offs.push(apart(&first.body, &first.is, &on(&first.is)));
            ticks.push(on(stands));
        }
        *clock = interval.end();
        let fraction = interval.display_fraction();
        for actor in actors {
            actor.drawn = response.pushed(actor.key, fraction, &actor.is).unwrap_or(actor.is);
        }
    }

    pub fn frames(&mut self, count: usize) {
        (0..count).for_each(|_| self.frame(TICK));
    }

    /// Strikes the first one and says what came of it, over `ticks` ticks of a frame each: the farthest any part was from its
    /// pose in metres and in degrees, and after how many ticks all were under 5 mm and 1° for good.
    pub fn struck(&mut self, blow: Blow, ticks: usize) -> (f32, f32, usize) {
        let begun = self.ticks.len();
        self.actors[0].blow = Some(blow);
        self.frames(ticks);
        self.seen(begun)
    }

    /// The same of all ticks from number `begun` on.
    pub fn seen(&self, begun: usize) -> (f32, f32, usize) {
        let seen = &self.offs[begun..];
        let widest = seen.iter().fold((0.0, 0.0), |a: (f32, f32), b| (a.0.max(b.0), a.1.max(b.1)));
        let is_off = |&(way, turn): &(f32, f32)| way >= 0.005 || turn >= 1.0;
        (widest.0, widest.1, seen.iter().rposition(is_off).map_or(0, |last| last + 1))
    }

    /// The farthest any part of the first one goes in a tick against their pose, from tick number `begun` on.
    pub fn fastest(&self, begun: usize) -> f32 {
        let way = |two: &[Pose]| apart(&self.actors[0].body, &two[0], &two[1]).0;
        self.ticks[begun.max(1) - 1..].windows(2).map(way).fold(0.0, f32::max)
    }
}
