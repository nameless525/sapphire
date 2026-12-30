//! A fight over a pack in memory, run frame by frame as the app runs it: what a new version of a fighter, its
//! graph or its clips does to it. These need a GPU.

use std::sync::Arc;

use sapphire_anim::{Clip, ClipSource, GraphProgram, Joint, JointTransform};
use sapphire_assets::material::{AnimeCharacterMaterial, Material};
use sapphire_assets::mesh::{
    Influences, MaterialSlot, Mesh, PositionFormat, Skin, SkinBind, Submesh, VERTEX_COLOR_NEUTRAL, Vertex,
    VertexFlags, VertexInfluence, quantize_weights,
};
use sapphire_assets::pack::{Codec, PackAsset, write_pack};
use sapphire_assets::rig::{CharacterRig, HumanBone, HumanoidJoint};
use sapphire_assets::texture::Swizzle;
use sapphire_assets::{
    AssetBudgets, AssetChange, AssetKind, AssetServer, LoadError, LoadPriority, MemoryPackSource,
};
use sapphire_body::{JointLimit as BodyLimit, Physique, SegmentId};
use sapphire_colliders::ColliderSet;
use sapphire_gameplay::replay::{SCENARIOS, find_scenario, warrior_enemy, warrior_moves};
use sapphire_gameplay::{ActorId, Simulation};
use sapphire_livelink::LivePacks;
use sapphire_math::{Affine3A, Mat4, Vec3};
use sapphire_render::graph::{FrameGraph, GraphExecutor};
use sapphire_render::{RenderSettings, SkinningStats};
use sapphire_rhi::{GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

use super::scene_tests::limbed::plain;
use super::*;
use crate::arena;
use sapphire_stage::anim_graph::{GraphScript, GraphShow};
use sapphire_stage::content::SKY;
use sapphire_stage::lookdev::{self, Plant, Shot, TownMeshes};
use sapphire_stage::scene::{LookDev, Scene};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const SIDE: u32 = 32;
/// The test's pack.
const PACK: &str = "shared";

/// How many falls each kind has.
const FALLS: usize = 4;

/// A fight over a pack in memory, run frame by frame as the app runs it.
struct Stage {
    // Drop order: what lives on the GPU before the device.
    scene: Scene,
    show: FightShow,
    content: Content,
    graph: GraphExecutor,
    renderer: Renderer,
    target: wgpu::Texture,
    gpu: GpuContext,
    source: Arc<MemoryPackSource>,
}

fn triangle(x: f32) -> Mesh {
    let vertex = |position: [f32; 3]| Vertex {
        position,
        normal: [0.0, 0.0, 1.0],
        outline_normal: [0.0, 0.0, 1.0],
        uv: [0.0, 0.0],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    };
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let material =
        Material::from_document(&AnimeCharacterMaterial::default(), &swizzles).expect("a valid material");
    Mesh::from_vertices(
        &[vertex([x, 0.0, 0.0]), vertex([1.0, 0.0, 0.0]), vertex([0.0, 2.0, 0.0])],
        vec![0, 1, 2],
        vec![Submesh { first_index: 0, index_count: 3, material: 0 }],
        vec![MaterialSlot::embedded("skin", material)],
        PositionFormat::Unorm16,
    )
}

/// `bytes` as a pack holds them.
fn packed(id: AssetId, kind: AssetKind, bytes: &[u8]) -> PackAsset {
    packed_with(id, kind, bytes, Vec::new())
}

/// `bytes` as a pack holds them, naming `dependencies`.
fn packed_with(id: AssetId, kind: AssetKind, bytes: &[u8], dependencies: Vec<AssetId>) -> PackAsset {
    PackAsset::encode(id, kind, Codec::Lz4, bytes, dependencies, 3).expect("encoded")
}

/// The test character's skeleton.
const SKELETON: AssetId = AssetId::from_bytes([0x5e; 16]);

/// A clip for the character: its root swings 1.5 m from one side to the other over [`SWING_TICKS`].
const SWING: AssetId = AssetId::from_bytes([0x5f; 16]);

const SWING_TICKS: u16 = 30;

/// A graph for the character that plays [`SWING`].
const GRAPH: AssetId = AssetId::from_bytes([0x60; 16]);

/// What draws the test character: the heroine's playable kind, mesh, rig and sword, with [`GRAPH`], the
/// sword in the test skeleton's right hand, and the content's motion in place of her own (M6 Y3), which
/// names her chains on her rig, not the test skeleton's, and isn't in the test's pack.
fn heroine_look() -> PlayableLook {
    let heroine = playable::tests::heroine();
    let hand = HumanBone::REQUIRED.iter().position(|&bone| bone == HumanBone::RightHand).expect("required");
    let held = heroine.held.map(|held| HeldWeapon { joint: format!("joint {hand}"), ..held });
    PlayableLook { graph: GRAPH, held, motion: None, ..heroine }
}

/// A cooked set of moves, as the graph show plays.
const MOVES: AssetId = AssetId::from_bytes([0x61; 16]);

/// A second clip, as [`SWING`], that a new version of the graph can play instead.
const OTHER_SWING: AssetId = AssetId::from_bytes([0x62; 16]);

/// The test enemy's skeleton, on the names its rig needs.
const ENEMY_SKELETON: AssetId = AssetId::from_bytes([0x63; 16]);

/// [`SWING`], for the enemy.
const ENEMY_SWING: AssetId = AssetId::from_bytes([0x64; 16]);

/// How far the test enemy's back bends forward, in radians.
const BEND: f32 = 1.0;

/// The enemy's skeleton's ragdoll profile, as a cook names it (M6 A13).
fn enemy_ragdoll_id() -> AssetId {
    CookedRagdoll::id(ENEMY_SKELETON)
}

/// A ragdoll profile of the enemy's skeleton as a cook writes it: `bodies` boxes from its pelvis up, each joined to the
/// one below, for any skeleton with as many joints.
fn enemy_ragdoll(bodies: usize) -> Vec<u8> {
    use sapphire_assets::ragdoll::{BodyShape, RagdollBody, RagdollJoint};
    let profile = sapphire_assets::ragdoll::RagdollProfile {
        bodies: (1..=bodies)
            .map(|joint| RagdollBody {
                joint: joint as u16,
                shape: BodyShape::Box { half_extents: Vec3::new(0.1, 0.05, 0.1) },
                mass: 5.0,
                offset: Vec3::new(0.0, 0.05, 0.0),
                turn: sapphire_math::Quat::IDENTITY,
            })
            .collect(),
        joints: (1..bodies)
            .map(|child| RagdollJoint {
                parent: (child - 1) as u16,
                child: child as u16,
                anchor_in_parent: Vec3::new(0.0, 0.1, 0.0),
                anchor_in_child: Vec3::ZERO,
            })
            .collect(),
    };
    profile.to_cooked().to_cooked().expect("cooked").into_vec()
}

/// `assets` with the enemy's skeleton's ragdoll profile of `bodies` boxes, or none.
fn with_ragdoll(mut assets: Vec<PackAsset>, bodies: Option<usize>) -> Vec<PackAsset> {
    assets.retain(|asset| asset.id != enemy_ragdoll_id());
    if let Some(bodies) = bodies {
        assets.push(packed(enemy_ragdoll_id(), AssetKind::Ragdoll, &enemy_ragdoll(bodies)));
    }
    assets
}

/// The enemy's mesh's body on its skeleton of `joints` joints, as a cook writes it, its back bending forward by `bend`
/// at most (M7 I2).
fn enemy_body(joints: usize, bend: f32) -> PackAsset {
    let (mut body, _) = plain::body(ENEMY_SKELETON);
    body.joint_count = joints as u16;
    let BodyLimit::SwingTwist { swing, .. } = &mut body.segments[SegmentId::Abdomen.index()].limit else {
        panic!("a back swings and twists")
    };
    swing[1] = bend;
    packed(Physique::id(look().mesh), AssetKind::Physique, &body.to_cooked().expect("cooked"))
}

/// A pack with the look-dev character, its first vertex at `x`, its rig and its skeleton: every
/// required humanoid bone a joint of its own under the root, and `extra` joints more.
/// What draws the enemy: the warrior's look, as its kind's document has it.
fn look() -> Look {
    Look::warrior()
}

fn pack(x: f32, extra: usize) -> Vec<u8> {
    pack_with_decay(x, extra, 5)
}

fn pack_with_decay(x: f32, extra: usize, decay: u32) -> Vec<u8> {
    pack_of(x, extra, decay, 0)
}

/// The first pack, with `strike` so many ticks longer in its cooked moves.
#[cfg(feature = "dev")]
fn pack_with_moves(longer_by: u32) -> Vec<u8> {
    pack_of(0.0, 0, 5, longer_by)
}

fn pack_of(x: f32, extra: usize, decay: u32, recovery: u32) -> Vec<u8> {
    pack_of_graph(x, extra, swing_graph(decay), SWING, recovery)
}

/// The first pack, with `graph` naming `clip`.
fn pack_of_graph(x: f32, extra: usize, graph: GraphProgram, clip: AssetId, recovery: u32) -> Vec<u8> {
    write_pack(pack_assets(x, extra, graph, clip, recovery)).expect("a pack")
}

/// What [`pack_of_graph`] packs.
fn pack_assets(x: f32, extra: usize, graph: GraphProgram, clip: AssetId, recovery: u32) -> Vec<PackAsset> {
    let count = HumanBone::REQUIRED.len() + extra;
    let at = |joint: usize| [joint as f32 * 0.1, 1.0, 0.0];
    let joints: Vec<Joint> = (0..count)
        .map(|joint| Joint {
            name: format!("joint {joint}"),
            parent: (joint > 0).then_some(0),
            rest: JointTransform {
                translation: if joint > 0 { [joint as f32 * 0.1, 0.0, 0.0] } else { at(0) },
                ..JointTransform::IDENTITY
            },
        })
        .collect();
    let binds = (0..count)
        .map(|joint| SkinBind {
            joint: joint as u16,
            inverse_bind_matrix: Mat4::from_translation(-Vec3::from(at(joint))).to_cols_array_2d(),
        })
        .collect();
    let held = VertexInfluence { binds: [0; 4], weights: quantize_weights([1.0, 0.0, 0.0, 0.0]) };
    let mut mesh = triangle(x);
    mesh.skin = Some(Skin {
        skeleton: Some(SKELETON),
        joint_count: count as u32,
        binds,
        influences: Influences::pack(&[held; 3], count),
    });
    // The enemy's own: its rig's names on the joints of a plain body and then in a chain, and `extra` joints more.
    let look = look();
    let hand = look.held.as_ref().map(|held| held.joint.as_str());
    let names = enemy::joint_names(hand);
    let enemy_count = names.len() + extra;
    let (_, parents) = plain::body(ENEMY_SKELETON);
    let enemy_joints: Vec<Joint> = (0..enemy_count)
        .map(|joint| Joint {
            name: names.get(joint).map_or_else(|| format!("joint {joint}"), |name| (*name).to_owned()),
            parent: parents.get(joint).copied().unwrap_or(Some(joint.saturating_sub(1) as u16)),
            rest: JointTransform { translation: [0.0, 0.1, 0.0], ..JointTransform::IDENTITY },
        })
        .collect();
    let mut warrior = triangle(x);
    warrior.skin = Some(Skin {
        skeleton: Some(ENEMY_SKELETON),
        joint_count: enemy_count as u32,
        binds: (0..enemy_count)
            .map(|joint| SkinBind {
                joint: joint as u16,
                inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d(),
            })
            .collect(),
        influences: Influences::pack(&[held; 3], enemy_count),
    });
    let enemy_swing = Clip { skeleton: Some(ENEMY_SKELETON), ..swing(enemy_count) };
    let kind = warrior_enemy().expect("compiles").to_cooked().expect("cooked");
    let [moves] = AssetKind::Enemy.references(&kind).expect("a kind")[..] else {
        panic!("a kind names its moves")
    };
    let mut enemy_graph = graph.clone();
    for clip in &mut enemy_graph.clips {
        clip.id = ENEMY_SWING;
    }
    let mut humanoid: Vec<_> = HumanBone::REQUIRED
        .iter()
        .enumerate()
        .map(|(joint, &bone)| HumanoidJoint { bone, joint: joint as u16 })
        .collect();
    humanoid.sort_by_key(|entry| entry.bone);
    let rig = CharacterRig {
        joint_count: count as u32,
        material_slot_count: 1,
        humanoid,
        ..CharacterRig::default()
    };
    vec![
        packed_with(heroine_look().mesh, AssetKind::Mesh, &mesh.to_cooked().expect("cooked"), vec![SKELETON]),
        packed(heroine_look().rig, AssetKind::Rig, &rig.to_cooked().expect("cooked")),
        packed(SKELETON, AssetKind::Skeleton, &Skeleton::new(&joints).to_cooked().expect("cooked")),
        packed_with(SWING, AssetKind::Clip, &swing(count).to_cooked().expect("cooked"), vec![SKELETON]),
        packed_with(OTHER_SWING, AssetKind::Clip, &swing(count).to_cooked().expect("cooked"), vec![SKELETON]),
        packed_with(GRAPH, AssetKind::AnimGraph, &graph.to_cooked().expect("cooked"), vec![clip]),
        packed(MOVES, AssetKind::MoveSet, &show_moves(recovery).to_cooked().expect("cooked")),
        // The enemy, as a fight loads it: its kind, which names its moves as a cook's pack lists them, and
        // those, then what its look names.
        packed_with(enemy::KIND, AssetKind::Enemy, &kind, vec![moves]),
        packed(moves, AssetKind::MoveSet, &warrior_moves().expect("compiles").to_cooked().expect("cooked")),
        packed_with(look.mesh, AssetKind::Mesh, &warrior.to_cooked().expect("cooked"), vec![ENEMY_SKELETON]),
        packed(
            look.held.as_ref().expect("a blade").mesh,
            AssetKind::Mesh,
            &triangle(x).to_cooked().expect("cooked"),
        ),
        packed(
            ENEMY_SKELETON,
            AssetKind::Skeleton,
            &Skeleton::new(&enemy_joints).to_cooked().expect("cooked"),
        ),
        packed_with(
            ENEMY_SWING,
            AssetKind::Clip,
            &enemy_swing.to_cooked().expect("cooked"),
            vec![ENEMY_SKELETON],
        ),
        packed_with(
            look.graph,
            AssetKind::AnimGraph,
            &enemy_graph.to_cooked().expect("cooked"),
            vec![ENEMY_SWING],
        ),
        // Its skeleton's ragdoll profile (M6 A13): two boxes.
        packed(enemy_ragdoll_id(), AssetKind::Ragdoll, &enemy_ragdoll(2)),
        enemy_body(enemy_count, BEND),
    ]
}

/// The graph show's moves as a cook makes them, with `strike` so many ticks longer.
fn show_moves(longer_by: u32) -> sapphire_moves::MoveSet {
    let text = include_str!("../../../../content/lookdev/character/show.moves.ron");
    let mut document = sapphire_moves::MoveSetDocument::parse(text).expect("parses");
    document.moves[0].recovery += longer_by;
    document.compile().expect("compiles")
}

/// The swing's document, looping. Its decay is all that tells one version from another. Its source is
/// the clip's own ID, so what a file of it resolves to is what a cook of it does.
fn swing_document(decay: u32) -> String {
    format!(
        r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
            clips: [(name: "swing", source: "{SWING}")],
            locomotion: (
                start: "ground",
                states: [(name: "ground", plays: Clip(clip: "swing", looping: true))],
            ),
            combat: (decay: {decay}, exit: {decay}, moves: []),
        ))"#
    )
}

/// A graph document, read (of either version), with its clips' IDs derived and compiled as the cook
/// compiles it (`Target::COOKED`): what a cooked `.sgraph` holds.
fn cooked(text: &str) -> GraphProgram {
    let mut graph = sapphire_anim::AnimGraph::from_document(text).expect("a good document");
    graph.resolve(sapphire_assets::graph::clip_id);
    graph.compile_for(sapphire_anim::Target::COOKED).expect("it compiles")
}

/// The combat layer's decay, in ticks, of a program that has one.
fn decay_of(graph: GraphProgram) -> u32 {
    graph.combat.map_or(0, |combat| u32::from(combat.decay))
}

/// [`swing_document`], as a cook makes it.
fn swing_graph(decay: u32) -> GraphProgram {
    cooked(&swing_document(decay))
}

/// The root from 0.75 m to the character's right to 0.75 m to its left, a clip for `joints` joints.
fn swing(joints: usize) -> Clip {
    let from = [-0.75, 1.0, 0.0];
    let to = [0.75, 1.0, 0.0];
    let range = sapphire_anim::VectorRange::enclosing([from, to]);
    Clip {
        name: "swing".into(),
        skeleton: Some(SKELETON),
        joint_count: joints as u32,
        rate: sapphire_assets::clip::DEFAULT_RATE,
        ticks: SWING_TICKS,
        translations: vec![sapphire_anim::VectorTrack { joint: 0, count: 2, first: 0, range }],
        vector_ticks: vec![0, SWING_TICKS],
        vector_keys: vec![range.encode(from), range.encode(to)],
        ..Clip::default()
    }
}

/// A graph naming `ids`, looping the first in its one state.
fn graph_naming(ids: &[AssetId]) -> GraphProgram {
    let clips: Vec<String> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| format!(r#"(name: "clip {index}", source: "{id}")"#))
        .collect();
    let text = format!(
        r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
            clips: [{clips}],
            locomotion: (
                start: "ground",
                states: [(name: "ground", plays: Clip(clip: "clip 0", looping: true))],
            ),
            combat: (decay: 5, exit: 5, moves: []),
        ))"#,
        clips = clips.join(", "),
    );
    cooked(&text)
}

/// [`swing_document`] with a blink no character here can bind, though it reads and its clip is in the
/// pack: the test rig has no expressions, and the enemy binds with no rig at all.
#[cfg(feature = "dev")]
fn blinking_document(decay: u32) -> String {
    swing_document(decay).replace(
        "combat:",
        r#"blink: Some((expression: "wink", every: (150, 360), close: 3, hold: 1, open: 7)), combat:"#,
    )
}

/// [`blinking_document`], as a cook makes it: a cook reads the same file a save writes.
#[cfg(feature = "dev")]
fn blinking_graph(decay: u32) -> GraphProgram {
    cooked(&blinking_document(decay))
}

pub(super) fn mounted() -> Content {
    Stage::mount(pack(0.0, 0)).1
}

/// As [`mounted`], with the zone `id` in and loaded, which names no assets.
pub(super) fn mounted_with_zone(id: AssetId, zone: &sapphire_zone::Zone) -> Content {
    let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
    assets.push(packed(id, AssetKind::Zone, &zone.to_cooked().expect("cooked")));
    let load = |server: &mut AssetServer| {
        let zone = server.load_with::<sapphire_zone::Zone>(id, LoadPriority::Critical).expect("loading");
        server.finish_without_uploads(&zone, &|| Duration::from_secs(10)).expect("loaded");
        server.pin(&zone);
    };
    Stage::mount_loading(write_pack(assets).expect("a pack"), load).1
}

impl Stage {
    fn new() -> Self {
        Self::over_pack(pack(0.0, 0))
    }

    fn over_pack(pack: Vec<u8>) -> Self {
        Self::over_pack_with(pack, Self::in_town)
    }

    /// The look-dev stage around the character.
    fn in_town(
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        mesh: MeshHandle,
        bounds: [[f32; 3]; 2],
    ) -> Scene {
        let (pose, figure) =
            lookdev::hold(content, &heroine_look(), renderer, gpu).expect("the character's pose");
        // What the town draws doesn't matter here.
        let bytes = triangle(0.0).to_cooked().expect("cooked");
        let plain = Mesh::read(&bytes).expect("a valid mesh");
        let materials = renderer.upload_embedded_materials(plain).expect("materials");
        let plain = renderer.upload_mesh(plain, &materials).expect("a mesh");
        let town =
            TownMeshes { plants: Plant::ALL.map(|_| plain), mountains: lookdev::MOUNTAINS.map(|_| plain) };
        let mut scene = Scene::with_character(mesh, bounds, false);
        scene.spawn_look_dev(Shot::Hero, LookDev { town, fog_cards: None, pose, figure });
        scene
    }

    fn mount(pack: Vec<u8>) -> (Arc<MemoryPackSource>, Content) {
        Self::mount_loading(pack, |_| ())
    }

    /// [`Self::mount`], with what `load` loads first.
    fn mount_loading(pack: Vec<u8>, load: impl FnOnce(&mut AssetServer)) -> (Arc<MemoryPackSource>, Content) {
        let source = Arc::new(MemoryPackSource::new());
        source.insert(PACK, pack);
        let live_packs = Arc::new(LivePacks::new(source.clone()));
        let budgets = AssetBudgets::UNLIMITED;
        let mut server = AssetServer::new(live_packs.clone(), budgets);
        server.mount_now(PACK).expect("the pack");
        load(&mut server);
        let character = server.load_with(heroine_look().mesh, LoadPriority::Critical).expect("loading");
        let mut content = Content::over_server(server, heroine_look().mesh, character, SKY, live_packs);
        content.keep_character_mesh();
        (source, content)
    }

    fn over_pack_with(
        pack: Vec<u8>,
        scene: impl FnOnce(&mut Content, &mut Renderer, &GpuContext, MeshHandle, [[f32; 3]; 2]) -> Scene,
    ) -> Self {
        let (source, mut content) = Self::mount(pack);
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let mut renderer = Renderer::new(&gpu, FORMAT, RenderSettings::default()).expect("renderer");
        let (mesh, bounds) = content.character(&mut renderer, &gpu).expect("the character");
        let scene = scene(&mut content, &mut renderer, &gpu, mesh, bounds);
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        Self {
            scene,
            show: FightShow::default(),
            content,
            graph: GraphExecutor::new(),
            renderer,
            target,
            gpu,
            source,
        }
    }

    /// One frame, as the app runs it: what the frame's loading uploaded, then extraction, and
    /// what the frame skins.
    fn frame(&mut self) -> SkinningStats {
        self.content.update(&mut self.renderer, &self.gpu);
        self.scene.follow_content(&mut self.content, &mut self.show);
        self.scene.step();
        self.scene.animate(&self.content, 1.0, &mut self.show);
        let packet = self.scene.frame_packet(1.0, Some((SIDE, SIDE)), &mut self.show);
        self.renderer.prepare(&self.gpu, packet);
        let stats = self.renderer.stats().skinning;
        let view = self.target.create_view(&Default::default());
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &view);
        self.renderer.record(&mut graph, target).expect("a view and a target");
        self.graph.execute(&self.gpu, graph).expect("a valid graph");
        self.scene.end_frame();
        stats
    }

    /// Plays the graph on the character, from a script that stands still.
    fn play_graph(&mut self) {
        self.content.load_graph(playable::KIND, &mut self.renderer, &self.gpu).expect("the graph");
        let driver = lookdev::graph_driver(&self.content, playable::KIND).expect("a driver");
        self.scene.play_graph(driver, GraphShow::new(GraphScript::Stand));
        self.frame_on_character();
    }

    /// Stands a fight's two fighters in the arena, each playing its graph.
    fn play_fighters(&mut self) {
        let enemy =
            self.show.load_enemy(&mut self.content, &mut self.renderer, &self.gpu).expect("the enemy");
        self.content.load_graph(playable::KIND, &mut self.renderer, &self.gpu).expect("the graph");
        self.show
            .load_enemy_graph(&mut self.content, &mut self.renderer, &self.gpu)
            .expect("the enemy's graph");
        let (mesh, bounds) = self.content.character(&mut self.renderer, &self.gpu).expect("the character");
        let (pose, figure) = lookdev::hold(&mut self.content, &heroine_look(), &mut self.renderer, &self.gpu)
            .expect("the character's pose");
        let bytes = triangle(0.0).to_cooked().expect("cooked");
        let plain = Mesh::read(&bytes).expect("a valid mesh");
        let materials = self.renderer.upload_embedded_materials(plain).expect("materials");
        let plain = self.renderer.upload_mesh(plain, &materials).expect("a mesh");
        let town =
            TownMeshes { plants: Plant::ALL.map(|_| plain), mountains: lookdev::MOUNTAINS.map(|_| plain) };
        let held = self.show.held_enemy(&self.content).expect("the enemy's pose");
        let cooked = sapphire_gameplay::arena::cooked_colliders().expect("it cooks");
        let set = ColliderSet::read(&cooked).expect("it reads");
        let ground = ArenaGround::new(set).expect("the stage stands on it");
        let world = ground.share();
        let shot = ArenaShot::Follow;
        let look = LookDev { town, fog_cards: None, pose, figure };
        let mut scene = Scene::with_character(mesh, bounds, false);
        self.show.spawn_arena(&mut scene, Arena { enemy, held, shot, look, ground });
        let player = lookdev::graph_driver(&self.content, playable::KIND).expect("the player's driver");
        let enemy = self.show.enemy_driver(&self.content, world).expect("the enemy's driver");
        self.show.play_fighters(&mut scene, player, enemy);
        self.scene = scene;
    }

    /// A fight of the arena's scenario, its first step told to the scene.
    fn start_fight(&mut self) -> (Simulation, Vec<ActorId>) {
        let scenario = find_scenario(&SCENARIOS, arena::FIGHT_SCENARIO).expect("listed");
        let (sim, cast) = scenario.start(scenario.config).expect("it starts");
        let mut fight = (sim, cast);
        self.step_fight(&mut fight);
        fight
    }

    /// A step of `fight`, told to the scene, and a frame.
    fn step_fight(&mut self, (sim, cast): &mut (Simulation, Vec<ActorId>)) -> SkinningStats {
        sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
        self.show.follow_simulation(&mut self.scene, sim, cast);
        self.frame()
    }

    /// Frames the character from the front, close enough for its triangle to fill much of the target.
    fn frame_on_character(&mut self) {
        *self.scene.camera_mut() =
            sapphire_stage::orbit::OrbitCamera::framing([[-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]]);
    }

    /// The pack re-cooked, as a watched file or a push hands it over.
    fn recook(&mut self, x: f32, extra: usize) {
        self.source.insert(PACK, pack(x, extra));
        self.content.remount(PACK).expect("the new pack");
    }

    /// The pack re-cooked with `extra` joints more and a graph of `decay`, with `late` still as the
    /// first pack has them, as a cook's pack lands in parts. Bytes that don't change make no new
    /// version, so what's late lands when a later pack brings it.
    fn recook_all_but(&mut self, late: &[AssetId], extra: usize, decay: u32) {
        let first = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
        let mut assets = pack_assets(0.0, extra, swing_graph(decay), SWING, 0);
        assets.retain(|asset| !late.contains(&asset.id));
        assets.extend(first.into_iter().filter(|asset| late.contains(&asset.id)));
        self.source.insert(PACK, write_pack(assets).expect("a pack"));
        self.content.remount(PACK).expect("the new pack");
    }

    /// The pack as [`pack_assets`] makes it with `extra` joints more, `late` as the first pack has them, and
    /// the enemy's ragdoll profile of `bodies` boxes, or none.
    fn recook_with_ragdoll(&mut self, late: &[AssetId], extra: usize, bodies: Option<usize>) {
        let first = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
        let mut assets = pack_assets(0.0, extra, swing_graph(5), SWING, 0);
        assets.retain(|asset| !late.contains(&asset.id));
        assets.extend(first.into_iter().filter(|asset| late.contains(&asset.id)));
        self.source.insert(PACK, write_pack(with_ragdoll(assets, bodies)).expect("a pack"));
        self.content.remount(PACK).expect("the new pack");
    }

    /// The enemy kind's falls stocked, as a fight's kinds are once its fighters play.
    fn stock_enemy_falls(&mut self) {
        self.show.falls.hold(FALLS, None);
        self.show.stock_falls(0, &self.content, None);
    }

    /// The enemy kind's falls: each one's skeleton's joints and its bodies.
    fn enemy_falls(&self) -> Vec<(usize, usize)> {
        self.show.falls.of_kind(0)
    }

    /// How far forward the back of each of the enemy kind's falls bends, by the body that holds it, if one does.
    fn enemy_bends(&self) -> Vec<Option<f32>> {
        self.show.falls.bends_of_kind(0)
    }

    /// The bodies of the enemy kind's ragdoll profile, as resident.
    fn resident_bodies(&self) -> Option<usize> {
        let held = self.show.assets.kinds[0].ragdoll.as_ref()?;
        Some(self.content.read(held)?.bodies.len())
    }

    /// Frames until `landed` says so.
    fn frames_until(&mut self, landed: impl Fn(&Self) -> bool) {
        for _ in 0..10_000 {
            self.frame();
            if landed(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("it never landed");
    }

    /// What plays the graph on `entity`.
    fn player_of(&self, entity: Entity) -> &sapphire_anim::GraphPlayer {
        self.scene.graph_drawn(entity).expect("playing")
    }

    /// Stands the enemy in `pose`, whatever its graph last played.
    fn set_enemy_pose(&mut self, pose: RenderPose) {
        let enemy = self.show.warriors[0].body;
        self.scene.world_mut().entity_mut(enemy).insert(pose);
    }

    /// What plays the enemy's graph.
    fn enemy_player(&self) -> &sapphire_anim::GraphPlayer {
        self.player_of(self.show.warriors[0].body)
    }

    /// How many joints the pose the character's graph plays has.
    fn joints(&self) -> usize {
        self.player_of(self.scene.character()).pose().joint_count()
    }

    /// How many joints the pose the enemy's graph plays has.
    fn enemy_joints(&self) -> usize {
        self.enemy_player().pose().joint_count()
    }

    /// The versions the character's mesh, rig and skeleton are at.
    fn versions(&self) -> (u32, u32, u32) {
        self.content.playable_versions(playable::KIND).expect("a rig")
    }
}

/// A pack with a new character and a new graph for the enemy, as a cook that touches both makes: the
/// player's driver starts over for its new joints, and the enemy's graph still binds.
#[test]
#[ignore = "needs a GPU"]
fn a_new_character_and_a_new_enemy_graph_in_one_pack_reach_the_enemy_too() {
    let mut stage = Stage::new();
    stage.play_fighters();
    for _ in 0..3 {
        stage.frame();
    }
    assert!(!stage.enemy_player().has_replacement());

    stage.source.insert(PACK, pack_with_decay(0.5, 0, 9));
    stage.content.remount(PACK).expect("the new pack");
    let mut waiting = false;
    for _ in 0..1000 {
        stage.frame();
        waiting = stage.enemy_player().has_replacement();
        if waiting {
            break;
        }
    }
    assert!(waiting, "the enemy's new graph reached it");

    drop(stage);

    // Between waves a compatible edit must reach both spare bodies and the next cloned driver.
    let mut stage = Stage::new();
    stage.play_fighters();
    stage.frame();
    let spare = stage.show.warriors[0].body;
    assert!(!stage.player_of(spare).has_replacement());
    stage.show.spares.append(&mut stage.show.warriors);
    stage.show.stocks[0].driver = None;
    let mut edited = swing_graph(9);
    for clip in &mut edited.clips {
        clip.id = ENEMY_SWING;
    }
    stage.content.set_live_graph(ENEMY_GRAPH, Some(edited));
    stage.show.follow_content(
        &mut stage.scene,
        &mut stage.content,
        ContentChanges { graphs: true, ..ContentChanges::default() },
    );
    assert!(stage.player_of(spare).has_replacement());
    assert!(stage.show.stocks[0].driver.is_some());
}

/// The arena's footsteps read a recooked terrain's layers, which the scene took.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn a_recooked_grounds_layers_reach_the_arena() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let layers = sapphire_zone::GroundLayers::default();
    stage.scene.hold_ground_layers(Some(Arc::new(layers)));
    for ground in [false, true] {
        let changes = ContentChanges { ground, ..ContentChanges::default() };
        stage.show.follow_content(&mut stage.scene, &mut stage.content, changes);
        let arena = stage.show.arena_mut().expect("an arena");
        assert_eq!(arena.ground_mut().layers().is_some(), ground);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_skeleton_reloaded_before_warming_reaches_the_first_arrival() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let stocked =
        |stage: &Stage| stage.show.stocks[0].driver.as_ref().expect("driver").pose_to_fit().joint_count();
    let joints = stocked(&stage);
    let walk = find_scenario(&SCENARIOS, "lantern-walk").expect("listed");
    let (sim, cast) = walk.start(walk.config).expect("starts");
    stage.show.follow_simulation(&mut stage.scene, &sim, &cast);
    assert!(stage.show.warriors.is_empty());
    // Leave only stock, as for a kind with no instance yet.
    for spare in stage.show.spares.drain(..) {
        stage.scene.world_mut().despawn(spare.body);
        if let Some(blade) = spare.blade {
            stage.scene.world_mut().despawn(blade);
        }
    }
    stage.recook(0.0, 1);
    stage.frames_until(|stage| {
        stocked(stage) == joints + 1 && stage.show.stocks[0].held.pose.palette().len() == joints + 1
    });
    stage.start_fight();
    assert_eq!(stage.enemy_joints(), joints + 1);
}

/// A new version of the enemy with a joint more, as a re-export of its model makes: it plays on, on the
/// new joints, and nothing draws it in its bind pose for want of a palette that fits.
#[test]
#[ignore = "needs a GPU"]
fn a_new_skeleton_under_the_enemy_plays_on() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let mut fight = stage.start_fight();
    let joints = stage.enemy_joints();
    let held = look().held.expect("it holds its blade");
    assert_eq!(joints, enemy::joint_names(Some(&held.joint)).len());
    // The warrior lies as a fall left it (M6 A11): the new version stands it up, still fallen.
    let arena = stage.show.arena.as_deref_mut().expect("an arena");
    assert!(arena.take_fall(1, true).is_some(), "it can fall");
    arena.lie_down(1);

    // The replacement driver and the held pose must agree on this kind's measurements.
    stage.show.assets.kinds[0].look.shape.body_radius = 0.47;
    let radius = stage.show.held_enemy(&stage.content).unwrap().figure.body_radius;
    assert_eq!(radius, 0.47);
    // The character's in the pack too, and while part of it has landed its pose may not fit.
    stage.recook(0.0, 1);
    stage.frames_until(|stage| stage.enemy_joints() != joints && stage.versions() == (1, 1, 1));
    assert_eq!(stage.enemy_joints(), joints + 1, "the enemy's driver is on the new skeleton");
    let arena = stage.show.arena.as_deref().expect("an arena");
    assert!(!arena.lies(1) && arena.has_fallen(1), "stood up from lying, still fallen");
    for _ in 0..30 {
        let stats = stage.step_fight(&mut fight);
        assert_eq!(stats.ignored_poses, 0, "{stats:?}");
    }
    let body = stage.show.warriors[0].body;
    assert_eq!(stage.scene.world().get::<Figure>(body).unwrap().body_radius, radius);
    let hand = stage.show.arena.as_deref_mut().expect("an arena").blade_hand(1).expect("a blade");
    assert_eq!(enemy::joint_names(Some(&held.joint))[hand], held.joint);
}

/// A new ragdoll profile for the enemy's skeleton, landing on its own while its kind waits for the rest of
/// a new version (a skeleton with a joint more, its mesh still to come): its falls are kept, made for the joints its
/// fighters still pose, and none is made from the resident skeleton, whose joints are others; once the
/// mesh lands its falls are made from the profile resident then, on the new joints (M6 A13).
#[test]
#[ignore = "needs a GPU"]
fn a_new_profile_waits_with_its_kind_and_falls_once_it_fits() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let _fight = stage.start_fight();
    stage.stock_enemy_falls();
    let joints = stage.enemy_joints();
    assert_eq!(stage.enemy_falls(), vec![(joints, 2); FALLS], "made from the first profile");
    let stocked = stage.show.falls.stocked();

    // The skeleton with a joint more lands, its mesh still to come: the kind waits.
    stage.recook_with_ragdoll(&[look().mesh], 1, Some(2));
    stage.frames_until(|stage| stage.show.assets.kinds[0].waits);
    for _ in 0..10 {
        stage.frame();
    }
    // Then a new profile, a frame of its own: the kind still waits.
    stage.recook_with_ragdoll(&[look().mesh], 1, Some(3));
    stage.frames_until(|stage| stage.resident_bodies() == Some(3));
    for _ in 0..10 {
        stage.frame();
    }
    assert!(stage.show.assets.kinds[0].waits, "it waits for its mesh");
    assert_eq!(stage.enemy_joints(), joints, "its fighters pose the old joints");
    assert_eq!(stage.enemy_falls(), vec![(joints, 2); FALLS], "its falls are kept");
    assert_eq!(stage.show.falls.stocked(), stocked, "nothing is restocked while it waits");

    stage.recook_with_ragdoll(&[], 1, Some(3));
    stage.frames_until(|stage| stage.enemy_joints() == joints + 1);
    assert!(!stage.show.assets.kinds[0].waits);
    assert_eq!(stage.enemy_falls(), vec![(joints + 1, 3); FALLS], "from the resident profile");
}

/// A new profile for a kind standing (M6 A13): its falls are made again from it, and its fighter lying as
/// it fell stands up to its graph's defeat end, still fallen. A kind whose skeleton has no profile has no
/// falls, so its defeats play as authored, and so has one whose mesh has no body. Both say why.
#[test]
#[ignore = "needs a GPU"]
fn a_new_profile_restocks_falls_and_none_plays_the_authored_defeat() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let _fight = stage.start_fight();
    stage.stock_enemy_falls();
    let joints = stage.enemy_joints();
    assert_eq!(stage.enemy_falls(), vec![(joints, 2); FALLS]);
    let stocked = stage.show.falls.stocked();
    let arena = stage.show.arena.as_deref_mut().expect("an arena");
    assert!(arena.take_fall(1, true).is_some(), "it can fall");
    arena.lie_down(1);

    stage.recook_with_ragdoll(&[], 0, Some(3));
    stage.frames_until(|stage| stage.enemy_falls().first().is_some_and(|&(_, bodies)| bodies == 3));
    assert_eq!(stage.enemy_falls(), vec![(joints, 3); FALLS], "made again from the new profile");
    assert_eq!(stage.show.falls.stocked(), stocked + 1, "once");
    let arena = stage.show.arena.as_deref().expect("an arena");
    assert!(!arena.lies(1) && arena.has_fallen(1), "stood up from lying, still fallen");

    // No profile, or no body: a kind loaded from a pack without holds none and has no falls.
    drop(stage);
    let assets = || pack_assets(0.0, 0, swing_graph(5), SWING, 0);
    let mut bodiless = assets();
    bodiless.retain(|asset| asset.id != Physique::id(look().mesh));
    for (assets, profiled, why) in [
        (with_ragdoll(assets(), None), false, "its skeleton cooked no ragdoll profile"),
        (bodiless, true, "its mesh cooked no body profile"),
    ] {
        let mut bare = Stage::over_pack(write_pack(assets).expect("a pack"));
        bare.play_fighters();
        let _fight = bare.start_fight();
        bare.stock_enemy_falls();
        assert_eq!(bare.show.assets.kinds[0].ragdoll.is_some(), profiled, "{why}");
        assert!(!bare.show.falls.has_kind(0), "{why}: no falls, so its defeat plays as authored");
        let Err(error) = bare.show.falls_mold(0, &bare.content) else { panic!("{why}: none to make") };
        assert!(error.contains(why), "{error}");
    }
}

/// A kind's falls are held to its mesh's body, and made again, once, when a cook changes that alone.
#[test]
#[ignore = "needs a GPU"]
fn a_fights_falls_are_held_to_their_body_and_restocked_with_a_new_one() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let _fight = stage.start_fight();
    stage.stock_enemy_falls();
    assert_eq!(stage.enemy_bends(), [Some(BEND); FALLS]);
    let (stocked, joints) = (stage.show.falls.stocked(), stage.enemy_joints());

    let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
    assets.retain(|asset| asset.id != Physique::id(look().mesh));
    assets.push(enemy_body(joints, 0.5 * BEND));
    stage.source.insert(PACK, write_pack(assets).expect("a pack"));
    stage.content.remount(PACK).expect("the new pack");
    stage.frames_until(|stage| stage.enemy_bends().first() != Some(&Some(BEND)));
    assert_eq!(stage.enemy_bends(), [Some(0.5 * BEND); FALLS], "made again from the new body");
    assert_eq!(stage.show.falls.stocked(), stocked + 1, "once");
}

/// A skeleton with a joint more, then a clip and a graph for it, with the mesh still to come, as a cook's
/// pack lands in parts: the enemy keeps what it has, and neither their landing nor an edit hands its old
/// pose a binding to the new joints. What names the skeleton lands after it here, since what lands
/// before it binds the old joints, as it may, which `has_replacement` can't tell apart.
#[test]
#[ignore = "needs a GPU"]
fn an_enemy_waits_for_the_rest_of_a_new_version_to_land() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let _fight = stage.start_fight();
    let joints = stage.enemy_joints();

    stage.recook_all_but(&[look().mesh, SWING, OTHER_SWING, GRAPH, ENEMY_SWING, look().graph], 1, 7);
    stage.frames_until(|stage| stage.show.enemy_versions(&stage.content) == Some((0, 1)));
    stage.recook_all_but(&[look().mesh], 1, 7);
    // Revisions identify changed views; readiness is the actual new graph and clip data.
    stage.frames_until(|stage| {
        stage.content.character_graph().is_ok_and(|graph| decay_of(graph) == 7)
            && stage.content.graph_program_of(ENEMY_GRAPH).is_ok_and(|graph| decay_of(graph) == 7)
            && stage
                .content
                .character_clips()
                .clip(SWING)
                .is_some_and(|clip| clip.joint_count.to_native() as usize == HumanBone::REQUIRED.len() + 1)
            && stage
                .content
                .graph_clips_of(ENEMY_GRAPH)
                .clip(ENEMY_SWING)
                .is_some_and(|clip| clip.joint_count.to_native() as usize == joints + 1)
    });
    assert_eq!(stage.enemy_joints(), joints, "it keeps what it has");
    let waiting = stage.enemy_player();
    assert!(!waiting.has_replacement(), "a graph bound to other joints waits with it");

    let mut edited = swing_graph(4);
    for clip in &mut edited.clips {
        clip.id = ENEMY_SWING;
    }
    let Stage { scene, show, content, renderer, gpu, .. } = &mut stage;
    let error = show
        .replace_graph_program(scene, ENEMY_GRAPH, edited, content, renderer, gpu)
        .expect_err("an edit waits with it");
    assert!(error.contains("still landing"), "{error}");

    stage.source.insert(PACK, pack_with_decay(0.0, 1, 7));
    stage.content.remount(PACK).expect("the rest of it");
    stage.frames_until(|stage| stage.enemy_joints() != joints);
    assert_eq!(stage.enemy_joints(), joints + 1, "the rest landed, and so did it");
}

/// A fighter whose pose doesn't fit its driver for a moment plays nothing, and what its graph had yet
/// to hear waits for the frame it plays.
#[test]
#[ignore = "needs a GPU"]
fn a_cut_waits_for_a_frame_the_fighter_plays() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let _fight = stage.start_fight();
    let fits = stage.enemy_player().pose().palette_len();
    let pose = |joints: usize| RenderPose::new(vec![Affine3A::IDENTITY; joints], Vec::new());

    stage.set_enemy_pose(pose(fits + 1));
    stage.show.arena.as_deref_mut().expect("an arena").cut_next(1);
    stage.frame();
    assert!(stage.show.arena.as_deref_mut().expect("an arena").has_cut_waiting(1), "it played nothing");

    stage.set_enemy_pose(pose(fits));
    stage.frame();
    assert!(!stage.show.arena.as_deref_mut().expect("an arena").has_cut_waiting(1), "it's heard");
}

/// An edited graph for the enemy, as the next test's for the character: it binds against the enemy's
/// own skeleton, leaves the character's alone, and stays what binds until a pack brings another.
#[test]
#[ignore = "needs a GPU"]
fn an_edited_enemy_graph_stays_until_a_pack_replaces_it() {
    let mut stage = Stage::new();
    stage.play_fighters();
    stage.frame();
    let Stage { scene, show, content, renderer, gpu, .. } = &mut stage;

    // The character's clip is for the character's joints.
    let error = show
        .replace_graph_program(scene, ENEMY_GRAPH, swing_graph(4), content, renderer, gpu)
        .expect_err("another skeleton's clip");
    assert!(error.contains("swing"), "{error}");
    let player = |scene: &Scene, show: &FightShow| {
        scene.graph_drawn(show.warriors[0].body).expect("playing").has_replacement()
    };
    assert!(!player(scene, show));

    let mut edited = swing_graph(4);
    for clip in &mut edited.clips {
        clip.id = ENEMY_SWING;
    }
    show.replace_graph_program(scene, ENEMY_GRAPH, edited, content, renderer, gpu).expect("it binds");
    assert!(player(scene, show));
    assert_eq!(decay_of(content.graph_program_of(ENEMY_GRAPH).expect("a graph")), 4);
    assert_eq!(decay_of(content.character_graph().expect("a graph")), 5, "the character's stays");
    assert!(!content.take_graph_changed(), "its own clips are nothing new");

    stage.source.insert(PACK, pack_with_decay(0.0, 0, 9));
    stage.content.remount(PACK).expect("the new pack");
    for _ in 0..1000 {
        stage.frame();
        if decay_of(stage.content.graph_program_of(ENEMY_GRAPH).expect("a graph")) == 9 {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the cook of the document should win over the edit it came after");
}

/// Live link's graph trace and overrides (M6 A9) reach the warriors playing the enemy's graph by its file
/// name: an override is what their graph is fed from the next frame until it's cleared, and a parameter
/// neither the graph nor the controller has is refused. The controller's `speed` is traced and taken
/// though the graph, which reads the smoothed velocity, never names it.
#[test]
#[ignore = "needs a GPU"]
fn live_links_graph_trace_and_overrides_reach_the_warriors_playing_it() {
    const WARRIOR: &str = "warrior.animgraph.ron";
    let speed = |stage: &Stage| {
        let trace =
            crate::tuning::graph_trace(WARRIOR, &stage.show, &stage.scene, stage.content.character_kind())
                .expect("a trace");
        assert_eq!(trace.graph, WARRIOR);
        assert!(trace.characters >= 1, "{trace:?}");
        let speed =
            trace.parameters.iter().find(|parameter| parameter.name == "speed").expect("the controller's");
        (speed.value, speed.overridden)
    };
    let mut stage = Stage::new();
    stage.play_fighters();
    let mut fight = stage.start_fight();
    assert!(!speed(&stage).1);

    let Stage { scene, show, content, .. } = &mut stage;
    let took =
        crate::tuning::override_graph(WARRIOR, Some(("speed", 2.5)), show, scene, content.character_kind())
            .expect("it takes");
    assert!(took >= 1);
    let refused =
        crate::tuning::override_graph(WARRIOR, Some(("height", 1.0)), show, scene, content.character_kind())
            .expect_err("neither has it");
    assert!(refused.contains("height"), "{refused}");
    stage.step_fight(&mut fight);
    assert_eq!(speed(&stage), (2.5, true));

    let Stage { scene, show, content, .. } = &mut stage;
    crate::tuning::override_graph(WARRIOR, None, show, scene, content.character_kind()).expect("it clears");
    stage.step_fight(&mut fight);
    assert!(!speed(&stage).1);
}

/// A cooked set's new version reaches the simulation that plays its document (M2 T2), which is how
/// moves that name clips get there, and bytes that didn't change make no new revision.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn a_new_cooked_set_reaches_the_fight() {
    let mut stage = Stage::new();
    stage.play_graph();
    let handle = stage.content.hold_move_set(MOVES).expect("in the pack");
    let mut tuning = crate::tuning::LiveTuning::following("show.moves.ron", handle);
    let revision = |stage: &Stage| {
        let show = stage.scene.graph_show().expect("a show");
        let set = show.simulation().actor(show.cast()[0]).expect("alive").moves.set.expect("a set");
        show.simulation().move_library().current_revision(set)
    };
    let frames = |stage: &mut Stage, tuning: &mut crate::tuning::LiveTuning, want: u32| {
        for _ in 0..1000 {
            stage.frame();
            let changes = stage.content.take_changes();
            let fight = crate::tuning::LiveFight { combat: None, scene: &mut stage.scene };
            let errors = tuning.follow_packs(&changes, &stage.content, fight);
            assert_eq!(errors, Vec::<String>::new());
            if revision(stage) == Some(want) {
                return;
            }
        }
        panic!("still at {:?}", revision(stage));
    };
    for _ in 0..10 {
        stage.frame();
    }
    assert_eq!(revision(&stage), Some(0));

    stage.source.insert(PACK, pack_with_moves(4));
    stage.content.remount(PACK).expect("the new pack");
    frames(&mut stage, &mut tuning, 1);
    let show = stage.scene.graph_show().expect("a show");
    let set = show.simulation().actor(show.cast()[0]).expect("alive").moves.set.expect("a set");
    assert!(show.simulation().move_library().is_current(set, &show_moves(4)));
}

#[cfg(feature = "dev")]
struct ScratchFolder(std::path::PathBuf);

#[cfg(feature = "dev")]
impl ScratchFolder {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("sapphire_sandbox_{name}_{}", std::process::id()));
        std::fs::create_dir(&root).expect("a fresh scratch folder");
        Self(root)
    }
}

#[cfg(feature = "dev")]
impl Drop for ScratchFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A cook reads a document when it starts, so one that started before the newest save brings what the
/// file said then, which mustn't undo the save with nothing to say so. A cook of what the file says is
/// no edit past its own.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn a_cook_older_than_the_newest_save_leaves_the_save_playing() {
    let mut stage = Stage::new();
    stage.play_graph();
    let handle = stage.content.hold_move_set(MOVES).expect("in the pack");
    let folder = ScratchFolder::new("older_cook");
    let file = folder.0.join("show.moves.ron");
    let save = |longer_by: u32| {
        let text = include_str!("../../../../content/lookdev/character/show.moves.ron");
        let mut document = sapphire_moves::MoveSetDocument::parse(text).expect("parses");
        document.moves[0].recovery += longer_by;
        std::fs::write(&file, document.to_text().expect("writes")).expect("the save");
    };
    let mut tuning = crate::tuning::LiveTuning::following("show.moves.ron", handle).reading(file.clone());
    let revision = |stage: &Stage| {
        let show = stage.scene.graph_show().expect("a show");
        let set = show.simulation().actor(show.cast()[0]).expect("alive").moves.set.expect("a set");
        show.simulation().move_library().current_revision(set)
    };
    let plays = |stage: &Stage, longer_by: u32| {
        let show = stage.scene.graph_show().expect("a show");
        let set = show.simulation().actor(show.cast()[0]).expect("alive").moves.set.expect("a set");
        show.simulation().move_library().is_current(set, &show_moves(longer_by))
    };
    // Frames until the pack has landed and been followed.
    let land = |stage: &mut Stage, tuning: &mut crate::tuning::LiveTuning, longer_by: u32| {
        stage.source.insert(PACK, pack_with_moves(longer_by));
        stage.content.remount(PACK).expect("the new pack");
        let mut followed = false;
        for _ in 0..1000 {
            stage.frame();
            let changes = stage.content.take_changes();
            followed |= changes
                .iter()
                .any(|change| matches!(change, AssetChange::Reloaded { kind: AssetKind::MoveSet, .. }));
            let fight = crate::tuning::LiveFight { combat: None, scene: &mut stage.scene };
            let errors = tuning.follow_packs(&changes, &stage.content, fight);
            if followed {
                return errors;
            }
            assert!(errors.is_empty(), "{errors:?}");
        }
        panic!("the pack never landed");
    };
    for _ in 0..10 {
        stage.frame();
    }

    // Saved during the cook: seven ticks longer, where it read four.
    save(7);
    assert!(land(&mut stage, &mut tuning, 4).is_empty());
    assert!(plays(&stage, 7), "the save stands");
    assert_eq!(revision(&stage), Some(1), "one edit, not the cook and then the save");

    // The next cook reads the save, and is no edit.
    assert!(land(&mut stage, &mut tuning, 7).is_empty());
    assert!(plays(&stage, 7));
    assert_eq!(revision(&stage), Some(1));

    // A malformed save yields to the cook, with a diagnostic for the author.
    std::fs::write(&file, "half a docu").expect("half a save");
    let errors = land(&mut stage, &mut tuning, 9);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains(file.to_str().unwrap()) && errors[0].contains("cooked moves"), "{errors:?}");
    assert!(plays(&stage, 9));
    assert_eq!(revision(&stage), Some(2));
}

/// The enemy's graph, which a bad save and a cook meet the same way: the save gives way to a cook that
/// fits, and a cook that doesn't leaves it waiting for the correction, which reaches it.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn an_enemys_graph_that_never_fits_keeps_nothing_waiting() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let _fight = stage.start_fight();
    let joints = stage.enemy_joints();
    let folder = ScratchFolder::new("unfit_enemy");
    let file = folder.0.join("warrior.animgraph.ron");
    stage.content.read_graphs_from(vec![(ENEMY_GRAPH, file.clone())]);
    let save = blinking_document(4).replace(&SWING.to_string(), &ENEMY_SWING.to_string());
    std::fs::write(&file, save).expect("the save");

    stage.source.insert(PACK, pack_with_decay(0.0, 1, 7));
    stage.content.remount(PACK).expect("the new pack");
    stage.frames_until(|stage| stage.enemy_joints() != joints);
    drop(folder);
    assert_eq!(decay_of(stage.content.graph_program_of(ENEMY_GRAPH).expect("a graph")), 7, "the cook's");

    stage.source.insert(PACK, pack_of_graph(0.0, 2, blinking_graph(9), SWING, 0));
    stage.content.remount(PACK).expect("the next pack");
    stage.frames_until(|stage| {
        stage.show.enemy_versions(&stage.content) == Some((2, 2))
            && stage.content.graph_program_of(ENEMY_GRAPH).is_ok_and(|g| g.blink.is_some())
    });
    for _ in 0..30 {
        stage.frame();
    }
    assert_eq!(stage.enemy_joints(), joints + 1, "it keeps what it has");
    let mut corrected = swing_graph(4);
    for clip in &mut corrected.clips {
        clip.id = ENEMY_SWING;
    }
    let Stage { scene, show, content, renderer, gpu, .. } = &mut stage;
    show.replace_graph_program(scene, ENEMY_GRAPH, corrected, content, renderer, gpu).expect("that one fits");
    assert_eq!(stage.enemy_joints(), joints + 2, "it started over on the new joints");
}

/// A clip one fighter's graph can't hold says nothing about the other's, which goes on to hold what it
/// names, either way round, and the first failure is still heard.
#[cfg(feature = "dev")]
#[test]
#[ignore = "needs a GPU"]
fn a_clip_one_fighter_cant_hold_leaves_the_others_held() {
    let nothing_cooked = AssetId::from_bytes([0x33; 16]);
    let mut stage = Stage::new();
    stage.play_fighters();
    let content = &mut stage.content;

    content.set_live_graph(ENEMY_GRAPH, Some(graph_naming(&[nothing_cooked])));
    content.set_live_graph(GraphKey::playable(playable::KIND), Some(graph_naming(&[OTHER_SWING])));
    let error = content
        .hold_graph_clips(&[(ENEMY_GRAPH, &[]), (GraphKey::playable(playable::KIND), &[])])
        .expect_err("nothing cooked it");
    assert_eq!(error, LoadError::NotFound(nothing_cooked));
    assert!(
        content.holds_graph_clip(GraphKey::playable(playable::KIND), OTHER_SWING),
        "the character's, past the enemy's failure"
    );

    content.set_live_graph(ENEMY_GRAPH, Some(graph_naming(&[OTHER_SWING])));
    content.set_live_graph(GraphKey::playable(playable::KIND), Some(graph_naming(&[nothing_cooked])));
    let error = content
        .hold_graph_clips(&[(ENEMY_GRAPH, &[]), (GraphKey::playable(playable::KIND), &[])])
        .expect_err("nothing cooked it");
    assert_eq!(error, LoadError::NotFound(nothing_cooked));
    assert!(content.holds_graph_clip(ENEMY_GRAPH, OTHER_SWING), "the enemy's, past the character's failure");
}

/// The same in a fight, where either fighter's clip landing retries both: the enemy's makes it whole
/// and leaves the player waiting for its own, and the player's starts its driver on the new joints.
#[test]
#[ignore = "needs a GPU"]
fn a_fighter_waits_for_clips_that_land_after_the_new_character() {
    let mut stage = Stage::new();
    stage.play_fighters();
    let mut fight = stage.start_fight();
    let (joints, enemy_joints) = (stage.joints(), stage.enemy_joints());

    stage.recook_all_but(&[SWING, OTHER_SWING, ENEMY_SWING], 1, 5);
    stage.frames_until(|stage| {
        stage.versions() == (1, 1, 1) && stage.show.enemy_versions(&stage.content) == Some((1, 1))
    });
    let versions = stage.content.graph_versions();
    stage.recook_all_but(&[SWING, OTHER_SWING], 1, 5);
    stage.frames_until(|stage| stage.content.graph_versions() != versions);
    assert_eq!(stage.joints(), joints, "it keeps what it has");
    let waiting = stage.player_of(stage.scene.character());
    assert!(!waiting.has_replacement(), "nothing bound to the new joints yet");
    assert_eq!(stage.enemy_joints(), enemy_joints + 1, "the enemy's whole");

    stage.recook(0.0, 1);
    stage.frames_until(|stage| stage.joints() != joints);
    assert_eq!(stage.joints(), joints + 1, "the clips landed, and it's on the new joints");
    for _ in 0..30 {
        let stats = stage.step_fight(&mut fight);
        assert_eq!(stats.ignored_poses, 0, "{stats:?}");
    }
}

// A local dev build can lack a current desktop cook. The lane that promises one must exercise every check.
fn missing_cook(why: impl std::fmt::Display) {
    assert!(std::env::var_os("SAPPHIRE_REQUIRE_COOK").is_none(), "required desktop cook: {why}");
    eprintln!("skipped: {why}. Run `cargo xtask content`");
}

fn stock_content() -> Option<Content> {
    let packs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/content/desktop");
    let host = sapphire_platform::Host::with_content_at(&packs);
    Content::new(&host, playable::KIND, SKY).map_err(missing_cook).ok()
}

/// M5 Z3: the stock arena's simulation binds its player's body by numbers compiled in with the arena's other
/// numbers, never by the playable kind's document, which is presentation a patch may change. A heroine's kind
/// with another seed and another rest expression stands the same fight, to the bit of its table hash, and a kind
/// on another mesh doesn't stand it. Reads the desktop cook (`cargo xtask content`), and stops without one.
#[test]
fn the_stock_profile_does_not_move_with_the_heroines_kind() {
    let Some(mut content) = stock_content() else { return };
    let stock = playable::tests::heroine();
    let other = PlayableLook {
        seed: stock.seed + 6,
        expression: Some((sapphire_assets::rig::ExpressionPreset::Happy, 0.8)),
        ..stock.clone()
    };
    let mut hash = |look: PlayableLook| {
        let option = CombatOption::Fight { script: None, party: false };
        let live = FightDocuments::default().live();
        let combat = Combat::from_live_with_setup(&option, &live, None, |scenario, simulation, cast| {
            assert_eq!(scenario.name, arena::FIGHT_SCENARIO);
            stock_arena::StockArenaAssets::load(&mut content, &look)?.install(simulation, cast)
        })
        .expect("the stock arena stands");
        combat.simulation().tables_hash()
    };
    let elsewhere = PlayableLook { mesh: playable::KIND, ..stock.clone() };
    let (stock, other) = (hash(stock), hash(other));
    assert_eq!(stock, other, "the heroine's kind moved the stock arena's simulation");
    let refused = stock_arena::StockArenaAssets::load(&mut content, &elsewhere).err();
    assert!(refused.is_some_and(|error| error.contains("another mesh")), "a kind on other assets stood");
}

/// M6 W19: every look every playable kind lists is a variant its pack declares the pipelines of, a key for each
/// slot it draws in another material, so the load's prewarm covers every look before one is worn. Reads the
/// desktop cook (`cargo xtask content`), and stops without one.
#[test]
fn every_look_of_every_kind_declares_what_it_draws_through() {
    use sapphire_assets::pack::{PACK_EXTENSION, PACK_VERSION, PackError, PackReader};
    let packs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/content/desktop");
    let Ok(files) = std::fs::read_dir(&packs).map_err(missing_cook) else { return };
    let mut assets = std::collections::HashMap::new();
    for file in files {
        let path = file.expect("a pack directory entry").path();
        if path.extension().and_then(|extension| extension.to_str()) != Some(PACK_EXTENSION) {
            continue;
        }
        let bytes = std::fs::read(&path).expect("a pack that reads");
        let reader = match PackReader::new(&bytes) {
            Ok(reader) => reader,
            // A cook from before this build's pack format: skipped, not failed, as the GPU suite skips one.
            Err(PackError::UnsupportedVersion(found)) => {
                missing_cook(format_args!(
                    "{} is pack format {found}, expected {PACK_VERSION}",
                    path.display()
                ));
                return;
            }
            Err(error) => panic!("{}: {error}", path.display()),
        };
        for entry in reader.toc().entries() {
            if matches!(entry.kind, AssetKind::Playable | AssetKind::Variant) {
                let cooked = reader.read(entry.id).expect("its bytes");
                assets.insert(entry.id, (entry.kind, cooked, reader.toc().pipeline_keys_of(entry).to_vec()));
            }
        }
    }
    let mut looks = 0;
    for (kind, (asset_kind, cooked, _)) in &assets {
        if *asset_kind != AssetKind::Playable {
            continue;
        }
        let playable = sapphire_moves::Playable::from_cooked(cooked).expect("a playable kind");
        for look in &playable.looks {
            let (_, variant, keys) =
                assets.get(look).unwrap_or_else(|| panic!("kind {kind}'s look {look} is packed"));
            let variant = sapphire_assets::variant::Variant::read(variant).expect("a variant");
            assert_eq!(
                keys.len(),
                variant.materials.len(),
                "kind {kind}'s look {look}: a key a slot it re-materials"
            );
            looks += 1;
        }
    }
    assert!(looks > 0, "the heroine lists a look");
}

/// M6 W19: a look is drawing alone. The heroine's kind stands the same stock fight, to its table hash and its
/// first checksum, in her own look and wearing each look her document lists. The fight stands once before her
/// kind is on the renderer, as a zone's does, and after each wear starts over as a fight after a wardrobe switch
/// does, off the frame on the bodies it kept (M6 J2), which read no content: so what this holds is that wearing a
/// look reaches nothing a run starting over reads. Reads the desktop cook (`cargo xtask content`), and stops
/// without one.
#[test]
#[ignore = "needs a GPU"]
fn every_look_of_the_heroine_stands_the_same_fight() {
    let Some(mut content) = stock_content() else { return };
    // Her skeleton is named by the copy of her mesh every stage that stands her keeps.
    content.keep_character_mesh();
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let mut renderer = Renderer::new(&gpu, FORMAT, RenderSettings::default()).expect("renderer");
    let heroine = playable::tests::heroine();
    assert!(!heroine.looks.is_empty(), "her document lists a look besides her own");
    let option = CombatOption::Fight { script: None, party: false };
    let mut fight = Fight::default();
    let first = fight.prepare_stock_combat(&option, &mut content).expect("the stock fight stands");
    let first = (first.simulation().tables_hash(), first.simulation().checksum());
    lookdev::load(&mut content, &heroine, &mut renderer, &gpu).expect("her kind loads");
    // What the mounted packs declare, every look of every kind among it, prewarmed as a load does: wearing a look
    // then builds no pipeline, the packer's `of_variant` keys being the ones the renderer builds.
    renderer.prewarm(&content.pipeline_inventory());
    let worn: Vec<Option<AssetId>> = std::iter::once(None)
        .chain(heroine.looks.iter().copied().map(Some))
        .chain(std::iter::once(None))
        .collect();
    let digests: Vec<(u64, u64)> = worn
        .iter()
        .map(|&look| {
            let before = renderer.stats().pipelines.first_use_builds;
            content.wear(playable::KIND, look, &mut renderer, &gpu).expect("the look is worn");
            assert_eq!(content.worn(playable::KIND), look);
            // A party's members are drawn from her own mesh whatever she wears, and only `follow_look` puts the
            // look on (M6 W19): `own_mesh` giving what she draws now would hand a recolor the look.
            let own = content.mesh_on_renderer(heroine.mesh).expect("her own mesh");
            let drawn = content.playable_mesh_on_renderer(playable::KIND).expect("what she draws");
            assert_eq!(own_mesh(&content, playable::KIND), Some(own), "wearing {look:?}");
            assert_eq!(
                drawn == own,
                look.is_none(),
                "wearing {look:?}, she draws her own mesh only in her own"
            );
            let built = renderer.stats().pipelines.first_use_builds - before;
            eprintln!("wearing {look:?} built {built} pipelines as a first use");
            assert_eq!(built, 0, "wearing {look:?} built pipelines its packs declared");
            let mut next = fight.prepare_run_off_frame(&option, true);
            let mut polls = 0_u32;
            let combat = loop {
                let polled =
                    next.poll(&mut fight, || Err(AppInitError::msg("the kept bodies read no content")));
                if let Some(combat) = polled.expect("the stock fight starts over") {
                    break combat;
                }
                polls += 1;
                assert!(polls < 10_000, "still preparing after ten seconds");
                std::thread::sleep(Duration::from_millis(1));
            };
            (combat.simulation().tables_hash(), combat.simulation().checksum())
        })
        .collect();
    assert!(
        digests.iter().all(|digest| *digest == first),
        "a look moved the fight: {first:?} then {worn:?} {digests:?}"
    );

    // The mixed party keeps its playable documents while every mesh must reach a new renderer.
    let party = playable::party_of_scenario(arena::KINDS_SCENARIO).unwrap().unwrap();
    fight.show.load_party(Some(&party), &mut content, &mut renderer, &gpu).unwrap();
    let other = party.kinds()[1];
    assert_ne!(other, playable::KIND);
    content.watch_uploads(Box::<PartyLooks>::default());
    let _previous = content.renderer_rebuilt();
    assert!(own_mesh(&content, other).is_none());
    let mut rebuilt = Renderer::new(&gpu, FORMAT, RenderSettings::default()).unwrap();
    let (base, _) = content.character(&mut rebuilt, &gpu).unwrap();
    let slots = fight.show.reload_party_meshes(&mut content, base, &mut rebuilt, &gpu).unwrap().unwrap();
    assert_eq!(slots[0], base);
    assert_eq!(Some(slots[1]), own_mesh(&content, other));
    assert_ne!(slots[1], base);
}

#[test]
fn a_stage_without_the_stock_package_refuses_only_the_configured_fight() {
    let mut content = mounted();
    let mut fight = Fight::default();
    let solo = CombatOption::Fight { script: Some("fight-back".to_owned()), party: false };
    let error = fight.prepare_on_stage(&solo, &mut content).err().expect("no stock assets");
    assert!(error.to_string().contains("prepare_stock_combat"));
    assert!(fight.stock_arena.is_none() && fight.combat.is_none());

    let party = CombatOption::Fight { script: None, party: true };
    let replay = CombatOption::Replay {
        path: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/replays/arena-fight-won.sreplay"),
        to_end: false,
    };
    for option in [party, replay] {
        let combat = fight.prepare_on_stage(&option, &mut content).unwrap();
        assert!(combat.simulation().overhead_presentation_pair().is_none());
    }
}

/// M6 J2: once a `Fight`'s first stock fight has loaded the arena's bodies, a run starting over is prepared on the
/// warm-up pool with the bodies it kept, reading no content, and stands the fight a setup on the frame stands, to
/// its tables, its checksum and its cast. Reads the desktop cook (`cargo xtask content`), and stops without one.
#[test]
fn the_stock_arena_starts_over_off_the_frame_on_the_bodies_it_kept() {
    let Some(mut content) = stock_content() else { return };
    let option = CombatOption::Fight { script: None, party: false };
    let mut fight = Fight::default();
    fight.prepare_stock_combat(&option, &mut content).expect("the first stock fight loads the bodies");
    let mut next = fight.prepare_run_off_frame(&option, true);
    let mut polls = 0_u32;
    let combat = loop {
        // Content that can't be read: a run the pool couldn't prepare would fail here, on the frame.
        let polled = next.poll(&mut fight, || Err(AppInitError::msg("the kept bodies read no content")));
        if let Some(combat) = polled.expect("the stock arena stands off the frame") {
            break combat;
        }
        polls += 1;
        assert!(polls < 10_000, "still preparing after ten seconds");
        std::thread::sleep(Duration::from_millis(1));
    };
    let again = fight.prepare_on_stage(&option, &mut content).expect("the stock arena stands on the frame");
    assert!(again.simulation().overhead_presentation_pair().is_some());
    assert_eq!(combat.simulation().tables_hash(), again.simulation().tables_hash());
    assert_eq!(combat.simulation().checksum(), again.simulation().checksum());
    assert_eq!(combat.cast(), again.cast());
}

#[test]
#[ignore = "needs a GPU"]
fn a_failed_stand_does_not_reenter_its_partial_scene() {
    let mut stage = Stage::new();
    let combat = Combat::new(&CombatOption::Fight { script: None, party: true }).unwrap();
    let mut plan = StandPlan::of_combat(&combat).unwrap();
    plan.playable.kind = AssetId::from_bytes([0xee; 16]);
    let mut stand = FightStand::over_frames(combat, plan, TierId::MobileLow);
    let mut fight = Fight::default();
    for expected in ["place", "failed", "failed"] {
        assert_eq!(stand.next_part(), expected);
        let error = fight
            .stand_part(&mut stand, &mut stage.scene, &mut stage.content, &mut stage.renderer, &stage.gpu)
            .expect_err("cannot stand a missing playable kind");
        if expected == "failed" {
            assert!(error.to_string().contains("already failed"));
        }
        assert!(fight.combat.is_none());
    }
}
