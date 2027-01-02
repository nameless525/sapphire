//! A fight on a scene, with no GPU: what stands where, what fires when, and what it allocates.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use sapphire_anim::{
    ArchivedClip, CharacterPose, Clip, Joint, JointTransform, PackedRotation, RotationTrack, Skeleton,
    VectorRange, VectorTrack,
};
use sapphire_assets::AssetId;
use sapphire_assets::clip::{DEFAULT_RATE, RootMotion, WeightRange, WeightTrack};
use sapphire_assets::mesh::SkinBind;
use sapphire_gameplay::Simulation;
use sapphire_math::{Affine3A, Mat4, Quat, Vec2, Vec3};
use sapphire_render::{CharacterBody, FaceExpression, FramePacket, InstanceId, MeshHandle};
use sapphire_time::TICK_HZ;
use sapphire_vfx::VfxBudget;

use super::*;
use crate::arena::{ArenaGround, ArenaShot};
use crate::timeline;
use sapphire_stage::bodies::ClipPlayer;
use sapphire_stage::lookdev::{self, FigureJoints, Shot, TownMeshes};
use sapphire_stage::scene::{Figure, Greeter, LookDev};
use sapphire_stage::turntable::Turntable;

#[path = "../../../../crates/sapphire_stage/tests/limbed/mod.rs"]
pub(super) mod limbed;
use limbed::limbed;

const HIPS: [f32; 3] = [0.0, 0.8, 0.0];

/// The test's skeleton's: five that its skins are on, and the rest of a body's limbs.
const JOINTS: u32 = 17;

/// Where the heroine's playable kind holds its sword, in the hand's space.
fn socket() -> Mat4 {
    playable::tests::heroine().held.expect("the heroine holds a sword").socket
}

/// A warrior's body and blade, for one whose kind holds a blade.
fn pair(warrior: &Warrior) -> (Entity, Entity) {
    (warrior.body, warrior.blade.expect("it holds a blade"))
}

const BOUNDS: [[f32; 3]; 2] = [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]];

/// A scene and a fight's show on it, which reads as the scene it's on.
pub(super) struct Staged {
    pub(super) scene: Scene,
    pub(super) show: FightShow,
    /// Whether the next packet's fighters are posed already: a frame that poses nobody stands them itself.
    posed: bool,
}

impl FightShow {
    /// Lists and poses the fighters alone, with no simulation behind them.
    pub(super) fn animate_fighters(
        &mut self,
        scene: &mut Scene,
        player: &ClipTable<'_>,
        enemies: &[ClipTable<'_>],
        alpha: f32,
    ) {
        self.sample_timeline(alpha);
        scene.pose_frame(
            self,
            |_, _, _| false,
            |scene, show, list| show.list_fighters(scene, list, (player, enemies), alpha, None),
            |scene, show, listed| show.pose_fighters(scene, listed, (player, enemies), alpha, None),
            |scene, show, frame| show.read_fighters(scene, frame),
        );
    }
}

impl Deref for Staged {
    type Target = Scene;

    fn deref(&self) -> &Scene {
        &self.scene
    }
}

impl DerefMut for Staged {
    fn deref_mut(&mut self) -> &mut Scene {
        &mut self.scene
    }
}

impl Staged {
    pub(super) fn of(scene: Scene) -> Self {
        Self { scene, show: FightShow::default(), posed: false }
    }

    /// A frame's packet, `alpha` of the way between the last two steps, everyone stood where the fight has them if
    /// nobody has posed them since the last.
    pub(super) fn frame_packet(&mut self, alpha: f32, size: Option<(u32, u32)>) -> &FramePacket {
        if !std::mem::take(&mut self.posed) {
            let at = self.show.alpha_of_fighters(alpha);
            self.show.sample_timeline(at);
            self.scene.pose_frame(
                &mut self.show,
                |_, _, _| false,
                |_, show, list| show.list_roots(list, at),
                |_, _, _| {},
                |_, _, _| {},
            );
        }
        self.scene.frame_packet(alpha, size, &mut self.show)
    }

    pub(super) fn follow_simulation(&mut self, sim: &Simulation, cast: &[sapphire_gameplay::ActorId]) {
        self.show.follow_simulation(&mut self.scene, sim, cast);
    }

    pub(super) fn follow_volumes(&mut self, sim: &Simulation, cast: &[sapphire_gameplay::ActorId]) {
        self.show.follow_volumes(&mut self.scene, sim, cast);
    }

    pub(super) fn show_cues(&mut self, sim: &Simulation) {
        self.show.show_cues(&mut self.scene, sim);
    }

    pub(super) fn end_cue_frame(&mut self, dt: f32, view_dt: f32, alpha: f32, rumble: &mut dyn RumbleSink) {
        self.show.end_cue_frame(&mut self.scene, dt, view_dt, alpha, rumble);
    }

    pub(super) fn play_cues(&mut self, budget: VfxBudget) -> Result<(), String> {
        self.show.play_cues(&mut self.scene, budget)
    }

    pub(super) fn drive_arena_camera(&mut self, dt: f32, look: Vec2, zoom: f32) -> bool {
        self.show.drive_camera(dt, look, zoom)
    }

    pub(super) fn camera_heading(&self) -> f32 {
        self.show.camera_heading(&self.scene)
    }

    pub(super) fn spawn_enemy(&mut self, meshes: EnemyMeshes, held: enemy::Held) {
        self.show.spawn_enemy(&mut self.scene, meshes, held);
    }

    pub(super) fn set_enemy_meshes(&mut self, meshes: EnemyMeshes) {
        self.show.set_enemy_meshes(&mut self.scene, meshes);
    }

    pub(super) fn spawn_blade(&mut self, mesh: MeshHandle, held_hand: Mat4) {
        self.show.hold_blade(&mut self.scene, mesh, held_hand, socket());
    }

    pub(super) fn set_blade_mesh(&mut self, mesh: MeshHandle) {
        self.show.set_blade_mesh(&mut self.scene, mesh);
    }

    pub(super) fn spawn_arena(&mut self, arena: Arena) {
        self.show.spawn_arena(&mut self.scene, arena);
    }

    pub(super) fn play_fighters(&mut self, player: GraphDriver, enemy: GraphDriver) {
        self.show.play_fighters(&mut self.scene, player, enemy);
    }

    pub(super) fn animate_fighters(&mut self, player: &ClipTable<'_>, enemy: &ClipTable<'_>, alpha: f32) {
        self.show.animate_fighters(&mut self.scene, player, std::slice::from_ref(enemy), alpha);
        self.posed = true;
    }

    pub(super) fn cue_show(&self) -> Option<&CueShow> {
        self.show.cue_show()
    }

    pub(super) fn cue_sounds(&self) -> CueSounds<'_> {
        self.show.cue_sounds()
    }
}

fn instance_id(entity: Entity) -> InstanceId {
    InstanceId(entity.to_bits())
}

fn scene() -> Staged {
    Staged::of(Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false))
}

fn skeleton() -> Skeleton {
    with_body().0
}

/// The test's skeleton, and the body that its ragdolls are held to.
pub(super) fn with_body() -> (Skeleton, sapphire_body::Body) {
    let joint = |name: &str, parent: Option<u16>, translation: [f32; 3]| Joint {
        name: name.to_owned(),
        parent,
        rest: JointTransform { translation, ..JointTransform::IDENTITY },
    };
    limbed(vec![
        joint("hips", None, HIPS),
        joint("spine", Some(0), [0.0, 0.4, 0.0]),
        joint("head", Some(1), [0.0, 0.3, 0.0]),
        joint("left foot", Some(0), [0.1, -0.7, 0.0]),
        joint("right foot", Some(0), [-0.1, -0.7, 0.0]),
    ])
}

/// Over 60 ticks: the head turning a quarter about Y, the hips dropping 0.2 m and
/// leaning, the second morph target from 0 to 1, and 3 m of root motion.
pub(super) fn clip() -> Clip {
    let half = core::f32::consts::FRAC_1_SQRT_2;
    let drop = VectorRange::enclosing([HIPS, [0.0, 0.6, 0.0]]);
    let root = VectorRange::enclosing([[0.0; 3], [0.0, 0.0, 3.0]]);
    let weight = WeightRange::enclosing([0.0, 1.0]);
    Clip {
        name: "turn".into(),
        skeleton: Some(AssetId::from_bytes([9; 16])),
        joint_count: JOINTS,
        morph_target_count: 2,
        rate: DEFAULT_RATE,
        ticks: 60,
        rotations: vec![
            RotationTrack { joint: 1, count: 2, first: 0 },
            RotationTrack { joint: 2, count: 2, first: 2 },
        ],
        translations: vec![VectorTrack { joint: 0, count: 2, first: 0, range: drop }],
        weights: vec![WeightTrack { target: 1, count: 2, first: 0, range: weight }],
        root: Some(RootMotion {
            joint: 0,
            translation: VectorTrack { joint: 0, count: 2, first: 2, range: root },
            rotation: RotationTrack { joint: 0, count: 1, first: 4 },
        }),
        rotation_ticks: vec![0, 60, 0, 60, 0],
        rotation_keys: vec![
            PackedRotation::encode([0.0, 0.0, 0.0, 1.0]),
            PackedRotation::encode(Quat::from_rotation_x(0.4).to_array()),
            PackedRotation::encode([0.0, 0.0, 0.0, 1.0]),
            PackedRotation::encode([0.0, half, 0.0, half]),
            PackedRotation::encode([0.0, 0.0, 0.0, 1.0]),
        ],
        vector_ticks: vec![0, 60, 0, 60],
        vector_keys: vec![
            drop.encode(HIPS),
            drop.encode([0.0, 0.6, 0.0]),
            root.encode([0.0; 3]),
            root.encode([0.0, 0.0, 3.0]),
        ],
        weight_ticks: vec![0, 60],
        weight_keys: vec![weight.encode(0.0), weight.encode(1.0)],
        ..Clip::default()
    }
}

fn skeleton_pose_rest() -> CharacterPose {
    let bytes = skeleton().to_cooked().expect("cooked");
    let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
    CharacterPose::new(skeleton, &[], &[], Vec::new())
}

/// A graph with `clip()` for its only clip, playing it standing and for the show's moves.
pub(super) fn graph() -> sapphire_anim::GraphProgram {
    let mut graph = sapphire_anim::AnimGraph::from_document(
        r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
            clips: [(name: "turn", source: "15af86bb-67b3-4208-bc54-1618aabf450b")],
            locomotion: (
                start: "ground",
                states: [(name: "ground", plays: Clip(clip: "turn", looping: true))],
            ),
            combat: (decay: 5, exit: 5, moves: [
                (move: "strike", clip: "turn"),
                (move: "dodge_back", clip: "turn"),
            ]),
        ))"#,
    )
    .expect("a good document");
    graph.resolve(|_| GRAPH_CLIP);
    graph.compile_for(sapphire_anim::Target::COOKED).expect("it compiles")
}

fn driver(table: &ClipTable<'_>) -> GraphDriver {
    driver_of(table, &graph())
}

/// A driver playing `program` over the test's skeleton, its clips from `table`.
pub(super) fn driver_of(table: &ClipTable<'_>, program: &sapphire_anim::GraphProgram) -> GraphDriver {
    let bytes = skeleton().to_cooked().expect("cooked");
    let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
    let binds: Vec<SkinBind> = (0..5)
        .map(|joint| SkinBind { joint, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
        .collect();
    let binding =
        sapphire_anim::GraphBinding::from_program(program, skeleton, None, 2, table).expect("it binds");
    let pose = CharacterPose::new(skeleton, &binds, &[], vec![0.25, 0.0]);
    let player = sapphire_anim::GraphPlayer::new(Arc::new(binding), pose, 1);
    GraphDriver::new(player, FigureJoints::of_joints(&skeleton_pose_rest(), 2, 0.0, [3, 4]))
}

pub(super) const GRAPH_CLIP: AssetId = AssetId::from_bytes([8; 16]);

/// What one frame's packet says of `id`.
#[derive(Clone, Debug, PartialEq)]
struct Drawn {
    palette: Option<Vec<[f32; 12]>>,
    weights: Option<Vec<f32>>,
    moved_to: Option<Vec3>,
    head: Option<Vec3>,
    forward: Vec3,
    body: CharacterBody,
    removed: bool,
}

/// The look-dev stage holding the character still.
fn stage() -> Staged {
    let mut scene = Staged::of(Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false));
    let pose = RenderPose::new(vec![Affine3A::IDENTITY; 5], vec![0.25, 0.0]);
    let figure = Figure {
        head: Vec3::new(0.0, 1.6, 0.0),
        feet: Vec3::ZERO,
        floor: 0.0,
        body_radius: 0.16,
        face: Quat::IDENTITY,
        expression: FaceExpression::default(),
        binds: sapphire_assets::rig::ExpressionBinds::NONE,
    };
    let town = TownMeshes {
        plants: [MeshHandle::from_raw(2); 8],
        mountains: [MeshHandle::from_raw(3); lookdev::MOUNTAINS.len()],
    };
    scene.spawn_look_dev(Shot::Hero, LookDev { town, fog_cards: None, pose, figure });
    scene
}

fn frame(scene: &mut Staged, clip: &ArchivedClip, alpha: f32, id: InstanceId) -> Drawn {
    scene.animate_clip(Some((clip, 0)), alpha);
    let drawn = drawn(scene, alpha, id);
    scene.end_frame();
    drawn
}

/// What this frame's packet says of `id`.
fn drawn(scene: &mut Staged, alpha: f32, id: InstanceId) -> Drawn {
    let packet = scene.frame_packet(alpha, Some((1920, 1080)));
    let posed = packet.skinned.iter().find(|skinned| skinned.id == id);
    let palette = posed.map(|skinned| {
        packet.palette(skinned).expect("in range").iter().map(Affine3A::to_cols_array).collect()
    });
    let weights = posed.map(|skinned| packet.morph_weights(skinned).expect("in range").to_vec());
    let moved_to = packet
        .instances
        .changed
        .iter()
        .find(|instance| instance.id == id)
        .map(|instance| instance.transform.transform_point3(Vec3::ZERO));
    let entry = packet.characters.iter().find(|character| character.id == id);
    Drawn {
        palette,
        weights,
        moved_to,
        head: entry.and_then(|entry| entry.lighting.gi.head),
        forward: entry.map_or(Vec3::ZERO, |entry| entry.face.head.forward),
        body: entry.map_or(CharacterBody::default(), |entry| entry.body),
        removed: packet.instances.removed.contains(&id),
    }
}

/// An arena whose fighters both play `driver`'s graph, standing at the start of a fight, and that
/// fight: the warrior's blade hangs from joint 2.
pub(super) fn fighting(table: &ClipTable<'_>) -> (Staged, Simulation, Vec<sapphire_gameplay::ActorId>) {
    fighting_on(driver(table).with_right_hand(1), driver(table), crate::arena::FIGHT_SCENARIO)
}

/// [`fighting`], the fighters played by `player` and `enemy`, in a fight of `scenario`.
pub(super) fn fighting_on(
    player: GraphDriver,
    enemy: GraphDriver,
    scenario: &str,
) -> (Staged, Simulation, Vec<sapphire_gameplay::ActorId>) {
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

    let mut scene = Staged::of(Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false));
    let pose = RenderPose::new(vec![Affine3A::IDENTITY; 5], vec![0.25, 0.0]);
    let figure = Figure { head: Vec3::new(0.0, 1.6, 0.0), ..Figure::MANNEQUIN };
    let town = TownMeshes {
        plants: [MeshHandle::from_raw(2); lookdev::Plant::ALL.len()],
        mountains: [MeshHandle::from_raw(3); lookdev::MOUNTAINS.len()],
    };
    let cooked = sapphire_gameplay::arena::cooked_colliders().expect("it cooks");
    let set = ColliderSet::read(&cooked).expect("it reads");
    let sizes = Look::warrior().sizes();
    let grip = Some(enemy::Grip { hand: 2, at: Mat4::IDENTITY });
    let held = enemy::Held { pose: pose.clone(), figure, grip, sizes, breathes: true };
    scene.spawn_arena(Arena {
        enemy: EnemyMeshes { warrior: MeshHandle::from_raw(4), blade: Some(MeshHandle::from_raw(5)) },
        held,
        shot: ArenaShot::Follow,
        look: LookDev { town, fog_cards: None, pose, figure },
        ground: ArenaGround::new(set).expect("the stage stands on it"),
    });
    scene.play_fighters(player, enemy);
    let scenario = find_scenario(&SCENARIOS, scenario).expect("listed");
    let (sim, cast) = scenario.start(scenario.config).expect("it starts");
    (scene, sim, cast)
}

/// The scene's two graphs bound to simulation-owned poses like the stock arena's.
fn fixed_duel(table: &ClipTable<'_>, cooked: &ArchivedClip) -> (Fight, Scene) {
    let (fight, scene, _) = fixed_duel_at(table, cooked, [Vec3::ZERO; 2]);
    (fight, scene)
}

/// [`fixed_duel`], with a body solved for each of them a step in, standing at `roots`.
fn fixed_duel_at(
    table: &ClipTable<'_>,
    cooked: &ArchivedClip,
    roots: [Vec3; 2],
) -> (Fight, Scene, Vec<BodySample>) {
    use sapphire_anim::{
        BodyRoot, BodyStep, CharacterIk, FixedBody, FixedBodyPolicy, FixedGraphHistory, FootSettings,
        GraphBinding, GraphInput, GraphStepStamp, IkRig, LookInput, LookSettings,
    };
    let (mut staged, _, _) = fighting(table);
    let mut combat = Combat::new(&CombatOption::Fight { script: None, party: false }).unwrap();
    combat.step(&mut no_bindings);
    staged.follow_simulation(combat.simulation(), combat.cast());
    let Staged { mut scene, mut show, .. } = staged;
    let bytes = skeleton().to_cooked().unwrap();
    let skeleton = Skeleton::read(&bytes).unwrap();
    let mut solved = Vec::new();
    for (index, &actor) in combat.cast().iter().enumerate() {
        let entity = show.arena.as_ref().unwrap().entity(index);
        let binding = GraphBinding::from_program(&graph(), skeleton, None, 2, table).unwrap();
        let pose = CharacterPose::new(skeleton, &[], &[], vec![0.25, 0.0]);
        let source = [(GRAPH_CLIP, cooked)];
        let history = FixedGraphHistory::new(Arc::new(binding), pose, 1, &source[..]);
        let rig = IkRig::new(history.pose(), &[], Vec3::ZERO, None, 0.);
        let ik = CharacterIk::new(rig, FootSettings::default(), LookSettings::default());
        let policy = FixedBodyPolicy { ground_turn: false, spine: None, head_look: None };
        let mut body = FixedBody::new(history, ik, policy, &[]);
        let mut driver = scene.world_mut().get_mut::<GraphDriver>(entity).unwrap();
        let renderer = driver.simulation_body_renderer(table, None, body.sample_buffer()).unwrap();
        show.fixed_fighters[index] = Some(FixedFighter { renderer, actor });
        let step = BodyStep {
            stamp: GraphStepStamp { step: 1, owner_now: sapphire_time::SimTime::ZERO, generation: 0 },
            graph: GraphInput::default(),
            root: BodyRoot { translation: roots[index], yaw: 0.0, scale: 1.0 },
            movement_released: false,
            fallback_contact: sapphire_anim::FootContact::Sole,
            look: LookInput { target: None, weight: 0.0 },
            weapon: None,
        };
        body.advance(step, |_, _| None).unwrap();
        let mut sample = body.sample_buffer();
        assert!(body.read(1.0, &mut sample));
        solved.push(sample);
    }
    (Fight { combat: Some(combat), show, ..Fight::default() }, scene, solved)
}

/// Hair on the test skeleton's head, which nothing the simulation reads hangs from.
fn hair(pose: &CharacterPose) -> sapphire_anim::SpringBones {
    use sapphire_assets::rig::{CharacterRig, Spring, SpringJoint, SpringTip};
    let joint = SpringJoint {
        joint: 2,
        hit_radius: 0.0,
        stiffness: 0.5,
        gravity_power: 0.0,
        gravity_dir: [0.0, -1.0, 0.0],
        drag_force: 0.4,
    };
    let rig = CharacterRig {
        joint_count: JOINTS,
        springs: vec![Spring {
            name: "hair".into(),
            joints: vec![joint],
            tip: SpringTip::Extended { length: 0.2 },
            collider_groups: Vec::new(),
            center: None,
        }],
        ..CharacterRig::default()
    };
    let bytes = rig.to_cooked().unwrap();
    sapphire_anim::SpringBones::new(CharacterRig::read(&bytes).unwrap(), pose).expect("a chain")
}

/// One who shows the body the simulation solved stands on the stage's list where that body is, not where its last two
/// steps have the fighter, and its hair takes a turn like everyone else's.
#[test]
fn a_solved_body_is_listed_where_it_stands_wears_its_springs_and_holds_nobody() {
    let bytes = clip().to_cooked().unwrap();
    let cooked = Clip::read(&bytes).unwrap();
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let roots = [Vec3::new(4.0, 0.0, 1.0), Vec3::new(-3.0, 0.0, 2.0)];
    let (mut fight, mut scene, solved) = fixed_duel_at(&table, cooked, roots);
    let show = &mut fight.show;
    let fighters = [0, 1].map(|index| show.arena.as_ref().unwrap().entity(index));
    for (&entity, (fixed, sample)) in fighters.iter().zip(show.fixed_fighters.iter_mut().zip(&solved)) {
        assert!(fixed.as_mut().unwrap().renderer.read_impact(sample));
        let mut driver = scene.world_mut().get_mut::<GraphDriver>(entity).unwrap();
        let worn = driver.clone();
        let springs = hair(worn.pose_to_fit());
        *driver = worn.with_springs(Some(springs));
    }
    *scene.camera_mut() = sapphire_stage::orbit::OrbitCamera::framing([[-5.0, 0.0, -5.0], [5.0, 2.0, 5.0]]);
    let _ = scene.frame_packet(1.0, Some((640, 360)), &mut ());
    let clips = (&table, std::slice::from_ref(&table));
    scene.pose_frame(
        show,
        |_, _, _| false,
        |scene, show, list| {
            show.list_fighters(scene, list, clips, 1.0, None);
            // The body's read already, with no simulation to read it from.
            show.roster.iter_mut().for_each(|fighter| fighter.plays = listing::Plays::Solved);
        },
        |scene, show, listed| show.pose_fighters(scene, listed, clips, 1.0, None),
        |scene, show, frame| show.read_fighters(scene, frame),
    );
    let frame = scene.finished().unwrap();
    for (entity, root) in fighters.into_iter().zip(roots) {
        assert_eq!(frame.root_of(entity), Some(Mat4::from_translation(root)));
    }
    let stats = scene.anim_stats();
    assert_eq!((stats.evaluated, stats.springs), (2, 2), "{stats:?}");

    // The simulation reads its hits from it, so nobody may take hold of it.
    use sapphire_stage::scene::joined::{HANDSHAKE, NotNow, Source};
    assert_eq!(scene.hold(HANDSHAKE, &fighters, Source::Runtime), Err(NotNow::Solved.into()));
    fight.finish().unwrap();
}

/// A fighter is posed when the list says so, at the level it says, whatever its own distance made of it. That's what
/// lets fighters be paced together after they're all listed.
#[test]
fn a_fighter_is_posed_at_the_pace_on_the_list() {
    use sapphire_stage::anim_levels::{AnimLevel, AnimPace};
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut stage, mut sim, cast) = fighting(&table);
    let mut frame = |pace: Option<AnimPace>| {
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        stage.follow_simulation(&sim, &cast);
        let Staged { scene, show, .. } = &mut stage;
        let clips = (&table, std::slice::from_ref(&table));
        scene.pose_frame(
            show,
            |_, _, _| false,
            |scene, show, list| {
                show.list_fighters(scene, list, clips, 1.0, None);
                if let Some(pace) = pace {
                    let arena = show.arena.as_ref().expect("built");
                    (0..arena.fighter_count()).for_each(|index| list.set_pace(arena.entity(index), pace));
                }
            },
            |scene, show, listed| show.pose_fighters(scene, listed, clips, 1.0, None),
            |scene, show, frame| show.read_fighters(scene, frame),
        );
        let stats = scene.anim_stats();
        (stats.characters, stats.evaluated, stats.held, stats.thinned)
    };
    assert_eq!(frame(None), (2, 2, 0, 0));
    assert_eq!(frame(Some(AnimPace::Hold { off_screen: false })), (2, 0, 2, 2), "held");
    let coarse = AnimLevel { ik: false, ..AnimLevel::FULL };
    assert_eq!(frame(Some(AnimPace::Update(coarse))), (2, 2, 0, 2), "thinned");
}

#[test]
fn a_frame_between_fixed_runs_holds_the_last_pose_and_releases_slow_motion() {
    let bytes = clip().to_cooked().unwrap();
    let cooked = Clip::read(&bytes).unwrap();
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut fight, mut scene) = fixed_duel(&table, cooked);
    let mut simulation = Simulation::new(sapphire_gameplay::SimConfig::default());
    simulation.world_clock_mut().0.push_scale(ScaleSource::Cinematic, 500).unwrap();
    fight.show.follow_slow_motion(&mut scene, &simulation);
    assert_eq!(scene.world_clock_mut().0.scales().count(), 1);
    let poses = |scene: &Scene, show: &FightShow| {
        show.arena
            .as_ref()
            .unwrap()
            .fighters()
            .map(|(entity, _)| scene.world().get::<RenderPose>(entity).unwrap().palette().to_vec())
            .collect::<Vec<_>>()
    };
    let before = poses(&scene, &fight.show);
    fight.end_run(&mut scene);
    fight.show.animate_fighters(&mut scene, &table, std::slice::from_ref(&table), 1.0);
    assert_eq!(poses(&scene, &fight.show), before);
    assert!(fight.show.fixed_fighters.iter().all(Option::is_some));
    assert_eq!(scene.world_clock_mut().0.scales().count(), 0);
    fight.finish().unwrap();
}

#[cfg(feature = "dev")]
#[test]
fn refusing_a_change_in_body_authority_leaves_the_display_on_the_current_run() {
    let mut content = content_tests::mounted();
    let bytes = clip().to_cooked().unwrap();
    let cooked = Clip::read(&bytes).unwrap();
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut fight, mut scene) = fixed_duel(&table, cooked);
    let before = fight.show.followed_run.unwrap();
    let option = CombatOption::Fight { script: None, party: true };
    let error = fight.start_on(&option, LiveMoves::default(), &mut scene, &mut content).unwrap_err();
    assert!(error.contains("body authority"));
    assert_eq!(fight.show.followed_run, Some(before));
    assert_eq!(fight.combat.as_ref().unwrap().simulation().run(), before);
    assert!(fight.start_run(Combat::new(&option).unwrap(), &mut scene, &content).is_err());
    assert_eq!(fight.show.followed_run, Some(before));
    assert_eq!(fight.combat.as_ref().unwrap().simulation().run(), before);
    fight.show.fixed_fighters = [None, None];
    fight.start_on(&option, LiveMoves::default(), &mut scene, &mut content).unwrap();
    let active = fight.combat.as_ref().unwrap().simulation().run();
    assert_ne!(active, before);
    assert_eq!(fight.show.followed_run, Some(active));
}

/// Two kinds of enemy in one fight (M3 B3b): each fighter draws as its own kind, at its kind's size, with
/// its kind's mesh, and one whose kind holds nothing of its own draws with no blade. The warrior the stage
/// stood before the fight is of the other kind than who it would draw, so it goes, and comes back for the
/// warrior. They all pose, and none allocates once they're there.
#[test]
fn each_kind_of_enemy_draws_as_itself() {
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = fighting(&table);
    let scenario = find_scenario(&SCENARIOS, "arena-captain").expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
    let kinds = scenario.kinds_of_enemy().expect("it plans");
    let (warrior_set, captain_set) = (kinds[0].set, kinds[1].set);
    assert_eq!(kinds[0].kind, enemy::KIND);

    // The captain's kind, standing by as `load_kinds` has it: a mesh of its own, bigger, and holding nothing.
    let warrior = &scene.show.stocks[0];
    let sizes = enemy::Sizes { scale: 0.95, ..warrior.held.sizes };
    let held = enemy::Held { grip: None, sizes, ..warrior.held.clone() };
    let captain_mesh = MeshHandle::from_raw(6);
    let meshes = EnemyMeshes { warrior: captain_mesh, blade: None };
    let driver = warrior.driver.clone();
    scene.show.stocks.push(WarriorStock { meshes, held, driver });
    let arena = scene.show.arena.as_deref_mut().expect("built");
    let staged =
        |set, place| StagedKind { set, place, name: kinds[place].name.clone(), boss: kinds[place].boss };
    arena.set_kinds(vec![staged(warrior_set, 0), staged(captain_set, 1)]);
    let stood = scene.show.warriors[0];

    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    assert_eq!(scene.show.warriors.len(), 2);
    assert!(scene.show.spares.is_empty(), "the warrior stood before came back for the warrior");
    assert!(scene.show.warriors.contains(&stood));
    let arena = scene.show.arena.as_ref().expect("built");
    let world = scene.world();
    for (place, id) in cast.iter().enumerate().skip(1) {
        let actor = sim.actor(*id).expect("alive");
        let (kind, scale) = if actor.moves.set == Some(captain_set) { (1, 0.95) } else { (0, 0.8) };
        let entity = arena.entity(place);
        let warrior = scene.show.warriors.iter().find(|warrior| warrior.body == entity).expect("drawn");
        assert_eq!(warrior.kind, kind, "{place}");
        assert_eq!(arena.kind(place), FighterKind::Enemy(kind), "{place}");
        let mesh = world.get::<RenderMesh>(entity).expect("drawn").0;
        assert_eq!(mesh == captain_mesh, kind == 1, "{place}");
        assert_eq!(warrior.blade.is_some(), kind == 0, "only the warrior holds a blade");
        assert_eq!(arena.blade_hand(place), (kind == 0).then_some(2));
        let drawn = arena.drawn(place, 1.0);
        assert!((drawn.x_axis.length() - scale).abs() < 1e-5, "{place} at its kind's size");
        assert!(drawn.transform_point3(Vec3::ZERO).distance(actor.position) < 1e-5, "{place}");
    }

    let _ = scene.frame_packet(1.0, Some((16, 9)));
    scene.end_frame();
    assert_eq!(
        scene.packet().characters.len(),
        1 + 1 + 2,
        "the player, the captain, and the warrior and blade"
    );
    scene.animate_fighters(&table, &table, 1.0);
    assert_eq!(scene.anim_stats().characters as usize, cast.len(), "they all pose");
    let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
        for _ in 0..200 {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            scene.follow_simulation(&sim, &cast);
            scene.animate_fighters(&table, &table, 0.5);
        }
    });
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{counts:?}");
    }

    // A new recording on this stage reuses the captain's ID for the warrior, and the
    // warrior's ID for a benched party member. Only the warrior should still be drawn.
    let party = find_scenario(&SCENARIOS, crate::arena::PARTY_SCENARIO).expect("listed");
    let (next, members) = party.start(party.config).expect("it starts");
    assert_eq!(cast[1], members[1]);
    assert!(next.party().slots().any(|slot| slot.actor == cast[2]));
    scene.follow_simulation(&next, &members);
    assert_eq!(scene.show.warriors.as_slice(), &[stood]);

    // Replacing just the first kind must not move the second opponent ahead of it.
    scene.follow_simulation(&sim, &cast);
    let skirmish = find_scenario(&SCENARIOS, crate::arena::SKIRMISH_SCENARIO).expect("listed");
    let (next, foes) = skirmish.start(skirmish.config).expect("it starts");
    scene.follow_simulation(&next, &foes);
    let arena = scene.show.arena.as_ref().expect("built");
    assert_eq!(scene.show.warriors.len(), foes.len() - 1);
    for (place, &id) in foes.iter().enumerate().skip(1) {
        assert_eq!(arena.actor_of(place), Some(id));
        assert_eq!(arena.kind(place), FighterKind::Enemy(0));
    }
}

/// A fight's every actor draws: a warrior comes on for each, playing the graph, with a blade of its own at
/// its hand, and goes with its actor. They all pose, and none allocates once they're there.
#[test]
fn everyone_in_a_fight_stands_on_the_stage() {
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = fighting(&table);
    let scenario = find_scenario(&SCENARIOS, crate::arena::SKIRMISH_SCENARIO).expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    assert_eq!(scene.show.warriors.len(), cast.len() - 1);
    let world = scene.world();
    for (warrior, blade) in scene.show.warriors.iter().map(pair) {
        assert!(world.get::<GraphDriver>(warrior).is_some());
        assert!(world.get::<RenderTransform>(blade).is_some());
    }

    let _ = scene.frame_packet(1.0, Some((16, 9)));
    scene.end_frame();
    let packet = scene.packet();
    assert_eq!(packet.characters.len(), 1 + 2 * (cast.len() - 1), "each lit as a character");
    let arena = scene.show.arena.as_ref().expect("built");
    for (place, id) in cast.iter().enumerate().skip(1) {
        let at = sim.actor(*id).expect("alive").position;
        let warrior = scene.show.warriors[place - 1].body;
        assert_eq!(arena.entity(place), warrior);
        let drawn = scene.world().get::<RenderTransform>(warrior).expect("placed").0;
        assert!(drawn.transform_point3(Vec3::ZERO).distance(at) < 1e-5, "{place}");
    }

    scene.animate_fighters(&table, &table, 1.0);
    assert_eq!(scene.anim_stats().characters as usize, cast.len(), "they all pose");
    let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
        for _ in 0..200 {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            scene.follow_simulation(&sim, &cast);
            scene.animate_fighters(&table, &table, 0.5);
        }
    });
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{counts:?}");
    }

    let leaving = scene.show.warriors[2];
    assert!(sim.despawn(cast[3]));
    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    assert_eq!(scene.show.warriors.len(), cast.len() - 2);
    assert!(scene.world().get::<RenderMesh>(leaving.body).is_none(), "nothing draws it");
    assert!(scene.world().get::<RenderMesh>(pair(&leaving).1).is_none());
    assert_eq!(scene.show.spares, [leaving], "and it's there for whoever comes next");
    let _ = scene.frame_packet(1.0, Some((16, 9)));
    scene.end_frame();
    assert_eq!(scene.packet().characters.len(), 1 + 2 * (cast.len() - 2), "they aren't lit either");
}

#[test]
fn a_precleared_walk_parks_the_preview_warrior_and_its_blade_until_needed() {
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

    let (mut scene, _) = arena_stage(ArenaShot::Director);
    let (body, blade) = pair(&scene.show.warriors[0]);
    for (name, drawn) in [("lantern-walk", false), ("arena-fight", true), ("lantern-walk", false)] {
        let scenario = find_scenario(&SCENARIOS, name).expect("listed");
        let (sim, cast) = scenario.start(scenario.config).expect("starts");
        scene.follow_simulation(&sim, &cast);
        for entity in [body, blade] {
            assert_eq!(scene.world().get::<RenderMesh>(entity).is_some(), drawn, "{name}");
        }
        let packet = scene.frame_packet(1.0, Some((16, 9)));
        assert_eq!(packet.characters.len(), if drawn { 3 } else { 1 });
        scene.end_frame();
    }
}

/// The preview warrior stands where the first zone's encounter would bring one. A trip that leaves before the
/// encounter starts leaves it behind too, rather than taking it to those coordinates in the next zone, and it's
/// there for a wave on the way back.
#[test]
fn a_trip_leaves_the_preview_warrior_behind() {
    use sapphire_gameplay::replay::{GROUND_START, HUB_FROM_GROUND, SCENARIOS, find_scenario};

    let (mut scene, _) = arena_stage(ArenaShot::Director);
    let (body, blade) = pair(&scene.show.warriors[0]);
    let scenario = find_scenario(&SCENARIOS, "ground-trip").expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("starts");
    scene.follow_simulation(&sim, &cast);
    assert!(scene.world().get::<RenderMesh>(body).is_some(), "it waits for the yard's first wave");
    for entry in [HUB_FROM_GROUND, GROUND_START] {
        sim.enter_zone(entry, cast[0]).expect("on the shelf");
        scene.follow_simulation(&sim, &cast);
        for entity in [body, blade] {
            assert!(scene.world().get::<RenderMesh>(entity).is_none(), "{entry:?}");
        }
        assert!(scene.show.warriors.is_empty());
        assert!(scene.show.spares.iter().any(|spare| spare.body == body), "it stands by");
    }
}

/// An encounter's waves come in fixed steps, with the fight well under way, so the warriors who'll draw them
/// were there before its first step. Their arrival takes the heap for nothing, here or in the simulation, and
/// the spares cost a frame nothing until then.
#[test]
fn a_wave_comes_on_with_no_heap() {
    use sapphire_gameplay::SimZone;
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = fighting(&table);
    let scenario = find_scenario(&SCENARIOS, "arena-waves").expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
    let planned = sim.zone().map_or(0, SimZone::planned);
    assert_eq!(planned, 7);

    // As `Fight::stand` does: before a step, with nobody but the player.
    scene.follow_simulation(&sim, &cast);
    assert_eq!(scene.show.warriors.len(), 1, "the one the stage had");
    assert_eq!(scene.show.spares.len(), planned - 1, "and the rest stand by");
    let _ = scene.frame_packet(1.0, Some((16, 9)));
    scene.end_frame();
    assert_eq!(scene.packet().characters.len(), 3, "the player, the one warrior and its blade");

    let steps = |scene: &mut Staged, sim: &mut sapphire_gameplay::Simulation, ticks: u32| {
        sapphire_core::alloc::count_in_scope(|| {
            for _ in 0..ticks {
                sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
                scene.follow_simulation(sim, &cast);
                scene.animate_fighters(&table, &table, 0.5);
            }
        })
        .1
    };
    let counts = steps(&mut scene, &mut sim, 900);
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{counts:?}");
    }
    assert_eq!(sim.zone().expect("it has one").stats().spawned, 7, "all of them came");
    assert_eq!(scene.show.warriors.len(), planned);
    assert!(scene.show.spares.is_empty());
    let world = scene.world();
    for (warrior, blade) in scene.show.warriors.iter().map(pair) {
        assert!(world.get::<RenderMesh>(warrior).is_some() && world.get::<RenderMesh>(blade).is_some());
    }
    scene.animate_fighters(&table, &table, 1.0);
    assert_eq!(scene.anim_stats().characters as usize, 1 + planned, "they all pose");
    let _ = scene.frame_packet(1.0, Some((16, 9)));
    scene.end_frame();
    assert_eq!(scene.packet().characters.len(), 1 + 2 * planned, "and they're all lit");

    // A timeline's foe is the encounter's first spawn, whoever the soft lock picks.
    let first = sim.zone().expect("it has one").encounters()[0].fighters().next().expect("came");
    let arena = scene.show.arena.as_ref().expect("built");
    let foe = arena.staged_foe().and_then(|slot| arena.actor_of(slot));
    assert_eq!(foe, Some(first), "the foe is the first to come");

    // One goes, and there's a place for it, heap-free too.
    let gone = first;
    assert!(sim.despawn(gone));
    let counts = steps(&mut scene, &mut sim, 2);
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{counts:?}");
    }
    assert_eq!(scene.show.warriors.len(), planned - 1);
    assert_eq!(scene.show.spares.len(), 1);
}

/// An encounter someone walks into (M3 W5): nothing of it stands while they're far off, its spares stand on
/// the way in, before its trigger fires, and its waves then take them with no heap.
#[test]
fn an_encounter_warms_on_the_way_in_and_its_waves_take_no_heap() {
    use sapphire_gameplay::replay::{self, SCENARIOS, find_scenario};

    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = fighting(&table);
    let scenario = find_scenario(&SCENARIOS, "square-street").expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");

    scene.follow_simulation(&sim, &cast);
    scene.follow_volumes(&sim, &cast);
    assert!(scene.show.spares.is_empty(), "nobody's near yet");
    assert_eq!(scene.show.volume_stats().encounters, 1);

    let script = replay::find_script("up-the-street").expect("listed");
    let (mut warm_at, mut fired_at) = (None, None);
    let step = |scene: &mut Staged, sim: &mut Simulation| {
        let actions = script.actions(sim.tick(), &cast);
        sim.step(&actions);
        scene.follow_simulation(sim, &cast);
        scene.follow_volumes(sim, &cast);
        scene.animate_fighters(&table, &table, 0.5);
    };
    while fired_at.is_none() {
        step(&mut scene, &mut sim);
        // The stage's own warrior is free for the first, so two stand by for the rest.
        if warm_at.is_none() && scene.show.spares.len() == 2 {
            warm_at = Some(sim.tick());
        }
        if sim.zone().expect("it has one").stats().triggers_fired > 0 {
            fired_at = Some(sim.tick());
        }
        assert!(sim.tick() < 600, "the run gets there");
    }
    let (warm_at, fired_at) = (warm_at.expect("they stood"), fired_at.expect("it fired"));
    assert!(warm_at > 10, "not at the start: {warm_at}");
    assert!(fired_at > warm_at + 30, "well before it fired: {warm_at} and {fired_at}");

    let counts = sapphire_core::alloc::count_in_scope(|| {
        for _ in 0..900 {
            step(&mut scene, &mut sim);
        }
    })
    .1;
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{counts:?}");
    }
    let zone = sim.zone().expect("it has one");
    assert!(zone.encounters()[0].spawned() >= 2, "a wave came");
    let stats = scene.show.volume_stats();
    assert_eq!((stats.started_warm, stats.started_cold), (1, 0), "{stats:?}");
    assert_eq!((stats.stood_ahead, stats.stood_in_step), (2, 0), "{stats:?}");
    assert!(stats.warming_frames >= 1);
    assert_eq!(stats.holding, zone.encounters()[0].phase() == sapphire_gameplay::EncounterPhase::Running);
}

/// An encounter a save cleared before the run's first step was never started in the run, warm or cold, when
/// the stage first looks and when the next run on the stage starts the same way.
#[test]
fn an_encounter_a_save_cleared_never_starts() {
    use sapphire_gameplay::replay::{self, SCENARIOS, find_scenario};
    use sapphire_gameplay::{EncounterPhase, ZoneStart};

    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, _, _) = fighting(&table);
    let scenario = find_scenario(&SCENARIOS, "square-street").expect("listed");
    let continued = || {
        let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
        let id = sim.zone().expect("it has one").encounters()[0].id();
        sim.start_at(&ZoneStart { checkpoint: None, cleared: vec![id] }).expect("a save's start");
        (sim, cast)
    };
    let script = replay::find_script("up-the-street").expect("listed");
    for run in ["the first run", "the next"] {
        let (mut sim, cast) = continued();
        scene.follow_simulation(&sim, &cast);
        scene.follow_volumes(&sim, &cast);
        // Through where its trigger would start it.
        for _ in 0..600 {
            let actions = script.actions(sim.tick(), &cast);
            sim.step(&actions);
            scene.follow_simulation(&sim, &cast);
            scene.follow_volumes(&sim, &cast);
        }
        let zone = sim.zone().expect("it has one");
        assert!(zone.stats().triggers_fired > 0, "{run}: the player walked into its trigger");
        assert_eq!(zone.encounters()[0].phase(), EncounterPhase::Cleared, "{run}");
        let stats = scene.show.volume_stats();
        assert_eq!((stats.started_warm, stats.started_cold), (0, 0), "{run}: {stats:?}");
    }
}

/// The character's sword stays in the hand of the held pose until its graph has made a pose.
#[test]
fn a_graphs_hand_says_nothing_until_it_has_a_pose() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = fighting(&table);
    let character = scene.character();
    let hand = |scene: &Staged| scene.finished()?.right_hand(scene.world(), character);
    assert_eq!(hand(&scene), None, "no pose yet");
    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    scene.animate_fighters(&table, &table, 1.0);
    let held = scene.graph_drawn(character).expect("on").pose().model()[1];
    assert_eq!(hand(&scene), Some(Mat4::from(held)));
}

#[test]
fn combat_views_read_the_drawn_socket_of_each_visible_blade() {
    let bytes = clip().to_cooked().unwrap();
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(Clip::read(&bytes).unwrap()))].into_iter());
    let (mut stage, mut sim, cast) = fighting(&table);
    stage.spawn_blade(MeshHandle::from_raw(9), Mat4::IDENTITY);
    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    stage.follow_simulation(&sim, &cast);
    let before = sim.checksum();
    stage.animate_fighters(&table, &table, 1.0);
    let _ = stage.frame_packet(1.0, Some((16, 9)));
    stage.end_frame();

    let player = stage.show.blade.unwrap().entity;
    let enemy = stage.show.warriors[0].blade.unwrap();
    let position = |stage: &Staged, actor| {
        DrawnBlades { show: &stage.show, scene: &stage.scene }.path_position(actor, crate::trails::BLADE)
    };
    for (actor, blade) in [(cast[0], player), (cast[1], enemy)] {
        let drawn = stage.world().get::<RenderTransform>(blade).unwrap().0;
        assert_eq!(position(&stage, actor), Some(drawn.w_axis.truncate()));
    }
    stage.show.blade.as_mut().unwrap().away = true;
    assert_eq!(position(&stage, cast[0]), None);
    stage.show.fighters_posed = false;
    assert_eq!(position(&stage, cast[1]), None);
    assert_eq!(sim.checksum(), before);
}

/// Both fighters play from the steps' views, the enemy's blade goes where its hand does, a frozen
/// clock asks nothing of them, and a frame allocates nothing.
#[test]
fn both_fighters_play_their_graphs_and_the_blade_stays_in_hand() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = fighting(&table);
    let (warrior, blade) = pair(&scene.show.warriors[0]);
    let palette =
        |scene: &Staged, entity| scene.world().get::<RenderPose>(entity).expect("posed").palette().to_vec();
    let held = palette(&scene, warrior);

    scene.animate_fighters(&table, &table, 1.0);
    assert_eq!(scene.anim_stats().characters, 0, "nothing before a fight");
    assert_eq!(palette(&scene, warrior), held, "it holds what it has");

    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    scene.animate_fighters(&table, &table, 1.0);
    assert_eq!(scene.anim_stats().characters, 2);
    assert_eq!(scene.anim_stats().evaluated, 2);
    assert_eq!(scene.anim_stats().joints, 2 * JOINTS);
    assert_ne!(palette(&scene, warrior), held, "the graph has it");
    assert_ne!(palette(&scene, scene.character()), held);

    let _ = scene.frame_packet(1.0, Some((16, 9)));
    scene.end_frame();
    let world = scene.world();
    let drawn = |entity| world.get::<RenderTransform>(entity).expect("placed").0;
    let hand = Mat4::from(scene.graph_drawn(warrior).expect("playing").pose().model()[2]);
    let expected = drawn(warrior) * hand;
    assert!(drawn(blade).abs_diff_eq(expected, 1e-5), "{} against {expected}", drawn(blade));

    scene.animate_fighters(&table, &table, 1.0);
    let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
        for _ in 0..200 {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            scene.follow_simulation(&sim, &cast);
            scene.animate_fighters(&table, &table, 0.5);
        }
    });
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0, "{counts:?}");
    }

    let mut frozen = false;
    for _ in 0..240 {
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        scene.follow_simulation(&sim, &cast);
        frozen = sim.actor(cast[0]).expect("alive").clock_delta == sapphire_time::SimDuration::ZERO;
        scene.animate_fighters(&table, &table, 1.0);
        if frozen {
            break;
        }
    }
    assert!(frozen, "a hit stops its target's clock within 4 s");
    for alpha in [0.25, 0.75] {
        scene.animate_fighters(&table, &table, alpha);
        assert!(scene.anim_stats().evaluated <= 1, "at most the one still moving");
    }
}

/// Live link's graph trace and overrides (M6 A9) reach the fighters by the graph's file name, with no GPU: the
/// warriors by the enemy's graph, the player by the heroine's, every name as text. A parameter neither the graph
/// nor the controller has is refused by the name sent, and none takes it. A fighter the fixed step poses (a
/// configured fight's overhead pair, whose graph players play nothing) is refused, its trace and its override,
/// and keeps none.
#[cfg(feature = "dev")]
#[test]
fn live_link_reaches_the_fighters_playing_a_graph_and_refuses_one_the_fixed_step_poses() {
    use crate::tuning::{graph_trace, override_among, override_graph, trace_among};
    use sapphire_livelink::protocol::GraphTrace;
    use sapphire_stage::content::GraphKey;

    const WARRIOR: &str = "warrior.animgraph.ron";
    const HEROINE: &str = "character.animgraph.ron";
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut scene, mut sim, cast) = fighting(&table);
    let mut step = |scene: &mut Staged| {
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        scene.follow_simulation(&sim, &cast);
        scene.animate_fighters(&table, &table, 1.0);
    };
    step(&mut scene);
    let kind = Some(playable::KIND);
    let warrior = scene.show.warriors[0].body;
    let trace = |scene: &Staged, graph: &str| graph_trace(graph, &scene.show, &scene.scene, kind);
    let speed = |trace: &GraphTrace| {
        let speed = trace.parameters.iter().find(|parameter| parameter.name == "speed")?;
        Some((speed.value, speed.overridden))
    };

    let traced = trace(&scene, WARRIOR).expect("the warrior's");
    assert_eq!((traced.graph.as_str(), traced.characters), (WARRIOR, 1));
    assert_eq!(traced.layers.first().map(|layer| layer.state.as_str()), Some("ground"), "{traced:?}");
    assert_eq!(speed(&traced).map(|(_, overridden)| overridden), Some(false));

    let Staged { scene: stage, show, .. } = &mut scene;
    assert_eq!(override_graph(WARRIOR, Some(("speed", 2.5)), show, stage, kind), Ok(1));
    let refused =
        override_graph(WARRIOR, Some(("height", 1.0)), show, stage, kind).expect_err("neither has it");
    assert!(refused.contains("has no parameter `height`"), "{refused}");
    let refused =
        override_graph(WARRIOR, Some(("speed", f32::NAN)), show, stage, kind).expect_err("a number");
    assert!(refused.contains("`speed`"), "{refused}");
    assert_eq!(override_graph(HEROINE, Some(("speed", 1.0)), show, stage, kind), Ok(1), "the player's own");
    step(&mut scene);
    assert_eq!(speed(&trace(&scene, WARRIOR).expect("a trace")), Some((2.5, true)));
    assert_eq!(speed(&trace(&scene, HEROINE).expect("a trace")), Some((1.0, true)));
    let Staged { scene: stage, show, .. } = &mut scene;
    assert_eq!(override_graph(WARRIOR, None, show, stage, kind), Ok(1));
    step(&mut scene);
    assert_eq!(
        speed(&trace(&scene, WARRIOR).expect("a trace")).map(|(_, overridden)| overridden),
        Some(false)
    );

    // The overhead pair: the arena's two fighters, in its order, the player's first.
    let posed =
        scene.show.graph_characters_posed(&scene.scene, kind, ENEMY_GRAPH, [false, true]).expect("there");
    assert_eq!(posed, [(warrior, true)]);
    let heroine = GraphKey::playable(playable::KIND);
    let player =
        scene.show.graph_characters_posed(&scene.scene, kind, heroine, [true, false]).expect("there");
    assert_eq!(player, [(scene.character(), true)]);
    let refused = trace_among(WARRIOR, ENEMY_GRAPH, &posed, &scene.scene).expect_err("it plays nothing");
    assert!(refused.contains("the fixed step poses"), "{refused}");
    let Staged { scene: stage, .. } = &mut scene;
    let refused = override_among(WARRIOR, ENEMY_GRAPH, Some(("speed", 3.0)), &posed, stage)
        .expect_err("presentation's");
    assert!(refused.contains("the fixed step poses"), "{refused}");
    let held = scene.world().get::<GraphDriver>(warrior).expect("playing").overrides().count();
    assert_eq!(held, 0, "it keeps none");
}

#[test]
fn a_party_can_start_unarmed_and_reuse_one_attachment_for_different_weapons() {
    let mut stage = stage();
    let Staged { scene, show, .. } = &mut stage;
    let first = MeshHandle::from_raw(9);
    show.reserve_blade(scene, first);
    let entity = show.blade.expect("shared attachment").entity;
    for mesh in [first, MeshHandle::from_raw(10), first] {
        assert_eq!(show.blade.expect("kept").shown(), None);
        assert!(scene.world().get::<RenderMesh>(entity).is_none());
        let hand = Mat4::from_translation(Vec3::Y);
        show.equip_blade(scene, Some((mesh, hand, socket())));
        show.follow_hand(scene);
        assert_eq!(show.blade.expect("equipped").shown(), Some(mesh));
        assert_eq!(scene.world().get::<RenderMesh>(entity).expect("visible").0, mesh);
        let place = scene.world().get::<RenderTransform>(entity).expect("placed").0;
        assert!(place.abs_diff_eq(hand * socket(), 1e-5));
        show.equip_blade(scene, None);
    }
}

/// The blade that's put away isn't drawn, whatever becomes of its mesh meanwhile, and comes back as what the kind holds.
#[test]
fn a_blade_put_away_comes_back() {
    let mut stage = stage();
    let Staged { scene, show, .. } = &mut stage;
    let [first, second] = [9, 10].map(MeshHandle::from_raw);
    show.hold_blade(scene, first, Mat4::IDENTITY, socket());
    let entity = show.blade.expect("held").entity;
    let drawn = |scene: &Scene| scene.world().get::<RenderMesh>(entity).map(|mesh| mesh.0);
    assert_eq!(drawn(scene), Some(first));
    show.put_blade_away(scene, true);
    assert_eq!(drawn(scene), None);
    show.set_blade_mesh(scene, second);
    assert_eq!(drawn(scene), None, "a new device doesn't draw it");
    show.put_blade_away(scene, false);
    assert_eq!(drawn(scene), Some(second));
    show.put_blade_away(scene, true);
    show.equip_blade(scene, None);
    show.put_blade_away(scene, false);
    assert_eq!(drawn(scene), None, "a kind without one has none to take in hand again");
}

/// The player's hand is empty for a greeting, and has the blade again after, or if they can't be greeted.
#[test]
fn the_hand_for_a_greeting_holds_no_blade() {
    let bytes = clip().to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let (mut stage, mut sim, cast) = fighting(&table);
    stage.spawn_blade(MeshHandle::from_raw(9), Mat4::IDENTITY);
    let entity = stage.show.blade.expect("held").entity;
    let in_a_frame = |stage: &mut Staged| {
        stage.show.follow_hands(&mut stage.scene);
        stage.scene.world().get::<RenderMesh>(entity).is_some()
    };
    let mut is_drawn = |stage: &mut Staged| {
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        stage.follow_simulation(&sim, &cast);
        in_a_frame(stage)
    };
    assert!(is_drawn(&mut stage));
    stage.show.greeting = greeting::Greeting::over();
    assert!(!is_drawn(&mut stage));
    stage.show.greeting = greeting::Greeting::default();
    assert!(is_drawn(&mut stage));
    let who = stage.scene.character();
    let hold = sapphire_core::Name::new("no_such_hold");
    let greeter = Greeter { who, hold, apart: (0.5, 0.85), at: Vec3::ZERO, faces: Vec3::Z };
    stage.show.greeting = greeting::Greeting::offered(greeter);
    assert!(in_a_frame(&mut stage), "there's no hand to take");
}

/// The blade is where the hand is, held or playing, and goes with the character when root
/// motion moves it. It draws as a character with no body, lit like the one holding it, and
/// keeps its place through a device loss's new mesh.
#[test]
fn the_blade_follows_the_hand_and_adds_no_body() {
    let bytes = clip().to_cooked().expect("cooked");
    let clip = Clip::read(&bytes).expect("a valid clip");
    let mut scene = stage();
    let held_hand = Mat4::from_translation(Vec3::new(-0.2, 0.9, 0.1));
    scene.spawn_blade(MeshHandle::from_raw(9), held_hand);
    let entity = scene.show.blade.expect("in the hand").entity;
    let id = instance_id(entity);
    let character = instance_id(scene.character());
    let transform =
        |scene: &Staged, entity: Entity| scene.world().get::<RenderTransform>(entity).expect("it draws").0;

    // Held: the held pose's hand.
    let packet = scene.frame_packet(1.0, Some((1920, 1080)));
    let drawn = packet.instances.changed.iter().find(|instance| instance.id == id).expect("it draws");
    assert!(drawn.transform.abs_diff_eq(held_hand * socket(), 1e-5), "{:?}", drawn.transform);
    let listed = |id| packet.characters.iter().find(|entry| entry.id == id).expect("listed");
    assert!(!listed(id).body.casts(), "it adds no capsule");
    let (own, holder) = (listed(id).lighting.key, listed(character).lighting.key);
    assert!(own.direction.abs_diff_eq(holder.direction, 1e-4), "the two are lit alike");
    scene.end_frame();

    // Playing: the pose's hand, with the root's place.
    let rest = skeleton_pose_rest();
    let hand = 1;
    let joints = FigureJoints::of_joints(&rest, 2, 0.0, [3, 4]).with_right_hand(hand);
    let bytes = skeleton().to_cooked().expect("cooked");
    let binds: Vec<SkinBind> = (0..5)
        .map(|joint| SkinBind { joint, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
        .collect();
    let pose = CharacterPose::new(Skeleton::read(&bytes).expect("valid"), &binds, &[], vec![0.25, 0.0]);
    scene.play_clip(ClipPlayer::new(pose, joints));
    let mut places = Vec::new();
    for _ in 0..30 {
        scene.step();
        frame(&mut scene, clip, 1.0, id);
        let hand = scene.finished().expect("posed").right_hand(scene.world(), scene.character());
        let expected = transform(&scene, scene.character()) * hand.expect("found") * socket();
        let place = transform(&scene, entity);
        assert!(place.abs_diff_eq(expected, 1e-4), "{place:?} against {expected:?}");
        places.push(place.transform_point3(Vec3::ZERO));
    }
    assert!(places[0].distance(places[29]) > 0.5, "root motion carried it: {places:?}");

    // A device loss's new mesh keeps its place.
    let before = transform(&scene, entity);
    scene.set_blade_mesh(MeshHandle::from_raw(10));
    let packet = scene.frame_packet(1.0, Some((1920, 1080)));
    let drawn = packet.instances.changed.iter().find(|instance| instance.id == id).expect("re-meshed");
    assert_eq!(drawn.mesh, MeshHandle::from_raw(10));
    assert!(drawn.transform.abs_diff_eq(before, 1e-5));
}

/// The arena's stage with stand-in meshes, framed by `shot`, and the figure it holds the character by.
pub(super) fn arena_stage(shot: ArenaShot) -> (Staged, Figure) {
    let plain = MeshHandle::from_raw(1);
    let town = TownMeshes {
        plants: [plain; lookdev::Plant::ALL.len()],
        mountains: [plain; lookdev::MOUNTAINS.len()],
    };
    let figure = Figure { head: Vec3::new(0.0, 1.45, 0.0), ..Figure::MANNEQUIN };
    let pose = RenderPose::new(vec![Default::default(); 2], vec![]);
    let look = LookDev { town, fog_cards: None, pose, figure };
    let cooked = sapphire_gameplay::arena::cooked_colliders().expect("it cooks");
    let set = ColliderSet::read(&cooked).expect("it reads");
    let ground = ArenaGround::new(set).expect("the stage stands on it");
    let mut scene = Staged::of(Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false));
    let enemy = EnemyMeshes { warrior: MeshHandle::from_raw(2), blade: Some(MeshHandle::from_raw(3)) };
    let blade_in_model = Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0));
    let held = enemy::Held {
        pose: RenderPose::new(vec![Default::default(); 2], vec![]),
        figure: Figure { head: Vec3::new(0.0, 2.2, 0.0), ..Figure::MANNEQUIN },
        grip: Some(enemy::Grip { hand: 0, at: blade_in_model }),
        sizes: Look::warrior().sizes(),
        breathes: true,
    };
    scene.spawn_arena(Arena { enemy, held, shot, look, ground });
    (scene, figure)
}

fn square_look() -> Arc<Timeline> {
    let text = include_str!("../../../../content/sequences/square_look.timeline.ron");
    let document = sapphire_timeline::TimelineDocument::from_ron(text).expect("reads");
    Arc::new(document.cook().expect("cooks"))
}

/// One frame `dt` after the last: where the view is, and what post it's drawn through.
fn timeline_frame(scene: &mut Staged, dt: f32) -> (Vec3, PostParams) {
    scene.drive_arena_camera(dt, Vec2::ZERO, 0.0);
    let post = scene.frame_packet(1.0, Some((640, 360))).post;
    scene.end_frame();
    (scene.camera().eye(), post)
}

/// The view's told where the player is drawn, and not where the simulation has them: else the floor under somebody whom a
/// timeline stands on a roof would fade.
#[test]
fn floors_stay_whole_under_a_player_whom_a_timeline_lifts() {
    const FRAME: f32 = 1.0 / 60.0;
    let feet = |scene: &mut Staged| {
        let packet = scene.frame_packet(1.0, Some((640, 360)));
        packet.main_view().expect("a view").feet.expect("somebody's followed")
    };
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    timeline_frame(&mut scene, FRAME);
    let before = feet(&mut scene);
    let text = include_str!("../../../../content/sequences/square_handshake.timeline.ron");
    let handshake = sapphire_timeline::TimelineDocument::from_ron(text).expect("reads");
    let roof = Origin { position: Vec3::Y * 3.0, ..Origin::default() };
    scene.show.play_timeline(Arc::new(handshake.cook().expect("cooks")), roof);
    timeline_frame(&mut scene, FRAME);
    assert_eq!(feet(&mut scene), 3.0, "where the timeline has them");
    for _ in 0..600 {
        timeline_frame(&mut scene, FRAME);
    }
    assert!(scene.show.timeline_player().is_none(), "it's over");
    assert!((feet(&mut scene) - before).abs() < 1e-3, "and where the fight has them again");
}

/// What Q1's golden shows, all the way through: the fight's held, the view goes to the shot and the post
/// takes its offsets, and at the end everything's as it was, the post at once and the view by its blend.
#[test]
fn a_timeline_takes_the_view_and_the_post_and_gives_them_back() {
    const FRAME: f32 = 1.0 / 60.0;
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    let (eye_before, post_before) = timeline_frame(&mut scene, FRAME);
    scene.show.play_timeline(square_look(), Origin::default());
    assert!(scene.show.holds_simulation());
    assert_eq!(scene.show.timeline_player().map(TimelinePlayer::length), Some(4.0));

    for _ in 0..120 {
        timeline_frame(&mut scene, FRAME);
    }
    let (eye, post) = timeline_frame(&mut scene, FRAME);
    assert!(scene.show.holds_simulation());
    assert!(eye.distance(eye_before) > 3.0, "on the shot: {eye} from {eye_before}");
    assert!(eye.z < 3.0, "in front of the player, where no rig goes: {eye}");
    let shot = *scene.frame_packet(1.0, Some((640, 360))).main_view().expect("a view");
    assert_eq!(
        (shot.solid_fade, shot.foliage_fade),
        (SOLID_FADE, FOLIAGE_FADE),
        "a shot fades as the fight does"
    );
    assert_eq!(shot.feet, Some(scene.show.player_feet(1.0).expect("a player").y));
    assert!((post.exposure - post_before.exposure + 0.35).abs() < 1e-3, "{}", post.exposure);
    assert!((post.vignette.intensity - post_before.vignette.intensity - 0.8).abs() < 1e-3);

    let frames_left = 2.1 / FRAME;
    for _ in 0..frames_left as u32 {
        timeline_frame(&mut scene, FRAME);
    }
    assert!(!scene.show.holds_simulation());
    assert!(scene.show.timeline_player().is_none(), "it's gone once it's over");
    let (eye, post) = timeline_frame(&mut scene, FRAME);
    assert_eq!(post, post_before, "handing back moves nothing");
    assert!(eye.distance(eye_before) > 0.01, "the view's still on its way back: {eye}");
    for _ in 0..180 {
        timeline_frame(&mut scene, FRAME);
    }
    let (eye, _) = timeline_frame(&mut scene, FRAME);
    assert!(eye.distance(eye_before) < 0.01, "and home: {eye} for {eye_before}");
}

#[test]
fn placed_tracks_move_render_roots_through_the_origin_and_release_on_skip() {
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    let actor = scene.character();
    let root = |stage: &Staged| stage.world().get::<RenderTransform>(actor).unwrap().0;
    timeline_frame(&mut scene, 0.0);
    let before = root(&scene);
    let text = r#"(type:"sapphire::timeline::TimelineDocument",version:4,data:(
        length:3.0, clock:Real,
        characters:[(role:"hero", places:[
          (at:0.0, position:(1.0,0.0,0.0), yaw_degrees:0.0),
          (at:2.0, position:(3.0,0.0,0.0), yaw_degrees:0.0)])]))"#;
    let timeline = sapphire_timeline::TimelineDocument::from_ron(text).unwrap().cook().unwrap();
    let origin = Origin { position: Vec3::new(10.0, 0.0, 0.0), yaw: std::f32::consts::FRAC_PI_2 };
    scene.show.play_timeline(Arc::new(timeline), origin);
    timeline_frame(&mut scene, 1.0);
    let expected =
        Mat4::from_rotation_translation(Quat::from_rotation_y(origin.yaw), Vec3::new(10.0, 0.0, -2.0));
    assert!(root(&scene).abs_diff_eq(expected, 1e-4));
    assert_eq!(scene.show.skip_timeline(), Some(1000));
    timeline_frame(&mut scene, 0.0);
    assert!(root(&scene).abs_diff_eq(before, 1e-4));
}

/// A role a timeline places is drawn where its track has it on the same frame, whether or not anyone plays a graph.
#[cfg(feature = "dev")]
#[test]
fn a_placed_track_is_drawn_on_its_own_frame_without_graphs() {
    let content = content_tests::mounted();
    let (mut stage, _) = arena_stage(ArenaShot::Director);
    let text = r#"(type:"sapphire::timeline::TimelineDocument",version:4,data:(
        length:3.0, clock:Real,
        characters:[(role:"hero", places:[
          (at:0.0, position:(1.0,0.0,0.0), yaw_degrees:0.0),
          (at:2.0, position:(3.0,0.0,0.0), yaw_degrees:0.0)])]))"#;
    let timeline = sapphire_timeline::TimelineDocument::from_ron(text).unwrap().cook().unwrap();
    stage.show.play_timeline(Arc::new(timeline), Origin::default());
    let drawn = [0.5; 3].map(|dt| {
        stage.drive_arena_camera(dt, Vec2::ZERO, 0.0);
        let Staged { scene, show, .. } = &mut stage;
        scene.animate(&content, 1.0, show);
        scene.frame_packet(1.0, Some((640, 360)), show);
        scene.end_frame();
        scene.world().get::<RenderTransform>(scene.character()).expect("drawn").0.w_axis.x
    });
    assert_eq!(drawn, [1.5, 2.0, 2.5]);
}

#[test]
fn a_skip_lets_go_on_the_next_frame_and_blends_home() {
    const FRAME: f32 = 1.0 / 60.0;
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    let (eye_before, post_before) = timeline_frame(&mut scene, FRAME);
    assert_eq!(scene.show.skip_timeline(), None, "nothing to skip");
    scene.show.play_timeline(square_look(), Origin::default());
    for _ in 0..90 {
        timeline_frame(&mut scene, FRAME);
    }
    let at_ms = scene.show.skip_timeline().expect("playing");
    assert_eq!(scene.show.skip_timeline(), None, "the same run cannot skip twice");
    assert!((1450..=1550).contains(&at_ms), "{at_ms} ms in");
    assert!(!scene.show.holds_simulation(), "the fight goes on from here");
    let (eye, post) = timeline_frame(&mut scene, FRAME);
    assert_eq!(post, post_before);
    assert!(eye.distance(eye_before) > 1.0, "a blend, not a cut: {eye}");
    for _ in 0..180 {
        timeline_frame(&mut scene, FRAME);
    }
    let (eye, _) = timeline_frame(&mut scene, FRAME);
    assert!(eye.distance(eye_before) < 0.01, "and home: {eye} for {eye_before}");
}

#[test]
fn restarting_mid_shot_returns_the_view_and_focus_immediately() {
    use crate::combat::{Combat, CombatOption};

    const FRAME: f32 = 1.0 / 60.0;
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    let mut fight = Combat::new(&CombatOption::Fight { script: None, party: false }).expect("fight");
    scene.follow_simulation(fight.simulation(), fight.cast());
    let (home, post) = timeline_frame(&mut scene, FRAME);
    scene.show.show_timeline(TimelineShow::of_move(focused_look(2.0), Origin::default()));
    for _ in 0..60 {
        timeline_frame(&mut scene, FRAME);
    }
    assert!(scene.show.arena.as_ref().expect("arena").takeover_weight() > 0.9);
    fight.restart();
    scene.follow_simulation(fight.simulation(), fight.cast());
    let (eye, after) = timeline_frame(&mut scene, FRAME);
    assert_eq!(scene.show.arena.as_ref().expect("arena").takeover_weight(), 0.0);
    assert_eq!(after.focus, post.focus);
    assert!(eye.distance(home) < 0.01);
    scene.drive_arena_camera(FRAME, Vec2::new(0.2, 0.0), 0.0);
    for _ in 0..30 {
        timeline_frame(&mut scene, FRAME);
    }
    assert!(scene.camera().eye().distance(home) > 0.01);
}

/// A timeline that holds the fight from before its first step has its people all the same, and they can be posed.
#[cfg(feature = "dev")]
#[test]
fn a_timeline_before_the_first_step_has_its_people() {
    use crate::combat::{Combat, CombatOption};

    let mut content = content_tests::mounted();
    let (mut staged, _) = arena_stage(ArenaShot::Director);
    let option = CombatOption::Fight { script: None, party: false };
    let mut fight = Fight {
        show: std::mem::take(&mut staged.show),
        combat: Some(Combat::new(&option).expect("fight")),
        ..Fight::default()
    };
    let has_people = |fight: &Fight| fight.show.arena.as_ref().expect("arena").clock_ticks(0).is_some();
    fight.follow_content(&mut staged.scene, &mut content, ContentChanges::default());
    assert!(!has_people(&fight), "it begins with its first step");
    fight.show.play_timeline(square_look(), Origin::default());
    fight.follow_content(&mut staged.scene, &mut content, ContentChanges::default());
    assert!(has_people(&fight));
}

#[test]
fn replacing_a_shot_with_post_only_blends_home() {
    const FRAME: f32 = 1.0 / 60.0;
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    let (home, _) = timeline_frame(&mut scene, FRAME);
    scene.show.play_timeline(square_look(), Origin::default());
    for _ in 0..90 {
        timeline_frame(&mut scene, FRAME);
    }
    let mut post = square_look();
    Arc::make_mut(&mut post).presentation.camera = None;
    scene.show.play_timeline(post, Origin::default());
    assert!(timeline_frame(&mut scene, FRAME).0.distance(home) > 1.0);
    for _ in 0..180 {
        timeline_frame(&mut scene, FRAME);
    }
    assert!(scene.camera().eye().distance(home) < 0.01);
}

#[test]
fn replacing_a_shot_with_another_blends_to_it() {
    const FRAME: f32 = 1.0 / 60.0;
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    scene.show.play_timeline(square_look(), Origin::default());
    for _ in 0..90 {
        timeline_frame(&mut scene, FRAME);
    }
    let (first, _) = timeline_frame(&mut scene, FRAME);
    let aside = Origin { position: Vec3::X * 5.0, yaw: 0.0 };
    scene.show.play_timeline(square_look(), aside);
    let (mut last, mut most) = (first, 0.0_f32);
    for _ in 0..90 {
        let (eye, _) = timeline_frame(&mut scene, FRAME);
        most = most.max(eye.distance(last));
        last = eye;
    }
    assert!(last.distance(first) > 3.0, "it's on the new one's shot: {last} from {first}");
    assert!(most < 1.0, "a blend, not a cut: {most} m in a frame");
}

/// A shot of the square keyed to keep a plane `distance` metres out sharp all its length (M5 L8).
fn focused_look(distance: f32) -> Arc<Timeline> {
    let focus = format!("focus: Some((on: Distance({distance}), near: 1.0, far: 3.0, blur: 0.01))");
    let text = format!(
        r#"(
            type: "sapphire::timeline::TimelineDocument",
            version: 3,
            data: (
                length: 4.0,
                clock: Real,
                camera: Some((
                    blend_in: 0.15,
                    blend_out: 0.2,
                    eye: Exact,
                    keys: [
                        (at: 0.0, eye: (6.0, 1.3, 2.4), look_at: (3.2, 1.2, 5.0), fov_degrees: 40.0, {focus}),
                        (at: 4.0, eye: (1.0, 1.6, 2.2), look_at: (3.2, 1.3, 5.0), fov_degrees: 32.0, {focus}),
                    ],
                )),
            ),
        )"#
    );
    let document = sapphire_timeline::TimelineDocument::from_ron(&text).expect("reads");
    Arc::new(document.cook().expect("cooks"))
}

/// A timeline played in place of another lands on its own focus on its first frame, as the first did: the
/// plane the last one held is no shot of this one's to ease from (M5 L8).
#[test]
fn a_new_timeline_lands_on_its_own_focus() {
    const FRAME: f32 = 1.0 / 60.0;
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    scene.show.play_timeline(focused_look(2.0), Origin::default());
    let (_, post) = timeline_frame(&mut scene, FRAME);
    assert_eq!(post.focus.distance, 2.0, "the first lands at once");
    for _ in 0..30 {
        timeline_frame(&mut scene, FRAME);
    }
    scene.show.play_timeline(focused_look(10.0), Origin::default());
    let (_, post) = timeline_frame(&mut scene, FRAME);
    assert_eq!(post.focus.distance, 10.0, "the next lands on its own, not eased from the last one's");
}

/// One with no camera has no focus to land on: the last one's fades with the blend back, as after its end.
#[test]
fn a_new_timeline_with_no_camera_lets_the_last_focus_fade_with_the_view() {
    const FRAME: f32 = 1.0 / 60.0;
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    scene.show.play_timeline(focused_look(2.0), Origin::default());
    for _ in 0..90 {
        timeline_frame(&mut scene, FRAME);
    }
    let (_, focused) = timeline_frame(&mut scene, FRAME);
    let mut unfocused = focused_look(2.0);
    Arc::make_mut(&mut unfocused).presentation.camera = None;
    scene.show.play_timeline(unfocused, Origin::default());
    let mut last = focused.focus.blur;
    assert!(last > 0.009, "{last}");
    for frame in 0..180 {
        let blur = timeline_frame(&mut scene, FRAME).1.focus.blur;
        assert!((0.0..0.0015).contains(&(last - blur)), "from {last} to {blur} at frame {frame}");
        last = blur;
    }
    assert_eq!(last, 0.0);
}

/// A shot that cuts home takes its blur with it on that frame, whether it's skipped or another timeline with no
/// camera takes its place.
#[test]
fn a_shot_that_cuts_home_leaves_no_blur_behind() {
    const FRAME: f32 = 1.0 / 60.0;
    let mut cuts = focused_look(2.0);
    Arc::make_mut(&mut cuts).presentation.camera.as_mut().expect("a shot").blend_out = 0.0;
    let mut unfocused = focused_look(2.0);
    Arc::make_mut(&mut unfocused).presentation.camera = None;
    for next in [None, Some(unfocused)] {
        let (mut scene, _) = arena_stage(ArenaShot::Director);
        let (home, _) = timeline_frame(&mut scene, FRAME);
        scene.show.play_timeline(Arc::clone(&cuts), Origin::default());
        for _ in 0..90 {
            timeline_frame(&mut scene, FRAME);
        }
        assert!(timeline_frame(&mut scene, FRAME).1.focus.blur > 0.009);
        match next {
            Some(next) => scene.show.play_timeline(next, Origin::default()),
            None => assert!(scene.show.skip_timeline().is_some()),
        }
        let (eye, post) = timeline_frame(&mut scene, FRAME);
        assert!(eye.distance(home) < 0.01, "home at once: {eye}");
        assert_eq!(post.focus.blur, 0.0);
    }
}

/// A timeline's time scale is on the simulation's world, and what the scene's clock times has to stay
/// with it, as it does with a perfect dodge.
#[test]
fn the_scenes_clock_follows_a_timelines_time_scale() {
    let text = include_str!("../../../../crates/sapphire_timeline/test_content/cinematic.timeline.ron");
    let timeline = sapphire_timeline::TimelineDocument::from_ron(text).expect("reads").cook().expect("cooks");
    let mut sim = Simulation::new(sapphire_gameplay::SimConfig::default());
    let id = sim.add_timeline(timeline.simulation).expect("loads");
    sim.play_timeline(id).expect("plays");
    let mut scene = scene();
    let mut slowed = false;
    for _ in 0..timeline.presentation.length as u32 * TICK_HZ + 2 {
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        scene.follow_simulation(&sim, &[]);
        let world = sim.world().resource::<WorldClock>().0.effective_scale();
        assert_eq!(scene.world_clock_mut().0.effective_scale(), world);
        slowed |= world < 1.0;
    }
    assert!(slowed, "the timeline's scale came and went");
    assert_eq!(scene.world_clock_mut().0.effective_scale(), 1.0);
}

/// A cutscene started within a perfect dodge's slow motion plays at its own speed, the scene's clock and the
/// world's sounds with it, and what was left of the slow motion comes back with the fight's next step.
#[test]
fn a_cutscene_isnt_slowed_by_the_dodge_before_it() {
    let mut scene = scene();
    scene.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table resolves");
    let mut sim = Simulation::new(sapphire_gameplay::SimConfig::default());
    let step = |sim: &mut Simulation, scene: &mut Staged| {
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        scene.follow_simulation(sim, &[]);
        scene.show_cues(sim);
    };
    let scales = |scene: &mut Staged| {
        (scene.world_clock_mut().0.effective_scale(), scene.cue_sounds().world_time_scale)
    };
    sim.request_slow_motion(200, 30);
    step(&mut sim, &mut scene);
    let slowed = sim.world().resource::<WorldClock>().0.effective_scale();
    assert!(slowed < 1.0);
    assert_eq!(scales(&mut scene), (slowed, slowed));

    scene.show.play_timeline(square_look(), Origin::default());
    for _ in 0..3 {
        timeline_frame(&mut scene, 1.0 / 60.0);
        assert!(scene.show.holds_simulation());
        assert_eq!(scales(&mut scene), (1.0, 1.0), "held, at the cutscene's own speed");
    }

    scene.show.skip_timeline().expect("playing");
    timeline_frame(&mut scene, 1.0 / 60.0);
    assert!(!scene.show.holds_simulation());
    step(&mut sim, &mut scene);
    assert_eq!(scales(&mut scene), (slowed, slowed), "the fight goes on as it was");
}

/// A conversation opened within a slow motion, as one is by the step after a cutscene that began in a perfect
/// dodge's, is read at the world's own speed, and what was left of the slow motion comes back with the next step.
#[test]
fn a_conversation_isnt_slowed_by_the_dodge_before_it() {
    let option = CombatOption::Run {
        scenario: "dialogue-flag".to_owned(),
        start: sapphire_gameplay::replay::RunStart::default(),
        script: None,
        keep: None,
    };
    let mut staged = scene();
    staged.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table resolves");
    let mut fight = Fight {
        combat: Some(Combat::new(&option).expect("sets up")),
        show: std::mem::take(&mut staged.show),
        dialogue: DialogueRunner::new(vec![Arc::new(sapphire_script::scenarios::ward_guide())]),
        ..Fight::default()
    };
    let mut sim = Simulation::new(sapphire_gameplay::SimConfig::default());
    let step = |sim: &mut Simulation, fight: &mut Fight, scene: &mut Scene| {
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        fight.show.follow_simulation(scene, sim, &[]);
        fight.show.show_cues(scene, sim);
    };
    let frame = |fight: &mut Fight, scene: &mut Scene| {
        fight.present(scene, 1.0, None);
        (scene.world_clock_mut().0.effective_scale(), fight.show.cue_sounds().world_time_scale)
    };
    sim.request_slow_motion(200, 30);
    step(&mut sim, &mut fight, &mut staged.scene);
    let slowed = sim.world().resource::<WorldClock>().0.effective_scale();
    assert!(slowed < 1.0);
    assert_eq!(frame(&mut fight, &mut staged.scene), (slowed, slowed));

    let run = fight.combat.as_mut().expect("on");
    fight.dialogue.open(sapphire_gameplay::DialogueId::from_raw(0), run).expect("it opens");
    for _ in 0..3 {
        assert!(fight.holds_step());
        assert!(fight.show.cue_sounds().held, "its loops wait too");
        assert_eq!(frame(&mut fight, &mut staged.scene), (1.0, 1.0), "held, at the world's own speed");
    }

    let run = fight.combat.as_mut().expect("on");
    for _ in 0..16 {
        if fight.dialogue.is_open() && !fight.dialogue.next(run).expect("goes on") {
            assert!(fight.dialogue.choose(0, run).expect("answers"));
        }
    }
    assert!(!fight.holds_step());
    step(&mut sim, &mut fight, &mut staged.scene);
    assert!(!fight.show.cue_sounds().held);
    assert_eq!(frame(&mut fight, &mut staged.scene), (slowed, slowed), "the fight goes on as it was");
}

/// A cutscene holds a fight that steps itself, and the fight takes its next step once it's let go, with
/// the fighters' clock never drawn behind what the hold drew.
#[test]
fn a_cutscene_holds_the_fight_and_a_skip_lets_it_go() {
    let option = CombatOption::Fight { script: Some("idle".to_owned()), party: false };
    let (mut staged, _) = arena_stage(ArenaShot::Director);
    let mut fight = Fight {
        combat: Some(Combat::new(&option).expect("sets up")),
        show: std::mem::take(&mut staged.show),
        ..Fight::default()
    };
    let tick = |fight: &Fight| fight.combat.as_ref().expect("on").simulation().tick();
    let mut laps = FrameLaps::default();
    fight.step_alone(&mut staged.scene, &mut laps);
    let started = tick(&fight);
    assert_eq!(fight.show.alpha_of_fighters(0.25), 0.25, "a fight going on draws between its steps");
    let waits = |fight: &Fight, scene: &Scene| fight.cue_sounds(false, scene).held;
    assert!(!waits(&fight, &staged.scene));

    fight.show.play_timeline(square_look(), Origin::default());
    for _ in 0..30 {
        fight.step_alone(&mut staged.scene, &mut laps);
    }
    assert_eq!(tick(&fight), started, "held");
    assert_eq!(fight.show.alpha_of_fighters(0.25), 1.0, "on the latest step");
    assert!(waits(&fight, &staged.scene), "and its loops with it");

    fight.show.skip_timeline().expect("playing");
    assert_eq!(fight.show.alpha_of_fighters(0.25), 1.0, "and still, until there's another");
    fight.step_alone(&mut staged.scene, &mut laps);
    assert_eq!(tick(&fight), started + 1);
    assert_eq!(fight.show.alpha_of_fighters(0.25), 0.25);
    assert!(!waits(&fight, &staged.scene));
}

/// A run that's another simulation, whose own count starts from 0 again, places its props under new numbers, so none is
/// taken for one of the last run's that moved. So does one that starts over in place.
#[test]
fn no_two_runs_props_have_a_number_in_common() {
    let option = CombatOption::Run {
        scenario: "coopers-yard".to_owned(),
        start: sapphire_gameplay::replay::RunStart::default(),
        script: None,
        keep: None,
    };
    let yard = || Combat::new(&option).expect("sets up");
    let mut fight = Fight { combat: Some(yard()), ..Fight::default() };
    let mut ground = sapphire_ground::Ground::default();
    let mut placed = |fight: &mut Fight| -> Vec<PropNumber> {
        ground.place_props(|props| assert!(fight.place_props(1.0, None, props)));
        let props = fight.combat.as_ref().expect("on").simulation().props();
        let names = props.iter().map(|prop| prop.name.expect("the document's").as_u64());
        names.map(|name| ground.prop_named(name, &mut 0).expect("placed").number).collect()
    };
    let mut seen = std::collections::HashSet::new();
    for run in 0..3 {
        let numbers = placed(&mut fight);
        assert!(!numbers.is_empty());
        assert_eq!(placed(&mut fight), numbers, "the same run's keep theirs");
        for number in numbers {
            assert!(seen.insert(number), "{number:?} again in run {run}");
        }
        fight.combat = Some(yard());
    }
    // One that starts over in place, as only the stock fight does, which has no props yet.
    let mut combat = Combat::new(&CombatOption::Fight { script: None, party: false }).expect("sets up");
    let first = fight.show.number_run(combat.simulation().run());
    combat.restart();
    assert_ne!(fight.show.number_run(combat.simulation().run()), first);
}

/// A new fight stands everyone somewhere else, so the renderer hears of it once: temporal AA drops
/// what it drew of the last fight, and velocity counts the camera as unmoved. A swap, which stands
/// someone new in the same place with the camera going on, isn't a cut.
#[test]
fn a_new_fight_cuts_the_view_once_and_a_swap_doesnt() {
    use sapphire_gameplay::replay::{Recording, SCENARIOS, find_scenario, find_script};

    let scenario = find_scenario(&SCENARIOS, crate::arena::SCENARIO).expect("listed");
    let cut_of = |scene: &mut Staged| {
        let cut = scene.frame_packet(1.0, Some((16, 9))).main_view().expect("a view").cut;
        scene.end_frame();
        cut
    };
    let (mut scene, _) = arena_stage(ArenaShot::Follow);
    assert!(!cut_of(&mut scene), "a first frame has nothing to drop");
    let mut first = Recording::new(scenario, scenario.config).expect("sets up");
    let cast = first.cast().to_vec();
    let mut source = find_script("arena-walk").expect("listed");
    for _ in 0..80 {
        first.step(&mut source).expect("short");
        scene.follow_simulation(first.simulation(), &cast);
    }
    assert!(!cut_of(&mut scene), "a fight going on");

    let mut next = Recording::new(scenario, scenario.config).expect("sets up");
    next.step(&mut source).expect("short");
    scene.follow_simulation(next.simulation(), &cast);
    // A frame with no target draws no view, and leaves the cut for the one that does.
    let _ = scene.frame_packet(1.0, None);
    scene.end_frame();
    assert!(cut_of(&mut scene), "the new fight's first view");
    assert!(!cut_of(&mut scene), "and only that");

    let party = find_scenario(&SCENARIOS, crate::arena::PARTY_SCENARIO).expect("listed");
    let mut swapping = Recording::new(party, party.config).expect("sets up");
    let cast = swapping.cast().to_vec();
    let mut source = find_script("party-swap").expect("listed");
    let (mut scene, _) = arena_stage(ArenaShot::Follow);
    for _ in 0..240 {
        swapping.step(&mut source).expect("short");
        scene.follow_simulation(swapping.simulation(), &cast);
        assert!(!cut_of(&mut scene), "tick {}", swapping.simulation().tick());
    }
    assert!(swapping.simulation().party().swaps() > 0, "it swapped");
}

#[test]
fn the_packet_keeps_the_directors_pose_through_the_pole_and_large_rolls() {
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    for (z, roll) in [(20.0, 0.0), (19.999, -30.0), (20.001, 30.0), (25.0, 90.0), (25.0, -90.0)] {
        let mut timeline = square_look();
        let track = Arc::make_mut(&mut timeline).presentation.camera.as_mut().expect("camera");
        track.blend_in = 0.0;
        for key in &mut track.keys {
            key.eye = [30.0, 3.0, 20.0];
            key.look_at = [30.0, 0.0, z];
            key.roll_degrees = roll;
        }
        scene.show.play_timeline(timeline, Origin::default());
        scene.drive_arena_camera(1.0 / 60.0, Vec2::ZERO, 0.0);
        let data = scene.frame_packet(1.0, Some((640, 360))).main_view().expect("view").camera;
        scene.end_frame();
        let arena = scene.show.arena.as_mut().expect("arena");
        assert_eq!(arena.takeover_weight(), 1.0);
        let pose = arena.director().expect("director").pose();
        assert!(data.view.inverse().is_finite());
        assert_eq!(data.position, pose.eye);
        assert!(data.view.abs_diff_eq(pose.view(), 1e-5));
    }
}

/// The director's shake rolls the view the frame draws.
#[test]
fn a_directors_shake_rolls_the_view_the_frame_draws() {
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    // How far the view's right has left level, from a frame `dt` seconds on.
    let tilt = |scene: &mut Staged, dt: f32| {
        assert!(scene.drive_arena_camera(dt, sapphire_math::Vec2::ZERO, 0.0));
        let view = scene.frame_packet(1.0, Some((16, 9))).main_view().expect("a view").camera.view;
        scene.end_frame();
        view.inverse().x_axis.y.abs()
    };
    assert!(tilt(&mut scene, 1.0 / 60.0) < 1e-5, "level with no shake");
    let director = scene.show.arena.as_mut().expect("built").director().expect("this shot has one");
    let finish = director.tuning().shake_id("finish").expect("a shipped preset");
    director.fire_shake(finish, 1.0);
    let most = (0..30).map(|_| tilt(&mut scene, 1.0 / 60.0)).fold(0.0_f32, f32::max);
    assert!(most > 1e-3, "it rolls: {most}");
}

/// The arena stands its two actors where the simulation has them, and no turntable moves them:
/// at their spawn points before a replay moves them, then each step's position, and the camera
/// follows the player. Moved or not, its town is the look-dev stage's, on its day.
#[test]
fn the_arena_stands_its_actors_where_the_simulation_has_them() {
    use sapphire_gameplay::arena::spawns;
    use sapphire_gameplay::replay::{Recording, SCENARIOS, find_scenario, find_script};

    let (mut scene, figure) = arena_stage(ArenaShot::Follow);
    assert_eq!(scene.time_of_day().timeline(), &lookdev::day(), "the look-dev stage's day");
    assert!(scene.world().get::<Turntable>(scene.character()).is_none());

    let spawns = spawns();
    let (character, enemy) = (scene.character(), scene.show.arena.as_ref().expect("built").entity(1));
    let origin = |scene: &Staged, entity: Entity| {
        scene.world().get::<RenderTransform>(entity).expect("placed").0.transform_point3(Vec3::ZERO)
    };
    let _ = scene.frame_packet(1.0, Some((16, 9)));
    scene.end_frame();
    assert_eq!(origin(&scene, character), spawns.player.position());
    assert_eq!(origin(&scene, enemy), spawns.enemy.position());
    assert_eq!(scene.figure(), figure);
    // Drawn at its own size, with its blade where the model holds it, facing where it faces.
    let (warrior, blade) = pair(&scene.show.warriors[0]);
    let scale = Look::warrior().scale;
    let transform = |scene: &Staged, entity| scene.world().get::<RenderTransform>(entity).expect("placed").0;
    let upright = transform(&scene, warrior).transform_vector3(Vec3::Y).length();
    assert!((upright - scale).abs() < 1e-5, "{upright}");
    let hand = transform(&scene, blade).transform_point3(Vec3::ZERO);
    let expected = spawns.enemy.position() + Vec3::new(0.0, scale, 0.0);
    assert!(hand.distance(expected) < 1e-5, "{hand}");
    let packet = scene.packet();
    assert_eq!(packet.characters.len(), 3, "all three are lit as characters");

    let scenario = find_scenario(&SCENARIOS, crate::arena::SCENARIO).expect("listed");
    let mut recording = Recording::new(scenario, scenario.config).expect("sets up");
    let mut source = find_script("arena-walk").expect("listed");
    let cast = recording.cast().to_vec();
    for _ in 0..80 {
        recording.step(&mut source).expect("short");
        scene.follow_simulation(recording.simulation(), &cast);
    }
    let walked = recording.simulation().actor(cast[0]).expect("alive").position;
    let view = scene.frame_packet(1.0, Some((16, 9))).main_view().expect("a view").camera;
    let eye = view.position;
    scene.end_frame();
    assert_eq!(origin(&scene, character), walked);
    assert_eq!(origin(&scene, enemy), spawns.enemy.position(), "the enemy stands");
    assert!(walked.distance(spawns.player.position()) > 1.5, "it walked: {walked}");
    let target = crate::arena::follow_target(walked);
    assert!((eye.distance(target) - ArenaShot::Follow.camera(walked).eye().distance(target)).abs() < 1e-4);
    assert!(eye.z > walked.z, "the camera came with it: {eye}");

    // The director's view is the frame's and the stick's, behind the player and framing both.
    let (mut scene, _) = arena_stage(ArenaShot::Director);
    let player = spawns.player.position();
    let view = scene.frame_packet(1.0, Some((16, 9))).main_view().expect("a view").camera;
    let eye = view.position;
    scene.end_frame();
    assert!(eye.z > player.z, "behind the player, who faces -Z: {eye}");
    assert!(eye.distance(player) > 2.0, "{eye}");
    assert!((scene.camera().eye() - eye).length() < 1e-3, "{eye}");
    let heading = scene.camera_heading();
    assert!(sapphire_math::det::cos(heading) < -0.8, "it looks along -Z: {heading}");
    assert!(
        (sapphire_math::det::sin(heading - scene.camera().heading())).abs() < 1e-3,
        "the camera's and the director's headings agree: {heading}, {}",
        scene.camera().heading()
    );
    // A look turns it, and nothing moves it without time.
    assert!(scene.drive_arena_camera(1.0 / 60.0, sapphire_math::Vec2::new(0.2, 0.0), 0.0));
    let _ = scene.frame_packet(1.0, Some((16, 9)));
    scene.end_frame();
    assert_ne!(scene.camera_heading(), heading);
    // With another shot it takes nothing, and the plain camera's heading is the one.
    let (mut scene, _) = arena_stage(ArenaShot::Follow);
    assert!(!scene.drive_arena_camera(1.0, sapphire_math::Vec2::ZERO, 0.0));
    assert_eq!(scene.camera_heading(), scene.camera().heading());
}

/// A fight fades its fighters near the eye (M4 C7): each enemy from a capsule as wide as it's framed, what it
/// holds and the player's blade with their holders, and the player by the scene's own range.
#[test]
fn a_fight_fades_its_fighters_near_the_eye() {
    let (mut scene, _) = arena_stage(ArenaShot::Follow);
    let (warrior, blade) = pair(&scene.show.warriors[0]);
    let near = |entity| scene.world().get::<NearFade>(entity).copied();
    let reach = Look::warrior().sizes().framed_radius;
    assert_eq!(near(warrior), Some(NearFade::Reach { radius: reach, range: FIGHTER_FADE }));
    assert_eq!(near(blade), Some(NearFade::With(warrior)));
    assert_eq!(near(scene.character()), None, "the player fades by the scene's range");
    // Nothing near the eye at the start, so all three are whole.
    let packet = scene.frame_packet(1.0, Some((16, 9)));
    let view = packet.main_view().expect("a view");
    assert_eq!(view.foliage_fade, FOLIAGE_FADE, "and the leaves near it");
    assert_eq!(view.solid_fade, SOLID_FADE, "and what's solid");
    let feet = view.feet.expect("the follow camera says whom it follows");
    assert_eq!(packet.characters.len(), 3);
    assert!(packet.characters.iter().all(|listed| listed.opacity == 1.0), "{:?}", packet.characters);
    let player = scene.show.player_feet(1.0).expect("a fight has a player");
    assert_eq!(feet, player.y, "a floor is measured from the player's feet");
}

/// The enemy stands beside the character in a shape of its own, and its blade lights as it does
/// but casts no capsule, so it adds nothing to shadows or occlusion. Each keeps its pose and
/// transform through a device loss's new meshes.
#[test]
fn the_enemy_stands_beside_the_character_in_a_shape_of_its_own() {
    let mut scene = Staged::of(Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false));
    let figure = Figure {
        head: Vec3::new(0.0, 1.45, 0.0),
        feet: Vec3::ZERO,
        floor: 0.0,
        body_radius: 0.16,
        face: Quat::IDENTITY,
        expression: FaceExpression::default(),
        binds: sapphire_assets::rig::ExpressionBinds::NONE,
    };
    let town = TownMeshes {
        plants: [MeshHandle::from_raw(2); 8],
        mountains: [MeshHandle::from_raw(3); lookdev::MOUNTAINS.len()],
    };
    let pose = RenderPose::new(vec![Affine3A::IDENTITY; 2], Vec::new());
    scene.spawn_look_dev(Shot::Enemy, LookDev { town, fog_cards: None, pose: pose.clone(), figure });
    let warrior_figure = Figure {
        head: Vec3::new(0.0, 2.0, 0.0),
        feet: Vec3::ZERO,
        floor: 0.0,
        body_radius: 0.3,
        face: Quat::IDENTITY,
        expression: FaceExpression::default(),
        binds: sapphire_assets::rig::ExpressionBinds::NONE,
    };
    let held = enemy::Held {
        pose,
        figure: warrior_figure,
        grip: Some(enemy::Grip { hand: 0, at: Mat4::from_translation(Vec3::new(-0.8, 1.2, 0.0)) }),
        sizes: Look::warrior().sizes(),
        breathes: true,
    };
    let meshes = EnemyMeshes { warrior: MeshHandle::from_raw(4), blade: Some(MeshHandle::from_raw(5)) };
    scene.spawn_enemy(meshes, held);
    scene.step();
    let (warrior, blade) = pair(&scene.show.warriors[0]);
    let (warrior, blade) = (InstanceId(warrior.to_bits()), InstanceId(blade.to_bits()));
    let character = InstanceId(scene.character().to_bits());
    let packet = scene.frame_packet(1.0, Some((1920, 1080)));
    assert_eq!(packet.characters.len(), 3, "the character, the warrior and its blade");
    assert_eq!(packet.skinned.iter().filter(|skinned| skinned.id == warrior).count(), 1, "the pose is sent");
    let listed = |id| packet.characters.iter().find(|character| character.id == id).expect("listed");
    let scale = Look::warrior().scale;
    assert!(
        (listed(warrior).body.radius - warrior_figure.body_radius * scale).abs() < 1e-4,
        "its own body, placed: {:?}",
        listed(warrior).body
    );
    assert!((listed(character).body.radius - figure.body_radius).abs() < 1e-5, "the character's own");
    assert!(!listed(blade).body.casts(), "the blade adds no capsule");
    let (warrior_key, blade_key) = (listed(warrior).lighting.key, listed(blade).lighting.key);
    assert!(warrior_key.direction.abs_diff_eq(blade_key.direction, 1e-4), "the two are lit alike");
    scene.end_frame();
    scene.set_enemy_meshes(EnemyMeshes {
        warrior: MeshHandle::from_raw(6),
        blade: Some(MeshHandle::from_raw(7)),
    });
    let packet = scene.frame_packet(1.0, Some((1920, 1080)));
    let drawn: Vec<MeshHandle> = packet.instances.changed.iter().map(|instance| instance.mesh).collect();
    assert!(
        drawn.contains(&MeshHandle::from_raw(6)) && drawn.contains(&MeshHandle::from_raw(7)),
        "{drawn:?}"
    );
}

/// G3's recording, from its start.
fn recorded_fight() -> Combat {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/fight.sreplay");
    let option = CombatOption::Replay { path, to_end: true };
    Combat::new(&option).expect("a committed recording")
}

#[test]
fn attaching_combat_prepares_cues_without_following_a_tick() {
    assert!(sapphire_core::alloc::is_installed());
    let mut staged = scene();
    staged.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table resolves");
    let mut fight = Fight { show: std::mem::take(&mut staged.show), ..Fight::default() };
    let combat = recorded_fight();
    let checksum = combat.simulation().checksum();

    fight.attach_combat(Some(combat));
    let combat = fight.combat.as_ref().expect("attached");
    assert_eq!(combat.simulation().tick(), 0);
    assert_eq!(combat.simulation().checksum(), checksum);
    assert!(fight.show.followed_run.is_none());
    let (_, first) = sapphire_core::alloc::count_in_scope(|| {
        fight.show.follow_simulation(&mut staged.scene, combat.simulation(), combat.cast())
    });
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(first.allocations, 0);
    }
}

/// A fight whose cues can play a cut-in declares what drawing one builds (M5 L10): the inset path for its picture and
/// the interface's pipeline for its panel, a quad of the interface's list, with no HUD to declare the interface for it
/// (M6 line 56: Z2's `hud-look` probe, whose `bare` arm built the interface at its first cut-in). With its cut-ins off,
/// or no cues, it declares neither.
#[test]
fn a_fight_that_can_play_a_cut_in_declares_its_picture_and_its_panel() {
    let declared = |staged: &Staged| {
        let mut inventory = PipelineInventory::default();
        staged.show.declare_pipelines(&mut inventory);
        (inventory.insets, inventory.ui)
    };
    let mut staged = scene();
    assert_eq!(declared(&staged), (false, false), "no cues, no cut-in");
    staged.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table resolves");
    assert!(staged.show.cutins().is_some_and(CutIns::can_play), "the shipped table's ultimate plays one");
    assert_eq!(declared(&staged), (true, true), "its picture and its panel");
    staged.show.set_cutins(false);
    assert_eq!(declared(&staged), (false, false), "`--cutins off`");
}

/// A recorded fight fired as `--cues` does: the frame the first hit lands in draws its spark and its
/// screen effect and fires its shake, which moves the view from the next, the frames before it draw
/// none of them, and the simulation still reaches its recorded checksums.
#[test]
fn a_fights_first_hit_reaches_the_frame_it_lands_in() {
    let mut combat = recorded_fight();
    let mut scene = scene();
    scene.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table resolves");
    let view_at = |scene: &Staged| scene.camera().camera_data(16.0 / 9.0).view;
    let mut landed = false;
    for _ in 0..200 {
        scene.step();
        let still = view_at(&scene);
        combat.step(&mut no_bindings);
        scene.show_cues(combat.simulation());
        let hit = combat.simulation().cues().any(|cue| cue.about.landed().is_some());
        scene.end_cue_frame(1.0 / TICK_HZ as f32, 1.0 / TICK_HZ as f32, 1.0, &mut ());
        let shaken = view_at(&scene) != still;
        let packet = scene.frame_packet(1.0, Some((640, 360)));
        let (spark, effects) = (!packet.vfx.is_empty(), packet.post.effects);
        scene.end_frame();
        if hit {
            assert!(spark, "the hit's spark");
            assert_ne!(effects, sapphire_render::PostEffects::NONE, "the hit's screen effect");
            assert!(!shaken, "its shake is fired, and reads from where it begins, which is nothing");
            scene.step();
            scene.end_cue_frame(1.0 / TICK_HZ as f32, 1.0 / TICK_HZ as f32, 1.0, &mut ());
            assert!(view_at(&scene) != still, "the hit's shake, a frame on");
            landed = true;
            break;
        }
        assert_eq!(effects, sapphire_render::PostEffects::NONE, "nothing's landed yet");
    }
    assert!(landed, "the fight's first hit comes within 200 ticks");
    combat.check().expect("a fight fired is the fight recorded");
}

/// A step's firing allocates nothing once a whole fight has warmed it (rule R6). The simulation's
/// own steps are left out: a replay's trail of checksums grows.
#[test]
fn a_fights_cues_do_not_allocate_once_warmed() {
    let mut scene = scene();
    scene.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table resolves");
    let mut fight = || {
        let mut combat = recorded_fight();
        let mut allocations = 0;
        for _ in 0..1500 {
            scene.step();
            combat.step(&mut no_bindings);
            let ((), fired) = sapphire_core::alloc::count_in_scope(|| {
                scene.show_cues(combat.simulation());
                scene.end_cue_frame(1.0 / TICK_HZ as f32, 1.0 / TICK_HZ as f32, 1.0, &mut ());
            });
            allocations += fired.allocations;
            let _ = scene.frame_packet(1.0, Some((640, 360)));
            scene.end_frame();
        }
        allocations
    };
    let _ = fight();
    let allocations = fight();
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(allocations, 0, "rule R6");
    }
}

/// Without `--cues`, a fight stepping beside the scene fires nothing, whatever it publishes.
#[test]
fn a_fight_without_the_flag_fires_nothing() {
    let mut combat = recorded_fight();
    let mut scene = scene();
    for _ in 0..200 {
        scene.step();
        combat.step(&mut no_bindings);
        scene.show_cues(combat.simulation());
        scene.end_cue_frame(1.0 / TICK_HZ as f32, 1.0 / TICK_HZ as f32, 1.0, &mut ());
        let packet = scene.frame_packet(1.0, Some((640, 360)));
        assert!(packet.vfx.is_empty());
        assert_eq!(packet.post.effects, sapphire_render::PostEffects::NONE);
        scene.end_frame();
    }
    assert!(scene.cue_show().is_none());
    assert!(scene.cue_sounds().requests.is_empty());
}

/// M6 A6: a fighter's graph event plays in the fight, once each time its pose passes it. The player's clip sends
/// `plant` halfway through each loop, which her graph sends as `footstep_left`: it lands on the square's floor
/// under her, as a clip's own event (no foot), its sound on her emitter with the next frame's audio. Each tick is
/// drawn twice, as a fast display draws it, so the second frame finds nothing changed and doesn't evaluate: its
/// pose sent nothing new, and nothing fires twice. The player clearing that frame's events and the fight firing
/// only an evaluated graph's are each enough for that: without both, every plant fires on two frames running.
#[test]
fn a_fighters_graph_event_plays_once_a_loop_where_she_stands() {
    use sapphire_assets::clip::ClipEvent;
    use sapphire_assets::graph::v2::program::{ProgramEvent, ProgramEventSource};
    use sapphire_assets::graph::v2::{Contact, Foot};
    use sapphire_audio::CueTarget;

    let mut planting = clip();
    planting.events = vec![ClipEvent { tick: 30, name: "plant".into() }];
    let bytes = planting.to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let mut program = graph();
    program.events.push(ProgramEvent {
        name: "footstep_left".into(),
        from: ProgramEventSource::Clip("plant".into()),
        min_weight: 0.0,
    });
    // A foot's marker too, which this clip has none of: with no marker to judge, her moves' `step` plays.
    program.events.push(ProgramEvent {
        name: "footstep_right".into(),
        from: ProgramEventSource::Foot { foot: Foot::Right, contact: Contact::Down },
        min_weight: 0.5,
    });
    let player = driver_of(&table, &program).with_right_hand(1);
    let (mut scene, mut sim, cast) = fighting_on(player, driver(&table), crate::arena::FIGHT_SCENARIO);
    scene.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table resolves");

    let mut fired = Vec::new();
    for frame in 0..480 {
        if frame % 2 == 0 {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            scene.follow_simulation(&sim, &cast);
        }
        let before = scene.cue_show().expect("cues").stats().clip_events;
        scene.animate_fighters(&table, &table, 1.0);
        let show = scene.cue_show().expect("cues");
        let contacts = show.contacts();
        assert_eq!(show.stats().clip_events - before, contacts.len() as u64);
        for contact in contacts {
            assert_eq!(contact.event, sapphire_core::Name::new("footstep_left"));
            assert_eq!(contact.actor, Some(cast[0]), "the player's");
            assert_eq!(contact.foot, None, "a clip's own event");
            let stands = sim.actor(cast[0]).expect("alive").position;
            assert!(
                (contact.at.y - stands.y).abs() < 0.05,
                "on the floor she stands on: {contact:?} at {stands}"
            );
            let sounds = scene.cue_sounds();
            let hers = CueTarget::On(sapphire_cues::emitter_of(cast[0]));
            assert!(
                sounds.requests.iter().any(|request| request.target == hers),
                "its sound, on her emitter"
            );
            fired.push(frame);
        }
        scene.end_cue_frame(1.0 / TICK_HZ as f32, 1.0 / TICK_HZ as f32, 1.0, &mut ());
        scene.end_frame();
    }
    // 240 ticks, the clip's loop at least once a second: a plant a loop, never two in a row of frames.
    assert!(fired.len() >= 2, "{fired:?}");
    // Marked a frame at a time (M6 A6's third review): her clip has no foot markers for her graph's foot event
    // to judge, so her moves' `step` still sounds, as a move clip with none keeps its own.
    assert!(scene.cue_show().expect("cues").footed().is_empty(), "no marker judged, so none footed");
    for pair in fired.windows(2) {
        assert!(pair[1] - pair[0] > 20, "one plant a loop: {fired:?}");
    }
}

/// A fighter whose pose judges her feet is footed (M6 A6's fourth review): her clip lands her right foot once a
/// loop and her graph sends that foot's `Down`, so her moves' `step` is dropped for her, while the enemy, whose
/// graph sends no feet, isn't marked; her footstep sounds on her emitter. Each tick is drawn twice and only the
/// first evaluates her graph: the second keeps the player's mark from the first, so nearly every frame marks her.
#[test]
fn a_fighter_whose_pose_judges_her_feet_is_footed() {
    use sapphire_assets::clip::{ContactTrack, FootMarker, Marker};
    use sapphire_assets::graph::v2::program::{ProgramEvent, ProgramEventSource};
    use sapphire_assets::graph::v2::{Contact, Foot};
    use sapphire_assets::rig::HumanBone;

    let mut stepping = clip();
    stepping.contacts = vec![ContactTrack {
        foot: HumanBone::RightFoot,
        joint: 2,
        planted: false,
        markers: vec![FootMarker { tick: 30, marker: Marker::Down }],
        slide: 0.0,
    }];
    let bytes = stepping.to_cooked().expect("cooked");
    let cooked = Clip::read(&bytes).expect("a valid clip");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(cooked))].into_iter());
    let mut program = graph();
    program.events.push(ProgramEvent {
        name: "footstep_right".into(),
        from: ProgramEventSource::Foot { foot: Foot::Right, contact: Contact::Down },
        min_weight: 0.5,
    });
    let player = driver_of(&table, &program).with_right_hand(1);
    let (mut scene, mut sim, cast) = fighting_on(player, driver(&table), crate::arena::FIGHT_SCENARIO);
    scene.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table resolves");

    let (mut marked, mut steps) = (0, 0);
    for frame in 0..240 {
        if frame % 2 == 0 {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            scene.follow_simulation(&sim, &cast);
        }
        scene.animate_fighters(&table, &table, 1.0);
        let show = scene.cue_show().expect("cues");
        let footed = show.footed();
        assert!(footed.is_empty() || footed == [cast[0]], "only she is footed: {footed:?}");
        marked += usize::from(footed == [cast[0]]);
        steps += show.contacts().iter().filter(|contact| contact.foot.is_some()).count();
        scene.end_cue_frame(1.0 / TICK_HZ as f32, 1.0 / TICK_HZ as f32, 1.0, &mut ());
        scene.end_frame();
    }
    assert!(marked > 200, "her pose judged her feet: footed on {marked} of 240 frames");
    assert!(steps >= 2, "and her right foot sounded: {steps}");
}

/// M6 U14: a fight's line goes up for its length as the audio heard it and `CAPTION_TAIL`, carried as an app's
/// frame carries it: the step says it, the audio's update hears it, `Fight::hear` hands it to the cues, and the
/// frame's end starts its time. A line nobody heard (`Heard::NOTHING`, as with no device) stays up 2.5 s.
#[test]
fn a_fights_heard_line_is_captioned_for_its_length_and_an_unheard_one_for_the_fixed_time() {
    use sapphire_audio::{HeardLine, LineKey};
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

    use crate::cues::{CAPTION_TAIL, UNHEARD_CAPTION_SECONDS};

    let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
    let shipped: Vec<String> =
        sapphire_cues::default_table().rows().iter().map(|row| row.cue.clone()).collect();
    let said = |sim: &Simulation| {
        shipped.iter().find(|name| sim.cues().any(|cue| cue.cue == sapphire_core::Name::new(name))).cloned()
    };
    let heard = [HeardLine { line: LineKey::of("perfect-dodge"), seconds: 0.8 }];
    for (heard, lasts) in
        [(Heard { said: None, lines: &heard }, 0.8 + CAPTION_TAIL), (Heard::NOTHING, UNHEARD_CAPTION_SECONDS)]
    {
        let (mut sim, _) = scenario.start(scenario.config).expect("sets up");
        let cue = (0..1200)
            .find_map(|_| {
                sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
                said(&sim)
            })
            .expect("the fixture publishes one of the shipped table's cues");
        let speaking = sapphire_cues::CueTable::from_ron(&format!(
            r#"(type: "sapphire::cues::CueTable", version: 1, data: (rows: [(cue: "{cue}", line: Some("perfect-dodge"))]))"#
        ))
        .expect("valid on its own");
        let mut staged = scene();
        let (show, variants) = staged.scene.with_screen_effects(|_, presets| {
            let mut show = CueShow::with_table(
                speaking,
                sapphire_vfx::EffectLibrary::default_effects(),
                VfxBudget::DESKTOP_LOW,
                presets,
            )
            .expect("resolves");
            show.prepare(&sim);
            let variants = show.post_variants(presets);
            (show, variants)
        });
        staged.scene.will_push_effects(variants);
        staged.show.cues = Some(show);
        let mut fight = Fight { show: std::mem::take(&mut staged.show), ..Fight::default() };

        // The frame: its step, the audio's update (what `heard` is), then its end.
        fight.show.show_cues(&mut staged.scene, &sim);
        assert_eq!(fight.show.captions().count(), 1, "the step's line");
        fight.hear(heard);
        let frame = 1.0 / 60.0;
        let mut up = 0.0;
        while fight.show.captions().count() > 0 {
            assert!(up < 5.0, "a caption comes down");
            fight.show.end_cue_frame(&mut staged.scene, frame, frame, 1.0, &mut ());
            fight.hear(Heard::NOTHING);
            up += frame;
        }
        assert!((up - lasts).abs() <= frame + 1e-4, "up {up} s, not {lasts} s");
    }
}

/// Reused storage can restart at the same tick as the last presentation, including zero.
#[test]
fn a_same_tick_restart_cuts_history_and_fighter_poses_once() {
    for tick in [0, 2] {
        let mut combat = Combat::new(&CombatOption::Fight { script: None, party: false }).expect("sets up");
        let (mut scene, _) = arena_stage(ArenaShot::Follow);
        let mut walk = |_: u64, cast: &[sapphire_gameplay::ActorId]| {
            let mut actions = sapphire_gameplay::TickActions::NEUTRAL;
            actions
                .set(
                    cast[0],
                    sapphire_gameplay::ActorActions {
                        buttons: sapphire_gameplay::Buttons::NONE,
                        stick: sapphire_gameplay::Stick::new(127, 0),
                    },
                )
                .expect("room");
            actions
        };
        for _ in 0..tick {
            combat.step(&mut walk);
        }
        scene.follow_simulation(combat.simulation(), combat.cast());
        let _ = scene.frame_packet(1.0, Some((16, 9)));
        scene.end_frame();
        combat.restart();
        for _ in 0..tick {
            combat.step(&mut no_bindings);
        }
        let followed = scene.show.follow_simulation(&mut scene.scene, combat.simulation(), combat.cast());
        assert!(followed.started_over, "same tick {tick}, fresh run generation");
        let arena = scene.show.arena.as_ref().expect("an arena");
        assert_eq!(arena.drawn(0, 0.0), arena.drawn(0, 1.0), "no pose interpolation from the last fight");
        assert!(scene.frame_packet(0.0, Some((16, 9))).main_view().expect("a view").cut);
        scene.end_frame();
        let followed = scene.show.follow_simulation(&mut scene.scene, combat.simulation(), combat.cast());
        assert!(!followed.started_over, "the same boundary is followed only once");
        assert!(!scene.frame_packet(1.0, Some((16, 9))).main_view().expect("a view").cut);
        scene.end_frame();
    }
}

#[test]
fn an_independent_simulation_at_the_same_tick_cuts_and_snaps_once() {
    use sapphire_gameplay::replay::{Recording, SCENARIOS, find_scenario, find_script};

    let scenario = find_scenario(&SCENARIOS, crate::arena::SCENARIO).expect("listed");
    for tick in [0, 20] {
        let (mut scene, _) = arena_stage(ArenaShot::Follow);
        let mut previous = Recording::new(scenario, scenario.config).expect("sets up");
        for _ in 0..tick {
            previous.step(&mut find_script("arena-walk").expect("listed")).expect("short");
        }
        let old_world = previous.simulation().world().id();
        let old_position = previous.simulation().actor(previous.cast()[0]).expect("player").position;
        scene.follow_simulation(previous.simulation(), previous.cast());
        assert!(!scene.frame_packet(1.0, Some((16, 9))).main_view().expect("view").cut);
        scene.end_frame();
        drop(previous);
        let mut next = Recording::new(scenario, scenario.config).expect("sets up");
        for _ in 0..tick {
            next.step(&mut no_bindings).expect("short");
        }
        if tick > 0 {
            assert_ne!(
                next.simulation().actor(next.cast()[0]).expect("player").position,
                old_position,
                "the first fight walked, the second stood still"
            );
        }
        assert_ne!(next.simulation().world().id(), old_world);
        assert_eq!(next.simulation().tick(), tick);
        let followed = scene.show.follow_simulation(&mut scene.scene, next.simulation(), next.cast());
        assert!(followed.started_over, "fresh world at the same public tick");
        let arena = scene.show.arena.as_ref().expect("arena");
        assert_eq!(arena.drawn(0, 0.0), arena.drawn(0, 1.0), "the new root is snapped");
        assert!(scene.frame_packet(0.0, Some((16, 9))).main_view().expect("view").cut);
        scene.end_frame();
        let followed = scene.show.follow_simulation(&mut scene.scene, next.simulation(), next.cast());
        assert!(!followed.started_over, "the same new boundary is followed once");
        assert!(!scene.frame_packet(1.0, Some((16, 9))).main_view().expect("view").cut);
        scene.end_frame();
    }
}

/// The Lantern Ward's court on a stage with stand-in meshes and no zone drawn (M3 Q3): the ground is the
/// ward's colliders, the fighters stand at its spawners, and the gate cutscene is what plays beside the
/// simulation's timeline 0.
fn ward_stage() -> Staged {
    let place = FightPlace::of("ward-court").expect("a zone's fight");
    let cooked =
        sapphire_gameplay::replay::zone_fight("ward-court").expect("in a zone").expect("it is").colliders;
    let ground =
        ArenaGround::at(ColliderSet::read(&cooked).expect("it reads"), None, &[], &place).expect("it stands");
    let mut scene = Staged::of(Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false));
    let enemy = EnemyMeshes { warrior: MeshHandle::from_raw(2), blade: Some(MeshHandle::from_raw(3)) };
    let held = enemy::Held {
        pose: RenderPose::new(vec![Default::default(); 2], vec![]),
        figure: Figure { head: Vec3::new(0.0, 2.2, 0.0), ..Figure::MANNEQUIN },
        grip: Some(enemy::Grip { hand: 0, at: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)) }),
        sizes: Look::warrior().sizes(),
        breathes: true,
    };
    let shot = ArenaShot::Director;
    scene.show.spawn_zone_arena(&mut scene.scene, ZoneArena { enemy, held, shot, ground });
    scene.show.timelines = vec![court_gate()];
    scene
}

fn court_gate() -> Arc<Timeline> {
    let text = include_str!("../../../../content/zones/lantern_ward/court_gate.timeline.ron");
    Arc::new(sapphire_timeline::TimelineDocument::from_ron(text).expect("reads").cook().expect("cooks"))
}

/// A recording of the ward's court on `ward-court-watched`'s script, which starts the gate before step 30.
/// The tick the ward's court scripts play its gate's cutscene before.
fn court_gate_tick() -> usize {
    use sapphire_gameplay::replay::{COURT_GATE_ID, ReplayCommand, find_script};
    let script = find_script("ward-court-watched").expect("listed");
    script.command_at(ReplayCommand::PlayTimeline(COURT_GATE_ID)).expect("it plays the gate") as usize
}

fn ward_recording(name: &str) -> Combat {
    let path = std::env::temp_dir().join(format!("sapphire-q3-{name}-{}.sreplay", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let option = CombatOption::Record {
        path,
        scenario: "ward-court".to_owned(),
        script: Some("ward-court-watched".to_owned()),
    };
    Combat::new(&option).expect("sets up")
}

#[test]
fn the_cleared_courts_gate_stages_the_cast_duelist_before_the_first_step() {
    let mut scene = ward_stage();
    let combat = ward_recording("cast");
    let simulation = combat.simulation();
    let checksum = simulation.checksum();
    let [_, opponent] = combat.cast() else { panic!("the court is a duel") };
    scene.follow_simulation(simulation, combat.cast());
    let arena = scene.show.arena.as_ref().expect("the duel");
    let role = timeline::fighter_of_role(sapphire_core::Name::new("foe"), arena).expect("warden");
    assert_eq!(arena.actor_of(role), Some(*opponent));
    assert_eq!(simulation.checksum(), checksum);
}

/// What a frame of the ward's stage showed.
struct WardFrame {
    eye: Vec3,
    cut: bool,
    held: bool,
}

/// One frame of an app's loop on the ward's stage: the director's time, then a step unless the timeline
/// holds the fight, then the frame drawn.
fn ward_frame(scene: &mut Staged, combat: &mut Combat) -> WardFrame {
    const FRAME: f32 = 1.0 / 60.0;
    scene.drive_arena_camera(FRAME, Vec2::ZERO, 0.0);
    let held = scene.show.holds_simulation();
    if !held {
        combat.step(&mut no_bindings);
        scene.follow_simulation(combat.simulation(), combat.cast());
    }
    let cut = scene.frame_packet(1.0, Some((640, 360))).main_view().expect("a view").cut;
    scene.end_frame();
    WardFrame { eye: scene.camera().eye(), cut, held }
}

/// M3 Q3, the brief's "no camera pop": the eye's path through the gate, from the fight's camera into the
/// cutscene and back out of it. Through the blends and the hold, but for the three cuts the timeline authors,
/// which the renderer's told of, the eye moves less than 0.35 m a frame and its path turns more gently than
/// the fight's own camera does following the fighters; the cutscene starts on the step its recording started
/// it before, and holds the fight all the way through.
#[test]
fn the_gate_blends_in_and_out_of_the_fights_camera_with_no_pop() {
    let mut scene = ward_stage();
    let mut combat = ward_recording("eye");
    let mut frames = Vec::new();
    for _ in 0..(30 + 9 * 60 + 120) {
        frames.push(ward_frame(&mut scene, &mut combat));
    }
    let tick = court_gate_tick();
    assert!(frames[..tick - 1].iter().all(|frame| !frame.held), "the fight goes on up to the gate");
    // The step before the gate is the last that runs, and the frame after it the first held.
    let first_held = frames.iter().position(|frame| frame.held).expect("the gate holds the fight");
    assert_eq!(first_held, tick);
    let last_held = frames.iter().rposition(|frame| frame.held).expect("held");
    let held_frames = last_held - first_held + 1;
    assert!((9 * 60 - 2..=9 * 60 + 2).contains(&held_frames), "held for its 9 s: {held_frames} frames");
    assert_eq!(
        combat.simulation().tick() as usize,
        frames.len() - held_frames,
        "no step was run twice or lost"
    );

    let cuts: Vec<usize> =
        frames.iter().enumerate().filter(|(_, frame)| frame.cut).map(|(at, _)| at).collect();
    assert_eq!(cuts.len(), 3, "the timeline's three cuts and nothing else: {cuts:?}");
    // How far the eye moves a frame, and how sharply that changes: a pop is a jump in the first, and a blend
    // that starts or stops dead is one in the second. Frames across a cut are the cut's.
    let moved = |at: usize| frames[at + 1].eye - frames[at].eye;
    let jerk = |at: usize| (moved(at + 1) - moved(at)).length();
    let smooth = |at: &usize| !frames[at + 1].cut && !frames[at + 2].cut;
    // The blend in, the hold and the blend out, through a second after the fight takes the camera back.
    let blended = (first_held - 2)..(last_held + 60);
    let fastest = blended.clone().filter(|at| !frames[at + 1].cut).map(|at| moved(at).length());
    let fastest = fastest.fold(0.0_f32, f32::max);
    let sharpest = blended.clone().filter(smooth).map(jerk).fold(0.0_f32, f32::max);
    // The fight's own camera, before the gate and after the blend out, following the fighters about.
    let fight = (0..first_held - 2).chain(last_held + 60..frames.len() - 2);
    let fights_sharpest = fight.filter(smooth).map(jerk).fold(0.0_f32, f32::max);
    assert!(fastest > 0.0 && fastest < 0.35, "the eye moved {fastest} m in a frame of the blends");
    assert!(sharpest < 0.05, "the blends turned the eye's path by {sharpest} m a frame");
    assert!(
        sharpest < fights_sharpest,
        "the blends turn the eye no more sharply than the fight's own camera, at {fights_sharpest} m a frame: {sharpest}"
    );
    // Into the first shot and back out of the last, by a blend: the frames either side of the hold are near
    // the frames of the hold beside them.
    let (into, out) = (moved(first_held - 1).length(), moved(last_held).length());
    assert!(into < 0.35 && out < 0.35, "into {into} m, out {out} m");
}

/// M3's exit test 3 on a stage: the gate watched to its end and skipped 3.1 s in, each as an app plays it,
/// frame by frame with the fight held, reach the same checksum at every step of the fight after it, and the
/// recording of the skip says so.
#[test]
fn the_gate_watched_or_skipped_on_a_stage_leaves_the_fight_on_one_checksum() {
    const STEPS: u64 = 300;
    let run = |skip_at: Option<usize>| {
        let mut scene = ward_stage();
        let mut combat = ward_recording(if skip_at.is_some() { "skipped" } else { "watched" });
        let mut checksums = vec![combat.simulation().checksum()];
        let mut frame = 0;
        while combat.simulation().tick() < STEPS {
            if Some(frame) == skip_at {
                let at_ms = scene.show.skip_timeline().expect("the gate is playing");
                combat.skip_timeline(at_ms);
            }
            let before = combat.simulation().tick();
            ward_frame(&mut scene, &mut combat);
            if combat.simulation().tick() > before {
                checksums.push(combat.simulation().checksum());
            }
            frame += 1;
        }
        (checksums, frame)
    };
    let (watched, watched_frames) = run(None);
    let tick = court_gate_tick();
    let (skipped, skipped_frames) = run(Some(tick + 186));
    assert_eq!(watched, skipped);
    assert!(
        watched_frames > skipped_frames + 300,
        "the skip cut the hold short: {watched_frames} {skipped_frames}"
    );
}

/// A track's rows reach the fighters' graphs through the combat slot (M3 Q3): the warrior's overhead as the
/// warden is seen, the character's guard as it's drawn, each a transition of its own.
#[test]
fn the_gates_tracks_stage_each_fighter_in_turn() {
    let mut show = TimelineShow::new(court_gate(), Origin::default());
    let mut at = |seconds: f32| {
        show.drive(seconds);
        show.present(1.0, None);
        ["hero", "foe"].map(|role| {
            let cue = show.player().character(sapphire_core::Name::new(role))?;
            let [one, next] = [1, 2].map(|timeline| timeline::staged_row(&cue, timeline));
            assert!(one.is_none() || one != next, "the next timeline's is another");
            one
        })
    };
    assert_eq!(at(1.0), [None, None]);
    let [hero, foe] = at(2.0);
    assert_eq!(hero, None);
    let foe = foe.expect("the warrior's overhead");
    assert_eq!(foe.name, sapphire_core::Name::new("overhead"));
    assert!((foe.position - 24.0).abs() < 0.5, "{}", foe.position);
    assert!(foe.serial >= 1 << 31, "no move of the simulation's has its serial");
    let [hero, foe] = at(3.0);
    assert_eq!(foe, None, "the overhead's play is over");
    let hero = hero.expect("the character's guard");
    assert_eq!(hero.name, sapphire_core::Name::new("court_guard"));
    assert!((hero.position - 60.0).abs() < 0.5, "{}", hero.position);
}

fn ultimate() -> Arc<Timeline> {
    let text = include_str!("../../../../content/combat/player/ultimate.timeline.ron");
    Arc::new(sapphire_timeline::TimelineDocument::from_ron(text).expect("reads").cook().expect("cooks"))
}

/// M3 Q3b, the brief's "cuts back to the fight camera with no pop": the eye's path through the player's
/// ultimate in the arena, on `arena-ultimate`'s script, from the fight's camera into the cinematic and back
/// out. It plays in the player's space as they stand on its first step, it never holds the fight (it plays on
/// the steps), a skip lets nothing go, and through its blends and its one shot (four, cut three times, until
/// M4 A7's flashes),
/// the eye moves less than 0.35 m a frame and turns its path no more sharply than the fight's own camera does.
#[test]
#[allow(clippy::print_stdout, reason = "the numbers the spec's note reports")]
fn the_ultimate_plays_on_its_owner_and_blends_in_and_out_with_no_pop() {
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario, find_script};

    let (mut scene, _) = arena_stage(ArenaShot::Director);
    scene.show.timelines = vec![ultimate()];
    let path = std::env::temp_dir().join(format!("sapphire-q3b-eye-{}.sreplay", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed").name.to_owned();
    let option = CombatOption::Record { path, scenario, script: Some("arena-ultimate".to_owned()) };
    let mut combat = Combat::new(&option).expect("sets up");
    let player = combat.cast()[0];
    let mut frames = Vec::new();
    let mut origin = None;
    let at = find_script("arena-ultimate")
        .expect("listed")
        .first_press(sapphire_gameplay::Buttons::ULTIMATE)
        .expect("pressed") as usize;
    for frame in 0..(at + 144 + 180) {
        let drawn = ward_frame(&mut scene, &mut combat);
        assert!(!drawn.held, "a move's cinematic runs the fight beneath it");
        if frame == at {
            let view = combat.simulation().actor(player).expect("alive");
            origin = Some((view.position, view.yaw));
            assert!(scene.show.timeline_player().is_some(), "it plays from the move's first step");
            assert_eq!(scene.show.skip_timeline(), None, "and can't be skipped");
            assert!(scene.show.timeline_player().is_some(), "it's still playing");
        }
        frames.push(drawn);
    }
    // The first shot eases in over the player's right shoulder, in their own space.
    let (position, yaw) = origin.expect("it started");
    let first = position + Quat::from_rotation_y(yaw) * Vec3::new(-0.85, 1.6, -1.8);
    let settled = frames[at + 56].eye;
    assert!(settled.distance(first) < 0.6, "the first shot stands at {settled}, its key at {first}");

    let cuts: Vec<usize> =
        frames.iter().enumerate().filter(|(_, frame)| frame.cut).map(|(at, _)| at).collect();
    assert!(cuts.is_empty(), "the cinematic cuts nowhere: {cuts:?}");
    let moved = |at: usize| frames[at + 1].eye - frames[at].eye;
    let jerk = |at: usize| (moved(at + 1) - moved(at)).length();
    let smooth = |at: &usize| !frames[at + 1].cut && !frames[at + 2].cut;
    let blended = (at - 2)..(at + 144 + 60);
    let fastest = blended.clone().filter(|at| !frames[at + 1].cut).map(|at| moved(at).length());
    let fastest = fastest.fold(0.0_f32, f32::max);
    let sharpest = blended.clone().filter(smooth).map(jerk).fold(0.0_f32, f32::max);
    let fight = (0..at - 2).chain(at + 144 + 60..frames.len() - 2);
    let fights_sharpest = fight.filter(smooth).map(jerk).fold(0.0_f32, f32::max);
    assert!(fastest > 0.0 && fastest < 0.35, "the eye moved {fastest} m in a frame of the blends");
    assert!(
        sharpest <= fights_sharpest.max(0.05),
        "the blends turn the eye no more sharply than the fight's own camera, at {fights_sharpest} m a frame: {sharpest}"
    );
    println!(
        "ultimate eye: fastest {fastest} m a frame, sharpest {sharpest}, the fight's own {fights_sharpest}"
    );
}

/// A move cut short takes its cinematic off the stage with it: the shot, the scene's slow time, and the cues it
/// hadn't reached, which would otherwise all fire on the frame it ends.
#[test]
fn a_cinematic_cut_short_leaves_the_stage_without_its_later_cues() {
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};
    use sapphire_gameplay::{ActorActions, Buttons, Place, TickActions};

    let scenario = find_scenario(&SCENARIOS, crate::arena::FIGHT_SCENARIO).expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
    let mut scene = scene();
    scene.show.timelines = vec![ultimate()];
    let mut pressed = TickActions::NEUTRAL;
    let ultimate = ActorActions { buttons: Buttons::ULTIMATE, ..ActorActions::NEUTRAL };
    pressed.set(cast[0], ultimate).expect("room");
    sim.step(&pressed);
    scene.follow_simulation(&sim, &cast);
    for _ in 0..10 {
        sim.step(&TickActions::NEUTRAL);
        scene.follow_simulation(&sim, &cast);
        timeline_frame(&mut scene, 1.0 / 60.0);
    }
    let said = |scene: &Staged| {
        let player = scene.show.timeline_player().expect("playing");
        (player.state(), player.stats().cues_fired, player.stats().cues_skipped)
    };
    assert_eq!(said(&scene), (Playing::Yes, 1, 0));

    sim.teleport(cast[0], Place { position: Vec3::new(8.6, 0.0, 7.0), yaw: 1.0 }).expect("alive");
    sim.step(&TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    assert_eq!(said(&scene), (Playing::Skipped, 1, 2));
    timeline_frame(&mut scene, 1.0 / 60.0);
    assert!(scene.show.timeline_player().is_none());
    assert_eq!(scene.world_clock_mut().0.effective_scale(), 1.0);
}

/// The player's flashes and camera motion (M4 A2, A3) reach the fight's screen effects after anything else that
/// sets them, and at full they're left as they were, bit for bit. Reduced flashes hold their swing and leave
/// what's authored.
#[test]
fn the_players_effect_scale_reaches_the_screen_effects() {
    use sapphire_render::{EffectScale, PostParams};
    use sapphire_stage::SceneShow;

    let mut post = PostParams::default();
    post.effects.inversion.amount = 1.0;
    post.effects.radial_blur.strength = 0.08;
    post.effects.speed_lines.opacity = 0.6;
    let authored = post.effects;
    let mut show = FightShow::default();
    let mut adjusted = post;
    show.adjust_post(&mut adjusted);
    assert_eq!(adjusted.effects, authored, "as authored at full");
    let reduced = EffectScale { flash_swing: EffectScale::SAFE_FLASH_SWING, motion: 0.0 };
    show.set_effect_scale(reduced);
    show.adjust_post(&mut adjusted);
    assert_eq!(adjusted.effects, authored.scaled(reduced));
    assert_eq!((adjusted.effects.inversion.amount, adjusted.effects.swing), (1.0, 0.08));
    assert_eq!(adjusted.effects.radial_blur.strength, 0.0);
}

/// M6 A23, through the fight: a timeline's face lane on the hero's track reaches the player's face by the show's
/// own route (the timeline's player, `cue_of_fighter`, the face). A smile curve shows over the pose, a face clip
/// (a clip block of the fighter's graph keying one morph) plays its weight over the body's row, and a face clip
/// that names the graph's body clip is refused, played as none and counted in `AnimStats::face_clips_refused`.
#[test]
fn a_timelines_face_lane_reaches_the_players_face_and_a_body_clip_is_refused() {
    use sapphire_assets::rig::{
        CharacterRig, Expression, ExpressionOverride, ExpressionPreset, MorphTargetWeight,
    };
    use sapphire_core::Name;
    const FRAME: f32 = 1.0 / 60.0;
    const FACE_CLIP: AssetId = AssetId::from_bytes([7; 16]);

    // A wince keying morph target 0 alone, 0 to 1 over a second, beside the body's `turn` in one graph.
    let wince = {
        let weight = WeightRange::enclosing([0.0, 1.0]);
        Clip {
            name: "wince".into(),
            skeleton: Some(AssetId::from_bytes([9; 16])),
            joint_count: JOINTS,
            morph_target_count: 2,
            rate: DEFAULT_RATE,
            ticks: 60,
            weights: vec![WeightTrack { target: 0, count: 2, first: 0, range: weight }],
            weight_ticks: vec![0, 60],
            weight_keys: vec![weight.encode(0.0), weight.encode(1.0)],
            ..Clip::default()
        }
    };
    let mut graph = sapphire_anim::AnimGraph::from_document(
        r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
            clips: [
                (name: "turn", source: "15af86bb-67b3-4208-bc54-1618aabf450b"),
                (name: "wince", source: "4b0b5e8e-8f0c-4d36-9b8f-3f7a3a1c2d10"),
            ],
            locomotion: (
                start: "ground",
                states: [(name: "ground", plays: Clip(clip: "turn", looping: true))],
            ),
            combat: (decay: 5, exit: 5, moves: [
                (move: "strike", clip: "turn"),
                (move: "dodge_back", clip: "turn"),
            ]),
        ))"#,
    )
    .expect("a good document");
    graph.resolve(|clip| if clip.name == "wince" { FACE_CLIP } else { GRAPH_CLIP });
    let program = graph.compile_for(sapphire_anim::Target::COOKED).expect("it compiles");
    let (body, face) = (clip().to_cooked().expect("cooked"), wince.to_cooked().expect("cooked"));
    let table = ClipTable::new(
        0,
        [
            (GRAPH_CLIP, Some(Clip::read(&body).expect("a clip"))),
            (FACE_CLIP, Some(Clip::read(&face).expect("a clip"))),
        ]
        .into_iter(),
    );

    // A face whose `happy` is morph target 1 and overrides nothing, so target 0 is the wince's alone.
    let rig = CharacterRig {
        morph_target_count: 2,
        expressions: vec![Expression {
            name: "happy".to_owned(),
            preset: Some(ExpressionPreset::Happy),
            binary: false,
            override_blink: ExpressionOverride::None,
            override_look_at: ExpressionOverride::None,
            override_mouth: ExpressionOverride::None,
            morph_targets: vec![MorphTargetWeight { target: 1, weight: 1.0 }],
            material_colors: Vec::new(),
            texture_transforms: Vec::new(),
        }],
        ..CharacterRig::default()
    };
    let rig = rig.to_cooked().expect("cooked");
    let face = sapphire_anim::FaceLayer::new(CharacterRig::read(&rig).expect("a rig"), 2, None);
    let player = driver_of(&table, &program).with_face(face).with_right_hand(1);
    let (mut scene, mut sim, cast) =
        fighting_on(player, driver_of(&table, &program), crate::arena::FIGHT_SCENARIO);
    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    scene.animate_fighters(&table, &table, 1.0);

    let text = r#"(type: "sapphire::timeline::TimelineDocument", version: 4, data: (
        length: 3.0,
        clock: Real,
        characters: [(
            role: "hero",
            curves: [(expression: "happy", keys: [(at: 0.0, value: 0.5), (at: 3.0, value: 0.5)])],
            face_clips: [(clip: "wince", from: 0.0, to: 1.0), (clip: "turn", from: 1.0, to: 2.0)],
        )],
    ))"#;
    let document = sapphire_timeline::TimelineDocument::from_ron(text).expect("reads");
    scene.show.play_timeline(Arc::new(document.cook().expect("cooks")), Origin::default());

    let (id, character) = (instance_id(scene.character()), scene.character());
    let (mut winced, mut refused_frames) = (0, 0);
    for frame in 1..=110 {
        scene.drive_arena_camera(FRAME, Vec2::ZERO, 0.0);
        scene.animate_fighters(&table, &table, 1.0);
        let cue = scene.show.timeline_player().and_then(|player| player.character(Name::new("hero")));
        assert!((scene.show.timeline_player().unwrap().playhead() - FRAME * frame as f32).abs() < 1e-5);
        let clip = cue.expect("the hero's track").face_clip.expect("a span the whole while");
        let refused = scene.anim_stats().face_clips_refused;
        let pose = scene.graph_drawn(character).expect("playing").pose().weights().to_vec();
        let weights = drawn(&mut scene, 1.0, id).weights;
        scene.end_frame();
        if clip.clip == Name::new("wince") {
            winced += 1;
            assert_eq!(refused, 0, "frame {frame}: the wince is the graph's and keys morphs alone");
            let weights = weights.unwrap_or_else(|| panic!("frame {frame}: the wince moves the face"));
            assert!(
                (weights[0] - clip.seconds).abs() < 1e-3,
                "frame {frame}: the wince's {}: {weights:?}",
                clip.seconds
            );
            let smiled = (pose[1] + 0.5).min(1.0);
            assert!(
                (weights[1] - smiled).abs() < 1e-5,
                "frame {frame}: the row's and the smile's: {weights:?}"
            );
        } else {
            assert_eq!(clip.clip, Name::new("turn"));
            assert_eq!(refused, 1, "frame {frame}: the body's clip is refused, a frame each");
            if refused_frames == 0 {
                let weights = weights.unwrap_or_else(|| panic!("frame {frame}: the wince lets go"));
                assert_eq!(
                    weights[0], pose[0],
                    "frame {frame}: the pose's own, the refused clip playing none"
                );
            }
            refused_frames += 1;
        }
    }
    assert!(winced > 50 && refused_frames > 40, "{winced} frames winced and {refused_frames} refused");
}

/// Photo mode's hold on the player's face through the fight's own route (M6 W18): `hold_player_face` holds an
/// expression over the pose at once, letting go asks for a release, the next posed frame shows the pose's own
/// face and ends it, and letting go of nothing holds nothing. Her feet are her drawn root, under her head.
#[test]
fn photo_modes_face_holds_lets_go_and_ends_through_the_fight() {
    use sapphire_assets::rig::{
        CharacterRig, Expression, ExpressionOverride, ExpressionPreset, MorphTargetWeight,
    };
    use sapphire_core::Name;

    use crate::faces::HeldFace;

    let body = clip().to_cooked().expect("cooked");
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(Clip::read(&body).expect("a clip")))].into_iter());
    let program = graph();
    // A face whose `happy` is morph target 1 alone.
    let rig = CharacterRig {
        morph_target_count: 2,
        expressions: vec![Expression {
            name: "happy".to_owned(),
            preset: Some(ExpressionPreset::Happy),
            binary: false,
            override_blink: ExpressionOverride::None,
            override_look_at: ExpressionOverride::None,
            override_mouth: ExpressionOverride::None,
            morph_targets: vec![MorphTargetWeight { target: 1, weight: 1.0 }],
            material_colors: Vec::new(),
            texture_transforms: Vec::new(),
        }],
        ..CharacterRig::default()
    };
    let rig = rig.to_cooked().expect("cooked");
    let face = sapphire_anim::FaceLayer::new(CharacterRig::read(&rig).expect("a rig"), 2, None);
    let player = driver_of(&table, &program).with_face(face).with_right_hand(1);
    let (mut scene, mut sim, cast) =
        fighting_on(player, driver_of(&table, &program), crate::arena::FIGHT_SCENARIO);
    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    scene.animate_fighters(&table, &table, 1.0);

    let (id, character) = (instance_id(scene.character()), scene.character());
    // One frame posed: the pose's own weights, and the drawn ones.
    let posed = |scene: &mut Staged| {
        scene.animate_fighters(&table, &table, 1.0);
        let pose = scene.graph_drawn(character).expect("playing").pose().weights().to_vec();
        let weights = drawn(scene, 1.0, id).weights.expect("a face");
        scene.end_frame();
        (pose, weights)
    };

    scene.show.hold_player_face(Some((Name::new("happy"), 1.0)));
    assert!(matches!(scene.show.held_face, HeldFace::Hold(_)));
    let (_, weights) = posed(&mut scene);
    assert_eq!(weights[1], 1.0, "held at once: {weights:?}");
    assert!(matches!(scene.show.held_face, HeldFace::Hold(_)), "and still held");

    scene.show.hold_player_face(None);
    assert!(matches!(scene.show.held_face, HeldFace::Release));
    let (pose, weights) = posed(&mut scene);
    assert_eq!(weights[1], pose[1], "the pose's own face at once: {weights:?}");
    assert!(matches!(scene.show.held_face, HeldFace::None), "the release ends with the frame that let go");
    scene.show.hold_player_face(None);
    assert!(matches!(scene.show.held_face, HeldFace::None), "nothing held, nothing to let go");

    let head = scene.show.player_head(1.0).expect("a head");
    let feet = scene.show.player_feet(1.0).expect("feet");
    assert!((head - feet - Vec3::Y * PLAYER_EYES).length() < 1e-5, "{head} over {feet}");
}

/// The player's effect settings reach the world's own effects as they do combat's (M6 N9): the fight filters the
/// whole frame once the world's are appended (`SceneShow::filter_effects`), so with distortion and decals off a
/// world effect's bend and mark draw nothing, and with them on they draw as the world wrote them.
#[test]
fn the_players_effect_settings_reach_the_worlds_effects() {
    // The bends and decals a frame draws, and those the world's own effects wrote into it, over 20 steps.
    let drawn = |distortion: bool, decals: bool| {
        let mut scene = Staged::of(Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false));
        scene.show.set_distortion(distortion);
        scene.show.set_decals(decals);
        let world = scene.world_effects_mut();
        let scorch = world.find("scorch_mark").expect("the shipped library's");
        world.spawn(scorch, sapphire_vfx::Placement::at(Vec3::new(0.0, 0.0, -3.0))).expect("room for it");
        let (mut shown, mut written) = ((0, 0), (0, 0));
        for _ in 0..20 {
            scene.step();
            let packet = scene.frame_packet(1.0, Some((16, 9)));
            shown.0 += packet.vfx.distortions.len();
            shown.1 += packet.vfx.decals.len();
            scene.end_frame();
            let wrote = scene.world_effect_stats().vfx;
            written.0 += wrote.distortions as usize;
            written.1 += wrote.decals as usize;
        }
        (shown, written)
    };
    let (shown, written) = drawn(true, true);
    assert!(written.0 > 0 && written.1 > 0, "the world's scorch bends and marks: {written:?}");
    assert_eq!(shown, written, "and draws all it wrote");
    let (shown, written) = drawn(false, false);
    assert!(written.0 > 0 && written.1 > 0, "it still plays: {written:?}");
    assert_eq!(shown, (0, 0), "but neither its bends nor its marks draw");
}

/// A boot's print that the snow fills, on ground called `grass` (M6 V7).
fn grass() -> sapphire_zone::GroundKind {
    let print = sapphire_zone::Print {
        shape: 0,
        shade: [0.8, 0.82, 0.76],
        lifetime: 90.0,
        refill: sapphire_zone::Refill::Snow,
    };
    sapphire_zone::GroundKind { terrain: false, name: sapphire_core::Name::new("grass"), print: Some(print) }
}

/// A contact at `at`: a foot's where `foot`, else a clip's own event, on `ground`.
fn contact(at: Vec3, foot: bool, ground: Option<sapphire_zone::GroundKind>) -> sapphire_cues::Contact {
    sapphire_cues::Contact {
        event: sapphire_core::Name::new("step"),
        actor: None,
        foot: foot.then_some(sapphire_assets::graph::v2::Foot::Left),
        at,
        yaw: 0.25,
        normal: Vec3::Y,
        ground,
    }
}

/// The fight's feet into the stage's footprints (M6 V7, after its second review): of a frame's contacts, each foot's on
/// ground that takes a print lays one where it landed; a clip's own event, ground with no print and ground no row names
/// lay none; and the stage's pool holds what's offered. It draws none here: the stock arena's ground takes no print
/// (`Scene::may_print`), and the stage's own tests draw them on a zone whose ground does.
#[test]
fn a_foots_contact_on_ground_that_takes_a_print_lays_one() {
    let stone =
        sapphire_zone::GroundKind { terrain: false, name: sapphire_core::Name::new("stone"), print: None };
    let printed = Vec3::new(0.5, 0.0, -1.0);
    let contacts = [
        contact(printed, true, Some(grass())),
        contact(Vec3::new(1.0, 0.0, -1.0), false, Some(grass())),
        contact(Vec3::new(1.5, 0.0, -1.0), true, Some(stone)),
        contact(Vec3::new(2.0, 0.0, -1.0), true, None),
    ];
    let laid: Vec<Footfall> = footfalls(&contacts).collect();
    assert_eq!(laid.len(), 1, "the foot on grass alone");
    let mut scene = scene();
    for footfall in laid {
        scene.offer_footfall(footfall);
    }
    assert!(scene.frame_packet(1.0, Some((1, 1))).stamps.is_empty(), "no zone whose ground prints");
    assert_eq!(scene.footprint_stats().live, 1, "the pool holds it");
}

/// A run started over in the same place lets the last run's prints go (M6 V7, after its second review): a game's
/// restart with no trip, whose ground is the same but whose steps aren't. Following the same run keeps them.
#[test]
fn a_run_started_over_clears_the_last_runs_prints() {
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

    let mut scene = scene();
    let scenario = find_scenario(&SCENARIOS, "arena-captain").expect("listed");
    let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    let footfall = footfalls(&[contact(Vec3::new(0.5, 0.0, -1.0), true, Some(grass()))]).next();
    scene.offer_footfall(footfall.expect("a print"));
    let held = |scene: &mut Staged| {
        scene.frame_packet(1.0, Some((1, 1)));
        scene.footprint_stats().live
    };
    assert_eq!(held(&mut scene), 1);
    sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
    scene.follow_simulation(&sim, &cast);
    assert_eq!(held(&mut scene), 1, "the same run keeps them");
    let (again, cast) = scenario.start(scenario.config).expect("it starts");
    scene.follow_simulation(&again, &cast);
    assert_eq!(held(&mut scene), 0, "the run started over");
}

/// A small zone's weather plan, cooked from its document and read as the stage reads a zone's (no shipped zone has a
/// story beat): snow all day, cold enough to breathe in, over which the flag `beat` lays the presets' blizzard.
fn zone_with_a_beat(beat: &str) -> sapphire_world::weather::WeatherSetup {
    let plan = format!(
        r#"weather_plan: Some((states: "presets.weather.ron", seed: 1, schedule: [(from: 0.0, states: [(state: "snow")])], overrides: [(flag: "{beat}", state: "blizzard", seconds: Some(4.0))]))"#
    );
    let document = sapphire_zone::ZoneDocument::from_ron(&format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0), {plan}))"#
    ))
    .expect("a zone");
    let states = include_str!("../../../../content/weather/presets.weather.ron").to_owned();
    let geometry =
        sapphire_zone::ZoneGeometry { weather: Some(states), ..sapphire_zone::ZoneGeometry::default() };
    let bytes = document.cook(geometry).expect("cooks").to_cooked().expect("writes");
    let zone = sapphire_zone::Zone::read(&bytes).expect("reads");
    let plan = zone.presentation.weather_plan.as_ref().expect("its plan").to_native();
    sapphire_world::weather::WeatherSetup::read(&plan).expect("the stage reads it")
}

/// A run started over in the same zone arrives in its weather as a load does (M6 Z3; it had kept the last run's), each
/// way round: the last run's story beat doesn't linger and fade out after the wipe (a retry, a new game), nor does the
/// new run's fade in (a continue whose save set it); and the characters' snow and breath from the last run go, a breath
/// in flight among them, so the first frame is a freshly stood stage's at that hour. Following the same run keeps the
/// beat.
#[test]
fn a_run_started_over_arrives_in_its_zones_weather() {
    use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

    let beat = "test_blizzard";
    let stand = || {
        let mut scene = scene();
        let sapphire_world::weather::WeatherSetup { document, plan } = zone_with_a_beat(beat);
        scene.set_weather_plan(document, Some(plan));
        scene
    };
    let flags_of = |set: bool| {
        let mut flags = sapphire_gameplay::Flags::default();
        flags.set(sapphire_core::Name::new(beat), i32::from(set));
        flags
    };
    // A frame as the stage runs one: the step, the fight followed, then the story's flags (`follow_content`).
    let frame = |scene: &mut Staged,
                 sim: &Simulation,
                 cast: &[sapphire_gameplay::ActorId],
                 flags: &sapphire_gameplay::Flags| {
        scene.step();
        scene.follow_simulation(sim, cast);
        scene.follow_flags(flags);
        let weather = scene.frame_packet(1.0, Some((1, 1))).characters[0].drive.weather;
        scene.end_frame();
        let system = scene.weather_system();
        let stats = system.stats();
        let shown =
            (system.blend(), (stats.state, stats.overridden, stats.transition), system.shares(), weather);
        (shown, scene.breath_stats())
    };
    let scenario = find_scenario(&SCENARIOS, "arena-captain").expect("listed");
    for (before, after) in [(true, false), (false, true)] {
        let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
        let mut scene = stand();
        let document = Arc::clone(scene.weather_system().document());
        let state = |name: &str| document.state(name).expect("a preset");
        let held = if before { state("blizzard") } else { state("snow") };
        let flags = flags_of(before);
        let mut last = frame(&mut scene, &sim, &cast, &flags);
        // Eight seconds in, then on until a breath is in flight.
        for tick in 0..(20 * TICK_HZ) {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            last = frame(&mut scene, &sim, &cast, &flags);
            if tick >= 8 * TICK_HZ && last.1.puffs > 0 {
                break;
            }
        }
        assert_eq!(last.0.1, (Some(held), before, 1.0), "the run's weather, arrived");
        assert!(last.0.3.dusting > 0.0, "it dusts the character: {:?}", last.0.3);
        assert!(last.1.breathing > 0 && last.1.puffs > 0, "a breath in flight: {:?}", last.1);

        // A new run in the same zone and process.
        let (again, cast) = scenario.start(scenario.config).expect("it starts");
        let flags = flags_of(after);
        let restarted = frame(&mut scene, &again, &cast, &flags);
        let hours = scene.time_of_day().clock().hours(1.0);
        let mut fresh = stand();
        fresh.time_of_day_mut().clock_mut().set_hours(hours);
        let (first, cast) = scenario.start(scenario.config).expect("it starts");
        let stood = frame(&mut fresh, &first, &cast, &flags);
        assert_eq!(
            restarted, stood,
            "beat {before} then {after}: a freshly stood stage's weather and breath"
        );
    }
}

/// A kind's look says whether it breathes (M6 Y9): a warrior of a kind that doesn't stands as `Breathless`, which
/// the stage's breathers skip, and one of a kind that does stands without it. Its blade fades with the body
/// (`NearFade::With`) and never breathes either way, so it needs none.
#[test]
fn a_kind_that_doesnt_breathe_stands_breathless() {
    let pose = RenderPose::new(vec![Affine3A::IDENTITY; 5], vec![0.25, 0.0]);
    let figure = Figure { head: Vec3::new(0.0, 1.6, 0.0), ..Figure::MANNEQUIN };
    let sizes = Look::warrior().sizes();
    let grip = Some(enemy::Grip { hand: 2, at: Mat4::IDENTITY });
    let meshes = EnemyMeshes { warrior: MeshHandle::from_raw(4), blade: Some(MeshHandle::from_raw(5)) };
    for breathes in [true, false] {
        let mut world = World::new();
        let held = enemy::Held { pose: pose.clone(), figure, grip, sizes, breathes };
        let warrior = spawn_warrior(&mut world, meshes, &held, 0);
        assert_eq!(world.get::<Breathless>(warrior.body).is_some(), !breathes, "breathes: {breathes}");
        let blade = warrior.blade.expect("it holds one");
        assert!(world.get::<Breathless>(blade).is_none(), "a blade needs none");
    }
}

#[cfg(feature = "dev")]
#[test]
fn a_cue_reload_changes_cut_ins_and_their_warm_up_together() {
    let mut staged = scene();
    staged.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table");
    let Staged { scene, show, .. } = &mut staged;
    let insets = |show: &FightShow| {
        let mut inventory = PipelineInventory::default();
        show.declare_pipelines(&mut inventory);
        inventory.insets
    };
    let silent = sapphire_cues::CueTable::new(Vec::new()).expect("no cues");
    show.set_cue_table(scene, silent.clone()).expect("no panels");
    assert!(!insets(show));
    let other = silent.clone().with_effect_library(Some(AssetId::from_bytes([8; 16])));
    assert!(show.set_cue_table(scene, other).expect_err("another library").contains("restart"));
    let missing = sapphire_cues::CueTable::from_ron(
        r#"(type: "sapphire::cues::CueTable", version: 1, data: (rows: [
            (cue: "ultimate_cutin", cutin: Some("missing")),
        ]))"#,
    )
    .expect("a valid table");
    assert!(show.set_cue_table(scene, missing).expect_err("unknown panel").contains("missing"));
    assert_eq!(show.cue_show().expect("still playing").table(), &silent);
    assert!(!insets(show));
    show.set_cue_table(scene, sapphire_cues::default_table()).expect("the first panel");
    assert!(insets(show));
    assert!(show.cutins.as_mut().expect("player").ask(0, None, None).is_some());
}

/// A tier change reaches the zones a trip brings (M6 Z3; they kept the old tier's way): the fight's show streams them
/// as the new tier does, its proxies where that tier draws them, as a load's do.
#[test]
fn a_tier_change_reaches_the_trips_streaming() {
    let mut scene = scene();
    scene.show.set_zone_streaming(StreamSettings { proxies: true, ..StreamSettings::DESKTOP });
    let phone = StreamSettings::MOBILE;
    scene.show.tier_changed(&mut scene.scene, TierId::MobileLow, phone);
    assert_eq!(scene.show.trips.settings, Some(phone));
}

/// A lightning strike in a fight at reduced flashes is held as it falls and never asks the cues' flash limiter
/// (M6 Z3, a fix after its review), so a flash of the fight's own 0.3 s later still shows; at the default
/// the strike, let through, is a flash of the fight's, and a shorter one of the cues' near it is held. Either way
/// a held strike weighs no more than `HELD_FLASH` on the frame.
#[test]
fn a_strike_at_reduced_flashes_spends_none_of_the_fights_flashes() {
    use sapphire_render::EffectScale;
    use sapphire_world::weather::lightning::{FLASH_SECONDS, HELD_FLASH, NEAREST, Strike};

    // The fight's cue flash `after` ticks past the strike's fall, 0.3 s long: whether it shows, and the frame's
    // heaviest lightning flash.
    let run = |reduced: bool, after: u32| {
        let mut staged = scene();
        staged.play_cues(VfxBudget::DESKTOP_LOW).expect("the shipped table resolves");
        if reduced {
            staged
                .show
                .set_effect_scale(EffectScale { flash_swing: EffectScale::SAFE_FLASH_SWING, motion: 1.0 });
        }
        staged.scene.strike(Strike { at: 0.5, bearing: 0.0, distance: NEAREST });
        let (mut fell, mut shown, mut heaviest) = (None, None, 0.0_f32);
        for tick in 0..120 {
            staged.step();
            staged.end_cue_frame(1.0 / TICK_HZ as f32, 1.0 / TICK_HZ as f32, 1.0, &mut ());
            staged.frame_packet(1.0, Some((64, 36)));
            staged.end_frame();
            heaviest = heaviest.max(staged.scene.lightning().flash());
            if fell.is_none() && staged.scene.lightning_stats().strikes > 0 {
                fell = Some(tick);
            }
            if fell.is_some_and(|fell| tick == fell + after) {
                shown = Some(staged.show.cues.as_mut().expect("cues").admit_flash(0.3));
            }
        }
        (shown.expect("the strike fell, and the cue came after it"), heaviest)
    };
    let quarter = (0.3 * TICK_HZ as f32) as u32;
    let (shown, heaviest) = run(true, quarter);
    assert!(shown, "at reduced, the fight's flash 0.3 s after a strike shows");
    assert!(heaviest > 0.0 && heaviest <= HELD_FLASH, "{heaviest}");
    // At the default, past the strike's own flash and within its second: shorter, so held.
    let past = (FLASH_SECONDS * TICK_HZ as f32) as u32 + 6;
    let (shown, heaviest) = run(false, past);
    assert!(!shown && heaviest > HELD_FLASH, "the strike was a flash of the fight's: {heaviest}");
    assert!(run(true, past).0, "and at reduced it wasn't");
}

#[test]
fn encounter_count_describes_just_the_current_zone_on_return() {
    use sapphire_gameplay::replay::{GROUND_START, HUB_START, SCENARIOS, find_scenario};

    let bytes = clip().to_cooked().unwrap();
    let table = ClipTable::new(0, [(GRAPH_CLIP, Some(Clip::read(&bytes).unwrap()))].into_iter());
    let (mut stage, _, _) = fighting(&table);
    let scenario = find_scenario(&SCENARIOS, "zone-trip").unwrap();
    let (mut simulation, cast) = scenario.start(scenario.config).unwrap();
    for entry in [GROUND_START, HUB_START, GROUND_START] {
        simulation.enter_zone(entry, cast[0]).unwrap();
        stage.follow_simulation(&simulation, &cast);
        stage.follow_volumes(&simulation, &cast);
        assert_eq!(
            stage.show.volume_stats().encounters as usize,
            simulation.zone().unwrap().encounters().len()
        );
    }
}
