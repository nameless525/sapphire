//! The heroine's hands on the face she climbs (M6 A16b), with no GPU and no cook read: `course-climb` played on
//! the course, and her shipped graph posing her from what each step says of her, then her feet and her hands and
//! feet on the face solved as the stage's IK solves them, against the course's own colliders. On every frame of
//! the climb each held hand whose palm is over the face is within [`WITHIN`] of it, measured at its palm, and at
//! least nine palms in ten frames are measured.
//!
//! **A frame of the climb** is one on which she has held a face for [`SETTLED`] ticks, so her graph's blend into
//! the climb and her limbs' ease onto the face have run.
//!
//! **A held hand** is told apart by its wrist, never by how far it is from the face, which is what the test
//! measures: `tools/motion/traversal.py` keys a held hand to slide back along the model at exactly what the body
//! climbs, so the graph's wrist, before any IK and with her own travel taken out ([`moved_since`]), stays still,
//! and a reaching one leaves it. A frame is decided a frame late: a hand is held where that wrist moves under
//! [`STILL`] into the frame or out of it, so the frame it lands on its hold counts ([`FIRST`]) and so does the one
//! it lifts from. The most a held wrist moves is 9.9 mm, at tick 981, seven ticks after her carry round the
//! outside corner at 974 (before M6 A7c's slow walk, 9.9 mm at tick 606, as her graph came out of a blend between
//! poses at ticks 604 and 605; `course-climb` holds no diagonal stick); the least a reaching hand moves, on a frame
//! the other holds, is 1.15 cm, at tick 772. A reaching hand isn't measured. A held hand
//! counts where a ray back along the face's normal from its palm meets that face: one past an outside corner or
//! over the lip has let go, as the IK lets it go (on `course-climb`, 10 past the outside corner, either side of
//! her carry round it).
//!
//! **The frames with no hand held** go unmeasured, at most [`BARE`]: each is either between poses, as her graph
//! blends from one climbing pose to another (the slower hand moving 1.2 cm to 3.3 cm a tick, the faster 2.5 cm to
//! 4.9 cm), or within [`CARRIED`] ticks of the one the controller carries her round a corner in (her hands slipping
//! 1.3 cm to 11 cm a tick after the outside one, until M6 A16c makes the corner a move). Their hands are counted
//! apart, neither held nor reaching.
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
/// The least number of held hands: `course-climb` has 570, so a held hand that slides while the other holds,
/// called reaching and measured nowhere, turns it red. It had 572 before M6 A7c's slow walk joined her ground
/// blend. Her climb enters at the phase her ground gait reached, since no transition into `climb` names one,
/// so that shifts her climbing cycle by a tick at two blends between poses (ticks 606 and 991 join 604 and
/// 605, and 989 and 990, as frames with no hand held). Every palm measured stays within [`WITHIN`] and as many
/// are measured (565 with the slow walk alone; A7c's crossing share gave back 5).
const HELD: u32 = 570;
/// The least number of hands measured on their first frame on a hold, the frame each lands: `course-climb` has 49.
const FIRST: u32 = 49;
/// The most frames with no hand held: `course-climb` has 19, 11 while her graph is between poses (see
/// [`ONE_SAMPLE`]) and 8 as she is carried round a corner (see [`CARRIED`]): the tick of the inside one, and the
/// outside one's tick and the 6 after it.
const BARE: usize = 19;
/// The ticks from the one the controller carries her round a corner on, in a tick: her graph reads that tick's
/// travel as a burst of speed (25 m/s round `course-climb`'s outside corner), and her cycle's hands slip after it
/// until it has passed (6 ticks after the outside corner).
const CARRIED: u32 = 7;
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
    /// How many ticks since the controller carried her round a corner, either one, in a tick: `None` before
    /// she first turns on a face.
    since_turn: Option<u32>,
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
    /// Over the frames with no hand held between poses, the least and the most the slower hand moved in a tick
    /// (its smaller move, into the frame or out), and the same of the faster hand.
    slower: (f32, f32),
    faster: (f32, f32),
    /// Of the frames with no hand held, those within [`CARRIED`] ticks of a carry round a corner; over those after
    /// the carry's own tick, the least and the most a hand moved into the frame; the frames neither carried nor
    /// between poses.
    carried: Vec<u32>,
    slip: (f32, f32),
    unblended: Vec<u32>,
    /// Held hands whose palm's ray met no face it holds, by tick and side.
    missed: Vec<(u32, usize)>,
    /// The most a held hand moved in a tick, and on which tick.
    held_moved: (f32, u32),
    /// The furthest a measured palm was from its face, and on which tick, by side.
    worst: (f32, u32, usize),
    /// The nearest.
    nearest: f32,
    /// Hands over the line, by tick and side.
    over: Vec<(u32, usize, f32, Vec3, Vec3)>,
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
            if off > WITHIN {
                self.over.push((frame.tick, side, signed, frame.at, frame.normal));
            }
        }
    }

    /// A frame with no hand held: its hands are counted apart from reaches, and how far they slid.
    fn bare(&mut self, frame: &Frame, after: [f32; 2]) {
        self.bare.push(frame.tick);
        self.bare_hands += 2;
        match frame.since_turn {
            Some(since) if since < CARRIED => {
                self.carried.push(frame.tick);
                if since > 0 {
                    let [left, right] = frame.moved;
                    self.slip = (self.slip.0.min(left.min(right)), self.slip.1.max(left.max(right)));
                }
            }
            _ => {
                let moves = [0, 1].map(|side| frame.moved[side].min(after[side]));
                let (slower, faster) = (moves[0].min(moves[1]), moves[0].max(moves[1]));
                self.slower = (self.slower.0.min(slower), self.slower.1.max(slower));
                self.faster = (self.faster.0.min(faster), self.faster.1.max(faster));
                if !frame.blending {
                    self.unblended.push(frame.tick);
                }
            }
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
fn each_held_hand_is_within_3_cm_of_the_face_on_every_frame_of_the_climb() {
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
        slip: (f32::MAX, 0.0),
        ..Measured::default()
    };
    let mut before: Option<([Vec3; 2], Vec3)> = None;
    let mut pending: Option<Frame> = None;
    let mut snapshot = GraphSnapshot::new();
    let (mut yaw, mut turned): (Option<f32>, Option<u32>) = (None, None);
    let scenery = QueryFilter::new(Group::World.mask());
    let mut tick = 0_u32;
    while replay.step() {
        tick += 1;
        let simulation = replay.simulation();
        let world: &PhysicsWorld = simulation.physics();
        let view = simulation.actors().next().expect("the player");
        let state = view.controller.state;
        let face = state.climb.filter(|_| state.traversal == TraversalMode::Climbing).map(|hold| hold.normal);
        held = if face.is_some() { held + 1 } else { 0 };
        let observed = sapphire_gameplay::body::observe_motion(&view);
        history.observe(observed);
        let locomotion = history.input(observed);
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
            if face.is_some() && yaw.is_some_and(|was: f32| (view.yaw - was).sin().abs() > 1e-4) {
                turned = Some(tick);
            }
            yaw = face.map(|_| view.yaw);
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
        ik.solve_on_face(player.pose_mut(), &world_from_model, face, dt, |probe| {
            rays += 1;
            let hit = world.cast_ray(probe.from, probe.direction, probe.reach, &scenery)?;
            (hit.distance > 0.0).then_some(GroundHit { point: hit.point, normal: hit.normal })
        });
        let took = clock.elapsed();
        player.finish();
        let Some(normal) = face.filter(|_| held >= SETTLED) else { continue };
        assert_eq!(rays, 4, "a ray a limb on the face, both hands and both feet, tick {tick}");
        measured.frames += 1;
        measured.rays += rays;
        measured.solve.push(took);
        let model = player.pose().model();
        let palms = [0, 1].map(|side| {
            let palm = (Vec3::from(model[hands[side]].translation)
                + Vec3::from(model[middles[side]].translation))
                * 0.5;
            let palm = world_from_model.transform_point3(palm);
            world
                .cast_ray(palm + normal * 0.3, -normal, 0.6, &scenery)
                .filter(|hit| hit.distance > 0.0 && hit.normal.dot(normal) >= SAME_FACE)
                .map(|hit| (palm - hit.point).dot(normal))
        });
        player.debug_snapshot(&mut snapshot);
        let blending = snapshot.decaying
            || snapshot.layers().first().is_some_and(|base| {
                !base.weights().is_empty() && base.weights().iter().all(|&weight| weight < ONE_SAMPLE)
            });
        let since_turn = turned.map(|at| tick - at);
        pending = Some(Frame { tick, moved, palms, at: view.position, normal, blending, since_turn });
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
         and their {} hands, ticks {:?}; ticks {:?} as she was carried round a corner, the hands after the carry \
         slipping {:.4} m to {:.4} m a tick; the rest between poses, the slower hand moving {:.4} m to {:.4} m a \
         tick and the faster {:.4} m to {:.4} m; {:.2} limb rays a frame; the limbs' rays and solve {:.2} µs at \
         the median, {:.2} at p99, {:.2} at worst; the graph samples at most {} clips an evaluation",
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
        measured.carried,
        measured.slip.0,
        measured.slip.1,
        measured.slower.0,
        measured.slower.1,
        measured.faster.0,
        measured.faster.1,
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
        "frames with no hand held, neither carried nor between poses: {:?}",
        measured.unblended
    );
    assert!(measured.bare.len() <= BARE, "frames with no hand held: {:?}", measured.bare);
    assert!(measured.one_reaching > measured.frames / 2, "she climbs a hand at a time: {measured:?}");
    assert!(measured.over.is_empty(), "hands past {WITHIN} m of the face: {:?}", measured.over);
}
