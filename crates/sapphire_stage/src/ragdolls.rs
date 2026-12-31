//! Ragdolls on the stage (M6 A10): the seam between `sapphire_ragdoll`, which takes the ground as plain
//! data, and the scene's [`Ground`], which knows it, as [`crate::ik`] is for the feet.
//!
//! - **[`RagdollSlots`]** is how many ragdolls the stage holds, against its tier's cap (spec §5.13: 4,
//!   2, 2 and 1 on Desktop-High, Desktop-Low, Mobile-High and Mobile-Low, set by
//!   [`Scene::set_motion_tier`](crate::scene::Scene::set_motion_tier)). A request past the cap is
//!   refused and counted, and whoever asked keeps its authored motion (M6 A11 plays its defeat clip).
//!   A slot is given back when it is dropped, wherever that happens (a player removed or despawned with
//!   its driver), so no path can hold one for good.
//! - **[`RagdollDriver`]** is what a character keeps beside its pose: its [`Ragdoll`], its slot while
//!   it holds one and the ground gathered round it. It starts from the pose
//!   and one a little before, moving as the character moved between the two, steps on the character's own
//!   clock (a frozen clock steps nothing, and the pose holds to the bit), and writes the pose's bones each
//!   frame it moves or the character's transform does. A drop [`LOST_AFTER`] in the air (through a
//!   terrain's hole, off the world's edge), or whose pose went to NaN, is ended: its slot goes back, the
//!   clip has the pose again at once, and it is counted ([`RagdollSlots::take_lost`]).
//! - **Under a graph (M6 A11),** [`RagdollDriver::frame_posed`] is the same frame for a character a graph
//!   poses ([`GraphEvaluation::with_ragdoll`](crate::bodies::GraphEvaluation::with_ragdoll)): the drop
//!   starts from this frame's graph pose, and the graph poses nothing while the ragdoll holds it. It sets off
//!   moving as the character did before the blow (`RagdollDriver::keep_motion`): between the last two poses its
//!   graph made, each kept with its time and its place, or a clip's a key apart. Never as it got from the last
//!   one to this frame's, which plays the blow's own clip already: a clip cut to in no time at all would throw it
//!   harder the shorter the frame. So a drop sets off as fast at any frame rate, and starts still if that
//!   motion is too old to be the character's any more (`MOTION_LASTS`). A slot is taken on the frame's
//!   thread before any job runs ([`RagdollDriver::take_slot`]), so a job steps only its own driver. A drop
//!   lost in the air hands the pose back to the graph on that same frame, at its defeat's end.
//! - **Powered reactions (M6 A12):** [`RagdollDriver::ask_powered`] asks for a heavy-hit reaction held on
//!   a powered ragdoll: it starts from the graph's pose as a drop does, struck by the blow, and while it
//!   holds the graph evaluates every frame, its pose the drives' target ([`Ragdoll::drive_toward`]), the
//!   ragdoll's pose drawn in its place. Back on the graph's pose ([`Ragdoll::is_back`]: near it, and not on its way past)
//!   no sooner than its `least` after its anchor (the blow, or its move's landing), or at its `count` regardless
//!   (counted late), it hands the pose back over the document's `hand_back` ticks and gives its slot back.
//!   The move it holds ending or another starting hands it back on that frame, the graph's pose shown
//!   (counted forced), so a knockdown's `recover` starts on the simulation's tick. A drop asked of a powered
//!   reaction falls from where the powered body is ([`Ragdoll::let_loose`]).
//! - **Its profile is cooked (M6 A13):** [`cooked_profile`] reads the profile the cook made for the
//!   character's skeleton ([`CookedRagdoll`](sapphire_assets::ragdoll::CookedRagdoll), from its humanoid map
//!   and its `<name>.ragdoll.ron`) and checks it against the pose's joints, the one function every ragdoll
//!   the stage and a game make reads its profile through. A character whose skeleton cooked none has no
//!   ragdoll: it keeps its authored motion.
//! - **Its limits and masses are its mesh's body's (M7 I2):** [`MeshBody`] loads the body the cook made for the
//!   character's mesh, which says what each segment weighs and how far its joints go, so the clips are read against and
//!   a ragdoll is held to one set of numbers. The ragdoll opens the limits itself where a pose goes further: nothing
//!   here has to know. A mesh the cook made no body for, whose why it warned of, has no ragdoll either and keeps its
//!   authored motion.
//! - **[`gather_ground`]** reads what a fall meets of the ground near a box ([`Ground::near`]), in ID order,
//!   into a [`RagdollGround`]:
//!   boxes, spheres and capsules as themselves, a mesh's triangles one by one, and a terrain's squares
//!   (M6 W12b's height fields) as their two triangles each, holes left out. A driver gathers as its
//!   ragdoll starts, with room round it, and again before any frame whose reach (each body's travel at
//!   its speed and under gravity, [`Ragdoll::swept_bounds`]) leaves what it gathered, so no frame steps
//!   into ground it never gathered. It gathers again when what it gathered has changed too: the scenery, or a prop
//!   that lay there or has come.
//! - **Asleep, it's woken by what it lies on.** It keeps how the ground close round it was when it fell asleep
//!   ([`Ground::look`]), and wakes if that has changed: a crate under it carried off, a terrain pushed up, something
//!   thrown against it. It asks each frame, so it misses only what crosses it whole between two ([`WAKE_ROOM`]). A
//!   fight's fallen lie as they fell, their ragdolls given back, and nothing wakes them.
//! - **[`RagdollBed`]** is the look-dev test bed, `--ragdoll-drop floor|step|wall`: IK's paving and step
//!   ([`IkGround`]), and a wall behind the character.
//!
//! Nothing here reaches a hit volume, the simulation or a checksum.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use sapphire_anim::{AnimStats, CharacterPose, CombatInput, Transform};
use sapphire_assets::physique::body_on;
use sapphire_assets::ragdoll::ArchivedCookedRagdoll;
use sapphire_assets::skeleton::Skeleton;
use sapphire_assets::{AssetId, Handle};
use sapphire_body::{Body, Physique};
use sapphire_ground::{Ground, Near, Purpose, Seen};
use sapphire_math::det::{quat_conjugate, quat_mul, quat_nlerp, quat_normalize, quat_rotate};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_physics::{
    Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticGeometryView, StaticShape, StaticView,
};
use sapphire_platform::AppInitError;
pub use sapphire_ragdoll::{DeathFall, RagdollReactions, RagdollThrow};
use sapphire_ragdoll::{
    MAX_FRAME_SECONDS, MAX_GROUND_SHAPES, Ragdoll, RagdollGround, RagdollProfile, RagdollQuality,
    RagdollShape, RagdollWork,
};
use sapphire_render::Renderer;
use sapphire_render::quality::TierId;
use sapphire_rhi::GpuContext;
use sapphire_time::TICK_HZ;

use crate::content::Content;
use crate::ik::IkGround;

/// Adds what a ragdoll did, in `time`, to a frame's counts. The ragdolls held and refused are counted by who holds them.
pub(crate) fn count_work(work: &RagdollWork, stats: &mut AnimStats, time: Duration) {
    if work.stepped {
        stats.ragdolls_stepped += 1;
        stats.ragdoll_bodies += work.bodies;
        stats.ragdoll_dropped += work.overflowed + work.shapes_dropped;
    }
    stats.ragdoll_substeps += work.steps;
    stats.ragdoll_contacts += work.contacts;
    stats.ragdoll_joint_solves += work.joint_solves;
    stats.ragdoll_most_contacts = stats.ragdoll_most_contacts.max(work.most_contacts);
    stats.ragdoll_time += time;
}

/// How many ragdolls a tier holds at once (spec §5.13's decision).
pub fn ragdoll_cap(tier: TierId) -> u32 {
    match tier {
        TierId::DesktopHigh => 4,
        TierId::DesktopLow | TierId::MobileHigh => 2,
        TierId::MobileLow => 1,
    }
}

/// How finely a tier steps its ragdolls.
pub fn ragdoll_quality(tier: TierId) -> RagdollQuality {
    match tier {
        TierId::DesktopHigh => RagdollQuality::DESKTOP_HIGH,
        TierId::DesktopLow => RagdollQuality::DESKTOP_LOW,
        TierId::MobileHigh => RagdollQuality::MOBILE_HIGH,
        TierId::MobileLow => RagdollQuality::MOBILE_LOW,
    }
}

/// How far round a ragdoll's reach over a frame its ground is gathered, in metres: room to fall and roll
/// before gathering again (a frame's travel at the solver's top speed is 0.82 m at most). A terrain's
/// squares (two triangles a metre square, M6 W12b) round a ragdoll lying with its arms out across the
/// grid come to about 72 triangles falling straight down, and about 84 moving sideways at its top speed
/// over a 1/15 s frame, inside the ground's [`MAX_GROUND_SHAPES`].
const GATHER_ROOM: f32 = 1.0;

/// How close round a sleeping ragdoll something must change to wake it, in metres. With it, whatever sweeps over a body
/// 30 cm wide at under 48 m/s is seen there at 60 frames a second.
const WAKE_ROOM: f32 = 0.25;

/// How long a drop may go without a contact pushing before the driver ends it, in seconds of its
/// clock: it is falling past everything, through a terrain's hole or off the world's edge, about 29 m
/// down (7.3 m to the solver's top speed of 12 m/s, then 21 m at it).
pub const LOST_AFTER: f32 = 3.0;

/// The stage's ragdolls against its tier's cap: see the [module docs](self).
#[derive(Debug)]
pub struct RagdollSlots {
    cap: u32,
    /// Slots out, which each slot gives back as it drops.
    held: Arc<AtomicU32>,
    /// Requests refused since the last [`Self::take_refused`].
    refused: u32,
    /// Drops ended in the air since the last [`Self::take_lost`].
    lost: u32,
}

/// One of a stage's ragdolls, held until it drops ([`RagdollSlots::give_back`] says so where it does).
#[derive(Debug)]
#[must_use = "a slot dropped at once gives its ragdoll back at once"]
pub struct RagdollSlot(Arc<AtomicU32>);

impl Drop for RagdollSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl RagdollSlots {
    /// Room for `cap` ragdolls, none held.
    pub fn new(cap: u32) -> Self {
        Self { cap, held: Arc::new(AtomicU32::new(0)), refused: 0, lost: 0 }
    }

    /// A slot, or `None` with the request counted as refused when the cap is reached. Allocates nothing.
    pub fn take(&mut self) -> Option<RagdollSlot> {
        if self.held() >= self.cap {
            self.refuse();
            return None;
        }
        self.held.fetch_add(1, Ordering::Relaxed);
        Some(RagdollSlot(Arc::clone(&self.held)))
    }

    /// Counts a request as refused: past the cap, or with no ragdoll to give it.
    pub fn refuse(&mut self) {
        self.refused += 1;
    }

    /// Hands a slot back, as dropping it anywhere does.
    pub fn give_back(&mut self, slot: RagdollSlot) {
        drop(slot);
    }

    /// Holds `cap` ragdolls from now on. Those held past a lower cap play on; no request is granted until
    /// fewer are held than it.
    pub fn set_cap(&mut self, cap: u32) {
        self.cap = cap;
    }

    pub fn cap(&self) -> u32 {
        self.cap
    }

    /// Ragdolls held now, awake or asleep.
    pub fn held(&self) -> u32 {
        self.held.load(Ordering::Relaxed)
    }

    /// Requests refused since the last call, which starts the count again.
    pub fn take_refused(&mut self) -> u32 {
        std::mem::take(&mut self.refused)
    }

    /// Drops ended [`LOST_AFTER`] in the air since the last call, which starts the count again.
    pub fn take_lost(&mut self) -> u32 {
        std::mem::take(&mut self.lost)
    }

    /// Counts a drop a driver ended in the air ([`RagdollDriver::take_lost`]), for [`Self::take_lost`].
    pub fn note_lost(&mut self) {
        self.lost += 1;
    }
}

/// Fills `gathered` with what a fall meets of `ground` ([`Purpose::Fall`]) that reaches into the box from `low` to
/// `high`, as plain shapes in the world's space. Only what has its bounds in the box is read, in ID order
/// ([`Ground::near`]), so a gather costs what is near it, not the zone's size, except a met mesh's triangles, each
/// tested (a zone-wide collider mesh makes every gather cost all of its triangles), and offers its shapes in the
/// order a walk of everything would. Past the room there is, the shapes nearest the box's middle are kept, and each
/// refused is counted ([`RagdollGround::dropped`]). Returns how many it read, and what to keep to know whether that has
/// changed. Allocates nothing.
pub fn gather_ground(ground: &Ground, low: Vec3, high: Vec3, gathered: &mut RagdollGround) -> (u32, Seen) {
    let mut gathering = Gathering::new(low, high, gathered);
    let mut read = 0;
    let seen = ground.near(Purpose::Fall, low, high, |near| {
        read += 1;
        match near {
            Near::Static(view) => gathering.offer_static(view, gathered),
            Near::Prop(prop) => gathering.offer_convex(prop.shape, prop.pose, gathered),
        }
    });
    (read, seen)
}

/// A gather under way: the box, and how far each shape kept lies from its middle.
struct Gathering {
    low: Vec3,
    high: Vec3,
    middle: Vec3,
    /// How far each shape kept lies from the middle, squared: the farthest gives way when full.
    gaps: [f32; MAX_GROUND_SHAPES],
}

impl Gathering {
    /// Starts a gather over the box from `low` to `high`, clearing `ground`.
    fn new(low: Vec3, high: Vec3, ground: &mut RagdollGround) -> Self {
        ground.clear();
        Self { low, high, middle: (low + high) * 0.5, gaps: [0.0; MAX_GROUND_SHAPES] }
    }

    fn meets(&self, a: Vec3, b: Vec3) -> bool {
        a.cmple(self.high).all() && self.low.cmple(b).all()
    }

    fn offer(&mut self, ground: &mut RagdollGround, shape: RagdollShape, a: Vec3, b: Vec3) {
        let gap = (self.middle.clamp(a, b) - self.middle).length_squared();
        let count = ground.shapes().len();
        if ground.push(shape) {
            self.gaps[count] = gap;
        } else if count >= MAX_GROUND_SHAPES {
            let (index, most) =
                self.gaps.iter().enumerate().fold((0, self.gaps[0]), |best, (index, &gap)| {
                    if gap > best.1 { (index, gap) } else { best }
                });
            if gap < most && ground.replace(index, shape) {
                self.gaps[index] = gap;
            }
        }
    }

    /// Offers a convex shape at `pose`, if it reaches into the box.
    fn offer_convex(&mut self, shape: Shape, pose: Pose, ground: &mut RagdollGround) {
        let shape = convex(shape, pose);
        let (a, b) = reach(&shape);
        if self.meets(a, b) {
            self.offer(ground, shape, a, b);
        }
    }

    /// Offers what of one static reaches into the box.
    fn offer_static(&mut self, view: StaticView<'_>, ground: &mut RagdollGround) {
        let StaticView { geometry, pose, .. } = view;
        match geometry {
            StaticGeometryView::Convex(shape) => self.offer_convex(shape, pose, ground),
            // Its triangles one by one: the tree has already found its box meets the gather's.
            StaticGeometryView::Mesh { vertices, triangles } => {
                for triangle in triangles {
                    let [a, b, c] = triangle
                        .map(|index| pose.position + quat_rotate(pose.rotation, vertices[index as usize]));
                    let (least, most) = (a.min(b).min(c), a.max(b).max(c));
                    if self.meets(least, most) {
                        self.offer(ground, RagdollShape::Triangle { a, b, c }, least, most);
                    }
                }
            }
            // A terrain (M6 W12b): the squares whose cells the box reaches, each as the two triangles every
            // query meets ([`HeightField::square`], counter-clockwise from above, so their fronts face up,
            // as the solver's triangles want), holes skipped.
            StaticGeometryView::HeightField(field) => {
                let (low, high) = (self.low, self.high);
                let undo = quat_conjugate(pose.rotation);
                let (mut field_low, mut field_high) =
                    (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
                for corner in 0..8 {
                    let pick = |bit: u32, low: f32, high: f32| if corner & bit == 0 { low } else { high };
                    let at =
                        Vec3::new(pick(1, low.x, high.x), pick(2, low.y, high.y), pick(4, low.z, high.z));
                    let local = quat_rotate(undo, at - pose.position);
                    (field_low, field_high) = (field_low.min(local), field_high.max(local));
                }
                let Some(columns) = squares_reached(field_low.x, field_high.x, field.spacing, field.columns)
                else {
                    return;
                };
                let Some(rows) = squares_reached(field_low.z, field_high.z, field.spacing, field.rows) else {
                    return;
                };
                for j in rows {
                    for i in columns.clone() {
                        let Some(square) = field.square(i, j) else { continue };
                        for [a, b, c] in square {
                            let [a, b, c] =
                                [a, b, c].map(|at| pose.position + quat_rotate(pose.rotation, at));
                            let (least, most) = (a.min(b).min(c), a.max(b).max(c));
                            if self.meets(least, most) {
                                self.offer(ground, RagdollShape::Triangle { a, b, c }, least, most);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The squares along one axis of a field with `samples` samples `spacing` apart whose cells reach from
/// `low` to `high` (in the field's space), by their −X or −Z sample; `None` past the field.
fn squares_reached(low: f32, high: f32, spacing: f32, samples: u32) -> Option<std::ops::RangeInclusive<u32>> {
    if !(low.is_finite() && high.is_finite()) {
        return None;
    }
    let last = samples.checked_sub(2)? as f32;
    let (first, end) = ((low / spacing).floor(), (high / spacing).floor());
    if end < 0.0 || first > last {
        return None;
    }
    Some(first.max(0.0) as u32..=end.min(last) as u32)
}

/// A convex shape at `pose` as a ragdoll's.
fn convex(shape: Shape, pose: Pose) -> RagdollShape {
    match shape {
        Shape::Box { half_extents } => {
            RagdollShape::Box { center: pose.position, rotation: pose.rotation, half_extents }
        }
        Shape::Sphere { radius } => RagdollShape::Sphere { center: pose.position, radius },
        Shape::Capsule { half_height, radius } => {
            let along = quat_rotate(pose.rotation, Vec3::Y * half_height);
            RagdollShape::Capsule { a: pose.position - along, b: pose.position + along, radius }
        }
    }
}

/// The box round a convex shape.
fn reach(shape: &RagdollShape) -> (Vec3, Vec3) {
    match *shape {
        RagdollShape::Box { center, rotation, half_extents } => {
            let reach = quat_rotate(rotation, Vec3::X * half_extents.x).abs()
                + quat_rotate(rotation, Vec3::Y * half_extents.y).abs()
                + quat_rotate(rotation, Vec3::Z * half_extents.z).abs();
            (center - reach, center + reach)
        }
        RagdollShape::Sphere { center, radius } => {
            (center - Vec3::splat(radius), center + Vec3::splat(radius))
        }
        RagdollShape::Capsule { a, b, radius } => {
            (a.min(b) - Vec3::splat(radius), a.max(b) + Vec3::splat(radius))
        }
        RagdollShape::Plane { .. } | RagdollShape::Triangle { .. } => (Vec3::NEG_INFINITY, Vec3::INFINITY),
    }
}

/// The ragdoll profile `cooked` is, cooked for the skeleton a character posed as `pose` is (M6 A13), checked
/// against the pose's joints: the one function every ragdoll the stage and a game make reads its profile
/// through, look-dev's and a fight's alike. The cook generated it ([`RagdollProfile::humanoid`], then the
/// source's override document); nothing at run time does. `None` for the cook's none, a profile with no
/// bodies, whose why the cook warned of: the character keeps its authored motion. Only a profile that doesn't
/// fit the pose is an error. Allocates.
pub fn cooked_profile(
    cooked: &ArchivedCookedRagdoll,
    pose: &CharacterPose,
) -> Result<Option<RagdollProfile>, String> {
    if cooked.bodies.is_empty() {
        return Ok(None);
    }
    RagdollProfile::from_cooked(cooked, pose.joint_count())
        .map(Some)
        .map_err(|error| format!("the character's ragdoll: {error}"))
}

/// A character's mesh's cooked body (M7 I2), loaded for as long as this is kept: where its ragdolls' limits and masses
/// come from, and what it joins a group with. The stage and a game load it by this alone, so neither a fight nor its
/// kinds of enemy know what a body is.
#[derive(Clone, Default)]
pub struct MeshBody(Option<Handle<Physique>>);

impl MeshBody {
    /// Loads the body cooked for `mesh`, if there is one: only a humanoid's has one.
    pub fn load(
        mesh: AssetId,
        content: &mut Content,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Self, AppInitError> {
        Self::asked(mesh, content, |content, id| content.hold(id, renderer, gpu))
    }

    /// The same, asked for as `ask` does.
    pub(crate) fn asked<E>(
        mesh: AssetId,
        content: &mut Content,
        ask: impl FnOnce(&mut Content, AssetId) -> Result<Handle<Physique>, E>,
    ) -> Result<Self, E> {
        let id = Physique::id(mesh);
        content.contains(id).then(|| ask(content, id)).transpose().map(Self)
    }

    /// What's loaded, if the cook made any.
    pub(crate) fn handle(&self) -> Option<&Handle<Physique>> {
        self.0.as_ref()
    }

    /// `body`, loaded already.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn of(body: Handle<Physique>) -> Self {
        Self(Some(body))
    }

    /// The version it's at: a new one means hot reload replaced it. Allocates nothing.
    #[must_use]
    pub fn version(&self, content: &Content) -> u32 {
        self.0.as_ref().map_or(0, |body| content.version_of(body))
    }

    /// Its limits on the mesh's skeleton, by [`Self::body`]. A mesh that no body was cooked for is an error: ask only for a
    /// character with a ragdoll. A kind's ragdolls share one.
    pub fn limits(
        &self,
        skeleton: &Handle<Skeleton>,
        content: &Content,
    ) -> Result<Option<BodyLimits>, String> {
        if self.0.is_none() {
            return Err("its mesh cooked no body profile".to_owned());
        }
        Ok(self.body(skeleton, content)?.map(BodyLimits))
    }

    /// The body on the mesh's skeleton, for a character that may [take hold](crate::Scene::hold) of others, or none if the
    /// cook made none. A body made for another version of the skeleton is an error, and so is one that isn't loaded.
    /// Allocates.
    pub fn body(&self, skeleton: &Handle<Skeleton>, content: &Content) -> Result<Option<Arc<Body>>, String> {
        let Some(body) = &self.0 else { return Ok(None) };
        let (Some(body), Some(joints)) = (content.read(body), content.read(skeleton)) else {
            return Err("its body profile or its skeleton isn't loaded".to_owned());
        };
        body_on(body.to_native(), skeleton.id(), joints)
            .map(|body| body.map(Arc::new))
            .map_err(|error| format!("the character's body: {error}"))
    }
}

/// How far a character's joints go and what its parts weigh, by its body ([`MeshBody::limits`]): what a
/// [`RagdollDriver`] is held to.
#[derive(Clone, Debug)]
pub struct BodyLimits(Arc<Body>);

impl From<Body> for BodyLimits {
    fn from(body: Body) -> Self {
        Self(Arc::new(body))
    }
}

/// A heavy-hit reaction to hold on a powered ragdoll (M6 A12, [`RagdollDriver::ask_powered`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoweredReaction {
    /// The playing of the move it holds ([`CombatInput::serial`]): another playing hands the pose back.
    pub serial: u32,
    /// Where in its move it lands, in ticks, for a move that does (a knockdown's `body_land` cue): its
    /// anchor, else the blow at its first tick.
    pub lands: Option<f64>,
    /// The blow, as [`Ragdoll::strike`] takes it.
    pub strike: RagdollThrow,
    /// The drives, the counts and the hand-back.
    pub reactions: RagdollReactions,
}

/// What powered reactions did since [`RagdollDriver::take_powered`], for the counters (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PoweredEvents {
    /// A reaction started.
    pub started: bool,
    /// Back on its pose, in ticks of its move after its anchor.
    pub back: Option<f64>,
    /// Its count ran out before it was back.
    pub late: bool,
    /// Its move ended, another started, or a fall took it, before it had handed the pose back.
    pub forced: bool,
    /// It handed the pose back, its slot with it.
    pub handed_back: bool,
}

/// Where a powered reaction is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// The drives hold it.
    Driving,
    /// Handing the pose back, from this tick of its move.
    HandingBack(f64),
}

/// A powered reaction under way.
#[derive(Clone, Copy, Debug)]
struct Powered {
    reaction: PoweredReaction,
    phase: Phase,
    /// Last weight of the graph pose in the blend back from the fall.
    shown: f32,
}

/// When a character was posed, in ticks on its own clock, and where it stood then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PosedAt {
    pub(crate) ticks: f64,
    pub(crate) root: Mat4,
}

/// How long how a character moved says how it moves, in ticks of its clock: a quarter of a second. Whoever's posed at
/// all is posed oftener: at 15 frames a second, every fourth tick in the farthest band
/// ([`AnimLevels`](crate::anim_levels::AnimLevels)), its last two poses are under 12 ticks old. Older than this it was
/// held in between, out of sight, and has stopped or turned since for all anyone here knows.
const MOTION_LASTS: f64 = 15.0;

/// How a character moved before its drop: two of its poses, with the time and the place of each.
struct Motion {
    before: Vec<Transform>,
    last: Vec<Transform>,
    /// When and where `before` and `last` were: `None` for a character that starts still, since nothing is known of
    /// it before, or it has jumped.
    at: Option<(PosedAt, PosedAt)>,
}

impl Motion {
    /// Turns `before` into the pose that far back from `now`, had the character moved to `now` as it did to `last`,
    /// and says how long before it was, in seconds, and where the character stood, for one at `root` now.
    fn up_to(&mut self, now: &[Transform], root: &Mat4) -> (f32, Mat4) {
        let Some((before, last)) = self.at else { return (0.0, *root) };
        for ((before, last), now) in self.before.iter_mut().zip(&self.last).zip(now) {
            // To the bit where the two are the same pose, as a clip's are.
            if last != now {
                before.translation += now.translation - last.translation;
                let turned = quat_mul(before.rotation, quat_conjugate(last.rotation));
                before.rotation = quat_normalize(quat_mul(turned, now.rotation));
            }
        }
        let seconds = ((last.ticks - before.ticks) / f64::from(TICK_HZ)) as f32;
        if last.root == *root {
            return (seconds, before.root);
        }
        // Its travel and its turn apart: the turn is about the character, wherever it has got to.
        let mut stood = before.root * last.root.inverse() * *root;
        stood.w_axis = root.w_axis + (before.root.w_axis - last.root.w_axis);
        (seconds, stood)
    }
}

/// A ragdoll asked for and not yet started.
#[derive(Clone, Copy, Debug)]
enum Ask {
    Fall(RagdollThrow),
    Powered(PoweredReaction),
}

/// A character's ragdoll: see the [module docs](self).
pub struct RagdollDriver {
    ragdoll: Ragdoll,
    ground: RagdollGround,
    /// The box its ground was gathered over, as that was then: `None` before the first.
    gathered: Option<Seen>,
    /// How it was close round the ragdoll as that fell asleep.
    lying: Option<Seen>,
    slot: Option<RagdollSlot>,
    /// A drop or a powered reaction asked for and not yet started: it starts on the next frame its clip
    /// or graph is evaluated.
    asked: Option<Ask>,
    /// The powered reaction it holds (M6 A12), and what powered reactions did since they were last taken.
    powered: Option<Powered>,
    events: PoweredEvents,
    /// Scratch: the graph's pose, the drives' target, while a powered reaction holds.
    target: Vec<Transform>,
    /// The time its clock last read, in ticks, while it holds a slot.
    seen: f64,
    /// How it moved before a drop, which sets off with it.
    motion: Motion,
    /// Where the character stood when the pose was last written, so a sleeping ragdoll is placed again
    /// when the character's transform moves.
    drawn_at: Mat4,
    /// A drop ended in the air or gone to NaN since [`Self::take_lost`], its slot given back.
    lost: bool,
}

impl RagdollDriver {
    /// A ragdoll of `profile` for a character posed as `pose` is, held to `limits`. Allocates; nothing after it does.
    pub fn new(profile: &RagdollProfile, limits: BodyLimits, pose: &CharacterPose) -> Result<Self, String> {
        let ragdoll = Ragdoll::new(profile, limits.0, pose)
            .map_err(|error| format!("the character's ragdoll: {error}"))?;
        Ok(Self {
            ragdoll,
            ground: RagdollGround::new(),
            gathered: None,
            lying: None,
            slot: None,
            asked: None,
            powered: None,
            events: PoweredEvents::default(),
            target: pose.rest().to_vec(),
            seen: 0.0,
            motion: Motion { before: pose.rest().to_vec(), last: pose.rest().to_vec(), at: None },
            drawn_at: Mat4::IDENTITY,
            lost: false,
        })
    }

    /// A ragdoll of the profile cooked for the character's skeleton ([`cooked_profile`]), held to its `limits`, or `None`
    /// where the cook made no profile or no body.
    pub fn cooked(
        cooked: &ArchivedCookedRagdoll,
        limits: Option<BodyLimits>,
        pose: &CharacterPose,
    ) -> Result<Option<Self>, String> {
        let (Some(profile), Some(limits)) = (cooked_profile(cooked, pose)?, limits) else { return Ok(None) };
        Self::new(&profile, limits, pose).map(Some)
    }

    /// Asks for a drop on the next frame the character's clip is evaluated (or, posed by a graph, the next
    /// with time passing), moving as its pose moves and thrown by `throw` besides; or, while it holds the
    /// pose already, throws it at once (a second blow on a falling body), waking it if it slept. A powered
    /// reaction it holds falls from where its body is, as it moves (M6 A12), forced; one asked and not yet
    /// started becomes this drop, its slot kept.
    pub fn ask(&mut self, throw: RagdollThrow) {
        if self.is_active() {
            if self.powered.take().is_some() {
                self.events.forced = true;
            }
            self.ragdoll.throw(throw.velocity, throw.spin);
        } else {
            self.asked = Some(Ask::Fall(throw));
        }
    }

    /// Asks for a powered heavy-hit reaction (M6 A12) on the next frame its graph is evaluated with time
    /// passing, as a drop is asked for; or, while one holds the pose, strikes it again for this playing of
    /// its move, the drives holding it anew. A drop holding the pose or asked for keeps it: a fall is not
    /// pulled back up.
    pub fn ask_powered(&mut self, reaction: PoweredReaction) {
        match (&mut self.powered, self.asked) {
            (Some(powered), None) if self.slot.is_some() => {
                self.ragdoll.strike(reaction.strike.velocity, reaction.strike.spin);
                powered.reaction = reaction;
                powered.phase = Phase::Driving;
            }
            (None, None) if self.slot.is_none() => self.asked = Some(Ask::Powered(reaction)),
            (None, Some(Ask::Powered(_))) => self.asked = Some(Ask::Powered(reaction)),
            _ => {}
        }
    }

    /// Whether it holds or waits to start a powered reaction (M6 A12).
    pub fn is_powered(&self) -> bool {
        self.powered.is_some() || matches!(self.asked, Some(Ask::Powered(_)))
    }

    /// What powered reactions did since the last call, which starts them again.
    pub fn take_powered(&mut self) -> PoweredEvents {
        std::mem::take(&mut self.events)
    }

    /// Hands a powered reaction's pose back at once (a fall wanting its slot, M6 A12), counted forced, and
    /// its slot to `slots`.
    pub fn yield_powered(&mut self, slots: &mut RagdollSlots) {
        if self.is_powered() {
            self.events.forced = true;
        }
        self.release(slots);
    }

    /// [`Self::take_slot`] for a character that plays a clip. A powered reaction is the graph path's alone, driven
    /// toward its pose: a clip's frame never holds one, nor its slot.
    pub(crate) fn take_slot_under_a_clip(&mut self, slots: &mut RagdollSlots) {
        if self.is_powered() {
            self.release(slots);
        } else {
            self.take_slot(slots);
        }
    }

    /// Takes a slot from `slots` for the drop asked for, on the thread that owns them, before the frame
    /// that starts it: whether it holds one. Past the cap the request is refused, counted and forgotten,
    /// and the character keeps its authored motion. Allocates nothing.
    pub fn take_slot(&mut self, slots: &mut RagdollSlots) -> bool {
        if self.asked.is_some() && self.slot.is_none() {
            match slots.take() {
                Some(slot) => self.slot = Some(slot),
                None => self.asked = None,
            }
        }
        self.slot.is_some()
    }

    /// Whether it holds the pose: started, with a slot.
    pub fn is_active(&self) -> bool {
        self.slot.is_some() && self.asked.is_none()
    }

    /// Whether a drop holds its slot and waits for a frame with time passing to start.
    pub fn waits(&self) -> bool {
        self.slot.is_some() && self.asked.is_some()
    }

    /// Whether a drop ended in the air, or with its pose gone to NaN, since the last call: its slot is back
    /// already, and whoever counts the stage's ragdolls counts it ([`RagdollSlots::note_lost`]).
    pub fn take_lost(&mut self) -> bool {
        std::mem::take(&mut self.lost)
    }

    /// Whether it has work this frame, the character standing at `world_from_model` on `ground`: a drop asked for,
    /// or a slot held and awake, or asleep with the character moved since its pose was written or the ground close
    /// round it changed.
    pub fn is_due(&self, world_from_model: &Mat4, ground: &Ground) -> bool {
        self.asked.is_some()
            || (self.is_active()
                && (!self.ragdoll.is_asleep()
                    || self.drawn_at != *world_from_model
                    || self.is_stirred(ground)))
    }

    /// Whether `ground` close round it has changed since it fell asleep.
    fn is_stirred(&self, ground: &Ground) -> bool {
        self.ragdoll.is_asleep() && self.lying.is_some_and(|seen| ground.moved_since(&seen))
    }

    /// Wakes it if what it lies on or against has changed. Scenery changed somewhere else leaves it asleep, whatever
    /// props moved out there meanwhile.
    ///
    /// One that slid as it fell can lie at the edge of the box it gathered, so what's close reaches out of that, and
    /// this gathers over both. What merely stands in the strip between them wasn't gathered before either. So it
    /// wakes such a sleeper too, once, when anything close changes, and that then settles where it lay.
    fn stir(&mut self, ground: &Ground) {
        if self.is_stirred(ground)
            && let Some((low, high)) = self.gathered.map(|seen| seen.bounds())
        {
            let close = self.look_close(ground);
            let (close_low, close_high) = close.bounds();
            let (low, high) = (low.min(close_low), high.max(close_high));
            self.gathered = Some(gather_ground(ground, low, high, &mut self.ground).1);
            self.ragdoll.wake_on(&self.ground, close.bounds());
            self.lying = Some(close);
        }
    }

    fn look_close(&self, ground: &Ground) -> Seen {
        let (low, high) = self.ragdoll.bounds();
        ground.look(Purpose::Fall, low - WAKE_ROOM, high + WAKE_ROOM)
    }

    pub fn ragdoll(&self) -> &Ragdoll {
        &self.ragdoll
    }

    /// Hands its pose back to its clip, and its slot to `slots`, and forgets a drop asked for and how the
    /// character moved (a fight's pooled ragdoll drops another fighter next).
    pub fn release(&mut self, slots: &mut RagdollSlots) {
        self.asked = None;
        if self.powered.take().is_some() {
            self.ragdoll.let_loose();
        }
        self.motion.at = None;
        if let Some(slot) = self.slot.take() {
            slots.give_back(slot);
        }
    }

    /// Keeps how the character moved, for a drop that waits to start on a frame at `now` on its clock: when and
    /// where two of its poses were, the earlier first, and their joints, which `write` copies in, in that order.
    /// Without them, or if either is over [`MOTION_LASTS`] old or yet to come, it starts still. Allocates nothing.
    pub(crate) fn keep_motion(
        &mut self,
        now: f64,
        at: Option<(PosedAt, PosedAt)>,
        write: impl FnOnce(&mut [Transform], &mut [Transform]),
    ) {
        if self.waits() {
            write(&mut self.motion.before, &mut self.motion.last);
            let lately = now - MOTION_LASTS..=now;
            let moves = |(before, last): &(PosedAt, PosedAt)| {
                before.ticks < last.ticks && lately.contains(&before.ticks) && lately.contains(&last.ticks)
            };
            self.motion.at = at.filter(moves);
        }
    }

    /// A frame of a character its graph or its clip poses (M6 A11), `ticks` on its clock, standing at
    /// `world_from_model` on `ground`, after that made its pose (`evaluated` if it made one) or in its place while
    /// the ragdoll holds the pose. A drop holding its slot starts here from this frame's pose, moving as
    /// [`Self::keep_motion`] was told the character did, its travel carried into the fall; then it steps.
    /// A lost drop gives its slot back and says so ([`Self::take_lost`]), and the graph or clip has the pose
    /// again. Returns whether it wrote the pose, which then needs finishing, and what the ragdoll did. It
    /// never touches the stage's slots, so a job may run it. Allocates nothing.
    ///
    /// A powered reaction (M6 A12, [`Self::ask_powered`]) reads `combat`, what the graph played this frame:
    /// the graph evaluates every frame one holds, and the pose it made is the drives' target, which the
    /// ragdoll's pose replaces (see the [module docs](self)).
    pub fn frame_posed(
        &mut self,
        pose: &mut CharacterPose,
        (evaluated, combat): (bool, Option<CombatInput>),
        ticks: f64,
        (world_from_model, ground): (&Mat4, &Ground),
        quality: RagdollQuality,
    ) -> (bool, RagdollWork) {
        if let Some(ask) = self.asked.filter(|_| self.slot.is_some()) {
            let (seconds, placed_before) = self.motion.up_to(pose.locals(), world_from_model);
            self.asked = None;
            match ask {
                Ask::Fall(throw) => {
                    let places = (world_from_model, &placed_before);
                    self.start(pose, throw, seconds, ticks, places, ground);
                    return (true, RagdollWork::default());
                }
                // Its move was gone by its first frame: nothing to hold, the slot goes back.
                Ask::Powered(reaction) if combat.map(|combat| combat.serial) != Some(reaction.serial) => {
                    self.events.forced = true;
                    self.hand_back();
                }
                // It starts on the graph's own pose of this frame, which stays this frame's.
                Ask::Powered(reaction) => {
                    let places = (world_from_model, &placed_before);
                    self.start_powered(pose, reaction, seconds, ticks, places, ground);
                }
            }
            return (false, RagdollWork::default());
        }
        if !self.is_active() {
            return (false, RagdollWork::default());
        }
        if self.powered.is_some() {
            return self.frame_powered(pose, (evaluated, combat), ticks, (world_from_model, ground), quality);
        }
        self.step(pose, ticks, (world_from_model, ground), quality)
    }

    /// Starts a powered reaction from the graph's pose and the one kept before it, `seconds` earlier with the
    /// character placed at `placed_before`, struck by its blow.
    fn start_powered(
        &mut self,
        pose: &CharacterPose,
        reaction: PoweredReaction,
        seconds: f32,
        ticks: f64,
        (world_from_model, placed_before): (&Mat4, &Mat4),
        ground: &Ground,
    ) {
        let drives = reaction.reactions.drives();
        let moving = (pose.locals(), &self.motion.before[..], seconds);
        self.ragdoll.start_powered(moving, world_from_model, placed_before, drives);
        self.ragdoll.strike(reaction.strike.velocity, reaction.strike.spin);
        self.powered = Some(Powered { reaction, phase: Phase::Driving, shown: 0.0 });
        self.events.started = true;
        self.seen = ticks;
        self.target.copy_from_slice(pose.locals());
        let (low, high) = self.ragdoll.swept_bounds(MAX_FRAME_SECONDS);
        if low.is_finite() && high.is_finite() {
            self.gather(ground, low, high);
        }
        self.drawn_at = *world_from_model;
    }

    /// A frame of the powered reaction it holds, after the graph's: hands the pose back if its move is gone;
    /// else drives toward the graph's pose, steps, writes the ragdoll's pose over it (blended back toward it
    /// while handing back), and judges whether it is back.
    fn frame_powered(
        &mut self,
        pose: &mut CharacterPose,
        (evaluated, combat): (bool, Option<CombatInput>),
        ticks: f64,
        (world_from_model, ground): (&Mat4, &Ground),
        quality: RagdollQuality,
    ) -> (bool, RagdollWork) {
        let Some(Powered { reaction, phase, shown: previous }) = self.powered else {
            return (false, RagdollWork::default());
        };
        let held = combat.filter(|combat| combat.serial == reaction.serial);
        let Some(position) = held.map(|combat| combat.position) else {
            // Its move ended or another started: the graph's pose is this frame's, and the slot goes back.
            self.events.forced = true;
            self.hand_back();
            return (false, RagdollWork::default());
        };
        if evaluated {
            self.target.copy_from_slice(pose.locals());
        }
        self.ragdoll.drive_toward(&self.target, world_from_model);
        let seconds = ((ticks - self.seen) / f64::from(TICK_HZ)) as f32;
        self.seen = ticks;
        let mut work = RagdollWork::default();
        if seconds > 0.0 {
            let (low, high) = self.ragdoll.swept_bounds(seconds);
            if !(low.is_finite() && high.is_finite() && self.ragdoll.is_started()) {
                // Gone to NaN, or never started for its size: ended as a lost drop is, the graph's pose shown.
                self.powered = None;
                self.lose();
                pose.locals_mut().copy_from_slice(&self.target);
                return (true, work);
            }
            self.keep_gathered(ground, low, high);
            work = self.ragdoll.update(seconds, &self.ground, quality);
        }
        let reactions = &reaction.reactions;
        let timing = reactions.timing(reaction.lands.is_some());
        let since = position - reaction.lands.unwrap_or(0.0);
        let phase = match phase {
            Phase::Driving => {
                // Nothing has moved on a frame that no time passed on, whatever has struck it or its pose since.
                if work.stepped && since >= f64::from(timing.least) && self.ragdoll.is_back(reactions) {
                    self.events.back = Some(since);
                    Phase::HandingBack(position)
                } else if since >= f64::from(timing.count) {
                    self.events.late = true;
                    Phase::HandingBack(position)
                } else {
                    Phase::Driving
                }
            }
            handing => handing,
        };
        let shown = match phase {
            Phase::Driving => 0.0,
            Phase::HandingBack(from) => ((position - from) / f64::from(reactions.hand_back)) as f32,
        };
        if shown >= 1.0 {
            // Handed back whole: the graph's pose, as it made it.
            self.hand_back();
            pose.locals_mut().copy_from_slice(&self.target);
            return (true, work);
        }
        self.powered = Some(Powered { reaction, phase, shown });
        // A graph evaluation overwrote the pose even on a frozen clock. Without one, a stationary
        // reaction already draws the right pose unless its blend or placement changed.
        if !evaluated && !work.stepped && previous == shown && self.drawn_at == *world_from_model {
            return (false, work);
        }
        self.ragdoll.place_at(world_from_model);
        self.ragdoll.write_pose(pose.locals_mut());
        if shown > 0.0 {
            for (local, target) in pose.locals_mut().iter_mut().zip(&self.target) {
                local.translation += (target.translation - local.translation) * shown;
                local.rotation = quat_nlerp(local.rotation, target.rotation, shown);
            }
        }
        self.drawn_at = *world_from_model;
        (true, work)
    }

    /// Ends the powered reaction it holds: its slot goes back, and the graph has the pose.
    fn hand_back(&mut self) {
        self.powered = None;
        // The solver's drives end with it: nothing steps it again until the next start.
        self.ragdoll.let_loose();
        self.slot = None;
        self.events.handed_back = true;
    }

    /// Starts the drop from `pose` and the pose kept before it, `seconds` earlier with the character
    /// placed at `placed_before`, thrown by `throw`, and writes the pose's locals as its bodies lie.
    fn start(
        &mut self,
        pose: &mut CharacterPose,
        throw: RagdollThrow,
        seconds: f32,
        ticks: f64,
        (world_from_model, placed_before): (&Mat4, &Mat4),
        ground: &Ground,
    ) {
        let before = &self.motion.before;
        self.ragdoll.start_moving(pose.locals(), before, seconds, world_from_model, placed_before);
        self.ragdoll.throw(throw.velocity, throw.spin);
        self.seen = ticks;
        let (low, high) = self.ragdoll.swept_bounds(MAX_FRAME_SECONDS);
        if low.is_finite() && high.is_finite() {
            self.gather(ground, low, high);
        }
        self.ragdoll.write_pose(pose.locals_mut());
        self.drawn_at = *world_from_model;
    }

    /// Steps the ragdoll that holds the pose over the frame to `ticks` and writes the pose's locals as its
    /// bodies lie, on frames it moved or the character's transform did.
    fn step(
        &mut self,
        pose: &mut CharacterPose,
        ticks: f64,
        (world_from_model, ground): (&Mat4, &Ground),
        quality: RagdollQuality,
    ) -> (bool, RagdollWork) {
        if !self.is_active() {
            return (false, RagdollWork::default());
        }
        let seconds = ((ticks - self.seen) / TICK_HZ as f64) as f32;
        self.seen = ticks;
        let mut work = RagdollWork::default();
        self.stir(ground);
        if !self.ragdoll.is_asleep() {
            // All the frame can reach, its bodies' travel included, or a fall steps into ground it
            // never gathered. A pose gone to NaN steps nothing and is ended as a lost drop is, and so is one the
            // solver didn't start.
            let (low, high) = self.ragdoll.swept_bounds(seconds);
            if !(low.is_finite() && high.is_finite() && self.ragdoll.is_started()) {
                self.lose();
                return (false, work);
            }
            self.keep_gathered(ground, low, high);
            work = self.ragdoll.update(seconds, &self.ground, quality);
            if self.ragdoll.seconds_aloft() >= LOST_AFTER {
                // Falling past everything: the slot goes back, and the clip or graph has the pose again.
                self.lose();
                return (false, work);
            }
            if work.slept {
                self.lying = Some(self.look_close(ground));
            }
        }
        let wrote = work.stepped || self.drawn_at != *world_from_model;
        if wrote {
            // Against where the character is drawn now, so the pose stays where its bodies lie.
            self.ragdoll.place_at(world_from_model);
            self.ragdoll.write_pose(pose.locals_mut());
            self.drawn_at = *world_from_model;
        }
        (wrote, work)
    }

    /// Ends a lost drop: its slot goes back at once (dropping it does), counted when taken.
    fn lose(&mut self) {
        self.asked = None;
        self.slot = None;
        self.lost = true;
    }

    /// Gathers again if the box from `low` to `high`, all this frame can reach, leaves what it last gathered, or if
    /// that has changed since.
    fn keep_gathered(&mut self, ground: &Ground, low: Vec3, high: Vec3) {
        let holds = |seen: Seen| {
            let (from, to) = seen.bounds();
            low.cmpge(from).all() && high.cmple(to).all() && !ground.moved_since(&seen)
        };
        if !self.gathered.is_some_and(holds) {
            self.gather(ground, low, high);
        }
    }

    /// Gathers `ground` round the box from `low` to `high` (all a frame can reach), with room to fall.
    fn gather(&mut self, ground: &Ground, low: Vec3, high: Vec3) {
        let room = Vec3::splat(GATHER_ROOM);
        self.gathered = Some(gather_ground(ground, low - room, high + room, &mut self.ground).1);
    }
}

impl std::fmt::Debug for RagdollDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RagdollDriver")
            .field("active", &self.is_active())
            .field("asleep", &self.ragdoll.is_asleep())
            .field("ground", &self.ground.shapes().len())
            .finish_non_exhaustive()
    }
}

/// What the look-dev character falls onto (`--ragdoll-drop`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RagdollBed {
    /// The square's paving, tipping back.
    #[default]
    Floor,
    /// IK's step under its left foot, tipping toward it.
    Step,
    /// A wall behind it, thrown back against it.
    Wall,
}

/// The wall behind the character: its half extents and its middle.
const WALL_HALF: Vec3 = Vec3::new(3.0, 1.25, 0.2);
const WALL_MIDDLE: Vec3 = Vec3::new(0.0, 1.25, -0.75);

impl RagdollBed {
    pub const ALL: [Self; 3] = [Self::Floor, Self::Step, Self::Wall];

    pub fn name(self) -> &'static str {
        match self {
            Self::Floor => "floor",
            Self::Step => "step",
            Self::Wall => "wall",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|bed| bed.name() == name)
    }

    /// IK's bed under it.
    fn ik(self) -> IkGround {
        if self == Self::Step { IkGround::Step } else { IkGround::Flat }
    }

    /// Its colliders: IK's paving and step, and the wall.
    pub(crate) fn world(self) -> PhysicsWorld {
        let mut colliders: Vec<StaticCollider> = self.ik().world().statics().map(collider_of).collect();
        if self == Self::Wall {
            colliders.push(StaticCollider {
                id: sapphire_physics::ColliderId(colliders.len() as u32),
                shape: StaticShape::Convex(Shape::Box { half_extents: WALL_HALF }),
                pose: Pose::at(WALL_MIDDLE),
                memberships: Group::World.mask(),
            });
        }
        PhysicsWorld::new(colliders, 0).expect("the test bed's colliders are valid")
    }

    /// Where the stage's stone box goes for each block: IK's, and the wall.
    pub(crate) fn blocks(self) -> Vec<Mat4> {
        let mut blocks = self.ik().blocks();
        if self == Self::Wall {
            let base = WALL_MIDDLE - Vec3::Y * WALL_HALF.y;
            blocks.push(Mat4::from_scale_rotation_translation(WALL_HALF * 2.0, Quat::IDENTITY, base));
        }
        blocks
    }

    /// How the character is thrown as it drops: tipped back on the paving, toward the step, back against
    /// the wall.
    pub fn throw(self) -> RagdollThrow {
        match self {
            Self::Floor => RagdollThrow { velocity: Vec3::new(0.0, 0.0, -1.0), spin: Vec3::X * -1.5 },
            Self::Step => RagdollThrow { velocity: Vec3::new(1.2, 0.0, 0.0), spin: Vec3::Z * -1.5 },
            Self::Wall => RagdollThrow { velocity: Vec3::new(0.0, 1.0, -3.0), spin: Vec3::X * -2.0 },
        }
    }
}

/// A static collider as a world is built from, from how a world holds it: the test bed's are boxes.
fn collider_of(view: StaticView<'_>) -> StaticCollider {
    let StaticGeometryView::Convex(shape) = view.geometry else {
        unreachable!("IK's test bed is boxes");
    };
    StaticCollider {
        id: view.id,
        shape: StaticShape::Convex(shape),
        pose: view.pose,
        memberships: view.memberships,
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::ragdoll::{CookedBody, CookedRagdoll, CookedShape};
    use sapphire_assets::skeleton::{Joint, JointTransform, Skeleton};

    use super::*;

    /// The cook's none (no bodies) reads as no profile, so a kind with one plays its authored defeat and
    /// nothing warns at run time; a profile that doesn't fit the pose's joints is still an error. So does a good profile
    /// whose mesh the cook made no body for.
    #[test]
    fn the_cooks_none_reads_as_no_profile_and_only_a_damaged_one_fails() {
        let joints = [Joint { name: "hips".to_owned(), parent: None, rest: JointTransform::IDENTITY }];
        let skeleton = Skeleton::new(&joints).to_cooked().expect("cooks");
        let pose = CharacterPose::new(Skeleton::read(&skeleton).expect("reads"), &[], &[], Vec::new());
        let none = CookedRagdoll::default().to_cooked().expect("cooks");
        let none = CookedRagdoll::read(&none).expect("the cook's none reads");
        assert!(cooked_profile(none, &pose).expect("not an error").is_none());
        let bone = |parent| Joint { name: String::new(), parent, rest: JointTransform::IDENTITY };
        let (_, body) = crate::limbed::limbed([None, Some(0), Some(1)].map(bone).into());
        for limits in [None, Some(body.into())] {
            let driver = RagdollDriver::cooked(none, limits, &pose);
            assert!(driver.expect("not an error").is_none());
        }
        let one_body = |joint| CookedRagdoll {
            bodies: vec![CookedBody {
                joint,
                shape: CookedShape::Capsule { half_height: 0.1, radius: 0.05 },
                offset: [0.0; 3],
                turn: [0.0, 0.0, 0.0, 1.0],
            }],
            joints: Vec::new(),
        };
        let good = one_body(0).to_cooked().expect("cooks");
        let good = CookedRagdoll::read(&good).expect("a profile of one body");
        assert!(cooked_profile(good, &pose).expect("it fits").is_some());
        let bodiless = RagdollDriver::cooked(good, None, &pose).expect("not an error");
        assert!(bodiless.is_none(), "nothing says how far its joints go");
        let past = one_body(5).to_cooked().expect("cooks");
        let past = CookedRagdoll::read(&past).expect("its bytes are sound by themselves");
        let error = cooked_profile(past, &pose).expect_err("a body on a joint the pose hasn't");
        assert!(error.starts_with("the character's ragdoll: "), "{error}");
    }

    #[test]
    fn caps_hold_on_every_tier() {
        for (tier, cap) in [
            (TierId::DesktopHigh, 4),
            (TierId::DesktopLow, 2),
            (TierId::MobileHigh, 2),
            (TierId::MobileLow, 1),
        ] {
            assert_eq!(ragdoll_cap(tier), cap);
            let mut slots = RagdollSlots::new(ragdoll_cap(tier));
            let held: Vec<RagdollSlot> = (0..cap + 3).filter_map(|_| slots.take()).collect();
            assert_eq!((held.len() as u32, slots.held(), slots.take_refused()), (cap, cap, 3), "{tier:?}");
            assert_eq!(slots.take_refused(), 0, "a count taken starts again");
            let mut held = held.into_iter();
            slots.give_back(held.next().expect("one held"));
            let again = slots.take().expect("room for one once one is given back");
            assert!(slots.take().is_none(), "{tier:?}: past the cap again");
            for slot in held.chain([again]) {
                slots.give_back(slot);
            }
            assert_eq!(slots.held(), 0);
        }
    }

    #[test]
    fn a_lower_cap_lets_those_held_play_on_and_refuses_the_rest() {
        let mut slots = RagdollSlots::new(4);
        let held: Vec<_> = (0..4).filter_map(|_| slots.take()).collect();
        slots.set_cap(1);
        assert_eq!(slots.held(), 4);
        assert!(slots.take().is_none());
        for slot in held {
            slots.give_back(slot);
        }
        let one = slots.take().expect("under the cap");
        assert!(slots.take().is_none());
        slots.give_back(one);
    }

    #[test]
    fn a_slot_dropped_anywhere_is_given_back() {
        let mut slots = RagdollSlots::new(1);
        // Kept in something that goes away (a player removed or despawned, its driver with it).
        let kept = vec![slots.take().expect("room")];
        assert!(slots.take().is_none());
        drop(kept);
        assert_eq!(slots.held(), 0);
        assert!(slots.take().is_some(), "room again once the holder is gone");
    }

    /// A terrain zone's ground (M6 W12b): one field, 8 by 8 squares a metre apart, rising along X, set 10 m
    /// out along X, with a hole two squares from the box gathered. The gather takes the squares the box
    /// reaches as two triangles each, facing up, and leaves the hole out.
    #[test]
    fn the_ground_gathered_takes_a_terrains_squares_and_leaves_its_holes() {
        let (columns, rows) = (9_u32, 9_u32);
        let heights = (0..rows).flat_map(|_| (0..columns).map(|i| (i * 2_000) as u16)).collect();
        let mut holes = vec![0_u32; sapphire_physics::HeightField::hole_words(columns, rows)];
        // The square at (4, 2): two squares along -Z from the box's.
        let hole = 2 * (columns - 1) + 4;
        holes[hole as usize / 32] |= 1 << (hole % 32);
        let field = sapphire_physics::HeightField {
            spacing: 1.0,
            columns,
            rows,
            height_min: 0.0,
            height_max: 2.0,
            heights,
            holes: holes.into(),
        };
        let world = PhysicsWorld::new(
            vec![StaticCollider {
                id: sapphire_physics::ColliderId(0),
                shape: StaticShape::HeightField(field.clone()),
                pose: Pose::at(Vec3::new(10.0, 0.0, 0.0)),
                memberships: Group::World.mask(),
            }],
            0,
        )
        .expect("a valid field");
        let scenery = Ground::on(&world);
        let mut ground = RagdollGround::new();
        // Over squares 3 to 5 along X and 3 to 5 along Z, and high enough to meet them all.
        gather_ground(&scenery, Vec3::new(13.5, -1.0, 3.5), Vec3::new(15.5, 3.0, 5.5), &mut ground);
        assert_eq!((ground.shapes().len(), ground.dropped()), (18, 0), "nine squares, two triangles each");
        for shape in ground.shapes() {
            let RagdollShape::Triangle { a, b, c } = *shape else { panic!("{shape:?}") };
            assert!((b - a).cross(c - a).y > 0.0, "faces up: {shape:?}");
            assert!(a.x >= 13.0 && c.x <= 16.0 && a.z >= 3.0 && b.z <= 6.0, "{shape:?}");
        }
        // Reaching the hole's row too: its square is left out.
        gather_ground(&scenery, Vec3::new(13.5, -1.0, 2.5), Vec3::new(15.5, 3.0, 5.5), &mut ground);
        assert_eq!(ground.shapes().len(), 2 * (12 - 1), "twelve squares, one a hole");
        assert!(field.square(4, 2).is_none());
    }

    #[test]
    fn the_ground_gathered_is_the_scenery_near_the_box() {
        let scenery = Ground::on(&RagdollBed::Wall.world());
        let mut ground = RagdollGround::new();
        gather_ground(&scenery, Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 1.0), &mut ground);
        // The paving and the wall; nothing else is there.
        assert_eq!(ground.shapes().len(), 2, "{:?}", ground.shapes());
        assert!(ground.shapes().iter().any(|shape| matches!(
            shape,
            RagdollShape::Box { center, .. } if (*center - WALL_MIDDLE).length() < 1e-6
        )));
        gather_ground(&scenery, Vec3::new(10.0, 3.0, 10.0), Vec3::new(11.0, 4.0, 11.0), &mut ground);
        assert!(ground.shapes().is_empty(), "nothing up in the air");
    }

    /// A zone-sized mixed world: a 20 by 20 grid of statics 4 m apart (turned boxes, spheres, capsules, two-
    /// triangle mesh ramps, and every seventh a camera blocker the ragdolls never meet), over one terrain
    /// 80 m square: 401 statics.
    fn mixed_world() -> PhysicsWorld {
        let mut colliders = Vec::new();
        for k in 0..400_u32 {
            let at = Vec3::new((k % 20) as f32 * 4.0 - 38.0, 0.6, (k / 20) as f32 * 4.0 - 38.0);
            let shape = match k % 4 {
                0 => StaticShape::Convex(Shape::Box { half_extents: Vec3::new(0.8, 0.6, 0.5) }),
                1 => StaticShape::Convex(Shape::Sphere { radius: 0.7 }),
                2 => StaticShape::Convex(Shape::Capsule { half_height: 0.5, radius: 0.3 }),
                _ => StaticShape::Mesh {
                    vertices: vec![
                        Vec3::new(-1.0, -0.6, -1.0),
                        Vec3::new(-1.0, -0.6, 1.0),
                        Vec3::new(1.0, 0.4, 1.0),
                        Vec3::new(1.0, 0.4, -1.0),
                    ],
                    indices: vec![[0, 1, 2], [0, 2, 3]],
                },
            };
            let memberships = if k % 7 == 0 { Group::CameraBlocker.mask() } else { Group::World.mask() };
            let turn = Quat::from_rotation_y(k as f32 * 0.3);
            colliders.push(StaticCollider {
                id: sapphire_physics::ColliderId(k + 1),
                shape,
                pose: Pose::new(at, turn),
                memberships,
            });
        }
        let side = 81_u32;
        let heights = (0..side * side).map(|k| ((k * 7_919) % 4_000) as u16).collect();
        let field = sapphire_physics::HeightField {
            spacing: 1.0,
            columns: side,
            rows: side,
            height_min: -0.2,
            height_max: 0.2,
            heights,
            holes: vec![0_u32; sapphire_physics::HeightField::hole_words(side, side)].into(),
        };
        colliders.push(StaticCollider {
            id: sapphire_physics::ColliderId(0),
            shape: StaticShape::HeightField(field),
            pose: Pose::at(Vec3::new(-40.0, 0.0, -40.0)),
            memberships: Group::World.mask(),
        });
        PhysicsWorld::new(colliders, 0).expect("a valid world")
    }

    /// The box 3 m square round the grid's static `k` (see [`mixed_world`]), from under the terrain to over it.
    fn round_static(k: u32) -> (Vec3, Vec3) {
        let at = Vec3::new((k % 20) as f32 * 4.0 - 38.0, 0.5, (k / 20) as f32 * 4.0 - 38.0);
        (at - Vec3::new(1.5, 1.5, 1.5), at + Vec3::new(1.5, 1.5, 1.5))
    }

    /// Boxes a gather is asked for: a ragdoll's with its room round a capsule, a mesh ramp, a box and a sphere
    /// (statics 170 to 173), round a ramp that is a camera blocker (175), at the terrain's corner, up in the
    /// air, and one wide enough to fill the ground past its room.
    fn boxes() -> [(Vec3, Vec3); 8] {
        [
            round_static(170),
            round_static(171),
            round_static(172),
            round_static(173),
            round_static(175),
            (Vec3::new(-41.0, -1.0, -41.0), Vec3::new(-39.5, 1.5, -39.5)),
            (Vec3::new(5.0, 6.0, 5.0), Vec3::new(8.0, 8.0, 8.0)),
            (Vec3::new(-12.0, -1.0, -12.0), Vec3::new(12.0, 2.0, 12.0)),
        ]
    }

    /// The walk A10 built first, of every static in ID order: what a gather through the tree must match.
    fn gather_by_walking(world: &PhysicsWorld, low: Vec3, high: Vec3, ground: &mut RagdollGround) {
        let mut gathering = Gathering::new(low, high, ground);
        let met = |view: &StaticView<'_>| view.memberships.intersects(Group::World.mask());
        for view in world.statics().filter(met) {
            gathering.offer_static(view, ground);
        }
    }

    /// A gather through the statics' tree fills the ground the walk of every static does, shape for shape
    /// and in the same order (the order moves where a ragdoll rests), whether the ground has room or fills
    /// past it and keeps the nearest.
    #[test]
    fn the_ground_gathered_through_the_tree_is_the_walks_in_order() {
        let world = mixed_world();
        let scenery = Ground::on(&world);
        let (mut through_tree, mut walked) = (RagdollGround::new(), RagdollGround::new());
        let mut kinds = [0_u32; 3];
        for (low, high) in boxes() {
            gather_ground(&scenery, low, high, &mut through_tree);
            gather_by_walking(&world, low, high, &mut walked);
            assert_eq!(through_tree.shapes(), walked.shapes(), "the box from {low} to {high}");
            assert_eq!(through_tree, walked, "the box from {low} to {high}: its bounds and its refusals");
            for shape in walked.shapes() {
                kinds[match shape {
                    RagdollShape::Triangle { .. } => 0,
                    RagdollShape::Box { .. } => 1,
                    _ => 2,
                }] += 1;
            }
        }
        assert!(kinds.iter().all(|&count| count > 0), "triangles, boxes and the rest: {kinds:?}");
        // The wide box fills the ground past its room: the same nearest shapes are kept either way.
        let (low, high) = boxes()[7];
        gather_ground(&scenery, low, high, &mut through_tree);
        assert_eq!(through_tree.shapes().len(), MAX_GROUND_SHAPES);
        assert!(through_tree.dropped() > 0);
    }

    /// A gather reads the statics near its box, not the world's: for a ragdoll's box in a world of 401, it
    /// reads the terrain and the few grid statics round the box. And it allocates nothing.
    #[test]
    fn a_gather_reads_only_the_statics_near_it_and_allocates_nothing() {
        let world = mixed_world();
        assert_eq!(world.static_count(), 401);
        let scenery = Ground::on(&world);
        let mut ground = RagdollGround::new();
        let [capsule, .., air, wide] = boxes();
        let (read, _) = gather_ground(&scenery, capsule.0, capsule.1, &mut ground);
        assert_eq!(read, 2, "the terrain and the capsule, of {} statics", world.static_count());
        let (wide, _) = gather_ground(&scenery, wide.0, wide.1, &mut ground);
        // Six of the grid's there are camera blockers.
        assert_eq!(wide, 31, "the wide box: the terrain and 6 by 6 of the grid, of {}", world.static_count());
        assert_eq!(gather_ground(&scenery, air.0, air.1, &mut ground).0, 0, "nothing up in the air");

        let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
            for _ in 0..50 {
                for (low, high) in boxes() {
                    gather_ground(&scenery, low, high, &mut ground);
                }
            }
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(counts.allocations, 0, "{} bytes allocated gathering", counts.bytes);
        }
    }

    /// A character (its hips a metre up, its spine 40 cm above them) and its ragdoll of two bodies.
    fn two_bodies() -> (CharacterPose, RagdollDriver) {
        use sapphire_assets::ragdoll::{BodyShape, RagdollBody, RagdollJoint};
        let at = |y: f32| JointTransform { translation: [0.0, y, 0.0], ..JointTransform::IDENTITY };
        let (skeleton, body) = crate::limbed::limbed(vec![
            Joint { name: "hips".to_owned(), parent: None, rest: at(1.0) },
            Joint { name: "spine".to_owned(), parent: Some(0), rest: at(0.4) },
            Joint { name: "head".to_owned(), parent: Some(1), rest: at(0.3) },
        ]);
        let skeleton = skeleton.to_cooked().expect("cooks");
        let pose = CharacterPose::new(Skeleton::read(&skeleton).expect("reads"), &[], &[], Vec::new());
        let profile = RagdollProfile {
            bodies: vec![
                RagdollBody {
                    joint: 0,
                    shape: BodyShape::Box { half_extents: Vec3::new(0.15, 0.1, 0.1) },
                    offset: Vec3::ZERO,
                    turn: Quat::IDENTITY,
                },
                RagdollBody {
                    joint: 1,
                    shape: BodyShape::Capsule { half_height: 0.1, radius: 0.1 },
                    offset: Vec3::new(0.0, 0.2, 0.0),
                    turn: Quat::IDENTITY,
                },
            ],
            joints: vec![RagdollJoint {
                parent: 0,
                child: 1,
                anchor_in_parent: Vec3::new(0.0, 0.4, 0.0),
                anchor_in_child: Vec3::new(0.0, -0.2, 0.0),
            }],
        };
        let driver = RagdollDriver::new(&profile, body.into(), &pose).expect("a valid ragdoll");
        (pose, driver)
    }

    /// What a ragdoll asleep lies on or against wakes it, whatever it is, and nothing else does.
    #[test]
    fn what_a_ragdoll_lies_on_wakes_it() {
        use sapphire_ground::{GroundProp, HeightField, PropNumber, Weight};
        use sapphire_math::det::{quat_from_rotation_y, quat_slerp};
        use sapphire_physics::ColliderId;
        const FIELDS: [(ColliderId, f32); 2] = [(ColliderId(0), 0.0), (ColliderId(1), 40.0)];
        let field = |height: u16| HeightField {
            spacing: 1.0,
            columns: 9,
            rows: 9,
            height_min: 0.0,
            height_max: 6.5535,
            heights: vec![height; 81].into(),
            holes: vec![0; HeightField::hole_words(9, 9)].into(),
        };
        let floor = FIELDS.map(|(id, x)| StaticCollider {
            id,
            shape: StaticShape::HeightField(field(0)),
            pose: Pose::at(Vec3::new(x - 4.0, 0.0, -4.0)),
            memberships: Group::World.mask(),
        });
        let prop = |number, half: Vec3, middle| GroundProp {
            number: PropNumber(number),
            named: None,
            shape: Shape::Box { half_extents: half },
            pose: Pose::at(middle),
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            weight: Weight::Heavy,
        };
        let table = prop(1, Vec3::new(1.0, 0.2, 1.0), Vec3::new(0.0, 0.2, 0.0));
        let can =
            |x| GroundProp { weight: Weight::Light, ..prop(2, Vec3::splat(0.05), Vec3::new(x, 0.45, 0.0)) };

        let mut ground = Ground::on(&PhysicsWorld::new(floor.to_vec(), 0).expect("two terrains"));
        let place = |ground: &mut Ground, props: &[GroundProp]| {
            ground.place_props(|placing| {
                props.iter().for_each(|prop| placing.put(prop).expect("there's room"));
            });
        };
        let (mut pose, mut driver) = two_bodies();
        let (mut slots, mut ticks) = (RagdollSlots::new(1), 0.0);
        let mut frame = |driver: &mut RagdollDriver, ground: &Ground| {
            let on = (&Mat4::IDENTITY, ground);
            let work =
                driver.frame_posed(&mut pose, (ticks == 0.0, None), ticks, on, RagdollQuality::DESKTOP_HIGH);
            ticks += 2.0;
            work.1.stepped
        };
        // Steps it until it sleeps, and says how high its hips lie.
        let mut rest = |driver: &mut RagdollDriver, ground: &Ground| {
            let steps = (0..600)
                .map_while(|_| driver.is_due(&Mat4::IDENTITY, ground).then(|| frame(driver, ground)))
                .filter(|&stepped| stepped)
                .count();
            assert!(driver.is_active() && driver.ragdoll().is_asleep(), "awake after {steps} frames");
            (steps, driver.ragdoll().bodies().next().expect("its hips").0.y)
        };

        place(&mut ground, &[table, can(3.0)]);
        driver.ask(RagdollThrow { velocity: Vec3::X * 0.5, spin: Vec3::ZERO });
        assert!(driver.take_slot(&mut slots));
        let (_, on_the_table) = rest(&mut driver, &ground);
        assert!(on_the_table > 0.45, "{on_the_table}");

        // The table lies where it lay, drawn between two steps that are the same: asleep, and nothing's done.
        let steady = Pose::new(table.pose.position, quat_from_rotation_y(0.4));
        let table = GroundProp { pose: steady, ..table };
        place(&mut ground, &[table, can(3.0)]);
        rest(&mut driver, &ground);
        for k in 0..240 {
            let along = (k % 7) as f32 / 7.0;
            let rotation = quat_slerp(steady.rotation, steady.rotation, along);
            let pose = Pose::new(steady.position.lerp(steady.position, along), rotation);
            place(&mut ground, &[GroundProp { pose, ..table }, can(3.0)]);
            assert!(!driver.is_due(&Mat4::IDENTITY, &ground), "at frame {k}");
        }
        // It creeps, a fiftieth of a millimetre a frame: awake before it's gone two tenths.
        let crept = (1..=10).position(|k| {
            let pose = Pose::new(steady.position + Vec3::X * 2e-5 * k as f32, steady.rotation);
            place(&mut ground, &[GroundProp { pose, ..table }, can(3.0)]);
            driver.is_due(&Mat4::IDENTITY, &ground)
        });
        assert!(crept.is_some_and(|k| k >= 4) && rest(&mut driver, &ground).0 > 0, "{crept:?}");
        place(&mut ground, &[table, can(3.0)]);
        let (_, on_the_table) = rest(&mut driver, &ground);

        // A can that rolls about over there, and a terrain pushed up over there: asleep.
        for k in 0..20 {
            place(&mut ground, &[table, can(3.0 - k as f32 * 0.02)]);
            assert!(!driver.is_due(&Mat4::IDENTITY, &ground));
        }
        ground.edit(vec![(FIELDS[1].0, field(900))]).expect("a terrain");
        assert_eq!(rest(&mut driver, &ground), (0, on_the_table), "it looks, and sleeps on");
        assert!(!driver.is_due(&Mat4::IDENTITY, &ground), "and has seen that now");
        // The same with a can that's gathered with its ground, but isn't near enough to matter.
        let (_, high) = driver.ragdoll().bounds();
        for (k, height) in [(1, 800), (2, 700)] {
            place(&mut ground, &[table, can(high.x + 0.4 + k as f32 * 0.1)]);
            ground.edit(vec![(FIELDS[1].0, field(height))]).expect("a terrain");
            assert_eq!(rest(&mut driver, &ground), (0, on_the_table), "it sleeps on, with a can {k} moved");
        }

        // One that comes right up to it.
        let (_, high) = driver.ragdoll().bounds();
        place(&mut ground, &[table, can(high.x + 0.1)]);
        assert!(rest(&mut driver, &ground).0 > 0, "woken by the can");
        // The table goes.
        place(&mut ground, &[]);
        let (steps, on_the_floor) = rest(&mut driver, &ground);
        assert!(steps > 0 && on_the_floor < on_the_table - 0.3, "{on_the_floor} from {on_the_table}");
        // The terrain it lies on is pushed up through it.
        ground.edit(vec![(FIELDS[0].0, field(500))]).expect("a terrain");
        let (steps, pushed) = rest(&mut driver, &ground);
        assert!(steps > 0 && pushed > on_the_floor + 0.02, "{pushed} from {on_the_floor}");
    }

    /// One that slid to the edge of the box it gathered hears of what comes close on that side too. What stood there
    /// already wakes it once, when something else close changes.
    #[test]
    fn a_ragdoll_that_slid_wakes_for_what_comes_close_past_what_it_gathered() {
        use sapphire_ground::{GroundProp, PropNumber, Weight};
        const CAN: f32 = 0.02;
        let bed = RagdollBed::Floor.world();
        let can = |number, middle| GroundProp {
            number: PropNumber(number),
            named: None,
            shape: Shape::Box { half_extents: Vec3::splat(CAN) },
            pose: Pose::at(middle),
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            weight: Weight::Light,
        };
        let place = |ground: &mut Ground, props: &[GroundProp]| {
            ground.place_props(|placing| {
                props.iter().for_each(|prop| placing.put(prop).expect("there's room"));
            });
        };
        let frame = |driver: &mut RagdollDriver, pose: &mut CharacterPose, ground: &Ground, k: u32| {
            let on = (&Mat4::IDENTITY, ground);
            let ticks = f64::from(k) * 2.0;
            driver.frame_posed(pose, (k == 0, None), ticks, on, RagdollQuality::DESKTOP_HIGH);
        };
        // Drops one that slides at `speed`, to where it sleeps, and says which frame is next.
        let slid = |speed: f32| {
            let (mut pose, mut driver) = two_bodies();
            let ground = Ground::on(&bed);
            driver.ask(RagdollThrow { velocity: Vec3::X * speed, spin: Vec3::ZERO });
            assert!(driver.take_slot(&mut RagdollSlots::new(1)));
            let asleep = (0..600).find(|&k| {
                frame(&mut driver, &mut pose, &ground, k);
                driver.ragdoll().is_asleep()
            });
            (pose, driver, ground, asleep.expect("it comes to rest") + 1)
        };
        // How far what's close round it reaches along X past what it gathered.
        let edge = |driver: &RagdollDriver| {
            let (_, close) = driver.lying.expect("it sleeps").bounds();
            let (_, gathered) = driver.gathered.expect("it gathered").bounds();
            (gathered.x, close.x)
        };
        let speed = (1..=50).map(|k| k as f32 * 0.1).find(|&speed| {
            let (gathered, close) = edge(&slid(speed).1);
            close - gathered > 4.0 * CAN
        });
        let speed = speed.expect("one that stops at the edge");

        let (mut pose, mut driver, mut ground, k) = slid(speed);
        let (gathered, close) = edge(&driver);
        let (low, high) = driver.ragdoll().bounds();
        let there = Vec3::new((gathered + close) * 0.5, low.y + CAN, (low.z + high.z) * 0.5);
        place(&mut ground, &[can(1, there)]);
        assert!(driver.is_due(&Mat4::IDENTITY, &ground), "it hears of it");
        frame(&mut driver, &mut pose, &ground, k);
        assert!(!driver.ragdoll().is_asleep(), "and wakes: {gathered} to {close}, at {speed} m/s");

        // The can stood there when it fell asleep, and the scenery changes somewhere, twice: only the first wakes it.
        let (mut pose, mut driver, _, mut k) = slid(speed);
        let mut ground = Ground::on(&bed);
        place(&mut ground, &[can(1, there)]);
        driver.lying = Some(driver.look_close(&ground));
        let woken = [(); 2].map(|()| {
            ground.stand_on(&bed);
            place(&mut ground, &[can(1, there)]);
            frame(&mut driver, &mut pose, &ground, k);
            let woken = !driver.ragdoll().is_asleep();
            while !driver.ragdoll().is_asleep() {
                k += 1;
                assert!(k < 1200, "it never settles");
                frame(&mut driver, &mut pose, &ground, k);
            }
            k += 1;
            woken
        });
        assert_eq!(woken, [true, false]);
    }

    /// What the graph plays on frame `tick` of a reaction's move: its spine leaning forward a little more
    /// each tick, so the target moves under the drives.
    fn graph_pose(pose: &mut CharacterPose, rest: &[Transform], tick: f64) {
        pose.locals_mut().copy_from_slice(rest);
        let lean = sapphire_math::det::quat_from_axis_angle(Vec3::X, 0.004 * tick as f32);
        pose.locals_mut()[1].rotation = lean;
    }

    /// The spine's turn and the hips' place in `pose`, by their bits.
    fn bits(pose: &CharacterPose) -> [u32; 7] {
        let [x, y, z, w] = pose.locals()[1].rotation.to_array().map(f32::to_bits);
        let [hx, hy, hz] = pose.locals()[0].translation.to_array().map(f32::to_bits);
        [x, y, z, w, hx, hy, hz]
    }

    /// A heavy blow from in front, as `ask_powered` takes it, for the playing `serial`.
    fn heavy(serial: u32) -> PoweredReaction {
        PoweredReaction {
            serial,
            lands: None,
            strike: RagdollThrow { velocity: Vec3::new(0.0, 0.0, -5.0), spin: Vec3::ZERO },
            reactions: *RagdollReactions::shipped(),
        }
    }

    /// A pause hands nothing back: a blow in it hasn't moved the body yet, however near its pose that was as the pause
    /// began. The frame after it says how the body moves.
    #[test]
    fn a_pause_hands_no_reaction_back() {
        use sapphire_core::Name;
        let least = f64::from(RagdollReactions::shipped().timing(false).least);
        for struck in [false, true] {
            let (mut pose, mut driver) = two_bodies();
            let ground = Ground::on(&RagdollBed::Floor.world());
            let rest = pose.rest().to_vec();
            driver.ask_powered(PoweredReaction {
                strike: RagdollThrow { velocity: Vec3::ZERO, spin: Vec3::ZERO },
                ..heavy(1)
            });
            assert!(driver.take_slot(&mut RagdollSlots::new(1)));
            let mut frame = |driver: &mut RagdollDriver, position: f64, ticks: f64| {
                graph_pose(&mut pose, &rest, position);
                let combat = CombatInput { name: Name::new("stagger_heavy"), serial: 1, position };
                let quality = RagdollQuality::MOBILE_LOW;
                let at = (&Mat4::IDENTITY, &ground);
                let (_, work) = driver.frame_posed(&mut pose, (true, Some(combat)), ticks, at, quality);
                (work.stepped, driver.take_powered().back.is_some())
            };
            assert_eq!(frame(&mut driver, 0.0, 0.0), (false, false));
            for tick in 1..least as u32 {
                assert_eq!(frame(&mut driver, f64::from(tick), f64::from(tick)), (true, false), "too soon");
            }
            assert!(driver.ragdoll.is_back(RagdollReactions::shipped()), "it never left its pose");
            if struck {
                driver.ragdoll.strike(Vec3::Z * 5.0, Vec3::ZERO);
            }
            assert_eq!(frame(&mut driver, least, least - 1.0), (false, false), "a pause");
            assert_eq!(frame(&mut driver, least, least), (true, !struck), "struck: {struck}");
        }
    }

    /// A drop, or a powered reaction, sets off as the character moved before the blow, whatever the frame's length and
    /// however far this frame's pose jumped from the last: turning, travelling and leaning, at the rates the last two
    /// poses did.
    #[test]
    fn a_drop_moves_as_before_the_blow_at_any_frame_length() {
        use sapphire_math::det::{quat_angle_between, quat_from_axis_angle, quat_from_rotation_y};
        // Running at 3 m/s round a bend, leaning a radian a second; the blow's clip bends the spine right back.
        let at = |ticks: f64| {
            let seconds = (ticks / f64::from(TICK_HZ)) as f32;
            let turned = quat_from_rotation_y(0.8 * seconds);
            Mat4::from_rotation_translation(turned, Vec3::new(3.0 * seconds, 0.0, 0.0))
        };
        let lean = |ticks: f64| quat_from_axis_angle(Vec3::X, (ticks / f64::from(TICK_HZ)) as f32);
        let combat =
            Some(CombatInput { name: sapphire_core::Name::new("stagger_heavy"), serial: 1, position: 0.0 });
        let still = RagdollThrow { velocity: Vec3::ZERO, spin: Vec3::ZERO };
        let sets_off = |length: f64, (jumps, powered): (bool, bool)| {
            let (mut pose, mut driver) = two_bodies();
            let ground = Ground::on(&RagdollBed::Floor.world());
            let mut slots = RagdollSlots::new(1);
            let rest = pose.rest().to_vec();
            if powered {
                driver.ask_powered(PoweredReaction { strike: still, ..heavy(1) });
            } else {
                driver.ask(still);
            }
            assert!(driver.take_slot(&mut slots));
            let posed = |ticks| PosedAt { ticks, root: at(ticks) };
            driver.keep_motion(0.0, Some((posed(-2.0 * length), posed(-length))), |before, last| {
                for (locals, ticks) in [(before, -2.0 * length), (last, -length)] {
                    locals.copy_from_slice(&rest);
                    locals[1].rotation = lean(ticks);
                }
            });
            pose.locals_mut().copy_from_slice(&rest);
            if jumps {
                pose.locals_mut()[1].rotation = quat_from_axis_angle(Vec3::X, -0.3);
            }
            let quality = RagdollQuality::MOBILE_LOW;
            driver.frame_posed(&mut pose, (true, combat), 0.0, (&at(0.0), &ground), quality);
            let start: Vec<_> = driver.ragdoll().bodies().collect();
            driver.frame_posed(&mut pose, (false, combat), 1.0, (&at(0.0), &ground), quality);
            assert_eq!(driver.is_powered(), powered);
            let bodies = driver.ragdoll().bodies().zip(start);
            bodies.map(|(now, then)| (now.0 - then.0, quat_angle_between(now.1, then.1))).collect::<Vec<_>>()
        };
        for how in [(false, false), (true, false), (false, true), (true, true)] {
            let even = sets_off(1.0, how);
            // A powered one's hips are held where its graph has them, and hold its chest back.
            let least = if how.1 { 1.0 } else { 2.9 };
            assert!(even[1].0.x * 60.0 > least, "{how:?}: it runs on: {even:?}");
            for length in [4.0, 2.0, 60.0 / 144.0, 0.1] {
                for ((went, turned), (even, even_turned)) in sets_off(length, how).iter().zip(&even) {
                    // In a tick: 0.06 m/s and 0.06 rad/s.
                    let off = (went.distance(*even), (turned - even_turned).abs());
                    assert!(off.0 < 1e-3 && off.1 < 1e-3, "{length} ticks a frame, {how:?}: {off:?} off");
                }
            }
        }
    }

    /// A joint goes on turning about its parent's axes, whichever way the blow's clip has turned it on this frame.
    #[test]
    fn a_drops_joint_turns_on_about_its_parents_axes() {
        use sapphire_math::det::quat_from_axis_angle;
        let (mut pose, mut driver) = two_bodies();
        let ground = Ground::on(&RagdollBed::Floor.world());
        let mut slots = RagdollSlots::new(1);
        let rest = pose.rest().to_vec();
        driver.ask(RagdollThrow::default());
        assert!(driver.take_slot(&mut slots));
        let posed = |ticks| PosedAt { ticks, root: Mat4::IDENTITY };
        // It leant forward a radian a second; the clip twists its spine round.
        driver.keep_motion(0.0, Some((posed(-2.0), posed(-1.0))), |before, last| {
            before.copy_from_slice(&rest);
            last.copy_from_slice(&rest);
            last[1].rotation = quat_from_axis_angle(Vec3::X, 1.0 / 60.0);
        });
        pose.locals_mut().copy_from_slice(&rest);
        pose.locals_mut()[1].rotation = quat_from_axis_angle(Vec3::Y, 0.35);
        let quality = RagdollQuality::MOBILE_LOW;
        let spine = |driver: &RagdollDriver| driver.ragdoll().bodies().nth(1).expect("its spine").1;
        driver.frame_posed(&mut pose, (true, None), 0.0, (&Mat4::IDENTITY, &ground), quality);
        let start = spine(&driver);
        driver.frame_posed(&mut pose, (false, None), 1.0, (&Mat4::IDENTITY, &ground), quality);
        let turned = quat_mul(spine(&driver), quat_conjugate(start));
        let axis = Vec3::new(turned.x, turned.y, turned.z).normalize() * turned.w.signum();
        assert!(axis.dot(Vec3::X) > 0.99, "it turns about {axis}");
    }

    /// The seam a graph's frame meets a powered reaction at (M6 A12): asked and given a slot, it starts on
    /// the graph's own pose of that frame; it reels off the graph's pose, comes back within the count and
    /// hands the pose back over the document's `hand_back` ticks, ending on the graph's pose to the bit with
    /// its slot given back; a frozen clock holds its pose to the bit; another playing, or none, hands it back
    /// at once, forced, the graph's pose shown; and none of it allocates.
    #[test]
    fn a_powered_reaction_starts_on_the_graphs_pose_and_hands_it_back() {
        use sapphire_core::Name;
        let (mut pose, mut driver) = two_bodies();
        let ground = Ground::on(&RagdollBed::Floor.world());
        let reactions = *RagdollReactions::shipped();
        let mut slots = RagdollSlots::new(1);
        let place = Mat4::IDENTITY;
        let quality = RagdollQuality::MOBILE_LOW;
        let combat =
            |serial, position| Some(CombatInput { name: Name::new("stagger_heavy"), serial, position });
        let rest = pose.rest().to_vec();

        let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
            driver.ask_powered(heavy(1));
            assert!(driver.is_powered() && driver.take_slot(&mut slots));
            let at = |ticks| PosedAt { ticks, root: place };
            driver.keep_motion(1.0, Some((at(-1.0), at(0.0))), |before, last| {
                before.copy_from_slice(&rest);
                last.copy_from_slice(&rest);
            });
            // Its first frame: the graph's pose stays this frame's.
            graph_pose(&mut pose, &rest, 0.0);
            let graphs = bits(&pose);
            let (wrote, _) =
                driver.frame_posed(&mut pose, (true, combat(1, 0.0)), 1.0, (&place, &ground), quality);
            assert!(!wrote && driver.is_active() && slots.held() == 1);
            assert_eq!(bits(&pose), graphs, "it starts on the graph's pose");
            assert!(driver.take_powered().started);

            let (mut back, mut handed, mut most) = (None, None, 0.0_f32);
            for tick in 1..=60 {
                let at = f64::from(tick);
                graph_pose(&mut pose, &rest, at);
                let graphs = bits(&pose);
                let target = pose.locals()[1].rotation;
                let (wrote, work) = driver.frame_posed(
                    &mut pose,
                    (true, combat(1, at)),
                    1.0 + at,
                    (&place, &ground),
                    quality,
                );
                let events = driver.take_powered();
                assert!(!events.late && !events.forced, "tick {tick}: {events:?}");
                if let Some(since) = events.back {
                    back = Some(since);
                }
                if events.handed_back {
                    assert!(wrote, "handed back whole, it writes the graph's pose, to be finished");
                    assert_eq!(bits(&pose), graphs, "tick {tick}: the graph's pose to the bit");
                    assert_eq!(slots.held(), 0, "its slot is given back");
                    assert!(!driver.ragdoll().is_powered(), "handed back, its drives end");
                    handed = Some(at);
                    break;
                }
                assert!(wrote && work.stepped, "tick {tick}: it holds the pose");
                let off = sapphire_math::det::quat_angle_between(pose.locals()[1].rotation, target);
                most = most.max(off);
                if back.is_some() {
                    assert!(
                        off <= reactions.near_degrees.to_radians(),
                        "tick {tick}: {off} rad from the graph's"
                    );
                }
            }
            let back = back.expect("back on the graph's pose");
            let timing = reactions.timing(false);
            assert!(back >= f64::from(timing.least) && back <= f64::from(timing.count), "back at {back}");
            assert_eq!(
                handed,
                Some(back + f64::from(reactions.hand_back)),
                "handed back over hand_back ticks"
            );
            assert!(most > 0.05, "the blow turned the spine off the graph's pose: {most} rad at most");

            // Again, then a frozen clock, then another playing: forced, the graph's pose shown.
            driver.ask_powered(heavy(2));
            assert!(driver.take_slot(&mut slots));
            graph_pose(&mut pose, &rest, 0.0);
            driver.frame_posed(&mut pose, (true, combat(2, 0.0)), 100.0, (&place, &ground), quality);
            for tick in 1..4 {
                graph_pose(&mut pose, &rest, f64::from(tick));
                driver.frame_posed(
                    &mut pose,
                    (true, combat(2, f64::from(tick))),
                    100.0 + f64::from(tick),
                    (&place, &ground),
                    quality,
                );
            }
            let held = bits(&pose);
            for _ in 0..5 {
                graph_pose(&mut pose, &rest, 3.0);
                let (wrote, work) =
                    driver.frame_posed(&mut pose, (true, combat(2, 3.0)), 103.0, (&place, &ground), quality);
                assert!(wrote && !work.stepped);
                assert_eq!(bits(&pose), held, "a frozen clock moved the powered pose");
            }
            for _ in 0..5 {
                let (wrote, work) =
                    driver.frame_posed(&mut pose, (false, combat(2, 3.0)), 103.0, (&place, &ground), quality);
                assert!(!wrote && !work.stepped);
                assert_eq!(bits(&pose), held);
            }
            let moved = Mat4::from_translation(Vec3::X);
            let (wrote, work) =
                driver.frame_posed(&mut pose, (false, combat(2, 3.0)), 103.0, (&moved, &ground), quality);
            assert!(wrote && !work.stepped);
            assert_ne!(bits(&pose), held);
            graph_pose(&mut pose, &rest, 0.0);
            let graphs = bits(&pose);
            let (wrote, _) =
                driver.frame_posed(&mut pose, (true, combat(3, 0.0)), 104.0, (&place, &ground), quality);
            let events = driver.take_powered();
            assert!(!wrote && events.forced && events.handed_back && !driver.is_active(), "{events:?}");
            assert_eq!((bits(&pose), slots.held()), (graphs, 0), "another playing has the graph's pose");
            assert!(!driver.ragdoll().is_powered(), "forced back, its drives end");

            // No move at all hands it back the same way.
            driver.ask_powered(heavy(4));
            assert!(driver.take_slot(&mut slots));
            driver.frame_posed(&mut pose, (true, combat(4, 0.0)), 200.0, (&place, &ground), quality);
            driver.frame_posed(&mut pose, (true, combat(4, 1.0)), 201.0, (&place, &ground), quality);
            let (wrote, _) = driver.frame_posed(&mut pose, (true, None), 202.0, (&place, &ground), quality);
            assert!(!wrote && driver.take_powered().forced && slots.held() == 0);
            assert!(!driver.ragdoll().is_powered(), "forced back, its drives end");

            // Released while it holds: its slot back and its drives ended.
            driver.ask_powered(heavy(5));
            assert!(driver.take_slot(&mut slots));
            driver.frame_posed(&mut pose, (true, combat(5, 0.0)), 300.0, (&place, &ground), quality);
            driver.frame_posed(&mut pose, (true, combat(5, 1.0)), 301.0, (&place, &ground), quality);
            assert!(driver.ragdoll().is_powered() && driver.is_active(), "it holds the reaction");
            driver.release(&mut slots);
            assert!(!driver.ragdoll().is_powered() && slots.held() == 0, "released, its drives end");
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(counts.allocations, 0, "{counts:?}");
        }
    }
}
