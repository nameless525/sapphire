//! Jolt Physics 5.7.0 behind a small C ABI: FFI declarations and nothing else.
//!
//! The owner decided on 27 December 2026 that Jolt becomes the core backend for collision and ragdolls ([ADR
//! 0005](https://github.com/nameless525/sapphire/blob/main/docs/adr/0005-jolt-physics-core.md)). This crate is
//! the library only. `sapphire_physics` puts a safe API on top, and is the one crate that may depend on it, which
//! `cargo xtask check-layers` enforces. The game's collision goes through the [static sets](#two-halves), and its
//! ragdolls and rigid bodies through the worlds.
//!
//! # Two halves
//!
//! - **Static sets**, `cpp/statics.cpp`: shapes ([`sj_shape_mesh`]), a set of them that never changes
//!   ([`sj_set_create`]), and what a shape meets on its way through it ([`sj_set_meet`]) or a ray may meet
//!   ([`sj_set_cast`]). [`sj_convex_meet`] asks the same of one shape that's in no set. Where a shape touches what it met
//!   is asked for the hits that are kept ([`sj_set_point`]).
//! - **Worlds**, `cpp/bridge.cpp`: bodies that fall and push ([`sj_world_step`]). A world may hold a figure instead
//!   (`cpp/figure.cpp`), bodies held together by joints, which is what a ragdoll is ([`sj_figure_step`]). Or it holds
//!   solids (`cpp/solids.cpp`), numbered bodies with groups that come and go on static shapes ([`sj_solids_put`]).
//!
//! # What's in the library
//!
//! - **Jolt**, from `third_party/jolt`: upstream's source with eight patches applied at build time.
//! - **The bridge**, `cpp`: the functions below. It's compiled in one build with Jolt, so both see one set of
//!   definitions and flags (`build/flags.rs`).
//!
//! # Determinism
//!
//! One set of calls gives the same bytes from [`sj_world_state`] every time, in any process, per architecture.
//! It rests on Jolt's own cross-platform mode, on one flag list for every profile (a dev build's Jolt is
//! release's), and on no fused multiply-add anywhere: `tests/fused.rs` reads the built library's instructions.
//! Positions are `f64`.
//!
//! # Memory
//!
//! A world or a set takes all it needs when it's made, and [`sj_world_step`] and every query never touch the heap
//! (rule R6). Jolt allocates through the bridge's hooks, which count ([`sj_memory`]). Running out of memory ends the process, as
//! it does in Rust.
//!
//! # Rules for a caller
//!
//! - Call [`check_build`], then [`sj_start`] once a process, before anything else.
//! - Every function returns a [`Status`]. A null pointer, a dead or foreign handle, a value that isn't finite or
//!   is outside the range its type gives, and a full world are each an error that changes nothing.
//! - What the compiler can't check is the safety contract of them all: **a pointer that isn't null points to its
//!   type**, valid for the call, [`sj_world_state`]'s buffer to `capacity` bytes, and a point's to three floats.
//! - A world is used by one thread at a time. A call that finds another thread inside returns [`Status::BUSY`].
//! - A shape or a set never changes, so any number of threads may use one at once. It's a plain pointer, so it
//!   must be alive for the whole call, and released once, with nobody using it.
//! - No C++ exception crosses the boundary, since the library is built without them. It calls back into Rust in two
//!   places, [`sj_set_cast`]'s [`Visit`] and [`sj_set_meet`]'s [`Meet`], which can't unwind.

mod figure;
mod solids;

use std::ffi::c_void;
use std::fmt;

pub use figure::*;
pub use solids::*;

/// What a call came to. A newtype and not an `enum`, since C may return any number.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct Status(pub i32);

macro_rules! statuses {
    ($($(#[$doc:meta])* $name:ident = $value:literal,)*) => {
        impl Status {
            $($(#[$doc])* pub const $name: Self = Self($value);)*
        }

        impl fmt::Debug for Status {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match *self {
                    $(Self::$name => f.write_str(stringify!($name)),)*
                    Self(other) => write!(f, "Status({other})"),
                }
            }
        }
    };
}

statuses! {
    OK = 0,
    /// [`sj_start`] hasn't run.
    NOT_STARTED = 1,
    /// The library runs.
    ALREADY_STARTED = 2,
    /// [`sj_stop`] ran, and a process starts the library once.
    STOPPED = 3,
    /// Another thread is starting or stopping the library, or inside this world.
    BUSY = 4,
    /// The caller, the bridge or Jolt was built from something else.
    VERSION_MISMATCH = 5,
    /// [`sj_stop`] with a world not destroyed.
    WORLDS_ALIVE = 6,
    NULL_POINTER = 7,
    /// Not finite, not a unit quaternion, or outside the range the type gives.
    INVALID_VALUE = 8,
    BAD_WORLD = 9,
    /// No such body in this world.
    BAD_BODY = 10,
    /// 256 are alive.
    TOO_MANY_WORLDS = 11,
    /// [`WorldConfig::max_bodies`] are in it. Or it has a figure or solids, which share their world with no other body.
    WORLD_FULL = 12,
    /// A velocity for a static body.
    STATIC_BODY = 13,
    /// The step ran and dropped contacts that didn't fit: [`StepReport::overflow`] says which.
    STEP_OVERFLOW = 14,
    BUFFER_TOO_SMALL = 15,
    /// [`sj_stop`] with a shape or a set not released.
    HELD = 16,
    /// Jolt won't build a shape from these triangles.
    BAD_SHAPE = 17,
    /// No figure in this world.
    NO_FIGURE = 18,
    /// No solids in this world.
    NO_SOLIDS = 19,
    /// A solid has this number.
    TAKEN = 20,
}

/// The version of the functions and types here.
pub const ABI_VERSION: u32 = 12;

/// How the library says it was built. Every flag is 0 or 1.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BuildInfo {
    /// Jolt's own `JPH_VERSION_ID`: its version, and most of its definitions as bits.
    pub version_id: u64,
    pub abi_version: u32,
    pub double_precision: u32,
    pub cross_platform_deterministic: u32,
    pub object_layer_bits: u32,
    pub cache_line_size: u32,
    pub broadphase_reserve: u32,
    pub asserts: u32,
    pub profiler: u32,
    pub debug_renderer: u32,
    pub object_stream: u32,
    pub fp_exceptions: u32,
    pub allocators_disabled: u32,
    pub cpp_exceptions: u32,
    pub rtti: u32,
    /// [`SIMD_NEON`], [`SIMD_SSE4_2`], or 0 for anything else.
    pub simd: u32,
    /// Whether `a * b + c` rounded once when the bridge computed it for this call.
    pub fused: u32,
    pub size_object_layer: u32,
    pub size_body_id: u32,
    pub size_body: u32,
    pub size_vec3: u32,
    pub size_rvec3: u32,
    pub size_transformed_shape: u32,
    pub size_build_info: u32,
    pub size_memory: u32,
    pub size_world_config: u32,
    pub size_pose: u32,
    pub size_velocity: u32,
    pub size_body_desc: u32,
    pub size_step_report: u32,
    pub size_world_counts: u32,
    pub size_convex: u32,
    pub size_place: u32,
    pub size_field: u32,
    pub size_entry: u32,
    pub size_cast: u32,
    pub size_hit: u32,
}

pub const SIMD_NEON: u32 = 1;
/// SSE4.2 and POPCNT, and neither AVX nor FMA.
pub const SIMD_SSE4_2: u32 = 2;

/// Jolt 5.7.0, with bits for double precision (1), its cross-platform mode (2) and 64-bit object layers (9).
/// Asserts, the profiler, the debug renderer, object streams and floating-point exceptions have bits too, and
/// they're clear.
pub const JOLT_VERSION_ID: u64 = (0x103 << 24) | (5 << 16) | (7 << 8);

/// What [`sj_build_info`] must say: written down here on its own, not taken from the build.
pub const EXPECTED_BUILD: BuildInfo = BuildInfo {
    version_id: JOLT_VERSION_ID,
    abi_version: ABI_VERSION,
    double_precision: 1,
    cross_platform_deterministic: 1,
    object_layer_bits: 64,
    cache_line_size: 128,
    broadphase_reserve: 1,
    asserts: 0,
    profiler: 0,
    debug_renderer: 0,
    object_stream: 0,
    fp_exceptions: 0,
    allocators_disabled: 0,
    cpp_exceptions: 0,
    rtti: 0,
    simd: if cfg!(target_arch = "aarch64") { SIMD_NEON } else { SIMD_SSE4_2 },
    fused: 0,
    size_object_layer: 8,
    size_body_id: 4,
    size_body: 160,
    size_vec3: 16,
    size_rvec3: 32,
    size_transformed_shape: 96,
    size_build_info: size_of::<BuildInfo>() as u32,
    size_memory: size_of::<Memory>() as u32,
    size_world_config: size_of::<WorldConfig>() as u32,
    size_pose: size_of::<Pose>() as u32,
    size_velocity: size_of::<Velocity>() as u32,
    size_body_desc: size_of::<BodyDesc>() as u32,
    size_step_report: size_of::<StepReport>() as u32,
    size_world_counts: size_of::<WorldCounts>() as u32,
    size_convex: size_of::<Convex>() as u32,
    size_place: size_of::<Place>() as u32,
    size_field: size_of::<Field>() as u32,
    size_entry: size_of::<Entry>() as u32,
    size_cast: size_of::<Cast>() as u32,
    size_hit: size_of::<Hit>() as u32,
};

/// A build that isn't the one these declarations are for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildMismatch {
    /// [`BuildInfo`]'s field.
    pub field: &'static str,
    pub expected: u64,
    pub found: u64,
}

impl fmt::Display for BuildMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { field, expected, found } = self;
        write!(f, "the native physics library's {field} is {found:#x}, and the engine expects {expected:#x}")
    }
}

impl std::error::Error for BuildMismatch {}

impl BuildInfo {
    /// Compares each field with [`EXPECTED_BUILD`], and names the first that differs.
    pub fn check(&self) -> Result<(), BuildMismatch> {
        macro_rules! compare {
            ($($field:ident)*) => {
                // Names every field, so one added to the type and not here doesn't compile.
                let Self { $($field: _),* } = *self;
                $(
                    let (expected, found) = (u64::from(EXPECTED_BUILD.$field), u64::from(self.$field));
                    if expected != found {
                        return Err(BuildMismatch { field: stringify!($field), expected, found });
                    }
                )*
            };
        }
        compare! {
            size_build_info version_id abi_version double_precision cross_platform_deterministic object_layer_bits
            cache_line_size broadphase_reserve asserts profiler debug_renderer object_stream fp_exceptions
            allocators_disabled cpp_exceptions rtti simd fused size_object_layer size_body_id size_body size_vec3
            size_rvec3 size_transformed_shape size_memory size_world_config size_pose size_velocity size_body_desc
            size_step_report size_world_counts size_convex size_place size_field size_entry size_cast size_hit
        }
        Ok(())
    }
}

/// Holds the library that was linked to [`EXPECTED_BUILD`]. Needs no [`sj_start`].
pub fn check_build() -> Result<(), BuildMismatch> {
    // Room for a larger struct: a bridge of another version writes its own size, and must not write past this one.
    #[repr(C)]
    struct Roomy(BuildInfo, [u64; 64]);
    let mut info = Roomy(BuildInfo::default(), [0; 64]);
    // SAFETY: the pointer covers the whole of `info`, which is more than any `SjBuildInfo` takes, and every bit
    // pattern is one of its integers.
    let status = unsafe { sj_build_info((&raw mut info).cast()) };
    debug_assert_eq!(status, Status::OK);
    info.0.check()
}

/// What Jolt has asked of the heap since the process began.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub allocations: u64,
    pub reallocations: u64,
    pub frees: u64,
}

/// A world's fixed capacities.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldConfig {
    /// 1 to 65,536.
    pub max_bodies: u32,
    /// 4 to 262,144: pairs near each other that room is made for. A step remembers them, 40 bytes each, in one block
    /// with their contacts, whose share is for four points each. So it has more pairs than this wherever contacts are
    /// fewer or smaller, and overflows with them only once the block is full.
    pub max_body_pairs: u32,
    /// 4 to 131,072: touching pairs the solver takes, 504 bytes each.
    pub max_contact_constraints: u32,
    /// m/s², each at most 1,000 either way.
    pub gravity: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    /// Metres, each at most 1,000,000 either way.
    pub position: [f64; 3],
    /// x, y, z, w: a unit quaternion, its squared length within 1e-5 of 1.
    pub rotation: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Velocity {
    /// m/s, at most 500 long.
    pub linear: [f32; 3],
    /// rad/s, at most 15π long.
    pub angular: [f32; 3],
}

/// [`BodyDesc::shape`]: `size` is its half extents along x, y and z.
pub const SHAPE_BOX: u32 = 0;
/// [`BodyDesc::shape`]: `size` is its radius, 0 and 0.
pub const SHAPE_SPHERE: u32 = 1;
/// [`BodyDesc::shape`]: `size` is half the height of the cylinder between the caps, along y, then the radius and 0.
pub const SHAPE_CAPSULE: u32 = 2;

/// [`BodyDesc::motion`].
pub const MOTION_STATIC: u32 = 0;
/// [`BodyDesc::motion`]: 1,000 kg/m³, and awake when it's added.
pub const MOTION_DYNAMIC: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BodyDesc {
    pub pose: Pose,
    /// Each from 1 mm to 10 km, and 0 where the shape has none. A dynamic body has a larger minimum:
    /// [`sj_body_add`].
    pub size: [f32; 3],
    pub shape: u32,
    pub motion: u32,
}

/// What a step came to, written on [`Status::OK`] and [`Status::STEP_OVERFLOW`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepReport {
    /// What didn't fit: 1 the manifold cache, 2 the body pairs, 4 the contact constraints.
    pub overflow: u32,
    /// Awake after the step.
    pub active_bodies: u32,
    /// Bytes of the step's own memory it used at most.
    pub temp_peak: u64,
    /// Bytes of it there are.
    pub temp_capacity: u64,
}

/// What a world's last step worked on.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldCounts {
    /// Bodies awake now, those that are driven among them.
    pub awake: u32,
    /// Pairs near enough to touch, which may be more than [`WorldConfig::max_body_pairs`].
    pub pairs: u32,
    /// Pairs of surfaces near enough for a contact, at most [`WorldConfig::max_contact_constraints`].
    pub contacts: u32,
}

/// A static shape, which only Jolt looks inside.
#[repr(C)]
pub struct Shape {
    _opaque: [u8; 0],
}

/// A static set, which only Jolt looks inside.
#[repr(C)]
pub struct Set {
    _opaque: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Convex {
    /// As [`BodyDesc::size`], each at least 0 and a radius above it. More than 1,000 km counts as that.
    pub size: [f32; 3],
    /// [`SHAPE_BOX`], [`SHAPE_SPHERE`] or [`SHAPE_CAPSULE`].
    pub shape: u32,
}

/// Where a shape stands, in the engine's own `f32` world space.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    /// Metres, finite, and in an [`Entry`] at most 1,000,000 either way.
    pub position: [f32; 3],
    /// x, y, z, w: a unit quaternion, its squared length within 1e-3 of 1.
    pub rotation: [f32; 4],
}

/// A grid of heights. Sample `(i, j)` stands at `(i × spacing, height, j × spacing)`, and a height is
/// `height_min + value × (height_max − height_min) / 65,535`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Field {
    /// Above 0.
    pub spacing: f32,
    /// Samples along +X, at least 2.
    pub columns: u32,
    /// Samples along +Z, at least 2: with [`columns`](Self::columns), at most 2³⁰ squares.
    pub rows: u32,
    pub height_min: f32,
    /// Above [`height_min`](Self::height_min).
    pub height_max: f32,
}

/// One of a set's shapes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub shape: *const Shape,
    pub place: Place,
    /// The groups it's in, a bit each.
    pub memberships: u32,
}

/// A convex shape moving in a straight line, never turning. A direction of 0 moves nowhere: it meets what the
/// shape overlaps where it stands.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cast {
    /// A sphere of radius 0 is a ray.
    pub shape: Convex,
    pub place: Place,
    /// A unit vector, its squared length within 1e-3 of 1, or 0 for a shape.
    pub direction: [f32; 3],
    /// Metres, at least 0.
    pub reach: f32,
    /// Entries with any of these memberships...
    pub take: u32,
    /// ...and none of these.
    pub leave: u32,
    /// 1 if what [`Visit`] returns bounds the rest of one entry and not the rest of the cast, or 0.
    pub all: u32,
    /// 1 if a round shape that stays in place is told how deep it is, the way out and where, which a [`Hit`] says nothing of
    /// otherwise, or 0. A box can't ask.
    pub depth: u32,
}

/// What a cast met of one part of an entry, in the world.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hit {
    /// Its place in the set.
    pub entry: u32,
    /// Or [`NO_TRIANGLE`].
    pub triangle: u32,
    /// Metres on the way, 0 where it starts.
    pub distance: f32,
    /// Metres the two overlap where the shape starts, and 0 for one met further on.
    pub depth: f32,
    /// A unit vector from the part toward the shape: the way out of an overlap.
    pub normal: [f32; 3],
    /// How fast a box closes the slowest of the ways it was already touching the part, for a metre a second: about 0 for
    /// one that slides flush along it. [`f32::MAX`] for none, or a round shape.
    pub pressed: f32,
    /// This and the next two are for [`sj_set_point`] and [`sj_convex_point`], which say where the two touch.
    pub at: [f64; 3],
    pub near: [f64; 3],
    pub across: [f64; 3],
}

/// Called for each part a cast meets, with `context`. Returns how far, in metres, whatever comes next is still wanted,
/// or less than 0 for no further. A part a hair past that may still be handed over, and an entry's parts come one after
/// another.
pub type Meet = extern "C" fn(context: *mut c_void, hit: *const Hit) -> f32;

/// The triangle [`Visit`] is given for a convex shape.
pub const NO_TRIANGLE: u32 = u32::MAX;

/// Called for each part of an entry a ray may touch within its reach: `context`, the entry by its place in the set,
/// and for a mesh or a field each triangle by its place in it. Returns how far, in metres, whatever comes next is
/// still wanted, or less than 0 for no further. Every part the ray touches within that is handed over, and so are
/// some it misses by a little: the caller has the triangles as they were given, and says what a ray along a shared edge
/// meets. An entry's parts come one after another.
pub type Visit = extern "C" fn(context: *mut c_void, entry: u32, triangle: u32) -> f32;

// The contract of every function is the crate's: a pointer that isn't null points to its type for the call.
unsafe extern "C" {
    pub fn sj_build_info(out: *mut BuildInfo) -> Status;
    pub fn sj_memory(out: *mut Memory) -> Status;

    /// Starts the library, once a process. The two versions are [`JOLT_VERSION_ID`] and [`ABI_VERSION`].
    pub fn sj_start(version_id: u64, abi_version: u32) -> Status;
    /// Stops the library, once every world is destroyed and every shape and set released.
    pub fn sj_stop() -> Status;

    pub fn sj_world_create(config: *const WorldConfig, out_world: *mut u64) -> Status;
    pub fn sj_world_destroy(world: u64) -> Status;
    /// Moves the world on by `seconds`, 0.0001 to 0.1, on this thread and without the heap.
    pub fn sj_world_step(world: u64, seconds: f32, out: *mut StepReport) -> Status;
    /// Goes over every pair, so it's for a test or a tool and not for each step. Changes nothing, without the heap.
    pub fn sj_world_counts(world: u64, out: *mut WorldCounts) -> Status;
    /// Writes the whole state as bytes: the same bytes for the same state, in any process. `out_size` gets what
    /// it takes, and `buffer` may be null when `capacity` is 0. Uses the heap.
    pub fn sj_world_state(world: u64, buffer: *mut u8, capacity: u64, out_size: *mut u64) -> Status;

    /// A dynamic body too small for Jolt to turn is [`Status::INVALID_VALUE`]: one whose moments of inertia, as a
    /// vector, are no longer than 1e-6 kg m². That's a sphere under 1.3 cm in radius or a cube under about 2 cm
    /// a side, which Jolt would give the inertia of a sphere of 1 m radius. A static body may be 1 mm.
    ///
    /// Bodies go into the broadphase one at a time, which leaves its two trees, for static and dynamic bodies,
    /// out of order. Each step puts one in order, and until then awake bodies search it slowly. Measured on an
    /// Apple M5, the first step took 4.9 ms after 1,000 dynamic bodies and 123 ms after 5,000. After 5,000
    /// static ones alone it took 0.1 ms.
    pub fn sj_body_add(world: u64, desc: *const BodyDesc, out_body: *mut u64) -> Status;
    pub fn sj_body_pose(world: u64, body: u64, out: *mut Pose) -> Status;
    pub fn sj_body_velocity(world: u64, body: u64, out: *mut Velocity) -> Status;
    /// Wakes a dynamic body.
    pub fn sj_body_set_pose(world: u64, body: u64, pose: *const Pose) -> Status;
    /// Wakes a dynamic body, unless the velocity is as good as zero.
    pub fn sj_body_set_velocity(world: u64, body: u64, velocity: *const Velocity) -> Status;

    pub fn sj_shape_convex(convex: *const Convex, out: *mut *const Shape) -> Status;
    /// `vertices` are `vertex_count × 3` floats and `triangles` are `triangle_count × 3` indices into them. It keeps
    /// a copy.
    pub fn sj_shape_mesh(
        vertices: *const f32,
        vertex_count: u32,
        triangles: *const u32,
        triangle_count: u32,
        out: *mut *const Shape,
    ) -> Status;
    /// `heights` are `columns × rows`, row after row, and `holes` a bit a square in the same order, 32 to a word, set
    /// where there's no ground. It keeps a copy. Its triangles are two a square: `(i, j)`, `(i, j + 1)`,
    /// `(i + 1, j + 1)`, and then `(i, j)`, `(i + 1, j + 1)`, `(i + 1, j)`.
    pub fn sj_shape_field(
        field: *const Field,
        heights: *const u16,
        holes: *const u32,
        out: *mut *const Shape,
    ) -> Status;
    /// A set keeps the shapes it's made of, so they may go first.
    pub fn sj_shape_release(shape: *const Shape) -> Status;

    /// The same entries in the same order make the same set. At most 1,048,576.
    pub fn sj_set_create(entries: *const Entry, count: u32, out: *mut *const Set) -> Status;
    pub fn sj_set_release(set: *const Set) -> Status;
    /// A ray's cast. It never touches the heap. Any number of threads may ask one set at once: all a query shares with
    /// another is the lock on Jolt's tree, which each holds as a reader, and nothing takes it as a writer once the set
    /// is made. `out_tested` gets how many
    /// entries it tested past their bounds and memberships. `context` is handed to `visit` and otherwise left alone.
    pub fn sj_set_cast(
        set: *const Set,
        cast: *const Cast,
        visit: Option<Visit>,
        context: *mut c_void,
        out_tested: *mut u32,
    ) -> Status;
    /// A shape's, the same.
    pub fn sj_set_meet(
        set: *const Set,
        cast: *const Cast,
        meet: Option<Meet>,
        context: *mut c_void,
        out_tested: *mut u32,
    ) -> Status;
    /// Either against one convex shape that's in no set, whatever the cast's memberships. `out_met` gets 1 if it
    /// met it.
    pub fn sj_convex_meet(
        convex: *const Convex,
        place: *const Place,
        cast: *const Cast,
        out: *mut Hit,
        out_met: *mut u32,
    ) -> Status;
    /// Where a shape touches what it met, as three floats: on the part, to a millimetre, and where they touch along a line or
    /// over a face, the middle of it. A cast meets more than its caller keeps, so this is for the hits that are kept.
    /// `hit` is one that a cast of `shape` from `from` gave, of this set. A ray's is that far along it, and isn't asked.
    pub fn sj_set_point(
        set: *const Set,
        shape: *const Convex,
        from: *const Place,
        hit: *const Hit,
        out: *mut f32,
    ) -> Status;
    /// The same of one [`sj_convex_meet`] gave.
    pub fn sj_convex_point(
        convex: *const Convex,
        place: *const Place,
        shape: *const Convex,
        from: *const Place,
        hit: *const Hit,
        out: *mut f32,
    ) -> Status;
}
