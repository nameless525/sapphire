//! A made-up stage: people who stand about, a frame at a time, and what the tests ask of them.

#![allow(dead_code, reason = "each test binary uses its own part")]

use std::f32::consts::PI;
use std::sync::Arc;

use sapphire_body::{AnchorId, Body, Frame, ProxyId, SegmentId};
use sapphire_contact::{ContactKind, GroupClock, Source};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_math::Vec3;
use sapphire_math::det::{quat_from_axis_angle, quat_rotate, sin_cos};

use super::{
    Caps, Group, GroupCounts, GroupEvent, GroupSize, Groups, Hold, HoldContact, HoldEvent, HoldKey, HoldNews,
    Kept, NoHold, What, Who, Work,
};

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
    /// Every event so far, and all that was said of holds.
    pub events: Vec<GroupEvent>,
    pub news: Vec<HoldEvent>,
    pub kept: Vec<(Who, Kept)>,
    /// For how many frames the first group has had nothing new to draw.
    pub rests: usize,
    /// What the last frame did.
    pub counts: GroupCounts,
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
            news: Vec::new(),
            kept: Vec::new(),
            rests: 0,
            counts: GroupCounts::default(),
            ticks: 0,
        }
    }

    /// Makes somebody another size, before they join.
    pub fn resize(&mut self, number: usize, scale: f32) {
        let actor = &mut self.actors[number];
        (actor.body, actor.clip) = (Arc::new(people::person(scale)), standing(scale));
        actor.drawn = actor.clip;
    }

    /// Has people take hold of each other for a scene, as `contacts` say. They're named there by their numbers.
    pub fn hold(&mut self, contacts: &[HoldContact]) -> HoldKey {
        self.hold_by(Source::Authored, contacts).expect("a hold that can be had")
    }

    pub fn hold_by(&mut self, by: Source, contacts: &[HoldContact]) -> Result<HoldKey, NoHold> {
        let mut people: Vec<_> = contacts.iter().flat_map(|contact| [contact.from.0, contact.to.0]).collect();
        people.sort_unstable();
        people.dedup();
        let place = |number: usize| people.iter().position(|&one| one == number).expect("they're in it");
        let contacts = contacts.iter().map(|contact| HoldContact {
            from: (place(contact.from.0), contact.from.1),
            to: (place(contact.to.0), contact.to.1),
            ..*contact
        });
        let hold = Hold::new(people.len(), contacts.collect()).expect("a hold");
        let who: Vec<_> = people.iter().map(|&n| (self.actors[n].who, &self.actors[n].body)).collect();
        self.groups.hold(&hold, &who, by)
    }

    /// Has everybody stand in one group, like those do who hold each other now and then: by a hold of all of them that asks
    /// for a hand's touch on itself, which moves nobody, and which whatever else needs that hand takes.
    pub fn gather(&mut self) -> HoldKey {
        let touch = HoldContact {
            kind: ContactKind::Touch,
            slide: 0.3,
            ..grip((0, "hand_back_l"), (0, "fingertips_l"), 0)
        };
        let hold = Hold::new(self.actors.len(), vec![touch]).expect("a hold");
        let everybody: Vec<_> = self.actors.iter().map(|actor| (actor.who, &actor.body)).collect();
        self.groups.hold(&hold, &everybody, Source::Automatic).expect("room for all")
    }

    pub fn let_go(&mut self, hold: HoldKey) {
        assert!(self.groups.let_go(hold), "it's over already");
    }

    /// One frame of `span` subticks.
    pub fn frame(&mut self, span: u64) {
        self.frame_solved(span, 1);
    }

    /// The same, with every group solved so many `times`.
    pub fn frame_solved(&mut self, span: u64, times: usize) {
        self.ticks += span / TICK;
        let Self { groups, work, actors, events, news, kept, counts, .. } = self;
        groups.settle(span, |who, left| kept.push((who, left)));
        for group in groups.groups() {
            pose(group, actors, span);
            (0..times).for_each(|_| group.solve(work));
            read(group, actors);
        }
        let is_at_rest = groups.groups().first().is_some_and(|group| !group.is_drawn_anew());
        self.rests = if is_at_rest { self.rests + 1 } else { 0 };
        *counts = groups.take_counts([work]);
        groups.close();
        events.extend(groups.events());
        news.extend(groups.hold_events());
        // Whoever is in no group is drawn as their clip has them.
        for actor in actors.iter_mut().filter(|actor| groups.seat(actor.who).is_none()) {
            actor.drawn = actor.clip;
        }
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
        ran.unwrap_or_else(|| panic!("never {what}: {:?}, {:?}", self.news, self.events))
    }

    /// The ticks at which `what` was said of a hold.
    pub fn told(&self, hold: HoldKey, what: HoldNews) -> Vec<u64> {
        let is_it = |event: &&HoldEvent| (event.hold, event.what) == (hold, what);
        self.news.iter().filter(is_it).map(|event| event.tick).collect()
    }

    /// All that was said of a hold, in order.
    pub fn said(&self, hold: HoldKey) -> Vec<HoldNews> {
        self.news.iter().filter(|event| event.hold == hold).map(|event| event.what).collect()
    }

    /// Whether the last that was said of a hold is that it has begun.
    pub fn is_held(&self, hold: HoldKey) -> bool {
        let last = self.news.iter().rfind(|event| event.hold == hold);
        last.is_some_and(|event| event.what == HoldNews::Begun)
    }

    pub fn until_held(&mut self, hold: HoldKey) -> usize {
        self.until("held", |stage| stage.is_held(hold))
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

/// The first has the second, each by their number on the stage, over `ticks` in and out.
pub fn grip(a: (usize, &str), b: (usize, &str), ticks: u16) -> HoldContact {
    HoldContact {
        from: (a.0, named(a.1)),
        to: (b.0, named(b.1)),
        kind: ContactKind::Grip,
        facing: false,
        slide: 0.0,
        comes: ticks,
        goes: ticks,
        required: true,
    }
}

/// The first two, right palm to right palm, facing each other.
pub fn handshake() -> HoldContact {
    HoldContact { facing: true, ..grip((0, "palm_r"), (1, "palm_r"), 0) }
}

/// A pose that nobody can read.
pub fn unreadable() -> Pose {
    let mut pose = standing(1.0);
    pose[SegmentId::Chest.index()].rotation.x = f32::NAN;
    pose
}
