//! A made-up stage: people who stand about, a frame at a time, and what the tests ask of them.

#![allow(dead_code, reason = "each test binary uses its own part")]

use std::f32::consts::PI;
use std::sync::Arc;

use sapphire_body::{AnchorId, Body, Frame, ProxyId, SegmentId};
use sapphire_contact::{
    Contact, ContactEnd, ContactFlags, ContactId, ContactKind, ContactLoad, ContactSpec, Endpoint,
    GroupClock, GroupKey, MemberKey, Motion, Request, SupportMode,
};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_math::Vec3;
use sapphire_math::det::{quat_from_axis_angle, quat_rotate, sin_cos};

use super::{Caps, Group, GroupEvent, GroupSize, Groups, Kept, What, Who, Work};

#[path = "../../../sapphire_contact_solver/tests/common/mod.rs"]
pub mod people;
pub use people::{Pose, standing};

pub const TICK: u64 = GroupClock::SUBTICKS as u64;
pub const CAPS: Caps = Caps { groups: 4, size: GroupSize::Six, all_members: 12, responses: 1 };

/// Somebody on the stage.
#[derive(Clone)]
pub struct Actor {
    pub who: Who,
    pub body: Arc<Body>,
    pub root: Frame,
    pub clip: Pose,
    pub stands: [f32; 4],
    /// Whether their clip gives a new pose this frame, and their clock goes on.
    pub plays: bool,
    /// Whether only their clock goes on, and their clip gives nothing.
    pub is_still: bool,
    /// What's drawn of them, against their root.
    pub drawn: Pose,
}

pub struct Stage {
    pub groups: Groups,
    pub work: Work,
    pub body: Arc<Body>,
    pub actors: Vec<Actor>,
    /// Every event so far.
    pub events: Vec<GroupEvent>,
    pub kept: Vec<(Who, Kept)>,
    /// How many ticks have gone by, of frames that everybody was posed in.
    ticks: u64,
}

pub fn who(number: u64) -> Who {
    Who { number, body: 0 }
}

pub fn root(x: f32, z: f32, yaw: f32) -> Frame {
    Frame { translation: Vec3::new(x, 0.0, z), rotation: quat_from_axis_angle(Vec3::Y, yaw) }
}

impl Stage {
    /// People as they stand at `places`: x, z and which way they face. Nobody is in a group.
    pub fn new(places: &[(f32, f32, f32)]) -> Self {
        let clip = standing(1.0);
        let body = Arc::new(people::person(1.0));
        let actor = |(number, &(x, z, yaw))| Actor {
            who: who(number),
            body: body.clone(),
            root: root(x, z, yaw),
            clip,
            stands: [1.0; 4],
            plays: true,
            is_still: false,
            drawn: clip,
        };
        Self {
            groups: Groups::new(7, CAPS),
            work: Work::new(CAPS.size),
            actors: (0..).zip(places).map(actor).collect(),
            body,
            events: Vec::new(),
            kept: Vec::new(),
            ticks: 0,
        }
    }

    /// Makes somebody another size, before they join.
    pub fn resize(&mut self, number: usize, scale: f32) {
        let actor = &mut self.actors[number];
        (actor.body, actor.clip) = (Arc::new(people::person(scale)), standing(scale));
        actor.drawn = actor.clip;
    }

    /// Two who face each other and can shake hands, in a group and posed once. `far` is between them.
    pub fn pair(far: f32) -> (Self, GroupKey, [MemberKey; 2]) {
        let mut stage = Self::new(&[(0.0, 0.0, 0.0), (0.0, far, PI)]);
        let (group, members) = stage.together(&[0, 1]);
        stage.frame(TICK);
        (stage, group, [members[0], members[1]])
    }

    /// A new group of those with these numbers.
    pub fn together(&mut self, numbers: &[u64]) -> (GroupKey, Vec<MemberKey>) {
        let group = self.groups.create_group().expect("room");
        (group, numbers.iter().map(|&number| self.join(group, number)).collect())
    }

    pub fn join(&mut self, group: GroupKey, number: u64) -> MemberKey {
        let body = self.actors.get(number as usize).map_or(&self.body, |actor| &actor.body);
        self.groups.add_member(group, who(number), body).expect("a place")
    }

    pub fn want(&mut self, group: GroupKey, contacts: &[Request]) {
        self.groups
            .want(group, sapphire_contact::Source::Authored, contacts)
            .expect("a list that can be had");
    }

    /// One frame of `span` subticks.
    pub fn frame(&mut self, span: u64) {
        self.frame_solved(span, 1);
    }

    /// The same, with every group solved so many `times`.
    pub fn frame_solved(&mut self, span: u64, times: usize) {
        self.ticks += span / TICK;
        let Self { groups, work, actors, events, kept, .. } = self;
        groups.settle(span, |who, left| kept.push((who, left)));
        for group in groups.groups() {
            pose(group, actors, span);
            (0..times).for_each(|_| group.solve(work));
            read(group, actors);
        }
        groups.close();
        events.extend(groups.events());
    }

    pub fn frames(&mut self, count: usize) {
        (0..count).for_each(|_| self.frame(TICK));
    }

    /// Runs frames of a tick until `done`, and says how many.
    pub fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) -> usize {
        let ran = (0..400).find(|_| {
            let is_done = done(self);
            if !is_done {
                self.frame(TICK);
            }
            is_done
        });
        ran.unwrap_or_else(|| panic!("never {what}: {:?}", self.events))
    }

    /// How many ticks a group has run that has been there from the first frame on.
    pub fn frames_so_far(&self) -> u64 {
        self.ticks
    }

    /// The ticks at which `what` happened.
    pub fn when(&self, what: What) -> Vec<u64> {
        self.events.iter().filter(|event| event.what == what).map(|event| event.tick).collect()
    }

    pub fn happened(&self, what: What) -> bool {
        !self.when(what).is_empty()
    }

    /// Where an anchor of somebody is in the world, as they're drawn.
    pub fn at(&self, number: usize, anchor: &str) -> Place {
        let actor = &self.actors[number];
        let place = actor.body.anchor(named(anchor)).expect("everybody has it");
        let frame = actor.root.then(Body::in_model(&actor.drawn)[place.segment.index()]);
        let [point, normal, tangent] = [place.point, place.normal, place.tangent].map(Vec3::from_array);
        let turned = |v| quat_rotate(frame.rotation, v);
        Place { point: frame.point(point), normal: turned(normal), tangent: turned(tangent) }
    }

    /// How far apart two anchors are drawn, in metres.
    pub fn gap(&self, a: (usize, &str), b: (usize, &str)) -> f32 {
        self.at(a.0, a.1).point.distance(self.at(b.0, b.1).point)
    }

    /// How deep any part of one is in the other as they're drawn, in metres, and below zero how far off. Hands and feet don't
    /// count: they hold and stand.
    pub fn depth(&self, one: usize, other: usize) -> f32 {
        let capsules = |number: usize| {
            let actor = &self.actors[number];
            let segments = Body::in_model(&actor.drawn);
            let end = |id: ProxyId| {
                let proxy = actor.body.proxy(id);
                let frame = actor.root.then(segments[proxy.segment.index()]);
                let [a, b] = [proxy.a, proxy.b].map(|end| frame.point(Vec3::from_array(end)));
                [(a, proxy.radius_a), (b, proxy.radius_b)]
            };
            let counts = |id: &&ProxyId| !id.segment().is_hand() && !is_foot(id.segment());
            ProxyId::ALL.iter().filter(counts).map(|&id| end(id)).collect::<Vec<_>>()
        };
        // Along the middle of each, a sixteenth at a time.
        let along = |[(a, thick), (b, other)]: [(Vec3, f32); 2]| {
            (0..=16).map(|at| at as f32 / 16.0).map(move |at| (a.lerp(b, at), thick + (other - thick) * at))
        };
        let (ours, theirs) = (capsules(one), capsules(other));
        let mut deepest = f32::MIN;
        for (a, thick) in ours.into_iter().flat_map(along) {
            for &[(b, one), (c, other)] in &theirs {
                let line = c - b;
                let at = ((a - b).dot(line) / line.dot(line).max(1e-9)).clamp(0.0, 1.0);
                deepest = deepest.max(thick + one + (other - one) * at - a.distance(b + line * at));
            }
        }
        deepest
    }

    /// How far the right palms of the first two are apart.
    pub fn hands(&self) -> f32 {
        self.gap((0, "palm_r"), (1, "palm_r"))
    }
}

fn is_foot(segment: SegmentId) -> bool {
    matches!(segment, SegmentId::LeftFoot | SegmentId::RightFoot)
}

/// `clip` with the arms round whoever stands in front, the right one high and the left one low, so that two who do so have
/// theirs past each other.
pub fn arms_round(clip: &mut Pose) {
    for (arm, forearm, side, up) in [
        (SegmentId::LeftUpperArm, SegmentId::LeftForearm, 1.0, 1.05),
        (SegmentId::RightUpperArm, SegmentId::RightForearm, -1.0, 1.55),
    ] {
        people::turn(clip, arm, Vec3::X, -up);
        people::turn(clip, arm, Vec3::Y, side * 0.35);
        people::turn(clip, forearm, Vec3::Z, -side);
    }
}

/// `clip` walking on one spot, `strides` of two steps on, and how much each sole stands. A foot swings for two fifths of its
/// stride, with the knee bent, and the arms go against the legs.
pub fn walking(clip: &Pose, strides: f32) -> (Pose, [f32; 4]) {
    use SegmentId as S;
    let sine = |turns: f32| sin_cos(turns * 2.0 * PI).0;
    let mut pose = *clip;
    pose[0].translation += Vec3::new(0.02 * sine(strides), 0.015 * sine(2.0 * strides), 0.0);
    people::turn(&mut pose, S::Pelvis, Vec3::Y, 0.08 * sine(strides));
    people::turn(&mut pose, S::Chest, Vec3::Y, -0.12 * sine(strides));
    let mut stands = [0.0; 4];
    for (side, [thigh, shin, foot, arm]) in [
        [S::LeftThigh, S::LeftShin, S::LeftFoot, S::LeftUpperArm],
        [S::RightThigh, S::RightShin, S::RightFoot, S::RightUpperArm],
    ]
    .into_iter()
    .enumerate()
    {
        const SWING: f32 = 0.4;
        let at = (strides + 0.5 * side as f32).fract();
        let bent = if at < SWING { sine(0.5 * at / SWING) } else { 0.0 };
        let ahead =
            if at < SWING { 0.7 * at / SWING - 0.35 } else { 0.35 - 0.7 * (at - SWING) / (1.0 - SWING) };
        people::turn(&mut pose, thigh, Vec3::X, -ahead - 0.3 * bent);
        people::turn(&mut pose, shin, Vec3::X, 0.9 * bent);
        people::turn(&mut pose, foot, Vec3::X, ahead - 0.4 * bent);
        people::turn(&mut pose, arm, Vec3::X, 0.25 * ahead);
        // It comes down and lifts off over a twelfth of the stride.
        let share = ((at - SWING).min(1.0 - at) * 12.0).clamp(0.0, 1.0);
        stands[2 * side..2 * side + 2].fill(share);
    }
    (pose, stands)
}

/// Gives a group the poses of its members' clips.
pub fn pose(group: &mut Group, actors: &[Actor], span: u64) {
    let members: Vec<_> = group.members().collect();
    for (member, who) in members {
        let actor = &actors[who.number as usize];
        let clip = (actor.plays && !actor.is_still).then_some((&actor.clip, actor.stands));
        group.pose(member, actor.root, clip, if actor.plays { span } else { 0 });
    }
}

/// Reads what's drawn of a group's members.
pub fn read(group: &Group, actors: &mut [Actor]) {
    for (member, who) in group.members() {
        if let Some(drawn) = group.drawn(member) {
            actors[who.number as usize].drawn = *drawn;
        }
    }
}

pub fn named(anchor: &str) -> AnchorId {
    AnchorId::named(anchor).expect("a standard anchor")
}

pub fn id(number: u16) -> ContactId {
    ContactId::new(number).expect("a number")
}

/// The first holds the second, over `ticks` in and out.
pub fn grip(number: u16, a: (MemberKey, &str), b: (MemberKey, &str), ticks: u16) -> Request {
    let end = |(member, anchor)| ContactEnd::Anchor { member, anchor: named(anchor) };
    let spec = ContactSpec {
        id: id(number),
        generation: 0,
        a: end(a),
        b: end(b),
        kind: ContactKind::Grip,
        effector_end: Some(Endpoint::A),
        support_modes: [SupportMode::Free; 2],
        gap: 0.0,
        tolerance: 0.0,
        slide: 0.0,
        weight: ContactLoad::FULL,
        priority: 0,
        flags: ContactFlags::NONE,
        breaks: None,
    };
    let contact = Contact::new(spec).expect("a contact");
    Request { contact, motion: Motion::Ramp { ticks }, let_go_ticks: ticks, make_way_ticks: 0 }
}

/// `request`, changed.
pub fn but(request: Request, change: impl FnOnce(&mut ContactSpec)) -> Request {
    let mut spec = *request.contact.spec();
    change(&mut spec);
    Request { contact: Contact::new(spec).expect("a contact"), ..request }
}

/// Right palm to right palm, facing each other: contact 1.
pub fn handshake(members: [MemberKey; 2]) -> Request {
    let hands = grip(1, (members[0], "palm_r"), (members[1], "palm_r"), 0);
    but(hands, |spec| spec.flags = ContactFlags::ALIGN_NORMAL)
}

pub fn key(group: GroupKey, request: &Request) -> sapphire_contact::ContactKey {
    let spec = request.contact.spec();
    sapphire_contact::ContactKey { group, contact: spec.id, generation: spec.generation }
}

/// A pose that nobody can read.
pub fn unreadable() -> Pose {
    let mut pose = standing(1.0);
    pose[SegmentId::Chest.index()].rotation.x = f32::NAN;
    pose
}
