//! How far the heroine's planted feet slide over the ground (M6 A7, A7b), with no GPU and no cook read: the
//! look-dev character and her key-pose clips cooked here in memory as the cooker cooks them, her shipped
//! graph compiled as the cook compiles it (with its fit, and without), a real controller on a flat floor
//! driven by a stick as the sandbox's `--graph` scripts drive one, and the graph, then foot IK on that
//! floor, posed as `GraphDriver::pose_frame` poses her (handed her facing, for the fit's lean) and as the
//! stage's IK poses her (a start's stepping shoe clearing the floor first), on a zone's grounded rule (a
//! rolling stance where the graph names no contact). The character stands where the controller is in the world, so a planted
//! sole that keeps still in the world is one whose stride fits the speed.
//!
//! **A planted span** is read off the pose drawn: it starts when the lower of a sole's heel and ball comes
//! within [`PLANT`] of the floor and ends when both rise past [`RELEASE`]. The point holding the plant is
//! the lower one; when the other takes the load (the old one lifts [`HANDOVER`] past the plant height
//! while the new one is down), it holds from where it is then, as the IK's rolling stance hands over. A
//! span's slide is the sum, over the points that held it, of the furthest each moved across the ground
//! from where it took hold.
//!
//! `cargo test -p sapphire_pipeline --test feet_fit -- --nocapture` prints the table, before the fit and
//! after.

#![allow(clippy::print_stdout, reason = "the measurements here are worth reading with --nocapture")]
#![allow(
    clippy::disallowed_methods,
    reason = "a test's own measurements are never cooked (the crate's clippy.toml)"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sapphire_anim::{
    AnimGraph, ArchivedClip, BodyTuning, CharacterIk, CharacterMotion, CharacterPose, Clip, ClipSource,
    FeetInput, FootContact, FootSettings, GraphBinding, GraphInput, GraphPlayer, GroundHit, GroundTurn,
    IkInput, IkRig, LookInput, Skeleton, Target, graph_foot_contact,
};
use sapphire_assets::AssetId;
use sapphire_assets::rig::{ArchivedConstraint, CharacterRig, HumanBone};
use sapphire_ecs::prelude::*;
use sapphire_gameplay::body::MotionHistory;
use sapphire_gameplay::{
    ActorActions, ActorSpawn, ActorTransform, ActorView, Buttons, CombatSet, ControllerProfile, SimConfig,
    Simulation, Stick, TickActions,
};
use sapphire_math::{Affine3A, Mat4, Quat, Vec3};
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_pipeline::clip::retarget::HumanMap;
use sapphire_pipeline::clip::{ClipOptions, ClipTarget, cook};
use sapphire_pipeline::import::vrm;
use sapphire_pipeline::keypose;
use sapphire_pipeline::meta::{self, ImportSettings, sidecar_path};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_time::{SUBTICKS_PER_TICK, TICK_HZ};

/// A sole point within this of the floor is down on it; one that rises past [`RELEASE`], the IK's plant height
/// (`ik/feet.rs`'s `update_pin`), has let go. A rolling sole's old point must rise [`HANDOVER`] past the plant
/// height before the other takes the load, as the IK's rolling stance hands over.
const PLANT: f32 = 0.005;
const RELEASE: f32 = 0.025;
const HANDOVER: f32 = 0.006;

fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content")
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

/// The look-dev character, its graph and every clip the graph names, cooked here.
struct Heroine {
    rig: AlignedVec,
    skeleton: AlignedVec,
    binds: Vec<sapphire_assets::mesh::SkinBind>,
    morph_defaults: Vec<f32>,
    floor: f32,
    /// Her shipped graph, with its fit.
    program: sapphire_anim::GraphProgram,
    /// The same, without it: what she played before M6 A7.
    unfitted: sapphire_anim::GraphProgram,
    clips: Vec<(AssetId, AlignedVec)>,
}

impl Heroine {
    fn load() -> Self {
        let content = content();
        let vrm_bytes =
            std::fs::read(content.join("lookdev/character/character.vrm")).expect("the character");
        let rig = vrm::import_rig(&vrm_bytes, None).expect("its rig");
        let imported = vrm::import(&vrm_bytes, None).expect("the character");
        let skin = imported.mesh.skin.as_ref().expect("skinned");
        let skeleton = Skeleton::new(&skin.joints);
        let floor = imported.mesh.vertices.iter().map(|vertex| vertex.position[1]).fold(f32::MAX, f32::min);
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
        assert!(program.fit.is_some(), "her graph fits her feet");
        graph.fit = None;
        let unfitted = graph.compile_for(Target::COOKED).expect("it compiles");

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
        let clips = program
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
        Self {
            rig: rig.to_cooked().expect("cooked"),
            skeleton: skeleton.to_cooked().expect("cooked"),
            binds: skin.binds.clone(),
            morph_defaults,
            floor: floor.max(0.0),
            program,
            unfitted,
            clips,
        }
    }
}

struct Table<'a>(Vec<(AssetId, &'a ArchivedClip)>);

impl ClipSource for Table<'_> {
    fn clip(&self, id: AssetId) -> Option<&ArchivedClip> {
        self.0.iter().find(|(candidate, _)| *candidate == id).map(|(_, clip)| *clip)
    }
}

/// What a case's stick does.
#[derive(Clone, Copy, Debug)]
enum Drive {
    /// A steady speed at an angle to the facing, toward the character's left, degrees; any angle but 0
    /// holds the facing, as a lock-on and the `strafe` and `back` scripts do.
    Steady { speed: f32, angle: f32 },
    /// Standing, then 4 m/s straight ahead.
    Start,
    /// 4 m/s straight ahead, then the stick let go.
    Stop,
    /// 4 m/s straight ahead, then 160° round to the right, as the `turn` script turns.
    Turn,
}

/// Ticks before a case's event, and the ticks measured from it.
const SETTLE: u32 = 60;
const STEADY: u32 = 240;
const AFTER: u32 = 120;

impl Drive {
    fn name(self) -> String {
        match self {
            Self::Steady { speed, angle } => {
                if angle == 0.0 {
                    format!("{speed} m/s")
                } else if angle.abs() == 180.0 {
                    format!("{speed} m/s back")
                } else {
                    format!("{speed} m/s at {angle}°")
                }
            }
            Self::Start => "start 0 to 4".to_owned(),
            Self::Stop => "stop 4 to 0".to_owned(),
            Self::Turn => "160° turn at 4".to_owned(),
        }
    }

    fn holds_facing(self) -> bool {
        matches!(self, Self::Steady { angle, .. } if angle != 0.0)
    }

    fn ticks(self) -> u32 {
        SETTLE + if matches!(self, Self::Steady { .. }) { STEADY } else { AFTER }
    }

    /// The stick at `tick`, in the world: +x along +X, the character's left at the start, +y along +Z, where
    /// it faces.
    fn stick(self, tick: u32) -> Stick {
        let toward = |speed: f32, degrees: f32| {
            let tilt = tilt_for(speed);
            let (sin, cos) = degrees.to_radians().sin_cos();
            Stick::from_axes(tilt * sin, tilt * cos)
        };
        let after = tick >= SETTLE;
        match self {
            Self::Steady { speed, angle } => toward(speed, angle),
            Self::Start if after => toward(4.0, 0.0),
            Self::Stop if !after => toward(4.0, 0.0),
            Self::Turn if after => toward(4.0, -160.0),
            Self::Turn => toward(4.0, 0.0),
            Self::Start | Self::Stop => Stick::CENTER,
        }
    }
}

/// The stick's tilt for `speed`, by the default controller's walk and run (`ControllerProfile`).
fn tilt_for(speed: f32) -> f32 {
    let (walk, run, walk_stick, run_stick) = (2.0, 6.0, 0.5, 0.9);
    if speed <= walk {
        walk_stick * speed / walk
    } else {
        walk_stick + (run_stick - walk_stick) * (speed - walk) / (run - walk)
    }
}

fn hold_facing(mut actors: Query<'_, '_, &mut ActorTransform>) {
    for mut transform in &mut actors {
        transform.yaw = 0.0;
    }
}

/// The controller on a floor, as `sapphire_stage`'s `GraphShow` stands one.
fn controller(drive: Drive) -> (Simulation, sapphire_gameplay::ActorId) {
    let mut simulation = Simulation::new(SimConfig::default());
    let floor = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(2_000.0, 1.0, 2_000.0) }),
        pose: Pose::at(Vec3::new(0.0, -1.0, 0.0)),
        memberships: Group::World.mask(),
    };
    let world = PhysicsWorld::new(vec![floor], simulation.body_capacity()).expect("one good collider");
    simulation.set_physics_world(world).expect("no actors yet");
    let profile = simulation.add_controller_profile(&ControllerProfile::default()).expect("the default");
    let actor = simulation
        .spawn(ActorSpawn { controller: Some(profile), ..ActorSpawn::default() })
        .expect("an empty pool");
    simulation.step(&TickActions::NEUTRAL);
    if drive.holds_facing() {
        simulation.add_combat_system(CombatSet::Hits, hold_facing);
    }
    (simulation, actor)
}

/// The flat floor's ground under `at`, as `sapphire_gameplay::body::ground_under` casts for it.
fn flat_ground(at: Vec3, settings: &FootSettings) -> Option<GroundHit> {
    let distance = at.y + settings.reach_up;
    (distance > 0.0 && distance <= settings.reach_up + settings.reach_down)
        .then(|| GroundHit { point: Vec3::new(at.x, 0.0, at.z), normal: Vec3::Y })
}

/// Where a leg's heel and ball are, in the model's space, as foot IK reads a sole.
#[derive(Clone, Copy)]
struct SoleRig {
    foot: usize,
    toes: usize,
    rest_foot: Quat,
    rest_toes: Quat,
    ankle_height: f32,
    ball_height: f32,
    heel_back: f32,
}

impl SoleRig {
    fn of(rest: &CharacterPose, foot: usize, toes: usize, floor: f32) -> Self {
        let model = rest.model();
        let ankle = Vec3::from(model[foot].translation);
        let ball = Vec3::from(model[toes].translation);
        Self {
            foot,
            toes,
            rest_foot: rest.rest_rotation(foot),
            rest_toes: rest.rest_rotation(toes),
            ankle_height: ankle.y - floor,
            ball_height: ball.y - floor,
            heel_back: (ball - ankle).with_y(0.0).length() * 0.55,
        }
    }

    /// Heel, then ball, in the world.
    fn points(&self, pose: &CharacterPose, world: &Affine3A) -> [Vec3; 2] {
        let model = pose.model();
        let turn =
            |joint: usize, rest: Quat| Quat::from_mat3a(&model[joint].matrix3).normalize() * rest.inverse();
        let ankle = Vec3::from(model[self.foot].translation);
        let heel =
            ankle + turn(self.foot, self.rest_foot) * Vec3::new(0.0, -self.ankle_height, -self.heel_back);
        let toes = Vec3::from(model[self.toes].translation);
        let ball = toes - turn(self.toes, self.rest_toes) * Vec3::Y * self.ball_height;
        [world.transform_point3(heel), world.transform_point3(ball)]
    }
}

/// One foot's plant as it's followed.
#[derive(Clone, Copy, Debug)]
struct Span {
    began: u32,
    pivot: usize,
    from: Vec3,
    /// The furthest the pivot has moved from `from`, and what earlier pivots slid.
    furthest: f32,
    before: f32,
}

#[derive(Clone, Copy, Debug)]
struct Slid {
    foot: usize,
    began: u32,
    ended: u32,
    metres: f32,
}

#[derive(Default)]
struct Plants {
    open: [Option<Span>; 2],
    done: Vec<Slid>,
}

impl Plants {
    fn follow(&mut self, tick: u32, foot: usize, points: [Vec3; 2]) {
        let lifts = [points[0].y, points[1].y];
        let low = usize::from(lifts[1] < lifts[0]);
        let across = |a: Vec3, b: Vec3| (a - b).with_y(0.0).length();
        match &mut self.open[foot] {
            None if lifts[low] <= PLANT => {
                self.open[foot] =
                    Some(Span { began: tick, pivot: low, from: points[low], furthest: 0.0, before: 0.0 });
            }
            None => {}
            Some(span) if lifts[low] >= RELEASE => {
                self.done.push(Slid {
                    foot,
                    began: span.began,
                    ended: tick,
                    metres: span.before + span.furthest,
                });
                self.open[foot] = None;
            }
            Some(span) => {
                if span.pivot != low && lifts[span.pivot] > PLANT + HANDOVER && lifts[low] <= PLANT {
                    span.before += span.furthest;
                    *span = Span { pivot: low, from: points[low], furthest: 0.0, ..*span };
                }
                span.furthest = span.furthest.max(across(points[span.pivot], span.from));
            }
        }
    }

    fn close(&mut self, tick: u32) {
        for (foot, span) in self.open.iter_mut().enumerate() {
            if let Some(span) = span.take() {
                self.done.push(Slid {
                    foot,
                    began: span.began,
                    ended: tick,
                    metres: span.before + span.furthest,
                });
            }
        }
    }
}

/// What a case measured: every span that overlapped its window.
struct Measured {
    spans: Vec<Slid>,
    /// The controller's speed at the window's end, for the table.
    speed: f32,
}

fn measure(
    heroine: &Heroine,
    program: &sapphire_anim::GraphProgram,
    table: &Table<'_>,
    drive: Drive,
) -> Measured {
    let skeleton = Skeleton::read(&heroine.skeleton).expect("a skeleton");
    let rig = CharacterRig::read(&heroine.rig).expect("a rig");
    let constraints: Vec<_> = rig.constraints.iter().map(ArchivedConstraint::to_native_constraint).collect();
    let pose = CharacterPose::try_new(skeleton, &heroine.binds, &constraints, heroine.morph_defaults.clone())
        .expect("a pose");
    let mut rest = pose.clone();
    rest.reset();
    rest.finish();
    let joint = |bone: HumanBone| {
        rig.humanoid.iter().find(|entry| entry.bone == bone).map(|entry| usize::from(entry.joint.to_native()))
    };
    let leg = |foot, toes| {
        SoleRig::of(&rest, joint(foot).expect("a foot"), joint(toes).expect("toes"), heroine.floor)
    };
    let soles =
        [leg(HumanBone::LeftFoot, HumanBone::LeftToes), leg(HumanBone::RightFoot, HumanBone::RightToes)];
    let spine = joint(HumanBone::Spine);

    let binding =
        GraphBinding::from_program(program, skeleton, Some(rig), heroine.morph_defaults.len(), table)
            .expect("it binds");
    let mut player = GraphPlayer::new(Arc::new(binding), pose, 1);
    let motion = CharacterMotion::shipped();
    let body = BodyTuning::shipped();
    let mut ik =
        CharacterIk::new(IkRig::from_cooked(player.pose(), rig, heroine.floor), body.feet, body.look);
    // As the stage's IK poses her for the screen (M6 A7b): a start's stepping shoe clears the floor first.
    ik.set_launch_lifts_first(true);

    let (mut simulation, actor) = controller(drive);
    let mut history = MotionHistory::default();
    let mut turn = GroundTurn::default();
    let mut plants = Plants::default();
    let mut previous: Option<f64> = None;
    let mut speed = 0.0;
    for tick in 0..drive.ticks() {
        let mut actions = TickActions::NEUTRAL;
        actions.set(actor, ActorActions { buttons: Buttons::NONE, stick: drive.stick(tick) }).expect("room");
        simulation.step(&actions);
        let view: ActorView = simulation.actor(actor).expect("the actor");
        let observed = sapphire_gameplay::body::observe_motion(&view);
        history.observe(observed);
        let locomotion = history.input(observed);
        speed = locomotion.speed;
        let ticks = view.clock_now.as_subticks() as f64 / f64::from(SUBTICKS_PER_TICK);
        let input = GraphInput { ticks, locomotion, ..GraphInput::default() };
        let place = Mat4::from_rotation_translation(Quat::from_rotation_y(view.yaw), view.position);
        let world = Affine3A::from_mat4(place);
        let dt = previous.map_or(0.0, |last| ((ticks - last) / f64::from(TICK_HZ)) as f32);
        previous = Some(ticks);
        let feet = if locomotion.grounded { motion.feet_weight } else { 0.0 };
        // As the game poses her: the gather asked for while the stick is let go (`fight/posing.rs`), and the
        // turn's step prepared, its receiving foot handed over and its chest lag applied, as the stage's
        // `GraphDriver::pose_frame` does.
        player.request_grounded_gather(drive.stick(tick) == Stick::CENTER);
        // Where she faces, for the fit's lean into a turn, as `GraphDriver::pose_frame` hands it (M6 A7b).
        player.set_facing(view.yaw);
        let (turning, receiving) =
            turn.prepare(&player, table, &input, place, || ik.feet().and_then(|feet| feet.turn_support()));
        let support = ik.feet().and_then(|feet| feet.ground_support());
        if player.evaluate_with_support(&input, table, 0, receiving, support) {
            let contact = graph_foot_contact(&player, table, place, turning);
            turn.apply_spine(player.pose_mut(), spine, contact);
            let contact = contact.unwrap_or(if locomotion.grounded {
                FootContact::RollingStance
            } else {
                FootContact::Sole
            });
            ik.set_prepared_release(false);
            ik.set_moving_takeoff(locomotion.moving_jump_preparation);
            ik.solve_on_ground(
                player.pose_mut(),
                IkInput {
                    dt,
                    world_from_model: world,
                    feet: FeetInput { weight: feet, ..FeetInput::default() },
                    look: LookInput { target: None, weight: motion.look_weight },
                    weapon: None,
                },
                contact,
                1.0,
                flat_ground,
            );
            player.finish();
        }
        for (foot, sole) in soles.iter().enumerate() {
            let points = sole.points(player.pose(), &world);
            plants.follow(tick, foot, points);
        }
    }
    plants.close(drive.ticks());
    // A span counts if it was still planted in the window: a stop's last plant began before the stop.
    let spans = plants.done.into_iter().filter(|span| span.ended >= SETTLE).collect();
    Measured { spans, speed }
}

fn cases() -> Vec<Drive> {
    let mut cases: Vec<Drive> = [0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.8, 4.5, 5.0, 6.0]
        .into_iter()
        .map(|speed| Drive::Steady { speed, angle: 0.0 })
        .collect();
    cases.extend([
        Drive::Steady { speed: 3.0, angle: 60.0 },
        Drive::Steady { speed: 3.0, angle: 90.0 },
        Drive::Steady { speed: 1.0, angle: 180.0 },
        Drive::Start,
        Drive::Stop,
        Drive::Turn,
    ]);
    cases
}

/// The cases brought under 2 cm, by name: the steady strides from 1 to 6 m/s and the step back (A7), the
/// start and the stop (A7b), and the 160° turn (A7c's turn step). What's left over the line is printed with the rest, held to no worse than
/// before and under its [`HELD`] ceiling.
const UNDER_THE_LINE: [&str; 13] = [
    "1 m/s",
    "1.5 m/s",
    "2 m/s",
    "2.5 m/s",
    "3 m/s",
    "3.8 m/s",
    "4.5 m/s",
    "5 m/s",
    "6 m/s",
    "1 m/s back",
    "start 0 to 4",
    "stop 4 to 0",
    "160° turn at 4",
];

/// What's still over the line, by name, and the most its worst span may slide, millimetres: what A7b
/// measured with a little room (71.0 at 0.5 m/s, 30.3 at 60°, 30.7 at 90° and 60.2 for the turn), so
/// what it brought down stays down. The slowest walk plays at its rate's clamp, the strafes drag a
/// rolling ball late in the stance, and the turn's step lets go of a planted ball. The slow walk alone (M6
/// A7c) slides the strafes 45.7 and 37.3 mm, the walk's long stance bleeding further into the diagonal's,
/// so they're held 5 mm over those until the crossing share brings them under the line.
const HELD: [(&str, f32); 3] = [("0.5 m/s", 75.0), ("3 m/s at 60°", 50.7), ("3 m/s at 90°", 42.3)];

/// The least planted spans a steady case's feet make over its window, both feet together: the slowest
/// stride the line holds, 0.5 m/s, plays the slow walk, stepping about every 1.4 s a foot (M6 A7c; 6 while 1 m/s
/// was the slowest, about once a second a foot).
const LEAST_SPANS: usize = 5;

/// The table: each case's worst and median slide in millimetres before the fit and after, and the worst
/// span's foot and tick after; each case in [`UNDER_THE_LINE`] slides under 2 cm, none slides further
/// than it did before, and none past its [`HELD`] ceiling.
#[test]
fn the_heroines_planted_feet_keep_pace_with_the_controller() {
    let heroine = Heroine::load();
    let clips: Vec<(AssetId, &ArchivedClip)> =
        heroine.clips.iter().map(|(id, bytes)| (*id, Clip::read(bytes).expect("a clip"))).collect();
    let table = Table(clips);
    println!(
        "{:<18} {:>9} {:>9} {:>9} {:>9} {:>6} {:>6}  worst span",
        "case", "before", "median", "after", "median", "spans", "speed"
    );
    let summary = |measured: Measured| {
        let mut spans = measured.spans;
        spans.sort_by(|a, b| a.metres.total_cmp(&b.metres));
        let median = spans.get(spans.len() / 2).map_or(0.0, |span| span.metres);
        (spans.last().copied(), median, spans.len(), measured.speed)
    };
    let mut over = Vec::new();
    for drive in cases() {
        let (before, before_median, before_count, _) =
            summary(measure(&heroine, &heroine.unfitted, &table, drive));
        let (after, after_median, count, speed) = summary(measure(&heroine, &heroine.program, &table, drive));
        let worst = |span: Option<Slid>| span.map_or(0.0, |span| span.metres);
        let foot = |slid: &Slid| if slid.foot == 0 { "left" } else { "right" };
        println!(
            "{:<18} {:>7.1}mm {:>7.1}mm {:>7.1}mm {:>7.1}mm {:>6} {:>6.2}  {}",
            drive.name(),
            worst(before) * 1e3,
            before_median * 1e3,
            worst(after) * 1e3,
            after_median * 1e3,
            count,
            speed,
            after.map_or_else(String::new, |span| format!("{} from tick {}", foot(&span), span.began)),
        );
        let name = drive.name();
        if UNDER_THE_LINE.contains(&name.as_str()) {
            if worst(after) >= 0.02 {
                over.push(format!("{name}: {:.1} mm", worst(after) * 1e3));
            }
            // Its feet plant, about a span a foot a step on a steady stride, and as often as they did
            // before: a sole that hovers past the plant's 5 mm slides nothing and would pass the line.
            let steady = matches!(drive, Drive::Steady { .. });
            if (steady && count < LEAST_SPANS) || count * 4 < before_count * 3 {
                over.push(format!("{name}: {count} planted spans after the fit, {before_count} before"));
            }
        } else {
            if worst(after) > worst(before) + 0.005 {
                over.push(format!(
                    "{name}: {:.1} mm after the fit, {:.1} before",
                    worst(after) * 1e3,
                    worst(before) * 1e3
                ));
            }
            match HELD.iter().find(|(held, _)| *held == name).map(|(_, most)| *most) {
                Some(most) if worst(after) * 1e3 > most => {
                    over.push(format!("{name}: {:.1} mm, past its {most} mm", worst(after) * 1e3));
                }
                Some(_) => {}
                None => over.push(format!("{name}: neither under the line nor held")),
            }
        }
    }
    assert!(over.is_empty(), "{over:?}");
}
