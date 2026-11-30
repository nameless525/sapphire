//! The heroine's hands on the face she climbs (M6 A16b), with no GPU and no cook read: `course-climb` played on
//! the course, and her shipped graph posing her from what each step says of her, then her feet and her hands and
//! feet on the face solved as the stage's IK solves them, against the course's own colliders. On every frame of
//! the climb off a corner's turn each held hand whose palm is over the face is within [`WITHIN`] of it, measured at
//! its palm, and at least nine palms in ten frames are measured; on a turn's frames, at most [`TURN_OVER`] are past
//! it and none past [`TURN_OFF`].
//!
//! **A frame of the climb** is one on which she has held a face for [`SETTLED`] ticks, so her graph's blend into
//! the climb and her limbs' ease onto the face have run.
//!
//! **A held hand** is told apart by its wrist, never by how far it is from the face, which is what the test
//! measures: `tools/motion/traversal.py` keys a held hand to slide back along the model at exactly what the body
//! climbs, so the graph's wrist, before any IK and with her own travel taken out ([`moved_since`]), stays still,
//! and a reaching one leaves it. A frame is decided a frame late: a hand is held where that wrist moves under
//! [`STILL`] into the frame or out of it, so the frame it lands on its hold counts ([`FIRST`]) and so does the one
//! it lifts from. The most a held wrist moves is 9.9 mm, at tick 1052 (`course-climb` holds no diagonal stick); the
//! least a reaching hand moves, on a frame the other holds, is 1.09 cm, at tick 977 as the outside corner's turn
//! ends. A reaching hand isn't measured. A held hand
//! counts where a ray back along the face's normal from its palm meets that face: one past an outside corner or
//! over the lip has let go, as the IK lets it go: at most [`MISSED`], each near a turn. On a frame a corner's turn
//! carries her, a palm is measured against the nearer of the turn's two faces its ray meets, since the hold's
//! normal is then between them. The face IK takes both of the turn's faces (M6 A18) and holds a limb on either,
//! but round the outside corner a few palms still float past the line, held only to [`TURN_OFF`].
//!
//! **The frames with no hand held** go unmeasured, at most [`BARE`]: each is between poses, as her graph blends
//! from one climbing pose to another (the slower hand moving 1.1 cm to 3.4 cm a tick, the faster 2.5 cm to 6.9 cm).
//! Their hands are counted apart, neither held nor reaching. Round a corner (M6 A16c) the controller carries her
//! over the turn's ticks at the climbing speed, so no frame from a turn's start to [`AFTER_TURN`] ticks past its
//! end is bare, and the speed her graph reads never bursts past [`MOST_SPEED`] on any frame she holds a face.
//!
//! **The palm** is the point halfway from the hand joint (the wrist) to the middle finger's root (its proximal
//! joint): the rig names no palm of its own, and that point is the middle of the hand's flat, the part of it
//! that lies on a hold.
//!
//! **It failed on a clip that holds badly,** two ways run (M6 A16b) while held hands were told by their wrist
//! standing still in the world into the frame alone: the clips' held wrists keyed 2 cm further off the face
//! (`traversal.py`'s `WRIST_OFF` 0.05), and the IK's keyed face 2 cm further from the root than the clips'
//! (`AUTHORED_WALL` 0.34 in `ik/face.rs`, which pulls every limb 2 cm off the face), each turning it red by held
//! palms over the line. The first moves every held wrist by the same 2 cm and the second moves none before the
//! IK, so neither changes which hands are held.
//!
//! `cargo test --release -p sapphire_pipeline --test climb_hands -- --nocapture` also prints what the limbs'
//! rays and solve cost a frame while she climbs: the timed run, the orchestrator's (M6 A16b, against 20 µs).

#![allow(clippy::print_stdout, reason = "the measurements here are worth reading with --nocapture")]
#![allow(
    clippy::disallowed_methods,
    reason = "a test's own measurements are never cooked (the crate's clippy.toml)"
)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use sapphire_anim::{
    AnimGraph, ArchivedClip, BodyTuning, CharacterIk, CharacterMotion, CharacterPose, Clip, ClipSource,
    FeetInput, FootContact, GraphBinding, GraphInput, GraphPlayer, GraphSnapshot, GroundHit, IkInput, IkRig,
    LookInput, Skeleton, Target, graph_foot_contact,
};
use sapphire_assets::AssetId;
use sapphire_assets::rig::{ArchivedConstraint, CharacterRig, HumanBone};
use sapphire_gameplay::TraversalMode;
use sapphire_gameplay::body::{MotionHistory, ground_under};
use sapphire_gameplay::replay::{Player, Replay, Scenario};
use sapphire_math::{Affine3A, Mat4, Quat, Vec3};
use sapphire_physics::{Group, PhysicsWorld, QueryFilter};
use sapphire_pipeline::clip::retarget::HumanMap;
use sapphire_pipeline::clip::{ClipOptions, ClipTarget, cook};
use sapphire_pipeline::import::vrm;
use sapphire_pipeline::keypose;
use sapphire_pipeline::meta::{self, ImportSettings, sidecar_path};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_time::{SUBTICKS_PER_TICK, Stopwatch, TICK_HZ};

/// The row's line: each hand within this of the face it holds.
const WITHIN: f32 = 0.03;
/// The most a held hand's wrist, before any IK, moves in a tick: see [`moved_since`].
const STILL: f32 = 0.01;
/// The least number of held hands: `course-climb` has 614, so a held hand that slides while the other holds,
/// called reaching and measured nowhere, turns it red. Her climb enters at the phase her ground gait reached,
/// since no transition into `climb` names one, so a change to her ground blend moves this count: M6 A7c's slow
/// walk shifted her climbing cycle by a tick (572 held at A16b, 570 after it, tick 606 joining 604 and 605 as
/// frames with no hand held), and M6 A16c's corner of several ticks keeps her on the faces longer.
const HELD: u32 = 614;
/// The least number of hands measured on their first frame on a hold, the frame each lands: `course-climb` has 49.
const FIRST: u32 = 49;
/// The most frames with no hand held: `course-climb` has 14, all while her graph is between poses (see
/// [`ONE_SAMPLE`]): three as the stick comes up off the face's start (the third, tick 606, since M6 A7c's slow
/// walk shifts the phase her climb enters at), one as she lets go, three as she grabs it again, six as the stick
/// turns from along the wing's south face to up it and one at the top-out.
const BARE: usize = 14;
/// The most a held hand's palm is off the nearer of a turn's two faces on a frame the turn carries her:
/// `course-climb`'s worst is 23.5 cm, the right hand at tick 990, late round the outside corner (27.4 cm before
/// M6 A18, when the face IK held a limb only within 45° of the carry's normal). Since A18 it holds one on either of
/// the turn's faces, along that face's own normal, and casts its ray twice as far past mid-turn; the palms still
/// over the line are the few whose clip has them more than that past the old face's edge, or still reaching onto
/// the new one, which no ray along either normal meets near them (owed: a ray along the carry's own path).
const TURN_OFF: f32 = 0.24;
/// The most held palms past [`WITHIN`] on each of `course-climb`'s turns, the inside corner's and then the outside
/// one's: none and 8 (2 and 15 before M6 A18's face IK took both of a turn's faces; 13 before A7c's slow walk
/// shifted her climbing cycle by a tick): the left hand on four ticks from 972 and the right on four from 987.
const TURN_OVER: [usize; 2] = [0, 8];
/// The most held palms whose ray meets no face: `course-climb`'s 7 are all at the outside corner, reaching past
/// its edge in the ticks before the turn (the IK lets them go, as past any outside corner) or still on the old
/// face late in it (8 before M6 A18).
const MISSED: usize = 7;
/// The ticks before a turn starts within which a held palm may miss: a hand reaching past an outside edge.
const BEFORE_TURN: u32 = 8;
/// The ticks past a corner's turn within which no frame is bare: A16a's corner, carried in one tick, left her
/// hands slipping for 6.
const AFTER_TURN: u32 = 7;
/// The most speed her graph reads on a frame she holds a face, in m/s: the controller's `climb_speed`, 1.5, and
/// a little. A16a's corner, a quarter turn carried in one tick, read 25 m/s round the outside one.
const MOST_SPEED: f32 = 1.55;
/// The least number of the climb's frames on which a corner's turn carries her: `course-climb`'s two take 15 and
/// 22 ticks, and those past the climb's first ticks count.
const TURNING: u32 = 30;
/// A blend's sample over this weight is the pose it plays.
const ONE_SAMPLE: f32 = 0.99;
/// Ticks on a face before a frame is the climb's.
const SETTLED: u32 = 12;
/// The cosine within which a hit is the held face: 45°.
const SAME_FACE: f32 = std::f32::consts::FRAC_1_SQRT_2;

static SCENARIOS: LazyLock<Vec<Scenario>> = LazyLock::new(|| {
    let zones = sapphire_synthetic_zone::ZONES;
    sapphire_gameplay::replay::SCENARIOS.iter().map(|scenario| Scenario { zones, ..*scenario }).collect()
});

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every key-pose document under `dir`, by its sidecar's ID.
fn key_poses(dir: &Path, found: &mut Vec<(AssetId, PathBuf)>) {
    let mut entries: Vec<PathBuf> =
        std::fs::read_dir(dir).expect("a folder").map(|entry| entry.expect("an entry").path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            key_poses(&path, found);
        } else if keypose::is_source(&path) {
            let sidecar = meta::read(&sidecar_path(&path)).expect("its sidecar");
            found.push((sidecar.id, path));
        }
    }
}

struct Table<'a>(Vec<(AssetId, &'a ArchivedClip)>);

impl ClipSource for Table<'_> {
    fn clip(&self, id: AssetId) -> Option<&ArchivedClip> {
        self.0.iter().find(|(candidate, _)| *candidate == id).map(|(_, clip)| *clip)
    }
}

/// A frame of the climb, kept a frame so each hand is told held by its wrist on either side of it.
struct Frame {
    tick: u32,
    /// How far each wrist moved since the frame before: see [`moved_since`].
    moved: [f32; 2],
    /// Each palm's signed distance off the face, where a ray back along the normal from it met that face.
    palms: [Option<f32>; 2],
    at: Vec3,
    normal: Vec3,
    /// Whether her graph was between poses: a transition's offset still decaying, or the base layer's blend
    /// weighing no one sample over [`ONE_SAMPLE`].
    blending: bool,
    /// Whether a corner's turn carried her on it.
    turning: bool,
}

/// What the climb measured.
#[derive(Debug, Default)]
struct Measured {
    /// Frames of the climb.
    frames: u32,
    /// Hands held on them; those whose palm was measured; of those, the hands on their first frame on a hold.
    held: u32,
    hands: u32,
    first: u32,
    /// Reaching hands, on frames with a hand held, never measured; the least one moved in a tick, and on which
    /// tick.
    reaching: u32,
    least_reach: (f32, u32),
    /// Frames with a hand or both held; frames with one held while the other reaches; the ticks with none, and
    /// their hands, neither held nor reaching.
    held_frames: u32,
    one_reaching: u32,
    bare: Vec<u32>,
    bare_hands: u32,
    /// Over the frames with no hand held, the least and the most the slower hand moved in a tick (its smaller
    /// move, into the frame or out), and the same of the faster hand; those frames not between poses.
    slower: (f32, f32),
    faster: (f32, f32),
    unblended: Vec<u32>,
    /// The climb's frames a corner's turn carried her on, and each turn's first and last of them.
    turning: u32,
    turns: Vec<(u32, u32)>,
    /// The most speed her graph read on a frame she held a face, and on which tick.
    fastest: (f32, u32),
    /// Held hands whose palm's ray met no face it holds, by tick and side.
    missed: Vec<(u32, usize)>,
    /// The most a held hand moved in a tick, and on which tick.
    held_moved: (f32, u32),
    /// The furthest a measured palm was from its face, and on which tick, by side.
    worst: (f32, u32, usize),
    /// The nearest.
    nearest: f32,
    /// Hands over the line, by tick and side, off a turn's frames and on them, and the furthest on them.
    over: Vec<(u32, usize, f32, Vec3, Vec3)>,
    turn_over: Vec<(u32, usize)>,
    turn_worst: f32,
    /// Rays the limbs cast on the climb's frames, and what their solve took.
    rays: u32,
    solve: Vec<Duration>,
}

impl Measured {
    /// Decides `frame`'s hands, now `after`, how far each wrist moves into the frame after it, is known
    /// (`f32::MAX` with none): a hand is held where its wrist is still from the frame before or into the one after,
    /// so the frame it lands on its hold counts, and the frame it starts to lift.
    fn decide(&mut self, frame: &Frame, after: [f32; 2]) {
        let by = [0, 1].map(|side| if frame.moved[side] < STILL { frame.moved[side] } else { after[side] });
        let held = by.iter().filter(|&&by| by < STILL).count();
        if held == 0 {
            self.bare(frame, after);
            return;
        }
        self.held_frames += 1;
        if held == 1 {
            self.one_reaching += 1;
        }
        for (side, &by) in by.iter().enumerate() {
            if by >= STILL {
                self.reaching += 1;
                let least = frame.moved[side].min(after[side]);
                if least < self.least_reach.0 {
                    self.least_reach = (least, frame.tick);
                }
                continue;
            }
            self.held += 1;
            if by > self.held_moved.0 {
                self.held_moved = (by, frame.tick);
            }
            let Some(signed) = frame.palms[side] else {
                self.missed.push((frame.tick, side));
                continue;
            };
            let off = signed.abs();
            self.hands += 1;
            if frame.moved[side] >= STILL {
                self.first += 1;
            }
            self.nearest = self.nearest.min(off);
            if off > self.worst.0 {
                self.worst = (off, frame.tick, side);
            }
            if frame.turning {
                self.turn_worst = self.turn_worst.max(off);
                if off > WITHIN {
                    self.turn_over.push((frame.tick, side));
                }
            } else if off > WITHIN {
                self.over.push((frame.tick, side, signed, frame.at, frame.normal));
            }
        }
    }

    /// A frame with no hand held: its hands are counted apart from reaches, and how far they slid.
    fn bare(&mut self, frame: &Frame, after: [f32; 2]) {
        self.bare.push(frame.tick);
        self.bare_hands += 2;
        let moves = [0, 1].map(|side| frame.moved[side].min(after[side]));
        let (slower, faster) = (moves[0].min(moves[1]), moves[0].max(moves[1]));
        self.slower = (self.slower.0.min(slower), self.slower.1.max(slower));
        self.faster = (self.faster.0.min(faster), self.faster.1.max(faster));
        if !frame.blending {
            self.unblended.push(frame.tick);
        }
    }
}

/// How far each of `wrists` (in the model's space, posed by the graph before any IK) moved since `before` (the
/// frame before's wrists and root), with the body's own travel taken out in the model, so neither her climbing past
/// a held hand nor her turning round a corner moves it: `m_t + R_t⁻¹ (P_t − P_{t−1}) − m_{t−1}`.
fn moved_since(
    wrists: [Vec3; 2],
    root: Vec3,
    model_from_world: &Affine3A,
    before: Option<([Vec3; 2], Vec3)>,
) -> [f32; 2] {
    let Some((then, was)) = before else { return [f32::MAX; 2] };
    let travel = model_from_world.transform_vector3(root - was);
    [0, 1].map(|side| (wrists[side] + travel - then[side]).length())
}

#[test]
fn each_held_hand_is_within_3_cm_of_the_face_off_a_corners_turn() {
    let content = repo().join("content");
    let vrm_bytes = std::fs::read(content.join("lookdev/character/character.vrm")).expect("the character");
    let rig = vrm::import_rig(&vrm_bytes, None).expect("its rig");
    let imported = vrm::import(&vrm_bytes, None).expect("the character");
    let skin = imported.mesh.skin.as_ref().expect("skinned");
    let skeleton = Skeleton::new(&skin.joints);
    let floor =
        imported.mesh.vertices.iter().map(|vertex| vertex.position[1]).fold(f32::MAX, f32::min).max(0.0);
    let targets: Vec<keypose::MorphTarget> = imported
        .mesh
        .morph_targets
        .iter()
        .map(|target| keypose::MorphTarget {
            name: target.name.clone(),
            default_weight: target.default_weight,
        })
        .collect();
    let morph_defaults: Vec<f32> = targets.iter().map(|target| target.default_weight).collect();

    let text = std::fs::read_to_string(content.join("lookdev/character/character.animgraph.ron"))
        .expect("the graph");
    let mut graph = AnimGraph::from_document(&text).expect("a good document");
    graph.resolve(sapphire_assets::graph::clip_id);
    let program = graph.compile_for(Target::COOKED).expect("it compiles");

    let mut documents = Vec::new();
    key_poses(&content, &mut documents);
    let map = HumanMap::from_rig(&rig);
    let skeleton_id = AssetId::from_bytes([7; 16]);
    let cooked_for = |path: &Path| {
        let sidecar = meta::read(&sidecar_path(path)).expect("its sidecar");
        let ImportSettings::KeyPose(settings) = &sidecar.importer else {
            panic!("{path:?} isn't a key pose")
        };
        let document = keypose::read(&std::fs::read(path).expect("the document")).expect("it reads");
        let named = if document.names_morphs() { &targets[..] } else { &[] };
        let sampled =
            keypose::sample(&document, &keypose::stem(path), &skeleton, &map, named).expect("it samples");
        let defaults = if named.is_empty() { &[][..] } else { &morph_defaults[..] };
        let target = ClipTarget {
            skeleton: Some((skeleton_id, &skeleton)),
            morph_defaults: defaults,
            map: Some(&map),
        };
        let options =
            ClipOptions { error: settings.error, contacts: settings.contacts, events: &settings.events };
        cook(&sampled, &target, &options).to_cooked().expect("cooked")
    };
    // The graph's other clips are KayKit's dodges, which nothing here plays: the idle stands in.
    let stand_in = cooked_for(&content.join("lookdev/character/idle_combat.keypose.ron"));
    let clips: Vec<(AssetId, AlignedVec)> = program
        .clips
        .iter()
        .map(|clip| {
            let bytes = documents
                .iter()
                .find(|(id, _)| *id == clip.id)
                .map_or_else(|| stand_in.clone(), |(_, path)| cooked_for(path));
            (clip.id, bytes)
        })
        .collect();
    let table = Table(clips.iter().map(|(id, bytes)| (*id, Clip::read(bytes).expect("a clip"))).collect());
    let rig_bytes = rig.to_cooked().expect("cooked");
    let rig = CharacterRig::read(&rig_bytes).expect("a rig");
    let skeleton_bytes = skeleton.to_cooked().expect("cooked");
    let skeleton = Skeleton::read(&skeleton_bytes).expect("a skeleton");

    let constraints: Vec<_> = rig.constraints.iter().map(ArchivedConstraint::to_native_constraint).collect();
    let pose =
        CharacterPose::try_new(skeleton, &skin.binds, &constraints, morph_defaults.clone()).expect("a pose");
    let joint = |bone: HumanBone| {
        rig.humanoid.iter().find(|entry| entry.bone == bone).map(|entry| usize::from(entry.joint.to_native()))
    };
    let hands = [joint(HumanBone::LeftHand).expect("a hand"), joint(HumanBone::RightHand).expect("a hand")];
    let middles = [
        joint(HumanBone::LeftMiddleProximal).expect("a middle finger"),
        joint(HumanBone::RightMiddleProximal).expect("a middle finger"),
    ];
    let binding = GraphBinding::from_program(&program, skeleton, Some(rig), morph_defaults.len(), &table)
        .expect("it binds");
    let mut player = GraphPlayer::new(Arc::new(binding), pose, 1);
    let motion = CharacterMotion::shipped();
    let body = BodyTuning::shipped();
    let mut ik = CharacterIk::new(IkRig::from_cooked(player.pose(), rig, floor), body.feet, body.look);
    ik.set_launch_lifts_first(true);

    let bytes = std::fs::read(repo().join("tests/replays/course-climb.sreplay")).expect("committed");
    let mut replay = Player::new(Replay::decode(&bytes).expect("it decodes"), &SCENARIOS).expect("it starts");
    let mut history = MotionHistory::default();
    let mut previous: Option<f64> = None;
    let mut held = 0_u32;
    let mut measured = Measured {
        nearest: f32::MAX,
        least_reach: (f32::MAX, 0),
        slower: (f32::MAX, 0.0),
        faster: (f32::MAX, 0.0),
        ..Measured::default()
    };
    let mut before: Option<([Vec3; 2], Vec3)> = None;
    let mut pending: Option<Frame> = None;
    let mut snapshot = GraphSnapshot::new();
    let scenery = QueryFilter::new(Group::World.mask());
    let mut tick = 0_u32;
    while replay.step() {
        tick += 1;
        let simulation = replay.simulation();
        let world: &PhysicsWorld = simulation.physics();
        let view = simulation.actors().next().expect("the player");
        let state = view.controller.state;
        let face = state.climb.filter(|_| state.traversal == TraversalMode::Climbing).map(|hold| hold.normal);
        let turn = state.climb.and_then(|hold| hold.turn);
        let turning = turn.is_some();
        held = if face.is_some() { held + 1 } else { 0 };
        let observed = sapphire_gameplay::body::observe_motion(&view);
        history.observe(observed);
        let locomotion = history.input(observed);
        if face.is_some() && locomotion.speed > measured.fastest.0 {
            measured.fastest = (locomotion.speed, tick);
        }
        let ticks = view.clock_now.as_subticks() as f64 / f64::from(SUBTICKS_PER_TICK);
        let input = GraphInput { ticks, locomotion, ..GraphInput::default() };
        let place = Mat4::from_rotation_translation(Quat::from_rotation_y(view.yaw), view.position);
        let world_from_model = Affine3A::from_mat4(place);
        let dt = previous.map_or(0.0, |last| ((ticks - last) / f64::from(TICK_HZ)) as f32);
        previous = Some(ticks);
        player.set_facing(view.yaw);
        if !player.evaluate_with_support(&input, &table, 0, None, None) {
            continue;
        }
        let contact = graph_foot_contact(&player, &table, place, None).unwrap_or(if locomotion.grounded {
            FootContact::RollingStance
        } else {
            FootContact::Sole
        });
        // How far each hand's wrist moved since the frame before, as the graph posed it, before any IK; then the
        // frame before is decided, now its hands' next move is known.
        let moved = {
            let mut solving = player.pose_mut().solving();
            let wrists = hands.map(|hand| {
                solving.refresh_chain(hand);
                solving.position(hand)
            });
            let moved = if face.is_some() {
                moved_since(wrists, view.position, &world_from_model.inverse(), before)
            } else {
                [f32::MAX; 2]
            };
            before = face.map(|_| (wrists, view.position));
            moved
        };
        if let Some(frame) = pending.take() {
            measured.decide(&frame, moved);
        }
        let feet = if locomotion.grounded { motion.feet_weight } else { 0.0 };
        ik.solve_on_ground(
            player.pose_mut(),
            IkInput {
                dt,
                world_from_model,
                feet: FeetInput { weight: feet, ..FeetInput::default() },
                look: LookInput { target: None, weight: motion.look_weight },
                weapon: None,
            },
            contact,
            1.0,
            |at, settings| ground_under(world, at, settings),
        );
        let mut rays = 0;
        let clock = Stopwatch::start();
        ik.solve_on_face(
            player.pose_mut(),
            &world_from_model,
            sapphire_gameplay::body::held_face(&view),
            dt,
            |probe| {
                rays += 1;
                let hit = world.cast_ray(probe.from, probe.direction, probe.reach, &scenery)?;
                (hit.distance > 0.0).then_some(GroundHit { point: hit.point, normal: hit.normal })
            },
        );
        let took = clock.elapsed();
        player.finish();
        let Some(normal) = face.filter(|_| held >= SETTLED) else { continue };
        assert_eq!(rays, 4, "a ray a limb on the face, both hands and both feet, tick {tick}");
        measured.frames += 1;
        measured.turning += u32::from(turning);
        if turning {
            match measured.turns.last_mut() {
                Some((_, last)) if *last + 1 == tick => *last = tick,
                _ => measured.turns.push((tick, tick)),
            }
        }
        measured.rays += rays;
        measured.solve.push(took);
        let model = player.pose().model();
        // Mid-corner the hold's normal is the carry's, between the two faces': a palm is measured against
        // whichever of the turn's two faces its ray meets, the nearer if both.
        let faces = turn.map_or([normal, normal], |turn| [turn.from, turn.onto]);
        let palms = [0, 1].map(|side| {
            let palm = (Vec3::from(model[hands[side]].translation)
                + Vec3::from(model[middles[side]].translation))
                * 0.5;
            let palm = world_from_model.transform_point3(palm);
            faces
                .iter()
                .filter_map(|&face| {
                    world
                        .cast_ray(palm + face * 0.3, -face, 0.6, &scenery)
                        .filter(|hit| hit.distance > 0.0 && hit.normal.dot(face) >= SAME_FACE)
                        .map(|hit| (palm - hit.point).dot(face))
                })
                .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        });
        player.debug_snapshot(&mut snapshot);
        let blending = snapshot.decaying
            || snapshot.layers().first().is_some_and(|base| {
                !base.weights().is_empty() && base.weights().iter().all(|&weight| weight < ONE_SAMPLE)
            });
        pending = Some(Frame { tick, moved, palms, at: view.position, normal, blending, turning });
    }
    if let Some(frame) = pending.take() {
        measured.decide(&frame, [f32::MAX; 2]);
    }

    let mut solve = measured.solve.clone();
    solve.sort_unstable();
    let micros = |at: usize| solve.get(at).map_or(0.0, |time| time.as_secs_f64() * 1e6);
    println!(
        "climb: {} frames, {} with a hand held, {} with one held while the other reaches; {} held hands, {} of them \
         measured at the palm ({} on their first frame on a hold), {:.4} m to {:.4} m off the face, the worst at \
         tick {} ({}), the palms missed at {:?} (tick, side); {} reaching hands not measured, the least moving \
         {:.4} m a tick (tick {}); held wrists moved at most {:.4} m a tick (tick {}); {} frames with no hand held \
         and their {} hands, ticks {:?}, the slower hand moving {:.4} m to {:.4} m a tick and the faster {:.4} m to \
         {:.4} m; {} frames carried round a corner, {} held palms on them over the line, the worst {:.4} m off; \
         her graph read {:.3} m/s at most on a face (tick {}); {:.2} limb rays a frame; the limbs' rays and solve \
         {:.2} µs at the median, {:.2} at p99, {:.2} at worst; the graph samples at most {} clips an evaluation",
        measured.frames,
        measured.held_frames,
        measured.one_reaching,
        measured.held,
        measured.hands,
        measured.first,
        measured.nearest,
        measured.worst.0,
        measured.worst.1,
        ["left", "right"][measured.worst.2],
        measured.missed,
        measured.reaching,
        measured.least_reach.0,
        measured.least_reach.1,
        measured.held_moved.0,
        measured.held_moved.1,
        measured.bare.len(),
        measured.bare_hands,
        measured.bare,
        measured.slower.0,
        measured.slower.1,
        measured.faster.0,
        measured.faster.1,
        measured.turning,
        measured.turn_over.len(),
        measured.turn_worst,
        measured.fastest.0,
        measured.fastest.1,
        f64::from(measured.rays) / f64::from(measured.frames.max(1)),
        micros(solve.len() / 2),
        micros(solve.len() * 99 / 100),
        micros(solve.len().saturating_sub(1)),
        program.cost.clips_sampled,
    );
    assert!(measured.frames > 300, "she climbed: {measured:?}");
    assert!(measured.hands * 10 >= measured.frames * 9, "palms measured on most frames: {measured:?}");
    assert!(measured.held >= HELD, "held hands: {measured:?}");
    assert!(measured.first >= FIRST, "hands measured on their first frame on a hold: {measured:?}");
    assert!(
        measured.unblended.is_empty(),
        "frames with no hand held not between poses: {:?}",
        measured.unblended
    );
    assert!(measured.turning >= TURNING, "frames carried round a corner: {measured:?}");
    assert_eq!(measured.turns.len(), 2, "both corners turned: {measured:?}");
    let near_turn: Vec<u32> = measured
        .bare
        .iter()
        .copied()
        .filter(|&bare| measured.turns.iter().any(|&(start, end)| (start..=end + AFTER_TURN).contains(&bare)))
        .collect();
    assert!(near_turn.is_empty(), "frames with no hand held at a corner's turn: {near_turn:?}");
    let near =
        |tick: u32| measured.turns.iter().any(|&(start, end)| tick + BEFORE_TURN >= start && tick <= end);
    assert!(measured.missed.len() <= MISSED, "held palms meeting no face: {:?}", measured.missed);
    assert!(
        measured.missed.iter().all(|&(tick, _)| near(tick)),
        "held palms meeting no face away from a turn: {:?}",
        measured.missed
    );
    let over_by_turn = measured.turns.iter().map(|&(start, end)| {
        measured.turn_over.iter().filter(|&&(tick, _)| (start..=end).contains(&tick)).count()
    });
    let over_by_turn: Vec<usize> = over_by_turn.collect();
    assert_eq!(over_by_turn.iter().sum::<usize>(), measured.turn_over.len(), "{:?}", measured.turn_over);
    assert!(
        over_by_turn.iter().zip(TURN_OVER).all(|(&over, most)| over <= most),
        "held palms past {WITHIN} m on each turn: {over_by_turn:?}, {:?}",
        measured.turn_over
    );
    assert!(
        measured.turn_worst <= TURN_OFF,
        "a held palm {} m off a turn's faces: {:?}",
        measured.turn_worst,
        measured.turn_over
    );
    assert!(measured.fastest.0 <= MOST_SPEED, "a burst of speed on a face: {:?}", measured.fastest);
    assert!(measured.bare.len() <= BARE, "frames with no hand held: {:?}", measured.bare);
    assert!(measured.one_reaching > measured.frames / 2, "she climbs a hand at a time: {measured:?}");
    assert!(measured.over.is_empty(), "hands past {WITHIN} m of the face: {:?}", measured.over);
}
