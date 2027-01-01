//! A zone's ambient characters (M5 C10): the people standing at its posts and walking its walks
//! (`sapphire_zone::ambient`), as presentation alone.
//!
//! - **Where they come from.** The zone's `.sambient` is its own sub-asset (`zone.sub_asset("ambient")`), which
//!   the zone's pack holds with the cast's meshes and the graph. Once the zone is on stage the crowd loads it in
//!   the background, then the cast's meshes (on the renderer, with a copy kept for their skins), their
//!   skeletons, the graph and its clips, so no frame waits on any of it; a capture or a bench waits for all of
//!   it once, before its first frame ([`Scene::finish_ambient`]). A zone without the section has no crowd, and
//!   nothing here costs it anything but a lookup as it opens. A later version of the section (its zone recooked
//!   as the game runs) or of anything its cast is made of stands its crowd over again, as does a later pack
//!   that mends what didn't load.
//! - **Who's there.** Each person belongs to the cell of the zone's grid their post stands in, or the middle
//!   of their walk lies in. On every frame the cells within the tier's reach of the focus the zone streams
//!   from are in ([`AmbientCap`]), and of their people the tier's count are drawn: by the ring of cells they're
//!   in round the focus's own, then by a rank the crowd's seed gives each person. A place is read to a few
//!   millimetres before its cell is taken ([`CELL_READING`]), so a camera on a cell's edge, whose place is
//!   the edge give or take a last bit that differs by machine, stands the same people everywhere (M6 X4: the
//!   benchmark's tour walks x = 0). The focus's own cell is all that's remembered from one frame to the next:
//!   it's kept until the focus goes [`CELL_MARGIN`] past its edge, so a focus hovering on an edge doesn't
//!   choose again at every crossing; a walk started again, or a held focus that comes, moves or goes, forgets
//!   it. So the same path draws the same people at any frame rate, but for one that goes past the margin
//!   and back between two frames, and who comes and goes does so with their cell.
//! - **Nothing the simulation reads.** A person is an entity with a mesh, a transform, a pose, a figure and
//!   a light rig, as a fighter is to the renderer, and an [`AmbientPerson`]: no actor, collider, nav agent or
//!   draw from the simulation's random numbers. The renderer gives them a crowd's shadows
//!   ([`ShadowRole::Ambient`](sapphire_render::ShadowRole)).
//! - **Posing.** One graph for all, on the world clock, through the tier's animation levels and the frame's
//!   jobs (M5 C1), never among a fight's characters that are never thinned. A walker's place and facing are
//!   functions of the tick: it walks its path at its pace, from a start its place on the walk gives. Its phase
//!   is the distance it has walked over the walk clip's stride: its first pose starts, cut, as far back as the
//!   distance since its stride last began, and the walk plays at a rate its speed sets, so a phase is a
//!   distance along the path (what C11 can bucket by). A post's person stands and breathes on a clock its rank
//!   shifts, and plays its gestures, the graph's moves, on a schedule that's a function of the tick. No one
//!   holds spring bones (`GraphDriver::new` without them), at any distance (M5 C11), and
//!   each draws and skins at the level its error gives ([`CharacterLevels`](super::CharacterLevels), M5 D5).
//!   Each has its mesh's body, so they may take hold of others and be held ([`Scene::hold`]).
//! - **Making way.** A walker steps aside, to its right, from the character and from the other people ahead of
//!   it within a couple of metres, by how close they are, without slowing, so its phase stays its distance. It
//!   doesn't see walls, fighters or anyone the scene doesn't draw, and nobody turns to look: the graph has no
//!   look-at, and the cast no IK.
//! - **Greeting.** A post may name a hold that whoever stands there greets with (M7 I6). The scene only says who
//!   does ([`Scene::greeter_near`]). Whom they greet, and when, is the game's to say, which asks for the hold.

use std::sync::Arc;
use std::time::Duration;

use sapphire_anim::{
    AnimStats, CharacterPose, Clip, ClipSource, CombatInput, GraphBinding, GraphInput, GraphPlayer,
    GraphProgram, LocomotionInput, Skeleton, evaluate_all, reuse_list,
};
use sapphire_assets::graph::v2::program::{BlendAxes, PoseOp};
use sapphire_assets::mesh::Mesh;
use sapphire_assets::{AssetId, AssetServer, Handle, LoadPriority, LoadState, UntypedHandle};
use sapphire_body::Body;
use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_ground::Ground;
use sapphire_math::{Affine3A, Mat4, Vec3};
use sapphire_render::quality::TierId;
use sapphire_render::{MeshHandle, Renderer};
use sapphire_rhi::GpuContext;
use sapphire_time::{Stopwatch, TICK_HZ};
use sapphire_world::light_rig::{CharacterLightRig, LightRigId};
use sapphire_zone::{AMBIENT_PART, Ambient, ArchivedAmbient, ArchivedCookedPost};

use super::book::HoldBook;
use super::{Figure, LOG_TARGET, Scene};
use crate::anim_graph::ClipTable;
use crate::anim_levels::{AnimLevels, AnimPace, LevelClock, LevelView, anim_levels};
use crate::bodies::{Drawn, Finished, GraphDriver, GraphEvaluation, List, Listed, Posing, RenderPose};
use crate::content::{Content, MeshCopyRead, SourceRevision};
use crate::extract::{RenderMesh, RenderTransform};
use crate::lookdev::FigureJoints;
use crate::ragdolls::MeshBody;

/// How many people a frame poses before it hands them to jobs, as a fight's frame does (M5 C1).
const JOBS_FROM: usize = 12;

/// How far a walker on an open walk keeps to the right of its line, in metres: there along one side and
/// back along the other, turning round at each end.
const KEEP_RIGHT: f32 = 0.45;

/// How far either way of a walker's place its facing looks along its path, in metres: what rounds a corner.
const TURN_REACH: f32 = 0.6;

/// The most a walker steps aside, and from how near and how far ahead it starts to, in metres.
const STEP_ASIDE: f32 = 0.8;
const ASIDE_NEAR: f32 = 1.0;
const ASIDE_FAR: f32 = 2.5;

/// How finely the crowd reads a place before taking its cell: to 1/256 m. A place within half that of a cell's
/// edge is on the edge, in the cell past it as `floor` would have it, whatever the sign of the last bits its
/// arithmetic left (M6 X4: the tour's eye on x = 0 read -1.6e-6 on an M5 and +0 on x86-64, and the two stood
/// different people). Any reading has edges of its own; these sit half a step off the cells', where no
/// camera keeps.
const CELL_READING: f32 = 256.0;

/// How far past an edge of its own cell the focus goes before the crowd takes the cell it's in as its own, as
/// a share of a cell's side: 2 m on a zone's 32 m grid.
const CELL_MARGIN: f32 = 1.0 / 16.0;

/// How many people a tier draws, and how far out from the focus their cells may lie (see the [module
/// docs](self)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AmbientCap {
    /// The most people drawn.
    pub count: u16,
    /// How near the focus, in metres, a cell must come to be in.
    pub reach: f32,
}

impl AmbientCap {
    pub const DESKTOP_HIGH: Self = Self { count: 60, reach: 72.0 };
    pub const DESKTOP_LOW: Self = Self { count: 60, reach: 60.0 };
    pub const MOBILE_HIGH: Self = Self { count: 30, reach: 48.0 };
    pub const MOBILE_LOW: Self = Self { count: 30, reach: 40.0 };
}

/// How many ambient characters a tier draws, and how far out (M5 C10).
#[must_use]
pub fn ambient_cap(tier: TierId) -> AmbientCap {
    match tier {
        TierId::DesktopHigh => AmbientCap::DESKTOP_HIGH,
        TierId::DesktopLow => AmbientCap::DESKTOP_LOW,
        TierId::MobileHigh => AmbientCap::MOBILE_HIGH,
        TierId::MobileLow => AmbientCap::MOBILE_LOW,
    }
}

/// What a frame's crowd came to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AmbientStats {
    /// People the zone on stage holds, drawn or not, once its crowd has loaded.
    pub people: u32,
    /// People standing in the scene: within reach and the tier's count.
    pub spawned: u32,
    /// Of those, the ones a view or its shadow shows, by the animation levels' test.
    pub in_view: u32,
    /// Of those in view, the ones in the animation levels' middle band and in their far band and past
    /// (M5 C11): the rest are in the nearest.
    pub middle_band: u32,
    pub far_band: u32,
    /// Standing people holding spring bones' state: none ever do, as the [module docs](self) say (M5
    /// C11), and the bench's count row says so.
    pub springs: u32,
    /// What deciding who's there took, with the spawning and despawning: a cell's activation.
    pub activation: Duration,
}

/// One of a zone's ambient characters, by its place among the zone's people: posts first, then each walk's
/// walkers. What the renderer's crowd shadows and a frame's posing find them by.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct AmbientPerson {
    pub index: u32,
    /// Whether it has been posed since it appeared.
    posed: bool,
}

/// Someone of the zone's people who greets whoever comes up to them ([`Scene::greeter_near`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Greeter {
    pub who: Entity,
    /// The hold they greet with ([`Scene::hold`]), themselves first.
    pub hold: Name,
    /// How far apart two stand for it, the least and the most, in metres between their feet.
    pub apart: (f32, f32),
    /// Where the scene draws their feet.
    pub at: Vec3,
    /// Which way they face on the ground.
    pub faces: Vec3,
}

/// What a frame poses a person with.
type People = QueryState<(
    Entity,
    &'static mut AmbientPerson,
    &'static mut GraphDriver,
    &'static mut RenderPose,
    &'static mut Figure,
    &'static mut CharacterLightRig,
    &'static mut RenderTransform,
)>;

/// One person.
#[derive(Clone, Copy, Debug)]
struct Person {
    member: u16,
    /// The seed's pick for them: lower draws first.
    rank: u64,
    /// The cell they belong to.
    cell: [i32; 2],
    /// Ticks their clock runs ahead of the world's: what keeps a crowd from breathing together.
    clock: f64,
    what: What,
}

#[derive(Clone, Copy, Debug)]
enum What {
    Post {
        at: Vec3,
        yaw: f32,
        post: u16,
    },
    /// On walk `walk`, `start` metres along its path at tick 0.
    Walk {
        walk: u16,
        start: f64,
    },
}

/// A walk's path: a closed loop, an open walk's there and back.
#[derive(Clone, Debug)]
struct Path {
    points: Vec<Vec3>,
    /// From the first point to each, along the path.
    along: Vec<f32>,
    pace: f32,
}

impl Path {
    fn new(points: &[Vec3], closed: bool, pace: f32) -> Self {
        let mut round: Vec<Vec3> = if closed {
            points.to_vec()
        } else {
            let back: Vec<Vec3> = points.iter().rev().copied().collect();
            keep_right(points).into_iter().chain(keep_right(&back)).collect()
        };
        round.push(round[0]);
        let mut along = Vec::with_capacity(round.len());
        let mut walked = 0.0;
        for (at, point) in round.iter().enumerate() {
            if at > 0 {
                walked += point.distance(round[at - 1]);
            }
            along.push(walked);
        }
        Self { points: round, along, pace }
    }

    fn length(&self) -> f32 {
        self.along.last().copied().unwrap_or(0.0)
    }

    /// Where `s` metres along the path is, round and round.
    fn at(&self, s: f64) -> Vec3 {
        let length = f64::from(self.length());
        let s = if length > 0.0 { s.rem_euclid(length) as f32 } else { 0.0 };
        let leg = self.along.partition_point(|&along| along <= s).clamp(1, self.points.len() - 1);
        let (from, to) = (self.along[leg - 1], self.along[leg]);
        let t = if to > from { (s - from) / (to - from) } else { 0.0 };
        self.points[leg - 1].lerp(self.points[leg], t)
    }

    /// Which way a walker `s` metres along faces, on the ground: its path's way, rounded over corners.
    fn facing(&self, s: f64) -> Vec3 {
        let reach = f64::from(TURN_REACH);
        let way = self.at(s + reach) - self.at(s - reach);
        Vec3::new(way.x, 0.0, way.z).try_normalize().unwrap_or(Vec3::Z)
    }
}

/// `points` moved [`KEEP_RIGHT`] to the right of the way they go.
fn keep_right(points: &[Vec3]) -> Vec<Vec3> {
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z).normalize_or_zero();
    (0..points.len())
        .map(|at| {
            let into = if at > 0 { flat(points[at] - points[at - 1]) } else { Vec3::ZERO };
            let out = if at + 1 < points.len() { flat(points[at + 1] - points[at]) } else { Vec3::ZERO };
            let way = (into + out).normalize_or_zero();
            points[at] + right_of(way) * KEEP_RIGHT
        })
        .collect()
}

/// The ground's direction to the right of facing `forward`: +X is a character's left as it faces +Z.
fn right_of(forward: Vec3) -> Vec3 {
    Vec3::new(-forward.z, 0.0, forward.x)
}

/// One kind of person, ready to stand.
struct Member {
    mesh: AssetId,
    on_renderer: MeshHandle,
    binding: Arc<GraphBinding>,
    pose: CharacterPose,
    joints: FigureJoints,
    render: RenderPose,
    figure: Figure,
    body: Option<Arc<Body>>,
}

/// A post's gestures, as the graph knows them.
#[derive(Clone, Debug)]
struct Gestures {
    moves: Vec<(Name, f64)>,
    /// Least and most apart, in ticks.
    every: [f64; 2],
}

/// A zone's crowd, loaded.
struct Cast {
    ambient: Handle<Ambient>,
    /// Everything it's made of, and what that was then ([`state_of`]).
    made_of: Vec<UntypedHandle>,
    state: u64,
    graph: Handle<GraphProgram>,
    revision: SourceRevision,
    clips: Vec<(AssetId, Handle<Clip>)>,
    members: Vec<Member>,
    paths: Vec<Path>,
    gestures: Vec<Gestures>,
    /// The hold each post greets with, if any, and its name as text.
    greets: Vec<Option<(Name, String)>>,
    /// How far the walk clip's stride carries a walker, in metres: 0 for a graph with none.
    stride: f32,
}

/// What a zone's crowd is loading, in the order it can: the section, then its meshes and graph, then their
/// skeletons and clips.
struct Loading {
    ambient: Handle<Ambient>,
    /// The version of the section its cast was read from, once that's asked for.
    version: u32,
    meshes: Vec<(AssetId, Handle<Mesh>)>,
    late_copy: Option<MeshCopyRead>,
    skeletons: Vec<Option<Handle<Skeleton>>>,
    bodies: Vec<MeshBody>,
    graph: Option<Handle<GraphProgram>>,
    clips: Option<Vec<(AssetId, Handle<Clip>)>>,
}

enum Load {
    None,
    Loading(Box<Loading>),
    /// What didn't load, held so the server tries it again from a later pack, and what it was then
    /// ([`Loading::state`]).
    Failed(Box<Loading>, u64),
    Ready(Box<Cast>),
}

/// How a step asks for an asset: in the background, or at once for a capture.
type Wait<'a> = Option<(&'a mut Renderer, &'a GpuContext)>;

/// Asks for `id`: in the background, or until it's resident and on the renderer.
fn ask<T: sapphire_assets::Asset>(
    content: &mut Content,
    id: AssetId,
    wait: &mut Wait<'_>,
) -> Result<Handle<T>, String> {
    match wait {
        Some((renderer, gpu)) => content.hold(id, renderer, gpu).map_err(|error| error.to_string()),
        None => {
            let (server, _) = content.streaming_parts();
            server.load_with(id, LoadPriority::Prefetch).map_err(|error| error.to_string())
        }
    }
}

/// Whether `handle` has loaded, or why it can't.
fn ready<T: sapphire_assets::Asset>(content: &mut Content, handle: &Handle<T>) -> Result<bool, String> {
    let (server, _) = content.streaming_parts();
    match server.state(handle) {
        LoadState::Ready => Ok(true),
        LoadState::Loading => Ok(false),
        LoadState::Failed(error) => Err(error.to_string()),
    }
}

/// A number that changes when one of `assets` fails, loads after all or is replaced.
fn state_of<'a>(server: &AssetServer, assets: impl Iterator<Item = &'a UntypedHandle>) -> u64 {
    assets
        .map(|asset| {
            let failed = matches!(server.untyped_state(asset), LoadState::Failed(_));
            2 * u64::from(server.untyped_generation(asset)) + u64::from(!failed)
        })
        .sum()
}

impl Loading {
    fn start(content: &mut Content, id: AssetId, wait: &mut Wait<'_>) -> Result<Self, String> {
        Ok(Self::of(ask(content, id, wait)?))
    }

    /// The crowd of `ambient` from the start.
    fn of(ambient: Handle<Ambient>) -> Self {
        Self {
            ambient,
            version: 0,
            meshes: Vec::new(),
            late_copy: None,
            skeletons: Vec::new(),
            bodies: Vec::new(),
            graph: None,
            clips: None,
        }
    }

    /// Every asset it holds.
    fn assets(&self) -> impl Iterator<Item = &UntypedHandle> {
        std::iter::once(self.ambient.untyped())
            .chain(self.meshes.iter().map(|(_, mesh)| mesh.untyped()))
            .chain(self.skeletons.iter().flatten().map(Handle::untyped))
            .chain(self.bodies.iter().filter_map(MeshBody::handle).map(Handle::untyped))
            .chain(self.graph.iter().map(Handle::untyped))
            .chain(self.clips.iter().flatten().map(|(_, clip)| clip.untyped()))
    }

    /// What the assets it holds are now ([`state_of`]).
    fn state(&self, server: &AssetServer) -> u64 {
        state_of(server, self.assets())
    }

    /// Takes the next steps that can be taken, and the cast once everything's in.
    fn advance(&mut self, content: &mut Content, wait: &mut Wait<'_>) -> Result<Option<Cast>, String> {
        if !ready(content, &self.ambient)? {
            return Ok(None);
        }
        if self.graph.is_none() {
            self.version = content.version_of(&self.ambient);
            let section = content.read(&self.ambient).ok_or("the section isn't resident")?;
            let graph = section.graph;
            let meshes: Vec<AssetId> = section.cast.iter().map(|member| member.mesh).collect();
            for &mesh in &meshes {
                content.register_mesh_copy(mesh);
            }
            for mesh in meshes {
                let handle =
                    ask(content, mesh, wait).map_err(|error| format!("cast mesh {mesh}: {error}"))?;
                let body = MeshBody::asked(mesh, content, |content, id| ask(content, id, wait))
                    .map_err(|error| format!("the body of cast mesh {mesh}: {error}"))?;
                self.meshes.push((mesh, handle));
                self.skeletons.push(None);
                self.bodies.push(body);
            }
            self.graph = Some(ask(content, graph, wait).map_err(|error| format!("graph {graph}: {error}"))?);
        }
        let graph = self.graph.as_ref().expect("asked for above");
        if self.clips.is_none() && ready(content, graph)? {
            let ids: Vec<AssetId> =
                content.read(graph).ok_or("the graph isn't resident")?.clip_ids().collect();
            let mut clips = Vec::with_capacity(ids.len());
            for id in ids {
                clips.push((id, ask(content, id, wait).map_err(|error| format!("clip {id}: {error}"))?));
            }
            self.clips = Some(clips);
        }
        let mut all = true;
        for ((id, mesh), skeleton) in self.meshes.iter().zip(&mut self.skeletons) {
            let landed = ready(content, mesh)? && content.mesh_on_renderer(*id).is_some();
            if !landed {
                all = false;
                continue;
            }
            if skeleton.is_none() {
                if !content
                    .finish_mesh_copy(*id, &mut self.late_copy, wait.is_some())
                    .map_err(|error| format!("cast mesh {id}: {error}"))?
                {
                    return Ok(None);
                }
                let skin = content
                    .mesh_copy(*id)
                    .ok_or_else(|| format!("cast mesh {id} has no CPU copy"))?
                    .skin
                    .as_ref()
                    .ok_or_else(|| format!("cast mesh {id} isn't skinned"))?;
                let named = skin.skeleton.ok_or_else(|| format!("cast mesh {id} names no skeleton"))?;
                *skeleton = Some(ask(content, named, wait)?);
            }
            all &= ready(content, skeleton.as_ref().expect("asked for above"))?;
        }
        for body in self.bodies.iter().filter_map(MeshBody::handle) {
            all &= ready(content, body)?;
        }
        let Some(clips) = &self.clips else { return Ok(None) };
        for (_, clip) in clips {
            all &= ready(content, clip)?;
        }
        if !all {
            return Ok(None);
        }
        let state = self.state(content.streaming_parts().0);
        Cast::new(self, state, content).map(Some)
    }
}

impl Cast {
    fn new(loading: &Loading, state: u64, content: &Content) -> Result<Self, String> {
        let section = content.read(&loading.ambient).ok_or("the section isn't resident")?;
        let graph_handle = loading.graph.clone().expect("loaded");
        let graph = content.read(&graph_handle).ok_or("the graph isn't resident")?;
        let graph = graph.to_program().map_err(|error| error.to_string())?;
        let clips = loading.clips.clone().expect("loaded");
        let mut revision = SourceRevision::new();
        let table = content.cast_clips(&mut revision, &graph_handle, &clips);
        let mut members = Vec::with_capacity(section.cast.len());
        for (at, cooked) in section.cast.iter().enumerate() {
            let name = cooked.name.as_str();
            let failed = |problem: &dyn std::fmt::Display| format!("cast member {name:?}: {problem}");
            let (id, _) = &loading.meshes[at];
            let mesh = content.mesh_copy(*id).ok_or_else(|| failed(&"its mesh isn't kept"))?;
            let skin = mesh.skin.as_ref().ok_or_else(|| failed(&"its mesh isn't skinned"))?;
            let handle = loading.skeletons[at].as_ref();
            let (handle, skeleton) = handle
                .and_then(|handle| Some((handle, content.read(handle)?)))
                .ok_or_else(|| failed(&"its skeleton isn't resident"))?;
            if skin.joint_count as usize != skeleton.len() {
                return Err(failed(&format!(
                    "its mesh is for {} joints, its skeleton has {}",
                    skin.joint_count,
                    skeleton.len()
                )));
            }
            let find = |joint: &str| {
                skeleton.find(joint).ok_or_else(|| failed(&format!("its skeleton has no {joint:?}")))
            };
            let head = find(cooked.head.as_str())?;
            let feet = [find(cooked.feet[0].as_str())?, find(cooked.feet[1].as_str())?];
            let binding = GraphBinding::from_program(&graph, skeleton, None, 0, &table)
                .map_err(|error| failed(&error))?;
            let body = loading.bodies[at].body(handle, content).map_err(|error| failed(&error))?;
            let pose = CharacterPose::new(skeleton, &skin.binds, &[], Vec::new());
            let joints = FigureJoints::of_joints(&pose, head, 0.0, feet);
            let mut palette = vec![Affine3A::IDENTITY; pose.palette_len()];
            pose.write_palette(&mut palette);
            let figure = joints.moving(&pose);
            let on_renderer =
                content.mesh_on_renderer(*id).ok_or_else(|| failed(&"its mesh isn't on the renderer"))?;
            members.push(Member {
                mesh: *id,
                on_renderer,
                binding: Arc::new(binding),
                pose,
                joints,
                render: RenderPose::new(palette, Vec::new()),
                figure,
                body,
            });
        }
        let paths = section
            .walks
            .iter()
            .map(|walk| {
                let points: Vec<Vec3> = walk
                    .points
                    .iter()
                    .map(|point| Vec3::from(point.map(|value| value.to_native())))
                    .collect();
                Path::new(&points, walk.closed, walk.pace.to_native())
            })
            .collect();
        let seconds = |clip: u16| -> Option<f64> {
            let clip = table.clip(graph.clips.get(usize::from(clip))?.id)?;
            let rate = f64::from(clip.rate.to_native());
            (rate > 0.0).then(|| f64::from(clip.ticks.to_native()) / rate)
        };
        let gestures = section
            .posts
            .iter()
            .map(|post| {
                let moves = post
                    .gestures
                    .iter()
                    .filter_map(|gesture| {
                        let length = graph.move_row(gesture.as_str()).and_then(|entry| seconds(entry.clip));
                        if length.is_none() {
                            tracing::warn!(target: LOG_TARGET, post = %post.name, %gesture, "the ambient graph plays no such gesture");
                        }
                        length.map(|length| (Name::new(gesture.as_str()), length * f64::from(TICK_HZ)))
                    })
                    .collect();
                let every = post.every.map(|seconds| f64::from(seconds.to_native()) * f64::from(TICK_HZ));
                Gestures { moves, every }
            })
            .collect();
        // The walk's stride: the synced sample of the base machine's first state's 2D blend that goes forward
        // fastest, carried over its clip at the speed it was authored at.
        let base = graph.layer_ops().iter().find_map(|op| match *op {
            PoseOp::Machine { machine, .. } => graph.machines.get(usize::from(machine)),
            _ => None,
        });
        let stride = base
            .and_then(|machine| {
                graph.state_ops(machine.start).iter().find_map(|op| match *op {
                    PoseOp::Blend { blend, .. } => graph.blends.get(usize::from(blend)),
                    _ => None,
                })
            })
            .filter(|blend| matches!(blend.axes, BlendAxes::Two(..)))
            .and_then(|blend| {
                graph
                    .samples
                    .get(blend.samples.range())?
                    .iter()
                    .filter(|sample| sample.sync && sample.at[1] > 0.0)
                    .max_by(|a, b| a.at[1].total_cmp(&b.at[1]))
                    .and_then(|sample| Some(sample.at[1] * seconds(sample.clip)? as f32))
            })
            .unwrap_or(0.0);
        Ok(Self {
            ambient: loading.ambient.clone(),
            made_of: loading.assets().cloned().collect(),
            state,
            graph: graph_handle,
            revision,
            clips,
            members,
            paths,
            gestures,
            greets: greetings(section),
            stride,
        })
    }
}

/// The hold each of the section's posts greets with, by its place among them.
fn greetings(section: &ArchivedAmbient) -> Vec<Option<(Name, String)>> {
    let greeting =
        |post: &ArchivedCookedPost| post.greets.as_deref().map(|hold| (Name::new(hold), hold.to_owned()));
    section.posts.iter().map(greeting).collect()
}

/// Says which of them nobody can greet with.
fn warn_of(greets: &[Option<(Name, String)>], book: &HoldBook) {
    for (_, greets) in greets.iter().flatten().filter(|(hold, _)| book.apart(*hold).is_none()) {
        tracing::warn!(target: LOG_TARGET, greets, "no hold of this name has an `apart`, so nobody is greeted");
    }
}

/// splitmix64: a person's picks, from the crowd's seed and what's picked.
fn pick(seed: u32, person: u64, what: u64) -> u64 {
    let mut z = ((u64::from(seed) << 32) ^ person.wrapping_mul(0x9e37_79b9) ^ what.wrapping_mul(0xbf58_476d))
        .wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A pick as a fraction from 0 up to 1.
fn fraction(pick: u64) -> f64 {
    (pick >> 11) as f64 / (1u64 << 53) as f64
}

/// A place along one of the grid's axes, read to [`CELL_READING`].
fn read(at: f32) -> f32 {
    (at * CELL_READING).round() / CELL_READING
}

/// The cell of a grid of `cell_size` cells a place along one of its axes lies in, once [`read`].
fn cell_of(at: f32, cell_size: f32) -> i32 {
    (read(at) / cell_size).floor() as i32
}

/// The focus's own cell along one of the grid's axes, at `at` once read: `held`, the last frame's, while the
/// focus is within [`CELL_MARGIN`] of it, else the cell it's in.
fn own_cell(held: Option<i32>, at: f32, cell_size: f32) -> i32 {
    let margin = cell_size * CELL_MARGIN;
    match held {
        Some(cell)
            if (cell as f32 * cell_size - margin..=(cell + 1) as f32 * cell_size + margin).contains(&at) =>
        {
            cell
        }
        _ => cell_of(at, cell_size),
    }
}

/// Who stands for a focus, `focus` once read, whose own cell is `own`: into `chosen`, by index and in order,
/// the tier's count of `people` whose cells come within the cap's reach of the focus, by the ring of cells
/// they're in round `own`, then by rank. `candidates` is room to work in.
fn choose(
    people: &[Person],
    cell_size: f32,
    cap: AmbientCap,
    focus: Vec3,
    own: [i32; 2],
    candidates: &mut Vec<(i32, u64, u32)>,
    chosen: &mut Vec<u32>,
) {
    candidates.clear();
    for (index, person) in people.iter().enumerate() {
        let near = |cell: i32, at: f32| {
            let least = cell as f32 * cell_size;
            (least - at).max(at - (least + cell_size)).max(0.0)
        };
        let (dx, dz) = (near(person.cell[0], focus.x), near(person.cell[1], focus.z));
        if dx * dx + dz * dz > cap.reach * cap.reach {
            continue;
        }
        let ring = (person.cell[0] - own[0]).abs().max((person.cell[1] - own[1]).abs());
        candidates.push((ring, person.rank, index as u32));
    }
    let count = usize::from(cap.count);
    if candidates.len() > count {
        candidates.select_nth_unstable(count);
        candidates.truncate(count);
    }
    chosen.clear();
    chosen.extend(candidates.iter().map(|&(_, _, index)| index));
    chosen.sort_unstable();
}

/// The zone's people, from its section, on its grid's `cell_size`.
fn people_of(section: &ArchivedAmbient, cast: &Cast, cell_size: f32) -> Vec<Person> {
    let seed = section.seed.to_native();
    let members = cast.members.len().max(1) as u64;
    let cell = |at: Vec3| [cell_of(at.x, cell_size), cell_of(at.z, cell_size)];
    let member = |who: u16, index: u64| {
        if who == sapphire_zone::ambient::ANYONE { (pick(seed, index, 1) % members) as u16 } else { who }
    };
    let mut people = Vec::new();
    for (at, post) in section.posts.iter().enumerate() {
        let index = people.len() as u64;
        let position = Vec3::from(post.position.map(|value| value.to_native()));
        people.push(Person {
            member: member(post.cast.to_native(), index),
            rank: pick(seed, index, 0),
            cell: cell(position),
            clock: (pick(seed, index, 2) % 600) as f64,
            what: What::Post { at: position, yaw: post.yaw.to_native(), post: at as u16 },
        });
    }
    for (at, walk) in section.walks.iter().enumerate() {
        let path = &cast.paths[at];
        let middle = walk
            .points
            .iter()
            .fold(Vec3::ZERO, |sum, point| sum + Vec3::from(point.map(|value| value.to_native())))
            / walk.points.len().max(1) as f32;
        let count = walk.count.to_native();
        for walker in 0..count {
            let index = people.len() as u64;
            let spacing = f64::from(path.length()) / f64::from(count);
            let start = spacing * (f64::from(walker) + 0.3 * fraction(pick(seed, index, 3)));
            people.push(Person {
                member: member(walk.cast.to_native(), index),
                rank: pick(seed, index, 0),
                cell: cell(middle),
                clock: (pick(seed, index, 2) % 600) as f64,
                what: What::Walk { walk: at as u16, start },
            });
        }
    }
    people
}

/// Where a person stands at tick `ticks`, in the zone's space before any stepping aside, which way they
/// face, how fast they go, and how far they've walked.
#[derive(Clone, Copy, Debug)]
struct Place {
    at: Vec3,
    forward: Vec3,
    speed: f32,
    walked: f64,
}

fn place_of(person: &Person, cast: &Cast, ticks: f64) -> Place {
    match person.what {
        What::Post { at, yaw, .. } => {
            Place { at, forward: Vec3::new(yaw.sin(), 0.0, yaw.cos()), speed: 0.0, walked: 0.0 }
        }
        What::Walk { walk, start } => {
            let path = &cast.paths[usize::from(walk)];
            let walked = start + f64::from(path.pace) * ticks / f64::from(TICK_HZ);
            Place { at: path.at(walked), forward: path.facing(walked), speed: path.pace, walked }
        }
    }
}

/// Jitter each slot's start by half the interval range. Adjacent starts are
/// then at least the minimum and at most the maximum apart, even on a seek.
fn gesture_at(gestures: &Gestures, seed: u32, index: u64, ticks: f64) -> Option<CombatInput> {
    if gestures.moves.is_empty() {
        return None;
    }
    let [least, most] = gestures.every;
    let period = (least + most) * 0.5;
    let jitter = (most - least) * 0.5;
    let slot = (ticks / period).floor();
    let sample = |slot: f64| {
        let picked = pick(seed, index, 4 ^ ((slot as i64 as u64) << 8));
        let start = slot * period + fraction(picked) * jitter;
        let (name, length) = gestures.moves[(picked % gestures.moves.len() as u64) as usize];
        (CombatInput { name, serial: slot as i64 as u32, position: ticks - start }, length)
    };
    let (current, duration) = sample(slot);
    // Before this slot's start the preceding gesture can still be playing.
    let (playing, length) =
        if current.position < 0.0 && slot > 0.0 { sample(slot - 1.0) } else { (current, duration) };
    (0.0..length).contains(&playing.position).then_some(playing)
}

/// A zone's crowd on stage: see the [module docs](self).
pub(super) struct Crowd {
    on: bool,
    cap: AmbientCap,
    /// The tier's animation levels, which the crowd is posed through whether or not anyone else is.
    levels: AnimLevels,
    /// The zone it's for, while one's on stage and the crowd is on.
    zone: Option<AssetId>,
    load: Load,
    /// [`AssetServer::pack_changes`] at the last follow.
    packs: u64,
    seed: u32,
    /// The zone's grid's cells' size, which people belong to cells of.
    cell_size: f32,
    people: Vec<Person>,
    /// Those standing, by index, with their entities, and the list the next frame's are made in.
    shown: Vec<(u32, Entity)>,
    kept: Vec<(u32, Entity)>,
    /// The focus's own cell, which the next frame keeps within [`CELL_MARGIN`] of it, and the zone's held
    /// focus it was taken under.
    own: Option<[i32; 2]>,
    own_held: Option<[f32; 3]>,
    /// This frame's choice, by index: kept from frame to frame.
    chosen: Vec<u32>,
    candidates: Vec<(i32, u64, u32)>,
    /// This frame's time on the world's clock, and where it has each of them.
    ticks: f64,
    places: Vec<Place>,
    /// How far each walker steps aside this frame.
    asides: Vec<f32>,
    query: Option<People>,
    gathered: Vec<Gathered<'static>>,
    jobs: Vec<AmbientJob<'static>>,
    stats: AmbientStats,
    anim: AnimStats,
}

impl Default for Crowd {
    fn default() -> Self {
        Self {
            on: true,
            cap: AmbientCap::DESKTOP_HIGH,
            levels: AnimLevels::DESKTOP_HIGH,
            zone: None,
            load: Load::None,
            packs: 0,
            seed: 0,
            cell_size: 32.0,
            people: Vec::new(),
            shown: Vec::new(),
            kept: Vec::new(),
            own: None,
            own_held: None,
            chosen: Vec::new(),
            candidates: Vec::new(),
            ticks: 0.0,
            places: Vec::new(),
            asides: Vec::new(),
            query: None,
            gathered: Vec::new(),
            jobs: Vec::new(),
            stats: AmbientStats::default(),
            anim: AnimStats::default(),
        }
    }
}

impl Crowd {
    /// What animation did for the crowd in the last frame.
    pub(super) fn anim_stats(&self) -> AnimStats {
        self.anim
    }

    /// Forgets the focus's own cell, so the next frame takes the one its focus is in: for a walk that starts
    /// again, whose first frame then stands whom it stood the first time, wherever the last walk ended.
    pub(super) fn forget_own_cell(&mut self) {
        (self.own, self.own_held) = (None, None);
    }

    /// The focus's own cell this frame, by axis: the last frame's while `focus` is within [`CELL_MARGIN`]
    /// past its edges ([`own_cell`]), unless the zone's held focus `held` came, went or moved since, which
    /// chooses afresh as a walk started again does.
    fn own_cell_at(&mut self, held: Option<[f32; 3]>, focus: Vec3) -> [i32; 2] {
        if self.own_held != held {
            self.forget_own_cell();
            self.own_held = held;
        }
        let own = [
            own_cell(self.own.map(|own| own[0]), focus.x, self.cell_size),
            own_cell(self.own.map(|own| own[1]), focus.z, self.cell_size),
        ];
        self.own = Some(own);
        own
    }

    /// The most people it stands at once.
    pub(super) fn most(&self) -> usize {
        usize::from(self.cap.count)
    }

    /// Takes everyone away and lets go of what they're made of.
    fn clear(&mut self, world: &mut World) {
        for (_, entity) in self.shown.drain(..) {
            world.despawn(entity);
        }
        self.load = Load::None;
        self.people.clear();
        self.forget_own_cell();
        self.stats = AmbientStats::default();
        self.anim = AnimStats::default();
    }

    /// Stands whoever this frame's choice has that isn't standing, and takes away whoever's standing that
    /// it hasn't. Both lists are by index.
    fn follow_choice(&mut self, world: &mut World, to_world: Mat4) {
        let Load::Ready(cast) = &self.load else { return };
        let mut kept = std::mem::take(&mut self.kept);
        kept.clear();
        let mut next = 0;
        for &(index, entity) in &self.shown {
            while next < self.chosen.len() && self.chosen[next] < index {
                kept.push(spawn(world, cast, &self.people, self.chosen[next], to_world));
                next += 1;
            }
            if next < self.chosen.len() && self.chosen[next] == index {
                kept.push((index, entity));
                next += 1;
            } else {
                world.despawn(entity);
            }
        }
        for &index in &self.chosen[next..] {
            kept.push(spawn(world, cast, &self.people, index, to_world));
        }
        self.kept = std::mem::replace(&mut self.shown, kept);
    }
}

/// Stands person `index` where tick 0 has them; its first pose places it.
fn spawn(world: &mut World, cast: &Cast, people: &[Person], index: u32, to_world: Mat4) -> (u32, Entity) {
    let person = &people[index as usize];
    let member = &cast.members[usize::from(person.member)];
    let seed = (person.rank >> 32) as u32;
    let player = GraphPlayer::new(member.binding.clone(), member.pose.clone(), seed);
    let place = place_of(person, cast, 0.0);
    let transform = to_world * Mat4::from_translation(place.at);
    let entity = world
        .spawn((
            RenderMesh(member.on_renderer),
            RenderTransform(transform),
            member.render.clone(),
            member.figure,
            CharacterLightRig { rig: LightRigId::DEFAULT, head: member.figure.head },
            GraphDriver::new(player, member.joints).with_mesh_body(member.body.clone()),
            AmbientPerson { index, posed: false },
        ))
        .id();
    (index, entity)
}

/// One person's components for a frame.
struct Gathered<'w> {
    index: u32,
    entity: Entity,
    person: Mut<'w, AmbientPerson>,
    driver: Mut<'w, GraphDriver>,
    drawn: Drawn<'w>,
}

/// One person's frame: its graph's, after a first pose that starts it where its phase is its distance.
struct AmbientJob<'w> {
    entity: Entity,
    evaluation: GraphEvaluation<'w>,
    first: Option<GraphInput>,
    clips: &'w ClipTable<'w>,
}

impl AmbientJob<'_> {
    fn run(&mut self, ground: &Ground) {
        if let Some(first) = &self.first {
            self.evaluation.start_from(first, self.clips, ground);
        }
        self.evaluation.run(self.clips, ground);
    }
}

impl Scene {
    /// Draws a zone's ambient characters, or none, from the next frame on (M5 C10, `--ambient`): on unless
    /// told otherwise. Nothing the simulation reads moves either way.
    pub fn set_ambient_on(&mut self, on: bool) {
        self.ambient.on = on;
    }

    /// Draws as many ambient characters as `cap` says, from as far out, from the next frame on.
    pub fn set_ambient_cap(&mut self, cap: AmbientCap) {
        self.ambient.cap = cap;
    }

    /// Draws and poses ambient characters as `tier` does, from the next frame on: its cap and its animation
    /// levels, which hold for the crowd whether or not the rest of the scene's motion follows the tier
    /// ([`Scene::set_motion_tier`]), so a zone's walk thins its people as the tier says.
    pub(crate) fn set_ambient_tier(&mut self, tier: TierId) {
        self.ambient.cap = ambient_cap(tier);
        self.ambient.levels = anim_levels(tier);
    }

    /// What the zone's crowd came to in the last frame.
    #[must_use]
    pub fn ambient_stats(&self) -> AmbientStats {
        self.ambient.stats
    }

    /// Who of the zone's people greets and stands nearest to `at`, if anybody does within `within` metres of it: a
    /// place as the scene draws it. Allocates nothing.
    #[must_use]
    pub fn greeter_near(&self, at: Vec3, within: f32) -> Option<Greeter> {
        let (Load::Ready(cast), Some(zone)) = (&self.ambient.load, &self.zone) else { return None };
        let greeters = self.ambient.shown.iter().filter_map(|&(index, who)| {
            let person = &self.ambient.people[index as usize];
            let What::Post { post, .. } = person.what else { return None };
            let &(hold, _) = cast.greets[usize::from(post)].as_ref()?;
            let apart = self.book.apart(hold)?;
            let place = place_of(person, cast, 0.0);
            Some(Greeter { who, hold, apart, at: place.at - zone.stand, faces: place.forward })
        });
        greeters
            .map(|greeter| (greeter.at.distance(at), greeter))
            .filter(|&(apart, _)| apart <= within)
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, greeter)| greeter)
    }

    /// Says which of the zone's people have a greeting that the book hasn't.
    pub(super) fn warn_of_greetings(&self) {
        if let Load::Ready(cast) = &self.ambient.load {
            warn_of(&cast.greets, &self.book);
        }
    }

    /// Loads the crowd of the zone on stage until it stands, and stands it: a capture's or a bench's, which
    /// must see the same people on its first frame as on any. A crowd that can't load says so and stays away.
    pub fn finish_ambient(&mut self, content: &mut Content, renderer: &mut Renderer, gpu: &GpuContext) {
        self.follow_ambient_waiting(content, Some((renderer, gpu)));
    }

    /// Release the cast before its pack is retired, including a cast still loading.
    pub(super) fn leave_ambient(&mut self) {
        self.ambient.clear(self.ecs.world_mut());
        self.ambient.zone = None;
    }

    /// This frame's crowd, after the zone's streaming: what loads, and who stands.
    pub(super) fn follow_ambient(&mut self, content: &mut Content) {
        self.follow_ambient_waiting(content, None);
    }

    fn follow_ambient_waiting(&mut self, content: &mut Content, mut wait: Wait<'_>) {
        let wanted = if self.ambient.on { self.zone_on_stage() } else { None };
        let packs = content.streaming_parts().0.pack_changes();
        let pack_changed = std::mem::replace(&mut self.ambient.packs, packs) != packs;
        // A later pack may hold the section no pack did.
        if self.ambient.zone != wanted || (pack_changed && matches!(self.ambient.load, Load::None)) {
            self.ambient.clear(self.ecs.world_mut());
            self.ambient.zone = wanted;
            if let Some(zone) = wanted {
                let id = zone.sub_asset(AMBIENT_PART);
                let (server, _) = content.streaming_parts();
                if server.contains(id) {
                    match Loading::start(content, id, &mut wait) {
                        Ok(loading) => self.ambient.load = Load::Loading(Box::new(loading)),
                        Err(error) => {
                            tracing::warn!(target: LOG_TARGET, %zone, error, "the zone's crowd stays away")
                        }
                    }
                }
            }
        }
        // A later version of the section (its zone recooked as the game runs), of what failed, or of what the people
        // standing are made of, whose binds and gestures are read once, starts it over.
        let (server, _) = content.streaming_parts();
        let again = match &self.ambient.load {
            Load::None => None,
            Load::Loading(loading) => (loading.graph.is_some()
                && server.generation(&loading.ambient) != loading.version)
                .then(|| loading.ambient.clone()),
            Load::Failed(loading, state) => {
                // What no pack held isn't in its state.
                (pack_changed || loading.state(server) != *state).then(|| loading.ambient.clone())
            }
            Load::Ready(cast) => {
                (state_of(server, cast.made_of.iter()) != cast.state).then(|| cast.ambient.clone())
            }
        };
        if let Some(ambient) = again {
            self.ambient.clear(self.ecs.world_mut());
            self.ambient.load = Load::Loading(Box::new(Loading::of(ambient)));
        }
        if let Load::Loading(loading) = &mut self.ambient.load {
            match loading.advance(content, &mut wait) {
                Ok(None) => return,
                Ok(Some(cast)) => self.take_cast(cast, content),
                Err(error) => {
                    let zone = self.ambient.zone;
                    tracing::warn!(target: LOG_TARGET, ?zone, error, "the zone's crowd stays away");
                    if let Load::Loading(loading) = std::mem::replace(&mut self.ambient.load, Load::None) {
                        let state = loading.state(content.streaming_parts().0);
                        self.ambient.load = Load::Failed(loading, state);
                    }
                    return;
                }
            }
        }
        self.choose_ambient();
    }

    /// The crowd's cast has loaded: its people, from its section on the zone's grid.
    fn take_cast(&mut self, cast: Cast, content: &mut Content) {
        let Some(zone) = &self.zone else { return };
        let (server, _) = content.streaming_parts();
        let cell_size =
            server.get(zone.streamer.zone()).map_or(32.0, |zone| zone.presentation.cell_size.to_native());
        let Some(section) = server.get(&cast.ambient) else { return };
        self.ambient.seed = section.seed.to_native();
        self.ambient.cell_size = cell_size;
        self.ambient.people = people_of(section, &cast, cell_size);
        self.ambient.stats.people = self.ambient.people.len() as u32;
        self.ambient.load = Load::Ready(Box::new(cast));
        self.warn_of_greetings();
        self.extract_poses();
    }

    /// Who stands this frame, and standing them: the cells in reach of the focus, the tier's count of their
    /// people, by ring round its own cell and rank (the [module docs](self)). Allocates nothing once its lists have held a crowd,
    /// but for the people it stands.
    fn choose_ambient(&mut self) {
        let stopwatch = Stopwatch::start();
        let Some(zone) = &self.zone else { return };
        let crowd = &mut *self.ambient;
        if !matches!(crowd.load, Load::Ready(_)) {
            return;
        }
        let eye = self.ecs.world().resource::<crate::orbit::OrbitCamera>().eye();
        let focus = zone.held_focus.map_or(eye + zone.stand, Vec3::from);
        let to_world = Mat4::from_translation(-zone.stand);
        let focus = Vec3::new(read(focus.x), focus.y, read(focus.z));
        let own = crowd.own_cell_at(zone.held_focus, focus);
        let cell_size = crowd.cell_size;
        choose(&crowd.people, cell_size, crowd.cap, focus, own, &mut crowd.candidates, &mut crowd.chosen);
        crowd.follow_choice(self.ecs.world_mut(), to_world);
        crowd.stats.spawned = crowd.shown.len() as u32;
        crowd.stats.activation = stopwatch.elapsed();
    }

    /// Lists the crowd for this frame, after everyone else (see the [module docs](self)): where each person is and
    /// steps aside to, from the player where it stood last frame (`player_stood`), and at what level they're posed.
    pub(super) fn list_ambient(&mut self, list: &mut List, alpha: f32, player_stood: Option<Vec3>) {
        self.ambient.anim = AnimStats::default();
        let ambient = &mut self.ambient.stats;
        (ambient.in_view, ambient.middle_band, ambient.far_band, ambient.springs) = (0, 0, 0, 0);
        if self.ambient.shown.is_empty() {
            return;
        }
        let Some(stand) = self.zone.as_ref().map(|zone| zone.stand) else { return };
        profiling::scope!("list ambient");
        let started = Stopwatch::start();
        let camera = self.camera().camera_data(self.aspect);
        let levels =
            LevelView::new(&camera, self.packet().sun.direction, self.ambient.levels, self.anim_levels_on);
        let world = self.ecs.world_mut();
        let ticks = world.resource::<WorldClock>().0.presented_ticks(alpha);
        let player = player_stood.map(|player| player + stand);
        let to_world = Mat4::from_translation(-stand);
        let crowd = &mut *self.ambient;
        let Load::Ready(cast) = &crowd.load else { return };
        crowd.ticks = ticks;

        // Where everyone is, then who steps aside for whom, from where they'd be.
        crowd.places.clear();
        crowd.places.extend(
            crowd.shown.iter().map(|&(index, _)| place_of(&crowd.people[index as usize], cast, ticks)),
        );
        crowd.asides.clear();
        for (at, place) in crowd.places.iter().enumerate() {
            crowd.asides.push(0.0);
            if place.speed <= 0.0 {
                continue;
            }
            let right = right_of(place.forward);
            let others =
                crowd.places.iter().enumerate().filter(|&(other, _)| other != at).map(|(_, other)| other.at);
            let mut aside = 0.0f32;
            for other in others.chain(player) {
                let to = other - place.at;
                let ahead = to.dot(place.forward);
                let side = to.dot(right);
                if ahead < -0.3 || ahead > ASIDE_FAR || side.abs() > ASIDE_NEAR + STEP_ASIDE {
                    continue;
                }
                let near = (1.0
                    - (Vec3::new(to.x, 0.0, to.z).length() - ASIDE_NEAR) / (ASIDE_FAR - ASIDE_NEAR))
                    .clamp(0.0, 1.0);
                let weight = near * near * (3.0 - 2.0 * near);
                // Away from them: to its right, unless they're on its right.
                let way = (1.0 - side * 4.0).clamp(-1.0, 1.0);
                if weight * way.abs() > aside.abs() {
                    aside = weight * way;
                }
            }
            crowd.asides[at] = aside * STEP_ASIDE;
        }
        for (place, aside) in crowd.places.iter_mut().zip(&crowd.asides) {
            place.at += right_of(place.forward) * *aside;
        }

        let query = crowd.query.get_or_insert_with(|| world.query());
        let mut stats = AnimStats::default();
        let mut springs = 0;
        for (entity, person, mut driver, _, figure, _, mut transform) in query.iter_mut(world) {
            let Ok(at) = crowd.shown.binary_search_by_key(&person.index, |&(index, _)| index) else {
                continue;
            };
            let place = crowd.places[at];
            let yaw = place.forward.x.atan2(place.forward.z);
            let root = to_world * Mat4::from_translation(place.at) * Mat4::from_rotation_y(yaw);
            // A crowd holds no springs (M5 C11), so nobody's asks for a turn.
            let mut listed = Listed::standing(entity, root);
            listed.draw_at_root(&mut transform);
            stats.characters += 1;
            listed.ticks = Some(ticks + crowd.people[person.index as usize].clock);
            listed.cut = !person.posed;
            let clock = LevelClock { tick: ticks.max(0.0) as u64, place: person.index, cut: listed.cut };
            listed.pace = levels.pace(driver.level_mut(), root, &figure, clock);
            springs += u32::from(driver.has_springs());
            list.add(listed);
        }
        stats.time = started.elapsed();
        crowd.anim = stats;
        crowd.stats.springs = springs;
    }

    /// Poses whoever of the crowd [`Self::list_ambient`] found due this frame.
    pub(super) fn pose_ambient(&mut self, everyone: &mut Posing, content: &Content) {
        if self.ambient.shown.is_empty() || self.zone.is_none() {
            return;
        }
        profiling::scope!("animate ambient");
        let started = Stopwatch::start();
        let jobs_on = self.anim_jobs;
        let world = self.ecs.world_mut();
        let crowd = &mut *self.ambient;
        let Load::Ready(cast) = &mut crowd.load else { return };
        let table = content.cast_clips(&mut cast.revision, &cast.graph, &cast.clips);
        let (cast, table, seed, ticks) = (&**cast, &table, crowd.seed, crowd.ticks);
        let query = crowd.query.get_or_insert_with(|| world.query());
        let mut gathered: Vec<Gathered<'_>> = reuse_list(std::mem::take(&mut crowd.gathered));
        for (entity, person, driver, render, figure, rig, _) in query.iter_mut(world) {
            let drawn = Drawn::new(render, figure, rig);
            gathered.push(Gathered { index: person.index, entity, person, driver, drawn });
        }
        gathered.sort_unstable_by_key(|person| person.index);

        let mut work: Vec<AmbientJob<'_>> = reuse_list(std::mem::take(&mut crowd.jobs));
        let (mut in_view, mut bands) = (0, [0u32; 3]);
        for Gathered { index, entity, mut person, mut driver, drawn } in gathered.drain(..) {
            let Some(listed) = everyone.of(entity) else { continue };
            listed.pace.count_in(&mut crowd.anim);
            if listed.pace != (AnimPace::Hold { off_screen: true }) {
                in_view += 1;
                bands[usize::from(driver.level_mut().band()).min(2)] += 1;
            }
            let AnimPace::Update(level) = listed.pace else { continue };
            let Ok(at) = crowd.shown.binary_search_by_key(&index, |&(index, _)| index) else { continue };
            let (who, place) = (&crowd.people[index as usize], crowd.places[at]);
            // A level past the nearest poses on a whole tick; the nearest between ticks, where transforms draw.
            let at_ticks = if level.interval <= 1 { ticks } else { ticks.floor() };
            let gesture = |ticks| match who.what {
                What::Post { post, .. } => {
                    gesture_at(&cast.gestures[usize::from(post)], seed, u64::from(index), ticks)
                }
                What::Walk { .. } => None,
            };
            let locomotion = LocomotionInput { speed: place.speed, ..LocomotionInput::default() };
            let combat = gesture(at_ticks);
            let input =
                GraphInput { ticks: at_ticks + who.clock, locomotion, combat, ..GraphInput::default() };
            // Its first pose starts it as far back as it has walked since its stride last began, cut.
            let first = (!person.posed).then(|| {
                let back = if place.speed > 0.0 && cast.stride > 0.0 {
                    let walked = place_of(who, cast, at_ticks).walked;
                    walked.rem_euclid(f64::from(cast.stride)) / f64::from(place.speed) * f64::from(TICK_HZ)
                } else {
                    1.0
                };
                GraphInput { ticks: input.ticks - back, combat: gesture(at_ticks - back), cut: true, ..input }
            });
            person.posed = true;
            // People never fall as ragdolls.
            let evaluation = GraphEvaluation::new(driver, drawn, input, listed);
            work.push(AmbientJob { entity, evaluation, first, clips: table });
        }
        (crowd.stats.in_view, crowd.stats.middle_band, crowd.stats.far_band) = (in_view, bands[1], bands[2]);
        let stats = &mut crowd.anim;
        let ground = everyone.ground();
        let run = |job: &mut AmbientJob<'_>| job.run(ground);
        if jobs_on && work.len() >= JOBS_FROM {
            stats.jobs = u32::try_from(evaluate_all(&mut work, run)).unwrap_or(u32::MAX);
        } else {
            work.iter_mut().for_each(run);
        }
        for AmbientJob { entity, evaluation, .. } in work.drain(..) {
            everyone.note(entity, evaluation.outcome());
        }
        stats.time += started.elapsed();
        crowd.gathered = reuse_list(gathered);
        crowd.jobs = reuse_list(work);
    }

    /// Counts what the crowd's `frame` came to ([`Self::anim_stats`]).
    pub(super) fn count_ambient(&mut self, frame: &Finished) {
        let world = self.ecs.world();
        let crowd = &mut *self.ambient;
        for &(_, entity) in &crowd.shown {
            if frame.outcome(entity).evaluated
                && let Some(player) = frame.graph(world, entity)
            {
                crowd.anim.evaluated += 1;
                crowd.anim.joints += player.pose().joint_count() as u32;
            }
        }
    }

    /// Draws the crowd with its cast's meshes on a new renderer: after device loss or for a new tier.
    pub(super) fn set_ambient_meshes(
        &mut self,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) {
        let Load::Ready(cast) = &mut self.ambient.load else { return };
        for member in &mut cast.members {
            // Cast meshes can be independent of everything the zone streamer finished.
            let id = member.mesh;
            if content.mesh_on_renderer(id).is_none()
                && let Err(error) = content.hold::<Mesh>(id, renderer, gpu)
            {
                tracing::warn!(target: LOG_TARGET, %id, %error, "cast mesh failed to reach the new renderer");
            }
            let Some(handle) = content.mesh_on_renderer(id) else {
                // Never publish a handle from the lost device. Let the next frame try the cast again.
                self.leave_ambient();
                return;
            };
            member.on_renderer = handle;
        }
        let world = self.ecs.world_mut();
        for &(index, entity) in &self.ambient.shown {
            let person = &self.ambient.people[index as usize];
            let member = &cast.members[usize::from(person.member)];
            world.entity_mut(entity).insert(RenderMesh(member.on_renderer));
        }
    }
}

/// Both frames' animation together.
pub(super) fn sum(a: AnimStats, b: AnimStats) -> AnimStats {
    AnimStats {
        characters: a.characters + b.characters,
        evaluated: a.evaluated + b.evaluated,
        held: a.held + b.held,
        face_clips_refused: a.face_clips_refused + b.face_clips_refused,
        thinned: a.thinned + b.thinned,
        off_screen: a.off_screen + b.off_screen,
        jobs: a.jobs + b.jobs,
        joints: a.joints + b.joints,
        springs: a.springs + b.springs,
        spring_substeps: a.spring_substeps + b.spring_substeps,
        spring_time: a.spring_time + b.spring_time,
        spring_entries: a.spring_entries + b.spring_entries,
        clearance_solves: a.clearance_solves + b.clearance_solves,
        clearance_parts: a.clearance_parts + b.clearance_parts,
        clearance_whole: a.clearance_whole + b.clearance_whole,
        clearance_measures: a.clearance_measures.plus(b.clearance_measures),
        wind_rigs: a.wind_rigs + b.wind_rigs,
        wind_chains: a.wind_chains + b.wind_chains,
        teleports: a.teleports + b.teleports,
        ik: a.ik + b.ik,
        ragdolls: a.ragdolls + b.ragdolls,
        ragdolls_stepped: a.ragdolls_stepped + b.ragdolls_stepped,
        ragdolls_refused: a.ragdolls_refused + b.ragdolls_refused,
        ragdolls_lost: a.ragdolls_lost + b.ragdolls_lost,
        ragdolls_meeting: a.ragdolls_meeting + b.ragdolls_meeting,
        ragdolls_rested: a.ragdolls_rested + b.ragdolls_rested,
        burst_starts: a.burst_starts + b.burst_starts,
        ragdolls_powered: a.ragdolls_powered + b.ragdolls_powered,
        ragdolls_powered_started: a.ragdolls_powered_started + b.ragdolls_powered_started,
        ragdolls_powered_refused: a.ragdolls_powered_refused + b.ragdolls_powered_refused,
        ragdolls_powered_late: a.ragdolls_powered_late + b.ragdolls_powered_late,
        ragdolls_powered_forced: a.ragdolls_powered_forced + b.ragdolls_powered_forced,
        ragdoll_bodies: a.ragdoll_bodies + b.ragdoll_bodies,
        ragdoll_substeps: a.ragdoll_substeps + b.ragdoll_substeps,
        ragdoll_contacts: a.ragdoll_contacts + b.ragdoll_contacts,
        ragdoll_joint_solves: a.ragdoll_joint_solves + b.ragdoll_joint_solves,
        ragdoll_most_contacts: a.ragdoll_most_contacts.max(b.ragdoll_most_contacts),
        ragdoll_dropped: a.ragdoll_dropped + b.ragdoll_dropped,
        ragdoll_time: a.ragdoll_time + b.ragdoll_time,
        limb_rays: a.limb_rays + b.limb_rays,
        footstep_rays: a.footstep_rays + b.footstep_rays,
        time: a.time + b.time,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whoever's post names no hold that people greet with greets nobody, and a name that's wrong is said.
    #[test]
    fn a_greeting_that_no_hold_has_is_a_warning() {
        use std::sync::Mutex;

        use tracing::field::{Field, Visit};
        use tracing::span::{Attributes, Id, Record};

        /// What's said of each hold's name.
        #[derive(Clone, Default)]
        struct Said(Arc<Mutex<Vec<String>>>);
        impl Visit for Said {
            fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
            fn record_str(&mut self, field: &Field, value: &str) {
                if field.name() == "greets" {
                    self.0.lock().unwrap().push(value.to_owned());
                }
            }
        }
        impl tracing::Subscriber for Said {
            fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
                *metadata.level() == tracing::Level::WARN
            }
            fn new_span(&self, _: &Attributes<'_>) -> Id {
                Id::from_u64(1)
            }
            fn record(&self, _: &Id, _: &Record<'_>) {}
            fn record_follows_from(&self, _: &Id, _: &Id) {}
            fn event(&self, event: &tracing::Event<'_>) {
                event.record(&mut self.clone());
            }
            fn enter(&self, _: &Id) {}
            fn exit(&self, _: &Id) {}
        }

        let post = |greets: Option<&str>| sapphire_zone::CookedPost {
            name: greets.unwrap_or("nobody").to_owned(),
            position: [0.0; 3],
            yaw: 0.0,
            cast: 0,
            gestures: Vec::new(),
            every: [8.0, 16.0],
            greets: greets.map(str::to_owned),
        };
        let member = sapphire_zone::CookedCastMember {
            name: "someone".to_owned(),
            mesh: AssetId::from_bytes([1; 16]),
            head: "head".to_owned(),
            feet: ["left".to_owned(), "right".to_owned()],
        };
        let section = Ambient {
            seed: 1,
            graph: AssetId::from_bytes([2; 16]),
            cast: vec![member],
            posts: vec![post(Some("handshake")), post(None), post(Some("handshak"))],
            walks: Vec::new(),
        };
        let bytes = section.to_cooked().expect("cooked");
        let section = Ambient::read(&bytes).expect("a good section");
        let said = Said::default();
        let greets = greetings(section);
        assert_eq!(greets.iter().flatten().count(), 2);
        tracing::subscriber::with_default(said.clone(), || warn_of(&greets, &HoldBook::shipped()));
        assert_eq!(*said.0.lock().unwrap(), ["handshak"]);
    }

    #[test]
    fn a_path_goes_round_and_an_open_one_comes_back_on_its_right() {
        let line = [Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0)];
        let path = Path::new(&line, false, 1.0);
        // There along one side and back along the other, 0.9 m apart, crossing over at each end.
        assert!((path.length() - (20.0 + 4.0 * KEEP_RIGHT)).abs() < 1e-4, "{}", path.length());
        let out = path.at(5.0);
        assert!((out.x + KEEP_RIGHT).abs() < 1e-4 && (out.z - 5.0).abs() < 1e-4, "{out}");
        let back = path.at(f64::from(path.length()) - 5.0);
        assert!((back.x - KEEP_RIGHT).abs() < 1e-4, "{back}");
        assert!(path.facing(5.0).abs_diff_eq(Vec3::Z, 1e-4));
        assert!(path.facing(f64::from(path.length()) - 5.0).abs_diff_eq(Vec3::NEG_Z, 1e-4));
        // Round and round.
        assert!(path.at(3.0).abs_diff_eq(path.at(3.0 + f64::from(path.length()) * 4.0), 1e-3));
    }

    #[test]
    fn a_corner_turns_over_its_reach() {
        let square =
            [Vec3::ZERO, Vec3::new(0.0, 0.0, 4.0), Vec3::new(4.0, 0.0, 4.0), Vec3::new(4.0, 0.0, 0.0)];
        let path = Path::new(&square, true, 1.0);
        assert!((path.length() - 16.0).abs() < 1e-4);
        let corner = path.facing(4.0);
        assert!((corner - Vec3::new(1.0, 0.0, 1.0).normalize()).length() < 1e-3, "{corner}");
        assert!(path.facing(4.0 - f64::from(TURN_REACH) - 0.01).abs_diff_eq(Vec3::Z, 1e-4));
    }

    #[test]
    fn gestures_come_by_the_tick_alone_within_their_spacing() {
        let gestures = Gestures {
            moves: vec![(Name::new("look_around"), 90.0), (Name::new("shift"), 60.0)],
            every: [8.0 * 60.0, 16.0 * 60.0],
        };
        let mut starts = Vec::new();
        let mut last = None;
        for tick in 0..(16 * 60 * 40) {
            let playing = gesture_at(&gestures, 7, 3, f64::from(tick));
            assert_eq!(playing, gesture_at(&gestures, 7, 3, f64::from(tick)), "the same every time");
            if let Some(playing) = playing
                && last.is_none_or(|serial| serial != playing.serial)
            {
                starts.push(f64::from(tick) - playing.position);
                last = Some(playing.serial);
            }
        }
        assert!(starts.len() >= 39, "one in each slot: {}", starts.len());
        for pair in starts.windows(2) {
            assert!((gestures.every[0]..=gestures.every[1]).contains(&(pair[1] - pair[0])), "{pair:?}");
        }
        let none = Gestures { moves: Vec::new(), every: [60.0, 120.0] };
        assert_eq!(gesture_at(&none, 7, 3, 100.0), None);
    }

    #[test]
    fn a_post_keeps_both_interval_bounds_and_finishes_across_a_slot_boundary() {
        let long = Gestures { moves: vec![(Name::new("shift"), 48.0)], every: [36.0, 72.0] };
        // Slot zero starts at 11.606, slot one at 69.693. The former ends past the boundary at 54.
        assert_eq!(gesture_at(&long, 11, 8, 59.0).unwrap().serial, 0);
        assert!(gesture_at(&long, 11, 8, 60.0).is_none());
        for every in [[36.0, 72.0], [36.0, 36.0]] {
            let gestures = Gestures { moves: vec![(Name::new("shift"), 36.0)], every };
            for (seed, index) in [(11, 2), (83, 0), (17, 8)] {
                let at = |ticks| gesture_at(&gestures, seed, index, ticks);
                let mut last = None;
                for tick in 0..10_000 {
                    let Some(playing) = at(f64::from(tick)) else { continue };
                    if playing.position < 1.0 {
                        let start = f64::from(tick) - playing.position;
                        if let Some(previous) = last {
                            assert!((every[0]..=every[1]).contains(&(start - previous)));
                        }
                        assert_eq!(at(start + 35.99).unwrap().serial, playing.serial);
                        last = Some(start);
                    }
                }
            }
        }
    }

    /// Four people a cell of 32 m, standing at its middle, over cells -3 to 2 each way.
    fn a_grid_of_people() -> Vec<Person> {
        let mut people = Vec::new();
        for x in -3..3 {
            for z in -3..3 {
                for _ in 0..4 {
                    let at = Vec3::new((x as f32 + 0.5) * 32.0, 0.0, (z as f32 + 0.5) * 32.0);
                    people.push(Person {
                        member: 0,
                        rank: pick(7, people.len() as u64, 0),
                        cell: [cell_of(at.x, 32.0), cell_of(at.z, 32.0)],
                        clock: 0.0,
                        what: What::Post { at, yaw: 0.0, post: 0 },
                    });
                }
            }
        }
        people
    }

    /// Who a crowd of `people` stands for a focus at `x`, 10 m into a cell along z, after the own cell `held`;
    /// and the own cell.
    fn chosen_at(people: &[Person], held: Option<[i32; 2]>, x: f32) -> (Vec<u32>, [i32; 2]) {
        let focus = Vec3::new(read(x), 0.0, read(10.0));
        let own = [
            own_cell(held.map(|own| own[0]), focus.x, 32.0),
            own_cell(held.map(|own| own[1]), focus.z, 32.0),
        ];
        let (mut candidates, mut chosen) = (Vec::new(), Vec::new());
        // Thirty of the 64 people within 48 m: the ring decides who.
        choose(people, 32.0, AmbientCap::MOBILE_HIGH, focus, own, &mut candidates, &mut chosen);
        (chosen, own)
    }

    #[test]
    fn a_focus_on_a_cells_edge_stands_the_same_people_whatever_its_last_bits() {
        let people = a_grid_of_people();
        // The benchmark tour's eye on x = 0, as an M5 left it and as x86-64 did (M6 X4).
        let (m5, own) = chosen_at(&people, None, -1.6e-6);
        let (x86, _) = chosen_at(&people, None, 0.0);
        assert_eq!(own, [0, 0], "on the edge is in the cell past it, as `floor` has an exact 0");
        assert_eq!(m5, x86);
        assert_eq!(chosen_at(&people, None, -0.0).0, x86);
        assert_eq!(chosen_at(&people, None, 1.6e-6).0, x86);
        // Read as it came, the residue's sign picked the own cell, and with it a different crowd.
        let (floored, _) = chosen_at(&people, Some([-1, 0]), -1.6e-6);
        assert_ne!(floored, x86, "the test's crowd tells the two cells apart");
        // A place is read, not moved: a centimetre off the edge is off it.
        assert_eq!(cell_of(-0.01, 32.0), -1);
        assert_eq!(cell_of(31.99, 32.0), 0);
    }

    #[test]
    fn a_focus_hovering_on_an_edge_keeps_its_own_cell() {
        let people = a_grid_of_people();
        let (start, mut own) = chosen_at(&people, None, 31.0);
        assert_eq!(own[0], 0);
        let (mut last, mut choices) = (start.clone(), 0);
        let (mut stateless, mut afresh) = (start, 0);
        // Back and forth over x = 32, a metre and a half either way, two hundred times.
        for step in 0..200 {
            let x = if step % 2 == 0 { 33.5 } else { 30.5 };
            let (chosen, kept) = chosen_at(&people, Some(own), x);
            choices += usize::from(chosen != last);
            (last, own) = (chosen, kept);
            // Chosen afresh each frame, as before M6 X4.
            let (chosen, _) = chosen_at(&people, None, x);
            afresh += usize::from(chosen != stateless);
            stateless = chosen;
        }
        assert_eq!(own[0], 0);
        assert_eq!(choices, 0, "the crowd never chose again");
        assert_eq!(afresh, 200, "where a choice afresh changed at every crossing");
        // Past the margin it chooses once, and keeps the new cell coming back as far.
        let (past, kept) = chosen_at(&people, Some(own), 32.0 + 2.01);
        assert_eq!(kept[0], 1);
        assert_ne!(past, last);
        assert_eq!(chosen_at(&people, Some(kept), 30.5), (past.clone(), kept));
        assert_eq!(chosen_at(&people, Some(kept), 29.99).1[0], 0);
        // A focus that jumps takes the cell it lands in.
        assert_eq!(chosen_at(&people, Some(kept), -40.0).1[0], -2);
    }

    #[test]
    fn a_walk_started_again_chooses_as_its_first_frame_did() {
        let mut crowd = Crowd::default();
        let (start, west) = (Vec3::new(1.0, 0.0, 10.0), Vec3::new(-5.0, 0.0, 10.0));
        let fresh = crowd.own_cell_at(None, start);
        assert_eq!(fresh, [0, 0]);
        // The tour's last leg comes back up x = 0 from the west and holds the west cell 2 m past its edge.
        assert_eq!(crowd.own_cell_at(None, west), [-1, 0]);
        assert_eq!(crowd.own_cell_at(None, start), [-1, 0]);
        // A walk started again forgets it, so its first frame stands the people the first walk's did.
        crowd.forget_own_cell();
        assert_eq!(crowd.own_cell_at(None, start), fresh);
        // As does a held focus that comes, moves or goes.
        let mut last = None;
        for held in [Some(start.to_array()), Some([0.5, 0.0, 10.0]), None] {
            crowd.own_cell_at(last, west);
            assert_eq!(crowd.own_cell_at(last, start), [-1, 0], "held under {last:?}");
            assert_eq!(crowd.own_cell_at(held, start), fresh, "{last:?} to {held:?}");
            last = held;
        }
    }

    #[test]
    fn picks_spread_and_repeat() {
        assert_eq!(pick(7, 3, 0), pick(7, 3, 0));
        assert_ne!(pick(7, 3, 0), pick(7, 4, 0));
        assert_ne!(pick(7, 3, 0), pick(8, 3, 0));
        let mean = (0..1000).map(|index| fraction(pick(1, index, 0))).sum::<f64>() / 1000.0;
        assert!((mean - 0.5).abs() < 0.05, "{mean}");
    }
}
