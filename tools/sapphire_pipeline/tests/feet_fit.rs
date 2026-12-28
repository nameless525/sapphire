//! How far the heroine's planted feet slide over the ground (M6 A7, A7b, A7c), with no GPU and no cook read:
//! the look-dev character and her key-pose clips cooked here in memory as the cooker cooks them, her shipped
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
            ik.set_launch_speed_before(player.launch_speed_before());
            ik.set_airborne(!locomotion.grounded);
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
    let mut cases: Vec<Drive> = [0.5, 0.75, 1.0, 1.5, 2.0, 2.25, 2.5, 3.0, 3.8, 4.5, 5.0, 6.0]
        .into_iter()
        .map(|speed| Drive::Steady { speed, angle: 0.0 })
        .collect();
    cases.extend([
        Drive::Steady { speed: 3.0, angle: 60.0 },
        Drive::Steady { speed: 3.0, angle: 90.0 },
        Drive::Steady { speed: 3.0, angle: 30.0 },
        Drive::Steady { speed: 3.0, angle: 45.0 },
        Drive::Steady { speed: 0.5, angle: 90.0 },
        Drive::Steady { speed: 1.0, angle: 90.0 },
        Drive::Steady { speed: 1.0, angle: 180.0 },
        Drive::Start,
        Drive::Stop,
        Drive::Turn,
    ]);
    cases
}

/// What's still over the line, off the cases the plan names, by name, and the most its worst span may
/// slide, millimetres (M6 A7c): each its head's number and 5 mm, so a regression past a few millimetres
/// turns it red and another machine's rounding doesn't (3 m/s at 30° 76.1, at 45° 74.0; walking sideways at
/// 0.5 m/s 224.2 and at 1 m/s 149.1; at A7c's base, bc06e2344, 80.0, 74.0, 387.8 and 190.0). A strafe
/// between ahead and the diagonal mixes the forward gaits' long stance with the diagonal's short one, and a
/// slow one sideways plays the diagonal near its rate's clamp; the clip cap leaves one more sample, and
/// walking diagonals take two (the cap's open question in m6-plan's deferred list).
const HELD: [(&str, f32); 4] =
    [("3 m/s at 30°", 81.1), ("3 m/s at 45°", 79.0), ("0.5 m/s at 90°", 229.2), ("1 m/s at 90°", 154.1)];

/// The least planted spans each foot makes over a case's window: on a steady stride, two at 0.5 m/s, where
/// the slow end's walk steps about every 1.4 s a foot, and three from 1 m/s; one through a start, a stop
/// or a turn.
fn least_spans_a_foot(drive: Drive) -> usize {
    match drive {
        Drive::Steady { speed, .. } if speed < 1.0 => 2,
        Drive::Steady { .. } => 3,
        _ => 1,
    }
}

/// The table: each case's worst and median slide in millimetres before the fit and after, the planted
/// spans, each foot's planted ticks within the window (printed, not asserted), and the worst span's foot
/// and tick after. Every case slides under 2 cm, but what [`HELD`] holds under its ceiling: the steady
/// strides from 1 to 6 m/s and the step back (A7), the start and the stop (A7b), and the slow end, the
/// strides between, both strafes and the 160° turn (A7c). On every case, each foot plants at least its
/// floor ([`least_spans_a_foot`]) and three quarters of the fit-off run's spans; where the fit-off run
/// shuffles, its spans few and long (0.5 m/s, the strafes, walking sideways), three quarters of them is
/// merely the looser of the two, and the floor binds.
#[test]
fn the_heroines_planted_feet_keep_pace_with_the_controller() {
    let heroine = Heroine::load();
    let clips: Vec<(AssetId, &ArchivedClip)> =
        heroine.clips.iter().map(|(id, bytes)| (*id, Clip::read(bytes).expect("a clip"))).collect();
    let table = Table(clips);
    println!(
        "{:<18} {:>9} {:>9} {:>9} {:>9} {:>6} {:>7} {:>6}  worst span",
        "case", "before", "median", "after", "median", "spans", "planted", "speed"
    );
    let mut over = Vec::new();
    for drive in cases() {
        let window = SETTLE..drive.ticks();
        let summary = |measured: Measured| {
            let mut spans = measured.spans;
            spans.sort_by(|a, b| a.metres.total_cmp(&b.metres));
            let median = spans.get(spans.len() / 2).map_or(0.0, |span| span.metres);
            let a_foot = |foot: usize| spans.iter().filter(|span| span.foot == foot).count();
            // Each foot's planted ticks within the window, left and right: what the footsteps hear. Printed
            // for the table, not asserted: the spans' count below is what holds a hovering foot.
            let planted = |foot: usize| -> u32 {
                spans
                    .iter()
                    .filter(|span| span.foot == foot)
                    .map(|span| span.ended.min(window.end).saturating_sub(span.began.max(window.start)))
                    .sum()
            };
            (spans.last().copied(), median, [a_foot(0), a_foot(1)], measured.speed, [planted(0), planted(1)])
        };
        let (before, before_median, before_spans, _, _) =
            summary(measure(&heroine, &heroine.unfitted, &table, drive));
        let (after, after_median, spans, speed, planted) =
            summary(measure(&heroine, &heroine.program, &table, drive));
        let worst = |span: Option<Slid>| span.map_or(0.0, |span| span.metres);
        let foot = |slid: &Slid| if slid.foot == 0 { "left" } else { "right" };
        println!(
            "{:<18} {:>7.1}mm {:>7.1}mm {:>7.1}mm {:>7.1}mm {:>6} {:>7} {:>6.2}  {}",
            drive.name(),
            worst(before) * 1e3,
            before_median * 1e3,
            worst(after) * 1e3,
            after_median * 1e3,
            format!("{}/{}", spans[0], spans[1]),
            format!("{}/{}", planted[0], planted[1]),
            speed,
            after.map_or_else(String::new, |span| format!("{} from tick {}", foot(&span), span.began)),
        );
        let name = drive.name();
        match HELD.iter().find(|(held, _)| *held == name).map(|(_, most)| *most) {
            Some(most) if worst(after) * 1e3 > most => {
                over.push(format!("{name}: {:.1} mm, past its {most} mm", worst(after) * 1e3));
            }
            Some(_) => {}
            None if worst(after) >= 0.02 => over.push(format!("{name}: {:.1} mm", worst(after) * 1e3)),
            None => {}
        }
        // Each foot plants at least its floor and three quarters of the fit-off run's spans: a sole that
        // hovers past the plant's 5 mm slides nothing and would pass the line.
        for side in 0..2 {
            if spans[side] < least_spans_a_foot(drive) || spans[side] * 4 < before_spans[side] * 3 {
                over.push(format!(
                    "{name}: foot {side} planted {} spans after the fit, {} before",
                    spans[side], before_spans[side]
                ));
            }
        }
    }
    assert!(over.is_empty(), "{over:?}");
}

/// Her cooked gaits land each foot once a loop (M6 A6's second review), as footsteps read their markers: her
/// forward gaits land the left heel at the loop's seam, which the cook leaves unmarked (its markers start at
/// tick 1), so footsteps read a `Down` at tick 0 where a looping track starts planted and its last marker is
/// `Up`. `-- --nocapture` prints each gait's counts, the cook's own and as read.
#[test]
fn her_cooked_gaits_land_each_foot_once_a_loop() {
    use sapphire_assets::clip::{ArchivedMarker, Marker};
    use sapphire_assets::rig::HumanBone;

    let heroine = Heroine::load();
    let mut wrong = Vec::new();
    for gait in ["walk_slow", "walk", "jog", "run", "walk_back", "strafe_left", "strafe_right"] {
        let id = heroine.program.clips.iter().find(|clip| clip.name == gait).expect("her gait").id;
        let (_, bytes) = heroine.clips.iter().find(|(found, _)| *found == id).expect("cooked");
        let clip = Clip::read(bytes).expect("a clip");
        for foot in [HumanBone::LeftFoot, HumanBone::RightFoot] {
            let track = clip.contacts.iter().find(|track| track.foot == foot).expect("a track for each foot");
            let cooked = track.markers.iter().filter(|found| found.marker == ArchivedMarker::Down).count();
            let read = sapphire_anim::graph::foot_markers(track, true)
                .filter(|&(_, marker)| marker == Marker::Down)
                .count();
            println!(
                "{gait:<13} {foot:?}: {cooked} Down cooked, {read} read, planted at its start: {}",
                track.planted
            );
            if read != 1 {
                wrong.push(format!("{gait} {foot:?}: {read}"));
            }
        }
    }
    assert!(wrong.is_empty(), "a foot not landing once a loop: {wrong:?}");
}

/// Prints each of her landing shots' and step-publishing moves' foot tracks (M6 A6's third review): whether
/// the foot starts planted, and each marker at its tick. `-- --nocapture --ignored` shows it.
#[test]
#[ignore = "a print"]
fn print_her_landing_and_move_tracks() {
    use sapphire_assets::clip::ArchivedMarker;

    let heroine = Heroine::load();
    for name in [
        "jump_prepare",
        "air",
        "air_run",
        "land",
        "land_move",
        "land_run",
        "land_accel",
        "light_1",
        "light_2",
        "skill",
        "mantle_low",
        "mantle_high",
        "vault",
    ] {
        let Some(id) = heroine.program.clips.iter().find(|clip| clip.name == name).map(|clip| clip.id) else {
            println!("{name}: not in her graph");
            continue;
        };
        let (_, bytes) = heroine.clips.iter().find(|(found, _)| *found == id).expect("cooked");
        let clip = Clip::read(bytes).expect("a clip");
        for track in clip.contacts.iter() {
            let markers: Vec<String> = track
                .markers
                .iter()
                .map(|found| {
                    let kind = if found.marker == ArchivedMarker::Down { "Down" } else { "Up" };
                    format!("{kind}@{}", found.tick.to_native())
                })
                .collect();
            println!(
                "{name:<12} {:?} {} ticks: planted {}, {}",
                track.foot,
                clip.duration() * TICK_HZ as f32,
                track.planted,
                markers.join(" ")
            );
        }
    }
}

/// A landing as `humanoid::Script::jump` scripts one, `per` ticks a frame: standing, up to `speed`, preparing,
/// `air` frames airborne, landing at `land` m/s, then `after` frames on at it; with the ticks it starts preparing
/// and touches down at.
fn landing_inputs(
    (speed, departure, land): (f32, f32, f32),
    air: usize,
    after: usize,
    per: f64,
) -> (Vec<GraphInput>, f64, f64) {
    use sapphire_anim::LocomotionInput;
    let still = LocomotionInput {
        speed: 0.0,
        direction: 0.0,
        grounded: true,
        landed: false,
        preparing_jump: false,
        moving_jump_preparation: None,
        departure_speed: None,
        touchdown_forward_speed: None,
        traversal: sapphire_assets::graph::v2::TraversalMode::None,
    };
    let moving = |speed: f32| LocomotionInput { speed, ..still };
    let mut frames = Vec::new();
    frames.extend(std::iter::repeat_n(still, 10));
    frames.extend((1..=10).map(|frame| moving(speed * frame as f32 / 10.0)));
    let takeoff = frames.len() as f64 * per + 1.0;
    frames.extend((0..4).map(|frame| LocomotionInput {
        preparing_jump: true,
        moving_jump_preparation: (speed > 0.0).then_some(frame as f32 / 4.0),
        ..moving(speed)
    }));
    frames.extend(std::iter::repeat_n(
        LocomotionInput { grounded: false, departure_speed: Some(departure), ..moving(speed) },
        air,
    ));
    let touchdown = frames.len() as f64 * per + 1.0;
    frames.push(LocomotionInput {
        landed: true,
        touchdown_forward_speed: Some(land),
        departure_speed: Some(departure),
        ..moving(land)
    });
    frames.extend(std::iter::repeat_n(moving(land), after));
    let inputs = frames
        .into_iter()
        .enumerate()
        .map(|(frame, locomotion)| GraphInput {
            ticks: frame as f64 * per + 1.0,
            locomotion,
            ..GraphInput::default()
        })
        .collect();
    (inputs, takeoff, touchdown)
}

/// Her player on her shipped graph and cooked clips, as `measure` binds it, with no IK.
fn her_player(heroine: &Heroine, table: &Table<'_>) -> GraphPlayer {
    let skeleton = Skeleton::read(&heroine.skeleton).expect("a skeleton");
    let rig = CharacterRig::read(&heroine.rig).expect("a rig");
    let constraints: Vec<_> = rig.constraints.iter().map(ArchivedConstraint::to_native_constraint).collect();
    let pose = CharacterPose::try_new(skeleton, &heroine.binds, &constraints, heroine.morph_defaults.clone())
        .expect("a pose");
    let binding = GraphBinding::from_program(
        &heroine.program,
        skeleton,
        Some(rig),
        heroine.morph_defaults.len(),
        table,
    )
    .expect("it binds");
    GraphPlayer::new(Arc::new(binding), pose, 1)
}

/// Her real landing's footsteps (M6 A6's third to fifth rounds), on her cooked shots through her shipped graph,
/// recorded from the jump's preparation: nothing sounds in the air; the foot her shots start planted on sounds on
/// the touchdown's frame; the plant the landing hands over to `ground` on (three ticks in below run speed) sounds
/// once, not never; and each foot sounds after the touchdown. Landing at 1.0 to 6.0 m/s, `land_run` weighed in
/// from a run, and with catches that gain speed (`land_accel` weighed in), every footstep from the touchdown to a
/// second on alternates feet: a plant lost or sent twice shows as one foot twice running. A landing into a stop
/// plays its landing out at two ticks a frame, pinned to L0 R6 L14 from 3 m/s and L0 R8 L14 from 5; at one it
/// hands over to the footless idle at tick 3 and sounds its touchdown alone, a limit `GraphPlayer::events` names.
/// Each case is played at one tick a frame and at two (30 fps): between `land_move`'s and
/// `land_run`'s fades her left sounded again at the hand-over until a landing's shots paired their plants by order
/// and a state left carried only a plant it would pass within the frame. The catch from 0.6 m/s to 5.0 is the
/// limit `GraphPlayer::events` names, its right sent again by the gait the hand-over's phase match starts: that one
/// pair, and only it, may repeat, on ticks 4 and 18 at both rates. Every 0.05 m/s from 1.2 to 2.2 is landed too,
/// where her slow landings' right is carried at the hand-over or not. `-- --nocapture` prints each case.
#[test]
fn her_cooked_landing_steps_each_foot_once() {
    let heroine = Heroine::load();
    let table = Table(
        heroine.clips.iter().map(|(id, bytes)| (*id, Clip::read(bytes).expect("a clip"))).collect::<Vec<_>>(),
    );
    let mut cases: Vec<(f32, f32, f32)> =
        (0..=25).map(|step| 1.0 + step as f32 * 0.2).map(|v| (v, v, v)).collect();
    // Every 0.05 m/s from 1.2 to 2.2, where her slow landings' right is carried at the hand-over or not.
    cases.extend((0..=20).map(|step| 120 + 5 * step).filter(|cents| cents % 20 != 0).map(|cents| {
        let v = cents as f32 / 100.0;
        (v, v, v)
    }));
    // Departures under 2.2 m/s touching down over 4.8: the accelerating catch.
    cases.extend([(1.0, 1.0, 5.6), (0.6, 0.6, 5.0), (2.0, 2.0, 4.9)]);
    // Landing into a stop, the stick let go at the touchdown.
    cases.extend([(3.0, 3.0, 0.0), (5.0, 5.0, 0.0)]);
    let tenths = |speed: f32| (speed * 10.0).round() as i32;
    let known = |speed: f32, land: f32| (tenths(speed), tenths(land)) == (6, 50);
    let mut wrong = Vec::new();
    for ((speed, departure, land), per) in cases.iter().flat_map(|&case| [(case, 1.0), (case, 2.0)]) {
        let (inputs, takeoff, touchdown) = landing_inputs((speed, departure, land), 12, 60, per);
        let mut player = her_player(&heroine, &table);
        let (mut fired, mut flying) = (Vec::new(), Vec::new());
        for input in &inputs {
            player.evaluate_with_support(input, &table, 0, None, None);
            player.finish();
            for foot in player.events().iter().filter_map(|event| event.foot) {
                if input.ticks >= touchdown {
                    fired.push((input.ticks - touchdown, foot.foot));
                } else if input.ticks >= takeoff && !input.locomotion.grounded {
                    flying.push((input.ticks - touchdown, foot.foot));
                }
            }
        }
        let case = format!("{speed:.1}/{land:.1} at {per} a frame");
        println!(
            "{speed:.1} m/s, landing at {land:.1}, {per} ticks a frame: {fired:?}, in the air {flying:?}"
        );
        if !flying.is_empty() {
            wrong.push(format!("{case}: sounded in the air, {flying:?}"));
        }
        let first = fired.first().map(|&(at, _)| at);
        if first != Some(0.0) {
            wrong.push(format!("{case}: no footstep on the touchdown's frame, first {first:?}"));
        }
        // A stop at one tick a frame hands over to the idle before `land_move`'s right comes down: a limit.
        let stopped = land == 0.0 && per == 1.0;
        if stopped && fired != [(0.0, sapphire_assets::graph::v2::Foot::Left)] {
            wrong.push(format!("{case}: a stop sounds its touchdown alone, not {fired:?}"));
        }
        // At two ticks a frame a stop plays its landing out, and sounds its plants in turn.
        if land == 0.0 && per == 2.0 {
            use sapphire_assets::graph::v2::Foot::{Left, Right};
            let right = if speed == 3.0 { 6.0 } else { 8.0 };
            if fired != [(0.0, Left), (right, Right), (14.0, Left)] {
                wrong.push(format!("{case}: a stop played out sounds L0 R{right} L14, not {fired:?}"));
            }
        }
        for foot in [sapphire_assets::graph::v2::Foot::Left, sapphire_assets::graph::v2::Foot::Right] {
            if !stopped && !fired.iter().any(|&(_, fired)| fired == foot) {
                wrong.push(format!("{case}: {foot:?} never sounded after the touchdown"));
            }
        }
        let twice: Vec<_> = fired.windows(2).filter(|pair| pair[0].1 == pair[1].1).collect();
        let right = sapphire_assets::graph::v2::Foot::Right;
        let allowed = known(speed, land)
            && match twice.as_slice() {
                [[(at, first), (then, second)]] => {
                    (*first, *second) == (right, right) && (*at, *then) == (4.0, 18.0)
                }
                _ => false,
            };
        if !twice.is_empty() && !allowed {
            wrong.push(format!("{case}: one foot twice running, {twice:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Her moves that publish the simulation's `step` (`player.moves.ron`), at their ticks.
const HER_STEPS: [(&str, u16); 6] =
    [("light_1", 11), ("light_2", 11), ("skill", 31), ("mantle_low", 20), ("mantle_high", 30), ("vault", 29)];

/// Within this many ticks of a move's `step`, a marker of her move's clip is that step: her low mantle's right foot
/// lands at 14, six ticks before the move publishes its `step`, a tenth of a second.
const NEAR_STEP: u16 = 8;

/// Each of her moves' `step` (M6 A6's third review) is heard once: while a move whose clip has foot markers shows,
/// her pose judges her feet and the simulation's `step` is silenced, so such a clip lands a foot near the step's
/// tick; a clip with none leaves the simulation's `step` to sound. `-- --nocapture` prints each clip's markers
/// beside its move's `step`.
#[test]
fn her_moves_steps_are_heard_from_a_marker_or_the_simulation() {
    use sapphire_assets::clip::Marker;

    let heroine = Heroine::load();
    let moves = std::fs::read_to_string(content().join("combat/player/player.moves.ron")).expect("her moves");
    let mut wrong = Vec::new();
    for (name, step) in HER_STEPS {
        assert!(moves.contains(&format!("(name: \"step\", at: {step})")), "{name}'s step at {step}");
        let id = heroine.program.clips.iter().find(|clip| clip.name == name).expect("her move's clip").id;
        let (_, bytes) = heroine.clips.iter().find(|(found, _)| *found == id).expect("cooked");
        let clip = Clip::read(bytes).expect("a clip");
        let markers: Vec<(f32, Marker, HumanBone)> = clip
            .contacts
            .iter()
            .flat_map(|track| {
                sapphire_anim::graph::foot_markers(track, false)
                    .map(move |(tick, marker)| (tick, marker, track.foot))
            })
            .collect();
        let downs: Vec<_> = markers.iter().filter(|(_, marker, _)| *marker == Marker::Down).collect();
        let near = downs.iter().any(|(tick, _, _)| (tick - f32::from(step)).abs() <= f32::from(NEAR_STEP));
        let heard = if markers.is_empty() {
            "the simulation's step"
        } else if near {
            "a marker"
        } else {
            "nothing"
        };
        println!("{name:<12} step at {step:>2}: markers {markers:?}, heard from {heard}");
        if !markers.is_empty() && !near {
            wrong.push(format!("{name}: step at {step}, Downs {downs:?}"));
        }
    }
    assert!(wrong.is_empty(), "a move's step silenced with no marker near it: {wrong:?}");
}
