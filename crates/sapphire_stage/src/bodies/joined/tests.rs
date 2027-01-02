//! Two people made up for the tests shake hands on a stage, and one of them leaves in every way there is.

use std::f32::consts::PI;
use std::sync::Arc;

use sapphire_anim::{
    AnimGraph, CharacterPose, Clip, CombatInput, GraphBinding, GraphInput, GraphPlayer, Joint,
    JointTransform, PackedRotation, RotationTrack, Skeleton, SpringBones, Target,
};
use sapphire_assets::AssetId;
use sapphire_assets::clip::DEFAULT_RATE;
use sapphire_assets::mesh::SkinBind;
use sapphire_assets::ragdoll::{BodyShape, RagdollBody, RagdollJoint, RagdollProfile};
use sapphire_assets::rig::{CharacterRig, Spring, SpringJoint, SpringTip};
use sapphire_body::{AnchorId, Body, Joints, Physique, ProxyId, SegmentId};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_ground::{Ground, GroundProp};
use sapphire_interaction::{GroupCounts, Groups, Torn, What, Who};
use sapphire_math::{Affine3A, Mat4, Quat, Transform, Vec3};
use sapphire_ragdoll::RagdollQuality;
use sapphire_render::MeshHandle;
use sapphire_render::quality::TierId;
use sapphire_world::light_rig::{CharacterLightRig, LightRigId};

use super::{HoldError, Never, NotNow};
use crate::Scene;
use crate::anim_graph::{ClipTable, GraphScript, GraphShow};
use crate::anim_levels::AnimPace;
use crate::bodies::{Drawn, GraphDriver, GraphEvaluation, Listed, RenderPose, SpringTurn};
use crate::extract::{RenderMesh, RenderTransform};
use crate::ik::{IkControls, IkDriver};
use crate::lookdev::FigureJoints;
use crate::ragdolls::{Blow, RagdollBed, RagdollDriver, RagdollSlots};
use crate::scene::Figure;
use crate::scene::joined::{Ending, HANDSHAKE, HoldBook, HoldEvent, HoldKey, HoldNews, Source};

mod met;
#[path = "../../../../sapphire_contact_solver/tests/common/mod.rs"]
mod people;
mod stairs;
mod struck;
mod told;
#[cfg(feature = "dev")]
mod view;
mod wanted;

const DOWN: Name = Name::new("down");
/// The playing of that move by whoever is struck.
const STRUCK: u32 = 2;
const TURNS: AssetId = AssetId::from_bytes([8; 16]);
/// A joint a segment, by its number, and three of hair from the head.
const JOINTS: usize = SegmentId::COUNT + 3;
const HAIR_END: usize = JOINTS - 1;
const APART: f32 = 0.75;
/// The stage's own character's.
const BOUNDS: [[f32; 3]; 2] = [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]];

/// What a clip turns, by how much about which axis, to the one side at a quarter of its second and to the other at
/// three.
type Turns<'a> = &'a [(SegmentId, Vec3, f32)];
/// Somebody who shifts about as they stand.
const SWAYS: Turns<'static> = &[
    (SegmentId::Abdomen, Vec3::Z, 0.05),
    (SegmentId::Chest, Vec3::X, 0.04),
    (SegmentId::RightUpperArm, Vec3::X, 0.12),
    (SegmentId::LeftUpperArm, Vec3::X, -0.12),
];
const WALKS: Turns<'static> = &[
    (SegmentId::LeftThigh, Vec3::X, 0.4),
    (SegmentId::RightThigh, Vec3::X, -0.4),
    (SegmentId::Chest, Vec3::Y, 0.1),
    (SegmentId::RightUpperArm, Vec3::X, 0.25),
    (SegmentId::LeftUpperArm, Vec3::X, -0.25),
];

fn parents() -> Vec<Option<u16>> {
    let mut parents: Vec<_> =
        SegmentId::ALL.iter().map(|id| id.parent().map(|parent| parent.index() as u16)).collect();
    parents.extend([Some(SegmentId::Head.index() as u16), Some(JOINTS as u16 - 3), Some(JOINTS as u16 - 2)]);
    parents
}

/// Where each joint is under its parent.
fn places() -> Vec<Vec3> {
    let mut places: Vec<_> = people::standing(1.0).iter().map(|frame| frame.translation).collect();
    places.extend([Vec3::new(0.0, 0.1, -0.1), Vec3::Y * -0.15, Vec3::Y * -0.15]);
    places
}

/// The made-up person's body, on a skeleton with hair.
fn body() -> Arc<Body> {
    body_with(|_| ())
}

/// The same, after `change`.
fn body_with(change: impl FnOnce(&mut Physique)) -> Arc<Body> {
    let bald = people::person(1.0);
    let mut profile = Physique {
        joint_count: JOINTS as u16,
        segments: SegmentId::ALL.iter().map(|&id| *bald.segment(id)).collect(),
        proxies: ProxyId::ALL.iter().map(|&id| *bald.proxy(id)).collect(),
        anchors: AnchorId::standard().map(|id| *bald.anchor(id).expect("a standard anchor")).collect(),
        measures: *bald.measures(),
        ..Physique::none(bald.rig())
    };
    change(&mut profile);
    let rest: Vec<_> = places().into_iter().map(Transform::from_translation).collect();
    let joints = Joints { parents: &parents(), rest: &rest };
    Arc::new(Body::new(profile, bald.rig(), joints).expect("a sound profile").expect("a body"))
}

fn skeleton() -> Vec<u8> {
    let joints: Vec<_> = parents()
        .into_iter()
        .zip(places())
        .map(|(parent, at)| Joint {
            name: String::new(),
            parent,
            rest: JointTransform { translation: at.to_array(), ..JointTransform::IDENTITY },
        })
        .collect();
    Skeleton::new(&joints).to_cooked().expect("cooked").to_vec()
}

/// The clip of a second that makes the turns `turns` from how the made-up person stands.
fn clip(turns: Turns<'_>) -> Vec<u8> {
    let ticks = [0, 15, 45, 60];
    let mut clip = Clip {
        name: "turns".into(),
        skeleton: Some(AssetId::from_bytes([9; 16])),
        joint_count: JOINTS as u32,
        rate: DEFAULT_RATE,
        ticks: 60,
        ..Clip::default()
    };
    for (segment, frame) in people::standing(1.0).iter().enumerate() {
        let turn = turns.iter().find(|(id, ..)| id.index() == segment);
        let first = clip.rotation_keys.len() as u32;
        clip.rotations.push(RotationTrack { joint: segment as u16, count: ticks.len() as u16, first });
        clip.rotation_ticks.extend(ticks);
        clip.rotation_keys.extend([0.0, 1.0, -1.0, 0.0].map(|way| {
            let more = turn.map_or(Quat::IDENTITY, |&(_, axis, by)| Quat::from_axis_angle(axis, by * way));
            PackedRotation::encode((more * frame.rotation).normalize().to_array())
        }));
    }
    clip.to_cooked().expect("cooked").to_vec()
}

fn driver(table: &ClipTable<'_>) -> GraphDriver {
    let bytes = skeleton();
    let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
    let mut graph = AnimGraph::from_document(
        r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
            clips: [(name: "turns", source: "15af86bb-67b3-4208-bc54-1618aabf450b")],
            locomotion: (start: "ground", states: [
                (name: "ground", plays: Clip(clip: "turns", looping: true)),
            ]),
            combat: (decay: 0, exit: 0, moves: [(move: "down", clip: "turns")]),
        ))"#,
    )
    .expect("a good document");
    graph.resolve(|_| TURNS);
    let program = graph.compile_for(Target::COOKED).expect("it compiles");
    let binding = GraphBinding::from_program(&program, skeleton, None, 0, table).expect("it binds");
    let binds: Vec<_> = (0..JOINTS as u16)
        .map(|joint| SkinBind { joint, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
        .collect();
    let pose = CharacterPose::new(skeleton, &binds, &[], Vec::new());
    let strand = |joint| SpringJoint {
        joint: joint as u16,
        hit_radius: 0.0,
        stiffness: 0.5,
        gravity_power: 0.2,
        gravity_dir: [0.0, -1.0, 0.0],
        drag_force: 0.4,
    };
    let rig = CharacterRig {
        joint_count: JOINTS as u32,
        springs: vec![Spring {
            name: "hair".into(),
            joints: vec![strand(JOINTS - 3), strand(JOINTS - 2), strand(HAIR_END)],
            tip: SpringTip::Joint,
            collider_groups: Vec::new(),
            center: None,
        }],
        ..CharacterRig::default()
    };
    let rig = rig.to_cooked().expect("cooked");
    let springs = SpringBones::new(CharacterRig::read(&rig).expect("a valid rig"), &pose);
    let feet = [SegmentId::LeftFoot.index(), SegmentId::RightFoot.index()];
    let joints = FigureJoints::of_joints(&pose, SegmentId::Head.index(), 0.0, feet);
    GraphDriver::new(GraphPlayer::new(Arc::new(binding), pose, 1), joints)
        .with_springs(springs)
        .with_mesh_body(Some(body()))
}

type Everyone = QueryState<(
    &'static mut GraphDriver,
    &'static mut RenderPose,
    &'static mut Figure,
    &'static mut CharacterLightRig,
)>;

/// Somebody on the stage, and what a pass would say of them.
struct Person {
    entity: Entity,
    root: Mat4,
    /// In metres a tick.
    walks: Vec3,
    ticks: f64,
    /// Whether their clock goes on.
    runs: bool,
    pace: AnimPace,
    cut: bool,
    /// Since which tick they're beaten: a move plays its clip once, and then they lie still while their clock goes on.
    down: Option<f64>,
    /// Since which tick they reel from a blow, for as long as a reaction can take.
    struck: Option<f64>,
    /// Whether they lie as their fall left them, and nothing poses them.
    lies: bool,
    fall: Option<RagdollDriver>,
}

struct Stage {
    scene: Scene,
    body: Arc<Body>,
    clip: Vec<u8>,
    people: Vec<Person>,
    query: Everyone,
    slots: RagdollSlots,
    /// What a frame places before it lists anybody.
    props: Vec<GroundProp>,
    /// The world's time, in ticks, which goes on whoever's stands still.
    ticks: f64,
}

impl Stage {
    /// Pairs who face each other, far from the other pairs. Nobody is in a group.
    fn pairs(turns: Turns<'_>, pairs: usize) -> Self {
        Self::pairs_in(Scene::new(BOUNDS, false), turns, pairs)
    }

    fn pairs_in(mut scene: Scene, turns: Turns<'_>, pairs: usize) -> Self {
        let clip = clip(turns);
        let query = scene.world_mut().query();
        let mut stage = Self {
            scene,
            body: body(),
            clip,
            people: Vec::new(),
            query,
            slots: RagdollSlots::new(2),
            props: Vec::new(),
            ticks: 60.0,
        };
        for pair in 0..pairs {
            for (z, yaw, ahead) in [(0.0, 0.0, 0.0), (APART, PI, 23.0)] {
                let root = Mat4::from_rotation_translation(
                    Quat::from_rotation_y(yaw),
                    Vec3::new(pair as f32 * 9.0, 0.0, z),
                );
                stage.spawn(root, 60.0 + ahead);
            }
        }
        stage
    }

    fn spawn(&mut self, root: Mat4, ticks: f64) {
        let driver = driver(&ClipTable::new(0, [(TURNS, Clip::read(&self.clip).ok())].into_iter()));
        let (pose, figure) = (driver.render_pose(), driver.render_figure());
        let rig = CharacterLightRig { rig: LightRigId(0), head: figure.head };
        let entity = self.scene.world_mut().spawn((driver, pose, figure, rig)).id();
        let (walks, runs, pace, cut) = (Vec3::ZERO, true, AnimPace::FULL, false);
        let (down, struck, lies, fall) = (None, None, false, None);
        self.people.push(Person { entity, root, walks, ticks, runs, pace, cut, down, struck, lies, fall });
    }

    /// Two who shake hands, and have for a second.
    fn shaking(turns: Turns<'_>) -> Self {
        Self::shaking_by(turns).0
    }

    fn shaking_by(turns: Turns<'_>) -> (Self, HoldKey) {
        let mut stage = Self::pairs(turns, 1);
        stage.frames(3, 1.0);
        let hold = stage.shake(0, 1);
        stage.frames(60, 1.0);
        assert!(stage.hands(0, 1) < 0.005, "{} m apart", stage.hands(0, 1));
        (stage, hold)
    }

    /// Has two shake hands.
    fn shake(&mut self, a: usize, b: usize) -> HoldKey {
        self.try_to_shake(a, b).expect("they may")
    }

    fn try_to_shake(&mut self, a: usize, b: usize) -> Result<HoldKey, HoldError> {
        let who = [a, b].map(|who| self.people[who].entity);
        self.scene.hold(HANDSHAKE, &who, Source::Authored)
    }

    fn groups(&mut self) -> &mut Groups {
        self.scene.joins().expect("somebody has held somebody").groups_mut()
    }

    fn who(&self, who: usize) -> Option<Who> {
        self.scene.world().get::<GraphDriver>(self.people[who].entity)?.who()
    }

    fn tear(&mut self, who: usize, why: Torn) {
        let who = self.who(who).expect("in a group");
        self.groups().tear(who, why);
    }

    /// One frame, `span` ticks after the last.
    fn frame(&mut self, span: f64) {
        self.ticks += span;
        let Self { scene, clip, people, query, props, ticks, .. } = self;
        let table = ClipTable::new(0, [(TURNS, Clip::read(clip).ok())].into_iter());
        for person in &mut *people {
            if person.runs {
                person.ticks += span;
                person.root.w_axis += (person.walks * span as f32).extend(0.0);
            }
        }
        scene.pose_frame(
            people,
            |_, _, placing| {
                props.iter().for_each(|prop| placing.put(prop).expect("there's room"));
                true
            },
            |_, people, list| {
                list.set_world_ticks(*ticks);
                for person in people {
                    let mut listed = Listed::standing(person.entity, person.root);
                    (listed.pace, listed.ticks) = (person.pace, Some(person.ticks));
                    (listed.cut, listed.lies) = (person.cut, person.lies);
                    listed.falls = person.fall.as_ref().is_some_and(|fall| fall.is_active() || fall.waits());
                    list.add(listed);
                }
            },
            |scene, people, everyone| {
                for person in people {
                    let listed = *everyone.of(person.entity).expect("listed");
                    let since = person.down.map(|began| person.ticks - began);
                    let beaten = since.filter(|&since| since < 20.0).map(|position| (1, position));
                    let reels = person.struck.map(|began| (STRUCK, person.ticks - began));
                    let blow = beaten.or(reels.filter(|&(_, since)| (0.0..40.0).contains(&since)));
                    if !listed.pace.updates() || person.lies {
                        continue;
                    }
                    let input = GraphInput {
                        ticks: person.ticks,
                        combat: blow.map(|(serial, position)| CombatInput { name: DOWN, serial, position }),
                        defeated: since.is_some(),
                        cut: std::mem::take(&mut person.cut),
                        ..GraphInput::default()
                    };
                    let (driver, render, figure, rig) =
                        query.get_mut(scene.world_mut(), person.entity).expect("spawned");
                    let springs = SpringTurn { run: true, floor: false, wind: Vec3::ZERO };
                    let mut job =
                        GraphEvaluation::new(driver, Drawn::new(render, figure, rig), input, &listed)
                            .with_springs(springs)
                            .with_ragdoll(person.fall.as_mut(), RagdollQuality::MOBILE_LOW);
                    job.run(&table, everyone.ground());
                    let outcome = job.outcome();
                    everyone.note(person.entity, outcome);
                }
            },
            |_, _, _| {},
        );
    }

    fn frames(&mut self, count: usize, span: f64) {
        (0..count).for_each(|_| self.frame(span));
    }

    fn joint(&self, who: usize, joint: usize) -> Mat4 {
        let frame = self.scene.finished().expect("a frame");
        frame.joint(self.scene.world(), self.people[who].entity, joint).expect("posed")
    }

    /// Where their right palm is drawn, in the world.
    fn palm(&self, who: usize) -> Vec3 {
        let palm = self.body.anchor(AnchorId::named("palm_r").expect("its name")).expect("everybody's");
        let hand = self.people[who].root * self.joint(who, palm.segment.index());
        hand.transform_point3(Vec3::from_array(palm.point))
    }

    fn hands(&self, a: usize, b: usize) -> f32 {
        self.palm(a).distance(self.palm(b))
    }

    fn drawn(&self, who: usize) -> Vec<[u32; 12]> {
        let pose = self.scene.world().get::<RenderPose>(self.people[who].entity).expect("drawn");
        pose.palette().iter().map(|joint: &Affine3A| joint.to_cols_array().map(f32::to_bits)).collect()
    }

    /// Whether each of `frames` draws everybody otherwise than the last.
    fn moves(&mut self, frames: usize) -> bool {
        (0..frames).all(|_| {
            let before: Vec<_> = (0..self.people.len()).map(|who| self.drawn(who)).collect();
            self.frame(1.0);
            before.iter().enumerate().all(|(who, before)| self.drawn(who) != *before)
        })
    }

    fn is_in(&mut self, who: usize) -> bool {
        self.who(who).is_some_and(|who| self.groups().seat(who).is_some())
    }

    /// How somebody left in the last frame, if anybody did.
    fn left(&mut self) -> Option<Option<Torn>> {
        self.groups().events().iter().find_map(|event| match event.what {
            What::Left(.., torn) => Some(torn),
            _ => None,
        })
    }

    /// Runs frames of a tick and gives the farthest that the hand of any of `watched` went in one, beyond how they
    /// walk.
    fn farthest(&mut self, watched: &[usize], frames: usize) -> f32 {
        let mut most = 0.0_f32;
        for _ in 0..frames {
            let before: Vec<_> = watched.iter().map(|&who| self.palm(who) + self.people[who].walks).collect();
            self.frame(1.0);
            for (&who, before) in watched.iter().zip(before) {
                most = most.max(self.palm(who).distance(before));
            }
        }
        most
    }
}

/// Stands two people in `scene` and has them take hands.
#[cfg(feature = "dev")]
pub(crate) fn two_hold_hands(scene: &mut Scene) -> HoldKey {
    let theirs = std::mem::replace(scene, Scene::new(BOUNDS, false));
    let mut stage = Stage::pairs_in(theirs, SWAYS, 1);
    stage.frame(1.0);
    let hold = stage.shake(0, 1);
    *scene = stage.scene;
    hold
}

/// A point that moves farther in a tick, beyond the clip's own motion, is seen to jump.
const JUMP: f32 = 0.055;

/// Whoever is in no group is drawn to the bit as if there were none, and a frame of theirs takes nothing from the heap.
/// Nothing is made for groups until somebody holds somebody.
#[test]
fn without_a_group_jobs_allocations_and_bytes_are_the_same() {
    let [mut without, mut beside] = [(); 2].map(|()| Stage::pairs(SWAYS, 2));
    without.frames(3, 1.0);
    beside.frames(3, 1.0);
    beside.shake(2, 3);
    let mut allocations = [0; 2];
    for frame in 0..90 {
        for (stage, made) in [&mut without, &mut beside].into_iter().zip(&mut allocations) {
            let ((), heap) = sapphire_core::alloc::count_in_scope(|| stage.frame(0.7));
            // The first with a group makes what the group is solved in.
            *made += if frame == 0 { 0 } else { heap.allocations };
        }
        for who in [0, 1] {
            assert_eq!(without.drawn(who), beside.drawn(who), "frame {frame}");
        }
        assert_eq!(without.who(0), None);
        assert_eq!(without.scene.hold_counts(), GroupCounts::default());
        let counts = beside.scene.hold_counts();
        assert_eq!((counts.groups, counts.members, counts.holds), (1, 2, 1));
    }
    assert!(beside.hands(2, 3) < 0.005 && without.hands(2, 3) > 0.1);
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(allocations, [0; 2]);
    }
    assert!(without.scene.joins().is_none());
}

/// The hands are taken and stay within 5 mm at any frame rate, while both sway and while they walk side on.
#[test]
fn a_handshake_holds_at_30_60_and_144() {
    for turns in [SWAYS, WALKS] {
        for rate in [30.0, 60.0, 144.0] {
            let mut stage = Stage::pairs(turns, 1);
            if turns == WALKS {
                stage.people.iter_mut().for_each(|person| person.walks = Vec3::X / 60.0);
            }
            stage.frames(3, 1.0);
            stage.shake(0, 1);
            let span = 60.0 / rate;
            let (mut most, mut apart) = (0.0_f32, 0.0_f32);
            for frame in 0..(3.0 * rate) as usize {
                stage.frame(span);
                if frame as f64 * span > 40.0 {
                    most = most.max(stage.hands(0, 1));
                }
                apart = apart.max(stage.hands(0, 1));
            }
            assert!(most < 0.005, "at {rate}: {most} m");
            assert!(apart > 0.1, "they never had to reach");
        }
    }
}

/// Groups share nothing but the memory that they're solved in, one after the other. So what's drawn is the same to the bit
/// whichever order that is, with whom, in how many jobs, and also alone.
#[test]
fn groups_that_take_turns_draw_the_same() {
    let play = |works: usize, jobs: bool, pairs: &[usize]| {
        let mut stage = Stage::pairs(SWAYS, 4);
        stage.scene.set_anim_jobs(jobs);
        stage.frame(1.0);
        pairs.iter().for_each(|pair| _ = stage.shake(2 * pair, 2 * pair + 1));
        stage.scene.joins().expect("somebody has held somebody").caps.works = works;
        let drawn: Vec<_> = (0..60)
            .map(|_| {
                stage.frame(1.0);
                (0..8).map(|who| stage.drawn(who)).collect::<Vec<_>>()
            })
            .collect();
        assert!(pairs.iter().all(|pair| stage.hands(2 * pair, 2 * pair + 1) < 0.005));
        let made = stage.scene.joins().expect("still there").works.len();
        assert_eq!(made, works.min(pairs.len()), "{pairs:?}");
        drawn
    };
    let all = play(1, false, &[0, 1, 2, 3]);
    for (works, pairs) in [(1, [3, 1, 0, 2]), (2, [0, 1, 2, 3]), (2, [3, 1, 0, 2]), (4, [0, 1, 2, 3])] {
        for jobs in [false, true] {
            assert!(play(works, jobs, &pairs) == all, "{works} at once, {pairs:?}, jobs {jobs}");
        }
    }
    let alone = |drawn: &[Vec<Vec<[u32; 12]>>], pair: usize| {
        drawn.iter().map(|all| all[2 * pair..2 * pair + 2].to_vec()).collect::<Vec<_>>()
    };
    for works in [1, 2] {
        let three = play(works, true, &[0, 2, 3]);
        assert!([0, 2, 3].iter().all(|&pair| alone(&three, pair) == alone(&all, pair)), "{works} at once");
        assert!(alone(&play(works, true, &[2]), 2) == alone(&all, 2), "{works} at once, one alone");
    }
}

/// As the plan's memory has it: every group of a tier takes its turn in the same.
#[test]
fn a_tier_has_memory_for_one_solve() {
    assert!(TierId::ALL.iter().all(|&tier| super::caps(tier).works == 1));
}

fn fall() -> RagdollDriver {
    let bytes = skeleton();
    let pose = CharacterPose::new(Skeleton::read(&bytes).expect("a valid skeleton"), &[], &[], Vec::new());
    let shape = BodyShape::Box { half_extents: Vec3::splat(0.1) };
    let hips = RagdollBody { joint: 0, shape, offset: Vec3::ZERO, turn: Quat::IDENTITY };
    RagdollDriver::new(
        &RagdollProfile { bodies: vec![hips], joints: Vec::new() },
        Body::clone(&body()).into(),
        &pose,
    )
    .expect("a valid ragdoll")
}

/// A fall begins with the arm where it was drawn, holding on, and not where the clip has it. The other lets go.
#[test]
fn a_member_who_falls_starts_from_the_drawn_pose() {
    let mut stage = Stage::shaking(SWAYS);
    let hand = SegmentId::RightHand.index();
    let clip_only = {
        let mut alone = Stage::pairs(SWAYS, 1);
        alone.frames(64, 1.0);
        alone.joint(0, hand).w_axis
    };
    let mut ragdoll = fall();
    ragdoll.ask(Blow::default());
    assert!(ragdoll.take_slot(&mut stage.slots));
    stage.people[0].fall = Some(ragdoll);
    let drawn = stage.joint(0, hand).w_axis;
    stage.frame(1.0);
    assert!(stage.people[0].fall.as_ref().is_some_and(RagdollDriver::is_active), "it has begun");
    assert_eq!(stage.left(), Some(Some(Torn::Fell)));
    let begins = stage.joint(0, hand).w_axis;
    assert!(begins.distance(drawn) < 0.02, "{} m from where it was", begins.distance(drawn));
    assert!(clip_only.distance(drawn) > 0.1, "the clip has it there anyway");
    assert!(!stage.is_in(0) && stage.is_in(1));
    let jump = stage.farthest(&[1], 40);
    assert!(jump < JUMP, "{jump} m in a tick");
}

/// Somebody whose own clock stands still is moved by whoever holds them, and drawn so. With everybody's clock still
/// nothing is touched.
#[test]
fn a_paused_members_arm_goes_along_and_a_paused_game_moves_nothing() {
    let mut stage = Stage::shaking(SWAYS);
    stage.people[1].runs = false;
    let mut went = 0.0_f32;
    // Once to either side.
    for _ in 0..60 {
        let before = stage.palm(1);
        stage.frame(1.0);
        went += stage.palm(1).distance(before);
        assert!(stage.hands(0, 1) < 0.005, "{} m", stage.hands(0, 1));
        let entity = stage.people[1].entity;
        let did = stage.scene.finished().expect("a frame").outcome(entity);
        assert_eq!((did.evaluated, did.moved), (false, true));
    }
    assert!(went > 0.02, "the other never moved it: {went} m");
    stage.people[0].runs = false;
    stage.frame(1.0);
    let still = [stage.drawn(0), stage.drawn(1)];
    for _ in 0..5 {
        stage.scene.world_mut().clear_trackers();
        stage.frame(1.0);
        assert_eq!([stage.drawn(0), stage.drawn(1)], still);
        for person in 0..2 {
            let entity = stage.people[person].entity;
            assert!(!stage.scene.world().entity(entity).get_ref::<RenderPose>().expect("drawn").is_changed());
        }
    }
}

/// The hair of whoever lies still and is only moved along hangs as it did, while their clock goes on. It isn't taken
/// for what the clip gives, or it would sink further with each frame.
#[test]
fn the_hair_of_whoever_is_moved_along_hangs_as_it_did() {
    let mut stage = Stage::shaking(SWAYS);
    stage.people[1].down = Some(stage.people[1].ticks);
    stage.frames(80, 1.0);
    let turned = |stage: &Stage| {
        let (head, end) = (stage.joint(1, SegmentId::Head.index()), stage.joint(1, HAIR_END));
        (head.inverse() * end).w_axis.truncate()
    };
    let before = turned(&stage);
    let mut sways = 0.0_f32;
    // Twice to either side and back, by the other's idle.
    for frame in 0..=120 {
        stage.frame(1.0);
        let did = stage.scene.finished().expect("a frame").outcome(stage.people[1].entity);
        assert_eq!((did.evaluated, did.moved), (false, true));
        let off = turned(&stage).distance(before);
        sways = sways.max(off);
        assert!(frame % 60 != 0 || off < 0.001, "{off} m lower after {frame} ticks");
    }
    assert!(sways > 0.002, "nothing moved it");
}

/// The one who reaches or the one who is held is drawn at 0.8, as some fighters are: their hands meet where they're drawn,
/// and the feet stay.
#[test]
fn whoever_is_drawn_smaller_holds_and_is_held_as_well() {
    for small in [0, 1] {
        let mut stage = Stage::pairs(SWAYS, 1);
        stage.people[small].root *= Mat4::from_scale(Vec3::splat(0.8));
        stage.people[1].root.w_axis.x = 0.1;
        stage.people[1].root *= Mat4::from_rotation_y(0.2);
        stage.frames(3, 1.0);
        let foot = |stage: &Stage| {
            let foot = stage.people[small].root * stage.joint(small, SegmentId::LeftFoot.index());
            foot.w_axis.truncate()
        };
        let stood = foot(&stage);
        assert!(stage.hands(0, 1) > 0.1, "they never had to reach");
        stage.shake(0, 1);
        stage.frames(40, 1.0);
        for _ in 0..60 {
            stage.frame(1.0);
            let apart = stage.hands(0, 1);
            assert!(apart < 0.005, "{apart} m between the hands drawn, person {small} the smaller");
            let slid = foot(&stage).distance(stood);
            assert!(slid < 0.005, "slid by {slid} m, person {small} the smaller");
        }
        // Out and in again, they have the same body, and what's left of the last hold, so nobody jumps: not them, and not
        // whoever still lets go of them. The group drops their ghost as they come back.
        stage.tear(small, Torn::Forced);
        let jump = stage.farthest(&[0, 1], 3);
        assert!(!stage.is_in(small));
        stage.shake(0, 1);
        let jump = jump.max(stage.farthest(&[0, 1], 20));
        assert!(jump < JUMP, "{jump} m in a tick");
    }
}

/// Nobody grows in the middle of a hold: whoever is drawn at another size than when they came is out, and may come again
/// as they are.
#[test]
fn whoever_grows_is_out() {
    for root in [Mat4::from_scale(Vec3::splat(1.1)), Mat4::from_scale(Vec3::new(1.0, 1.1, 1.0))] {
        let mut stage = Stage::shaking(SWAYS);
        stage.people[0].root *= root;
        stage.frame(1.0);
        assert_eq!(stage.left(), Some(Some(Torn::Forced)));
        assert!(!stage.is_in(0) && stage.is_in(1));
        stage.frames(40, 1.0);
        let came = stage.try_to_shake(0, 1);
        if root.x_axis.x == root.y_axis.y {
            assert!(came.is_ok(), "{came:?}");
        } else {
            assert_eq!(came, Err(NotNow::NoSize.into()));
        }
    }
}

/// Whoever is another size at once comes back so while the hand on them still lets go, alone or with the other, and
/// nobody jumps by it.
#[test]
fn whoever_comes_back_at_another_size_makes_nobody_jump() {
    for both_leave in [false, true] {
        let mut stage = Stage::shaking(SWAYS);
        stage.people[0].root *= Mat4::from_scale(Vec3::splat(1.1));
        let mut most = stage.farthest(&[1], 1);
        assert_eq!(stage.left(), Some(Some(Torn::Forced)));
        most = most.max(stage.farthest(&[0, 1], 2));
        if both_leave {
            stage.tear(1, Torn::Forced);
        }
        stage.shake(0, 1);
        most = most.max(stage.farthest(&[0, 1], 30));
        assert!(most < JUMP, "{most} m in a tick, and both had left: {both_leave}");
    }
}

/// Whoever is pulled leans over on the feet they stand on, and doesn't slide.
#[test]
fn a_pulled_members_feet_stay() {
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.people[1].root.w_axis.z = 1.35;
    stage.frames(3, 1.0);
    let feet = [SegmentId::LeftFoot, SegmentId::RightFoot].map(SegmentId::index);
    let places = |stage: &Stage| [0, 1].map(|who| feet.map(|foot| stage.joint(who, foot).w_axis.truncate()));
    let hips = |stage: &Stage| stage.joint(0, SegmentId::Pelvis.index()).w_axis.truncate();
    let (before, hips_before) = (places(&stage), hips(&stage));
    stage.shake(0, 1);
    let mut slid = 0.0_f32;
    for _ in 0..50 {
        stage.frame(1.0);
        for (now, then) in places(&stage).iter().flatten().zip(before.iter().flatten()) {
            slid = slid.max(now.distance(*then));
        }
    }
    assert!(hips(&stage).distance(hips_before) > 0.02, "nobody pulled");
    assert!(stage.hands(0, 1) < 0.005 && slid < 0.005, "slid by {slid} m");
}

/// How somebody leaves in the middle of a hold.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Leaves {
    /// The game ends their hold.
    LetsGo,
    /// Something else moves them now.
    Forced,
    /// They stand somewhere else at once.
    Jumps,
    /// Their own clock goes back, and only their graph knows that it jumped.
    Rewinds,
    Dies,
    /// A new version of their mesh, or another's: they have another driver.
    SwapsBody,
    /// Everything starts over, as on a trip to another zone.
    StartsOver,
}

/// Whoever leaves goes back to their own clip, and nobody's hand jumps by it: not theirs, and not that of whoever is
/// left, also if somebody is somewhere else at once. It's all over within a second.
#[test]
fn each_way_out_of_a_hold() {
    use Leaves::*;
    for way in [LetsGo, Forced, Jumps, Rewinds, Dies, SwapsBody, StartsOver] {
        let (mut stage, hold) = Stage::shaking_by(SWAYS);
        let entity = stage.people[0].entity;
        // Who is still drawn from where they were.
        let mut watched = vec![0, 1];
        let torn = match way {
            LetsGo => {
                assert!(stage.scene.let_go(hold));
                None
            }
            Forced => {
                stage.tear(0, Torn::Forced);
                Some(Torn::Forced)
            }
            Jumps => {
                stage.people[0].cut = true;
                stage.people[0].root.w_axis += Vec3::new(6.0, 0.0, 3.0).extend(0.0);
                watched = vec![1];
                Some(Torn::Moved)
            }
            Rewinds => {
                stage.people[0].ticks -= 60.0;
                watched = vec![1];
                Some(Torn::Moved)
            }
            Dies => {
                stage.scene.world_mut().despawn(entity);
                stage.people.remove(0);
                watched = vec![0];
                Some(Torn::Gone)
            }
            SwapsBody => {
                let mut entity = stage.scene.world_mut().entity_mut(entity);
                let copy = entity.get::<GraphDriver>().expect("spawned").clone();
                entity.insert(copy);
                watched = vec![1];
                Some(Torn::Gone)
            }
            StartsOver => {
                stage.scene.start_run_over();
                assert!(stage.groups().groups().is_empty());
                watched = Vec::new();
                None
            }
        };
        let mut left = None;
        let mut said = Vec::new();
        let mut most = 0.0_f32;
        for _ in 0..60 {
            most = most.max(stage.farthest(&watched, 1));
            left = left.or(stage.left());
            said.extend_from_slice(stage.scene.hold_events());
        }
        let said: Vec<_> = said.into_iter().map(|HoldEvent { hold, what, .. }| (hold, what)).collect();
        let ending = if way == LetsGo { Ending::LetGo } else { Ending::Left };
        let ended = (way != StartsOver).then_some((hold, HoldNews::Ended(ending)));
        assert_eq!(said, Vec::from_iter(ended), "{way:?}");
        assert!(!stage.scene.let_go(hold), "{way:?}: it's over already");
        assert!(most < JUMP, "{way:?}: {most} m in a tick");
        assert_eq!(left, (way != StartsOver).then_some(torn), "{way:?}");
        // The one who is left may be in the group by themselves. Whoever went is in none, and drawn by their clip
        // alone.
        if way != Dies {
            assert!(!stage.is_in(0), "{way:?}");
            // The same frames without a group, as a graph begins its clip with its first.
            let mut alone = Stage::pairs(SWAYS, 1);
            alone.frames(63, 1.0);
            alone.people[0].cut = way == Jumps;
            alone.people[0].ticks -= if way == Rewinds { 60.0 } else { 0.0 };
            alone.frames(60, 1.0);
            let hand = SegmentId::RightHand.index();
            let [own, there] = [&alone, &stage].map(|stage| stage.joint(0, hand).w_axis);
            assert!(own.distance(there) < 1e-4, "{way:?}: {} m from the clip", own.distance(there));
        }
    }
}

/// Somebody far off is stood elsewhere while the group rests between two poses. The hand that held theirs doesn't go
/// after them: it goes home from where it was, as fast as anybody's.
#[test]
fn nobody_reaches_after_whoever_is_stood_elsewhere() {
    let mut stage = Stage::shaking(SWAYS);
    let mut alone = Stage::pairs(SWAYS, 1);
    alone.frames(63, 1.0);
    let off = |stage: &Stage, alone: &Stage| stage.palm(1).distance(alone.palm(1));
    let mut last = off(&stage, &alone);
    assert!(last > 0.1, "it never had to reach");
    stage.people.iter_mut().for_each(|person| person.pace = AnimPace::Hold { off_screen: false });
    stage.frame(1.0);
    alone.frame(1.0);
    stage.people[0].root.w_axis += Vec3::new(6.0, 0.0, 3.0).extend(0.0);
    stage.people[0].cut = true;
    for frame in 0..24 {
        // Posed every fourth, as those far off are.
        let is_posed = frame % 4 == 3;
        let pace = if is_posed { AnimPace::FULL } else { AnimPace::Hold { off_screen: false } };
        (stage.people[1].pace, alone.people[1].pace) = (pace, pace);
        alone.frame(1.0);
        let most = stage.farthest(&[1], 1);
        assert!(most < if is_posed { 4.0 * JUMP } else { JUMP }, "{most} m in frame {frame}");
        assert_eq!(stage.left(), (frame == 0).then_some(Some(Torn::Moved)));
        let now = off(&stage, &alone);
        assert!(now < last + 0.005, "{now} m from its clip in frame {frame}, and {last} before");
        last = now;
    }
    assert!(last < 1e-4, "{last} m from its clip");
}

/// Everybody in a group is posed when its leader is, and rests when it does: whoever is nearest among those who show.
#[test]
fn a_group_is_paced_as_one() {
    let full = AnimPace::FULL;
    let [waits, away] = [false, true].map(|off_screen| AnimPace::Hold { off_screen });
    let mut stage = Stage::shaking(SWAYS);
    // Neither band is told here, so both are in the nearest, where whoever waits can't be posed at all.
    for (paces, wanted) in [
        ([full, full], full),
        ([full, away], full),
        ([away, full], full),
        ([waits, full], full),
        ([waits, away], waits),
        ([away, away], away),
    ] {
        (stage.people[0].pace, stage.people[1].pace) = (paces[0], paces[1]);
        stage.frame(1.0);
        for person in &stage.people {
            let frame = stage.scene.finished().expect("a frame");
            assert_eq!(frame.paced(person.entity), wanted.updates(), "{paces:?}");
        }
    }
    let rank = |pace, lies, band| {
        super::rank(&Listed { pace, lies, ..Listed::standing(Entity::PLACEHOLDER, Mat4::IDENTITY) }, band)
    };
    assert!(rank(waits, false, 1) < rank(full, false, 2), "the nearer band's turns");
    assert!(rank(waits, false, 0) > rank(full, false, 1), "it can't be posed");
    assert!(rank(waits, true, 1) > rank(waits, false, 2), "nor can whoever lies there");
}

/// Whoever holds somebody that lies still goes on moving, and their hands stay together.
#[test]
fn whoever_lies_still_leads_nobody() {
    use crate::anim_levels::{AnimLevels, LevelClock, LevelView};
    let mut stage = Stage::shaking(SWAYS);
    let camera = sapphire_render::CameraData::look_at(Vec3::ZERO, Vec3::Z, Vec3::Y, 1.0, 1.0, 0.1);
    let view = LevelView::new(&camera, Vec3::NEG_Y, AnimLevels::DESKTOP_HIGH, true);
    let clock = LevelClock { tick: 0, place: 0, cut: true };
    for who in [0, 1] {
        let entity = stage.people[who].entity;
        let mut driver = stage.scene.world_mut().get_mut::<GraphDriver>(entity).expect("spawned");
        let figure = driver.render_figure();
        let there = Mat4::from_translation(Vec3::Z * 30.0);
        assert!(view.pace(driver.level_mut(), there, &figure, clock).updates());
        assert_eq!(driver.level_mut().band(), 1);
    }
    stage.people[0].lies = true;
    stage.people[0].pace = AnimPace::Hold { off_screen: false };
    for _ in 0..60 {
        assert!(stage.moves(1), "somebody stands still");
        assert!(stage.hands(0, 1) < 0.005, "{} m", stage.hands(0, 1));
    }
}

/// A group's time goes on while nobody looks, so whoever lets go has left by the time somebody does.
#[test]
fn whoever_is_out_of_sight_still_leaves() {
    let (mut stage, hold) = Stage::shaking_by(SWAYS);
    stage.scene.let_go(hold);
    stage.people.iter_mut().for_each(|person| person.pace = AnimPace::Hold { off_screen: true });
    let gone = (0..40).find(|_| {
        stage.frame(1.0);
        !stage.is_in(0)
    });
    assert!(gone.is_some(), "still there after 40 ticks");
}

/// Somebody far off leaves between two poses. What they keep of the hold begins to fade when they left, not when they
/// were last posed.
#[test]
fn whoever_leaves_unposed_still_has_a_whole_way_home() {
    let mut stage = Stage::shaking(SWAYS);
    let mut alone = Stage::pairs(SWAYS, 1);
    alone.frames(63, 1.0);
    let off = |stage: &Stage, alone: &Stage| stage.palm(0).distance(alone.palm(0));
    let held = off(&stage, &alone);
    for pace in [AnimPace::Hold { off_screen: false }, AnimPace::FULL] {
        let frames = if pace.updates() { 1 } else { 12 };
        for stage in [&mut stage, &mut alone] {
            stage.people.iter_mut().for_each(|person| person.pace = pace);
        }
        if pace.updates() {
            stage.tear(0, Torn::Forced);
        }
        stage.frames(frames, 1.0);
        alone.frames(frames, 1.0);
    }
    let now = off(&stage, &alone);
    assert!(held > 0.1 && now > held - JUMP, "{held} m from their clip, and {now} a tick later");
}

/// Somebody who has left and is stood elsewhere before what they kept has faded is drawn by their clip there at once.
#[test]
fn nothing_is_kept_of_a_hold_elsewhere() {
    let mut stage = Stage::shaking(SWAYS);
    stage.tear(0, Torn::Forced);
    let mut alone = Stage::pairs(SWAYS, 1);
    alone.frames(63, 1.0);
    let off = [&mut stage, &mut alone].map(|stage| {
        stage.frames(2, 1.0);
        let before = stage.palm(0);
        stage.people[0].cut = true;
        stage.frame(1.0);
        (before, stage.palm(0))
    });
    let [(before, after), (own_before, own_after)] = off;
    assert!(before.distance(own_before) > 0.05, "it had faded already");
    assert!(after.distance(own_after) < 1e-4, "{} m from the clip", after.distance(own_after));
}

/// Whose mesh has changed while their graph is still the old one's is out, before anything is written to it.
#[test]
fn whoever_no_longer_fits_their_mesh_is_out() {
    let mut stage = Stage::shaking(SWAYS);
    let entity = stage.people[0].entity;
    let other = RenderPose::new(vec![Affine3A::IDENTITY; JOINTS - 1], Vec::new());
    stage.scene.world_mut().entity_mut(entity).insert(other);
    stage.people[0].pace = AnimPace::Hold { off_screen: false };
    stage.frame(1.0);
    assert_eq!(stage.left(), Some(Some(Torn::Gone)));
}

/// `driver` with IK for its feet.
fn with_legs(driver: GraphDriver) -> GraphDriver {
    use sapphire_anim::{BodyTuning, CharacterMotion, IkRig};
    use sapphire_assets::rig::HumanBone;

    let bones = [
        (HumanBone::Hips, SegmentId::Pelvis),
        (HumanBone::Head, SegmentId::Head),
        (HumanBone::LeftUpperLeg, SegmentId::LeftThigh),
        (HumanBone::LeftLowerLeg, SegmentId::LeftShin),
        (HumanBone::LeftFoot, SegmentId::LeftFoot),
        (HumanBone::RightUpperLeg, SegmentId::RightThigh),
        (HumanBone::RightLowerLeg, SegmentId::RightShin),
        (HumanBone::RightFoot, SegmentId::RightFoot),
    ]
    .map(|(bone, id)| (bone, id.index()));
    let rig = IkRig::new(driver.pose_to_fit(), &bones, Vec3::ZERO, None, 0.0);
    let (motion, tuning) = (CharacterMotion::shipped(), BodyTuning::shipped());
    driver.with_ik(IkDriver::new(rig, IkControls::default(), motion, tuning))
}

/// With IK a sole stands by the ground that its foot was put on, wherever that is, and by how far it has risen since
/// rest. In the air none does, whether there's IK or not.
#[test]
fn soles_stand_where_ik_has_them() {
    // Their soles are farther from the floor at rest than a sole that stands ever is.
    const THICK: f32 = 0.06;
    let thick = body_with(|profile| {
        let soles = super::member::SOLES.map(|name| AnchorId::named(name).expect("its name").number());
        for anchor in profile.anchors.iter_mut().filter(|anchor| soles.contains(&anchor.id)) {
            anchor.point[1] += THICK;
        }
    });
    let clip = clip(SWAYS);
    let table = ClipTable::new(0, [(TURNS, Clip::read(&clip).ok())].into_iter());
    let plain = driver(&table);
    let with_ik = with_legs(plain.clone());

    let floor = RagdollBed::Floor.world();
    let ground = Ground::on(&floor);
    for mut driver in [plain, with_ik] {
        let has_ik = driver.ik.is_some();
        for tick in 0..120 {
            let input = GraphInput { ticks: f64::from(tick), ..GraphInput::default() };
            driver.pose_joints(&input, &table, Mat4::IDENTITY, &ground);
        }
        let segments = thick.segments_from_joints(driver.player.pose().locals());
        let stands = |driver: &GraphDriver, lift: f32| {
            let mut segments = segments;
            segments[SegmentId::Pelvis.index()].translation.y += lift;
            driver.stands(&thick, &segments, &Mat4::IDENTITY)
        };
        let on = stands(&driver, 0.0);
        assert!(on.iter().all(|&stands| stands > 0.99), "IK {has_ik}: {on:?}");
        assert_eq!(stands(&driver, 0.1), [0.0; 4], "IK {has_ik}, 0.1 m up");
        driver.grounded = false;
        assert_eq!(stands(&driver, 0.0), [0.0; 4], "IK {has_ik}, in a jump");
    }
}

/// The look-dev character's own defeat takes it out of its partner's hand as it falls.
#[test]
fn the_look_dev_character_leaves_as_it_falls() {
    let clip = clip(SWAYS);
    let table = ClipTable::new(0, [(TURNS, Clip::read(&clip).ok())].into_iter());
    let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
    scene.play_graph(driver(&table), GraphShow::new(GraphScript::Defeat));
    scene.stand_on(&RagdollBed::Floor.world());
    scene.fall_on_defeat(fall());
    scene.add_partner(driver(&table)).expect("they're alike");
    scene.animate_graph(&table, 1.0);
    let both = {
        let mut everybody = scene.world_mut().query_filtered::<Entity, With<GraphDriver>>();
        everybody.iter(scene.world()).collect::<Vec<_>>()
    };
    let hold = scene.hold(HANDSHAKE, &both, Source::Authored).expect("they may");
    let over = (0..40).find_map(|_| {
        scene.step();
        scene.animate_graph(&table, 1.0);
        let is_over = |event: &&HoldEvent| event.what == HoldNews::Ended(Ending::Left);
        let over = scene.hold_events().iter().find(is_over)?.hold;
        Some((over, scene.anim_stats().ragdolls))
    });
    assert_eq!(over, Some((hold, 1)), "with the frame it falls in");
}

/// Somebody new whose clock isn't known yet owes nothing for the time before it is.
#[test]
fn a_clock_begins_when_it_is_first_told() {
    let mut stage = Stage::shaking(SWAYS);
    stage.scene.start_run_over();
    stage.shake(0, 1);
    let entity = stage.people[0].entity;
    let mut driver = stage.scene.world_mut().get_mut::<GraphDriver>(entity).expect("spawned");
    let spans = [None, Some(5000.0), None, Some(5001.0), Some(5001.5)];
    let tick = super::member::subticks(1.0);
    let spans = spans.map(|ticks| driver.membership.tell(ticks).expect("in a group").1);
    assert_eq!(spans, [0, 0, 0, tick, tick / 2]);
}

/// Who can take hold of others, and who can't yet or ever. With an error nothing has changed.
#[test]
fn who_may_hold() {
    let mut stage = Stage::shaking(SWAYS);
    let world = stage.scene.world();
    let copy = world.get::<GraphDriver>(stage.people[0].entity).expect("spawned").clone();
    assert_eq!(copy.who(), None, "a copy is in no group");
    stage.spawn(Mat4::from_translation(Vec3::X * 0.8), 0.0);
    let nobody = stage.scene.world_mut().spawn_empty().id();
    let [one, two, new] = [0, 1, 2].map(|who| stage.people[who].entity);
    let hold = |stage: &mut Stage, how, who: &[Entity]| stage.scene.hold(how, who, Source::Runtime);
    let is_not_drawn = Err(NotNow::NotDrawn.into());
    assert_eq!(hold(&mut stage, HANDSHAKE, &[one, nobody]), is_not_drawn);
    assert_eq!(hold(&mut stage, HANDSHAKE, &[one, new]), is_not_drawn, "before they are");
    stage.scene.world_mut().despawn(nobody);
    assert_eq!(hold(&mut stage, HANDSHAKE, &[one, nobody]), Err(Never::Gone.into()));
    assert_eq!(hold(&mut stage, Name::new("a dance"), &[one, two]), Err(Never::NoSuchHold.into()));
    for who in [&[one][..], &[one, one], &[one, two, one]] {
        assert_eq!(hold(&mut stage, HANDSHAKE, who), Err(Never::WrongPeople.into()));
    }
    stage.frame(1.0);
    let mut without = stage.scene.world_mut().get_mut::<GraphDriver>(new).expect("spawned");
    let body = without.mesh_body.take();
    assert_eq!(hold(&mut stage, HANDSHAKE, &[one, new]), Err(Never::NoBody.into()));
    assert!(!stage.is_in(2) && stage.groups().groups().len() == 1);
    stage.scene.world_mut().get_mut::<GraphDriver>(new).expect("spawned").mesh_body = body;
    // The third comes to the two, and what's asked for last has the hand.
    hold(&mut stage, HANDSHAKE, &[one, new]).expect("they may");
    assert!(stage.is_in(2) && stage.groups().groups().len() == 1);
    stage.frames(60, 1.0);
    assert!(stage.hands(0, 2) < 0.005 && stage.hands(0, 1) > 0.05);
}

/// Whoever was stood elsewhere out of sight, or falls, can't be held yet: they'd be torn out of it with every frame. A wish
/// that's made again and again has them as soon as they're drawn there.
#[test]
fn whoever_isnt_drawn_where_they_are_waits() {
    let mut stage = Stage::pairs(SWAYS, 1);
    let away = AnimPace::Hold { off_screen: true };
    stage.people[1].pace = away;
    stage.frames(3, 1.0);
    assert_eq!(stage.try_to_shake(0, 1), Err(NotNow::NotDrawn.into()), "they were never posed");
    stage.people[1].pace = AnimPace::FULL;
    stage.frames(3, 1.0);
    (stage.people[1].cut, stage.people[1].pace) = (true, away);
    for _ in 0..5 {
        stage.frame(1.0);
        assert_eq!(stage.try_to_shake(0, 1), Err(NotNow::NotDrawn.into()));
    }
    stage.people[1].pace = AnimPace::FULL;
    stage.frame(1.0);
    assert!(!stage.people[1].cut);
    stage.shake(0, 1);
    stage.frames(3, 1.0);
    assert!(stage.is_in(1));

    let mut ragdoll = fall();
    ragdoll.ask(Blow::default());
    assert!(ragdoll.take_slot(&mut stage.slots));
    stage.people[1].fall = Some(ragdoll);
    stage.frame(1.0);
    assert_eq!(stage.left(), Some(Some(Torn::Fell)));
    assert_eq!(stage.try_to_shake(0, 1), Err(NotNow::NotDrawn.into()));
}

/// Whoever waits is asked for with every frame. To say that they can't be had yet takes nothing from the heap, whatever their
/// size.
#[test]
fn no_allocation_says_not_now() {
    let mut stage = Stage::pairs(SWAYS, 2);
    for person in &mut stage.people[2..] {
        person.root *= Mat4::from_scale(Vec3::splat(1.15));
    }
    stage.frames(3, 1.0);
    stage.scene.set_motion_tier(TierId::MobileLow);
    let who = [0, 1, 2, 3].map(|who| stage.people[who].entity);
    stage.scene.hold(HANDSHAKE, &who[..2], Source::Authored).expect("the only group that tier has");
    let mut ask = || stage.scene.hold(HANDSHAKE, &who[2..], Source::Authored);
    let no_room = Err(HoldError::NotNow(NotNow::NoRoom));
    // Each one's body is made in their own size once.
    assert_eq!(ask(), no_room);
    let (refused, heap) =
        sapphire_core::alloc::count_in_scope(|| (0..100).filter(|_| ask() == no_room).count());
    assert_eq!(refused, 100);
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(heap.allocations, 0);
    }
    // Each time it was asked for counts, with the frame that follows.
    let counted = [(); 2].map(|()| {
        stage.frame(1.0);
        stage.scene.hold_counts().holds_without_room
    });
    assert_eq!(counted, [101, 0]);
}

/// Whoever holds somebody as the book is saved goes on as they began and lets go in the old way, and nobody begins that
/// hold anew. A book that has it again has it as it says now.
#[test]
fn a_book_saved_in_the_middle_lets_the_old_hold_end() {
    let book = |name: &str, goes: u16| {
        let text = include_str!("../../../default_holds.ron").replacen("handshake", name, 1);
        HoldBook::from_ron(&text.replacen("goes: 18", &format!("goes: {goes}"), 1)).expect("a good book")
    };
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.scene.set_holds(book("handshake", 60));
    stage.frames(3, 1.0);
    let old = stage.shake(0, 1);
    stage.frames(40, 1.0);
    stage.scene.set_holds(book("wave", 60));
    assert_eq!(stage.try_to_shake(0, 1), Err(Never::NoSuchHold.into()));
    // How long the two stay in the group after they were told to let go.
    let leaves = |stage: &mut Stage, hold| {
        stage.frames(20, 1.0);
        assert!(stage.hands(0, 1) < 0.005, "held: {} m", stage.hands(0, 1));
        assert!(stage.scene.let_go(hold));
        (1..200).find(|_| {
            stage.frame(1.0);
            !stage.is_in(0)
        })
    };
    let slowly = leaves(&mut stage, old).expect("they leave");
    assert!((60..70).contains(&slowly), "{slowly} ticks");
    stage.scene.set_holds(book("handshake", 18));
    let new = stage.shake(0, 1);
    stage.frames(20, 1.0);
    let sooner = leaves(&mut stage, new).expect("they leave");
    assert!((18..28).contains(&sooner), "{sooner} ticks");
}

/// An entity that's put away and stood up as somebody else, all between two frames, is no longer who was in the hold.
#[test]
fn whoever_comes_back_from_the_spares_is_in_no_group() {
    let mesh = RenderMesh(MeshHandle::from_raw(0));
    let mut stage = Stage::pairs(SWAYS, 1);
    for person in &stage.people {
        stage.scene.world_mut().entity_mut(person.entity).insert(mesh);
    }
    stage.frames(3, 1.0);
    let hold = stage.shake(0, 1);
    stage.frames(40, 1.0);
    stage.scene.world_mut().clear_trackers();
    // A new renderer has the same mesh under another handle, and that's nobody else.
    let mut entity = stage.scene.world_mut().entity_mut(stage.people[0].entity);
    entity.insert(RenderMesh(MeshHandle::from_raw(1)));
    stage.frame(1.0);
    assert!(stage.is_in(0) && stage.scene.hold_events().is_empty());
    let mut entity = stage.scene.world_mut().entity_mut(stage.people[0].entity);
    entity.remove::<RenderMesh>();
    entity.insert(mesh);
    // Before anybody has looked they aren't taken for the old one either.
    assert_eq!(stage.try_to_shake(1, 0), Err(NotNow::NotDrawn.into()));
    stage.frame(1.0);
    assert!(!stage.is_in(0));
    let said: Vec<_> = stage.scene.hold_events().iter().map(|event| (event.hold, event.what)).collect();
    assert_eq!(said, [(hold, HoldNews::Ended(Ending::Left))]);
}

/// A hold that's asked for anew in every frame, by whoever knows no better, brings the hands together all the same: the
/// clocks of those who are in go on.
#[test]
fn a_hold_renewed_in_every_frame_stops_no_clock() {
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.frames(3, 1.0);
    let mut hold = stage.shake(0, 1);
    for _ in 0..60 {
        stage.frame(1.0);
        let next = stage.shake(0, 1);
        assert!(stage.scene.let_go(hold));
        hold = next;
    }
    assert!(stage.hands(0, 1) < 0.1, "{} m", stage.hands(0, 1));
}

/// The groups are the frame's from its list to its finish: nobody comes or goes then, and none are made in their place.
#[test]
fn nobody_takes_hold_midway() {
    let mut stage = Stage::shaking(SWAYS);
    let who = [0, 1].map(|who| stage.people[who].entity);
    let is_midway = |scene: &mut Scene| {
        assert_eq!(scene.hold(HANDSHAKE, &who, Source::Authored), Err(NotNow::Midway.into()));
    };
    let last = stage.scene.hold_counts();
    assert_eq!((last.members, last.ticks), (2, 1));
    stage.scene.pose_frame(
        &mut (),
        |(), _, _| false,
        |scene, (), _| {
            is_midway(scene);
            assert_eq!(scene.hold_counts(), last, "the last frame's while this one is listed");
        },
        |scene, (), _| {
            is_midway(scene);
            assert_eq!(scene.hold_counts(), GroupCounts::default());
            assert!(scene.joins().is_none(), "none in their place");
        },
        |scene, (), _| {
            // All are posed, and what that did is there, though nobody takes hold yet.
            is_midway(scene);
            let counts = scene.hold_counts();
            assert_eq!(
                (counts.groups, counts.members),
                (1, 0),
                "this frame's, in which nobody's listed and both have left"
            );
        },
    );
    assert!(stage.scene.joins().is_some());
}

/// Ended there, a hold would go on, and whoever has forgotten its key by then can't end it any more.
#[cfg(debug_assertions)]
#[test]
fn nobody_lets_go_midway() {
    for ends in
        [|scene: &mut Scene, hold| _ = scene.let_go(hold), |scene: &mut Scene, _| scene.start_run_over()]
    {
        let mut stage = Stage::pairs(SWAYS, 1);
        stage.frames(3, 1.0);
        let hold = stage.shake(0, 1);
        let mut frame = || {
            stage.scene.pose_frame(
                &mut (),
                |(), _, _| false,
                |_, (), _| {},
                |scene, (), _| ends(scene, hold),
                |_, (), _| {},
            );
        };
        let caught =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut frame)).expect_err("it's caught");
        let what = caught.downcast_ref::<String>().expect("words");
        assert!(what.contains("end it between frames"), "{what}");
    }
}

/// Another tier's caps come once nobody is in a group, and no key of a hold from before then fits one after it.
#[test]
fn a_tiers_caps_wait_for_the_last_group() {
    let mut stage = Stage::pairs(SWAYS, 3);
    stage.frames(3, 1.0);
    let old = stage.shake(0, 1);
    stage.scene.set_motion_tier(TierId::MobileLow);
    stage.shake(2, 3);
    stage.frame(1.0);
    stage.scene.start_run_over();
    let new = stage.shake(0, 1);
    assert_ne!(new, old);
    assert!(!stage.scene.let_go(old));
    assert_eq!(stage.try_to_shake(2, 3), Err(NotNow::NoRoom.into()), "one group on that tier");
    assert!(stage.moves(5), "somebody is held for a group that isn't there any more");
}

/// The last ones leave on another tier, and the game asks for a hold with every step, before the next frame has told
/// anybody. Everyone goes on moving, and what happened last is still there to read.
#[test]
fn whoever_leaves_as_the_tier_changes_goes_on() {
    let mut stage = Stage::pairs(SWAYS, 2);
    stage.frames(3, 1.0);
    let hold = stage.shake(0, 1);
    stage.frames(60, 1.0);
    stage.scene.set_motion_tier(TierId::MobileLow);
    assert!(stage.scene.let_go(hold));
    let mut ended = 0;
    for _ in 0..60 {
        assert!(stage.moves(1), "somebody stands still");
        assert_eq!(stage.try_to_shake(0, 0), Err(Never::WrongPeople.into()));
        ended += stage.groups().events().iter().filter(|event| event.what == What::GroupEnded).count();
    }
    assert_eq!(ended, 1);
    stage.shake(0, 1);
    assert_eq!(stage.try_to_shake(2, 3), Err(NotNow::NoRoom.into()), "the new tier's one");
}

/// The look-dev scene: the script has the two take hands and let go, and whatever else the character plays, the
/// partner is gone.
#[test]
fn the_look_dev_pair_shakes_hands_and_lets_go() {
    let clip = clip(SWAYS);
    let table = ClipTable::new(0, [(TURNS, Clip::read(&clip).ok())].into_iter());
    let body = body();
    let palm = body.anchor(AnchorId::named("palm_r").expect("its name")).expect("everybody's");
    let palms = |scene: &mut Scene| {
        let mut drawn = scene.world_mut().query::<(&GraphDriver, &RenderTransform)>();
        let palms: Vec<_> = drawn
            .iter(scene.world())
            .map(|(driver, place)| {
                let hand = driver.pose_to_fit().model()[palm.segment.index()];
                place.0.transform_point3(hand.transform_point3(Vec3::from_array(palm.point)))
            })
            .collect();
        palms
    };
    // A new run has no holds. Nor has somebody new, who isn't drawn yet as they're asked for theirs.
    let start_over: &dyn Fn(&mut Scene) = &Scene::start_run_over;
    let another = |scene: &mut Scene| scene.add_partner(driver(&table)).expect("they're alike");
    for start_anew in [start_over, &another] {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        scene.play_graph(driver(&table), GraphShow::new(GraphScript::Handshake));
        scene.add_partner(driver(&table)).expect("they're alike");
        let mut apart = Vec::new();
        for frame in 0..200 {
            if frame == 80 {
                // They take hands again.
                start_anew(&mut scene);
            }
            scene.step();
            scene.animate_graph(&table, 1.0);
            let &[a, b] = &palms(&mut scene)[..] else { panic!("there are two") };
            apart.push(a.distance(b));
        }
        assert!(apart[..18].iter().all(|&apart| apart > 0.2), "not yet");
        assert!(apart[60..80].iter().all(|&apart| apart < 0.005), "{:?}", &apart[60..80]);
        assert!(apart[80..90].iter().any(|&apart| apart > 0.1), "{:?}", &apart[80..90]);
        assert!(apart[120..138].iter().all(|&apart| apart < 0.005), "{:?}", &apart[120..138]);
        assert!(apart[199] > 0.2, "{}", apart[199]);
        scene.pose_character_by_graph(driver(&table));
        assert_eq!(palms(&mut scene).len(), 1);
    }
}
