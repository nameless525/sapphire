// The C ABI between Sapphire and Jolt Physics. `src/lib.rs` declares the same types and functions in Rust, and the
// build info's sizes hold the two together.
//
// Rules for every function here:
//   - It returns a status and never throws, traps or aborts on what it was given. The one abort is running out of memory.
//   - A null pointer, a dead or foreign handle and a value outside its range each return an error and change nothing.
//   - A pointer that isn't null must point to its type, as in any C function: that can't be checked.
//   - A world is used by one thread at a time. A call that finds another one inside the world returns SJ_BUSY.
//   - A shape and a set never change once made, so any number of threads may use one at once. Each is a plain pointer:
//     it must be alive for the whole call, and released once, with nobody using it.
#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef int32_t SjStatus;
enum
{
    SJ_OK = 0,
    SJ_NOT_STARTED = 1,        // sj_start hasn't run
    SJ_ALREADY_STARTED = 2,    // the library runs
    SJ_STOPPED = 3,            // sj_stop ran, and a process starts the library once
    SJ_BUSY = 4,               // another thread is starting, stopping or inside this world
    SJ_VERSION_MISMATCH = 5,   // the caller, the bridge or Jolt was built from something else
    SJ_WORLDS_ALIVE = 6,       // sj_stop with a world not destroyed
    SJ_NULL_POINTER = 7,
    SJ_INVALID_VALUE = 8,      // not finite, not a unit quaternion or outside the range the type's comment gives
    SJ_BAD_WORLD = 9,
    SJ_BAD_BODY = 10,          // no such body in this world
    SJ_TOO_MANY_WORLDS = 11,
    SJ_WORLD_FULL = 12,        // max_bodies are in it, or a figure or solids, or bodies where those are to go, or all the
                               // solids of several parts that it has room for
    SJ_STATIC_BODY = 13,       // a velocity for a static body
    SJ_STEP_OVERFLOW = 14,     // the step ran, but dropped contacts that didn't fit: SjStepReport::overflow says which
    SJ_BUFFER_TOO_SMALL = 15,
    SJ_HELD = 16,              // sj_stop with a shape or a set not released
    SJ_BAD_SHAPE = 17,         // Jolt won't build a shape from these triangles
    SJ_NO_FIGURE = 18,         // no figure in this world (figure.h)
    SJ_NO_SOLIDS = 19,         // no solids in this world (solids.h)
    SJ_TAKEN = 20              // a solid has this number
};

// How the library was built. Every flag is 0 or 1.
typedef struct SjBuildInfo
{
    uint64_t version_id;                   // Jolt's own JPH_VERSION_ID: its version and most of its definitions
    uint32_t abi_version;                  // SJ_ABI_VERSION
    uint32_t double_precision;             // JPH_DOUBLE_PRECISION
    uint32_t cross_platform_deterministic; // JPH_CROSS_PLATFORM_DETERMINISTIC
    uint32_t object_layer_bits;            // JPH_OBJECT_LAYER_BITS
    uint32_t cache_line_size;              // JPH_CACHE_LINE_SIZE
    uint32_t broadphase_reserve;           // JPH_BROADPHASE_RESERVE
    uint32_t asserts;                      // JPH_ENABLE_ASSERTS
    uint32_t profiler;                     // JPH_PROFILE_ENABLED or JPH_EXTERNAL_PROFILE
    uint32_t debug_renderer;               // JPH_DEBUG_RENDERER
    uint32_t object_stream;                // JPH_OBJECT_STREAM
    uint32_t fp_exceptions;                // JPH_FLOATING_POINT_EXCEPTIONS_ENABLED
    uint32_t allocators_disabled;          // JPH_DISABLE_TEMP_ALLOCATOR or JPH_DISABLE_CUSTOM_ALLOCATOR
    uint32_t cpp_exceptions;
    uint32_t rtti;
    uint32_t simd;                         // SJ_SIMD_*
    uint32_t fused;                        // 1 if a * b + c rounded once, in float or double, when this was called
    uint32_t size_object_layer;            // sizeof of Jolt's types that differ between builds...
    uint32_t size_body_id;
    uint32_t size_body;
    uint32_t size_vec3;
    uint32_t size_rvec3;
    uint32_t size_transformed_shape;
    uint32_t size_build_info;              // ...and of this header's
    uint32_t size_memory;
    uint32_t size_world_config;
    uint32_t size_pose;
    uint32_t size_velocity;
    uint32_t size_body_desc;
    uint32_t size_step_report;
    uint32_t size_world_counts;
    uint32_t size_convex;
    uint32_t size_place;
    uint32_t size_field;
    uint32_t size_entry;
    uint32_t size_cast;
    uint32_t size_hit;
} SjBuildInfo;

#define SJ_ABI_VERSION 13u

enum
{
    SJ_SIMD_OTHER = 0,  // none, or more than the baseline
    SJ_SIMD_NEON = 1,
    SJ_SIMD_SSE4_2 = 2  // and neither AVX nor FMA
};

// What Jolt has asked of the heap since the process began.
typedef struct SjMemory
{
    uint64_t allocations;
    uint64_t reallocations;
    uint64_t frees;
} SjMemory;

// A world's fixed capacities.
typedef struct SjWorldConfig
{
    uint32_t max_bodies;              // 1 to 65,536
    uint32_t max_body_pairs;          // 4 to 262,144: pairs near each other that room is made for
    uint32_t max_contact_constraints; // 4 to 131,072: touching pairs the solver takes, 504 bytes each
    float gravity[3];                 // m/s², each at most 1,000 either way
} SjWorldConfig;
// A step remembers its pairs, 40 bytes each, in one block with their contacts, whose share is for four points each. So
// it has more pairs than max_body_pairs wherever contacts are fewer or smaller, and overflows with them only once the
// block is full. max_contact_constraints is exact.

typedef struct SjPose
{
    double position[3]; // metres, each at most 1,000,000 either way
    float rotation[4];  // x, y, z, w: a unit quaternion, its squared length within 1e-5 of 1
} SjPose;

typedef struct SjVelocity
{
    float linear[3];  // m/s, at most 500 long
    float angular[3]; // rad/s, at most 15π long
} SjVelocity;

enum { SJ_BOX = 0, SJ_SPHERE = 1, SJ_CAPSULE = 2 };
enum { SJ_STATIC = 0, SJ_DYNAMIC = 1, SJ_KINEMATIC = 2 }; // the last for a solid alone (solids.h)

typedef struct SjBodyDesc
{
    SjPose pose;
    // Each from 1 mm to 10 km, and 0 where a shape has none. A dynamic body has a larger minimum: sj_body_add.
    //   box:     half extents along x, y and z
    //   sphere:  radius, 0, 0
    //   capsule: half height of the cylinder between the caps along y, radius, 0
    float size[3];
    uint32_t shape;  // SJ_BOX...
    uint32_t motion; // SJ_STATIC...
} SjBodyDesc;

typedef struct SjStepReport
{
    uint32_t overflow;      // Jolt's EPhysicsUpdateError bits: 1 manifold cache, 2 body pairs, 4 contact constraints
    uint32_t active_bodies; // awake after the step
    uint64_t temp_peak;     // bytes of the step's own memory it used at most
    uint64_t temp_capacity; // bytes of it there are
} SjStepReport;

// What a world's last step worked on.
typedef struct SjWorldCounts
{
    uint32_t awake;    // bodies awake now, those that are driven among them
    uint32_t pairs;    // pairs near enough to touch, which may be more than SjWorldConfig::max_body_pairs
    uint32_t contacts; // pairs of surfaces near enough for a contact, at most max_contact_constraints
} SjWorldCounts;

// ---- Static sets: what stands still, to cast shapes against

typedef struct SjShape SjShape;
typedef struct SjSet SjSet;

typedef struct SjConvex
{
    // As SjBodyDesc::size, each at least 0 and a radius above it. More than 1,000 km counts as that.
    float size[3];
    uint32_t shape; // SJ_BOX...
} SjConvex;

typedef struct SjPlace
{
    float position[3]; // metres, finite
    float rotation[4]; // x, y, z, w: a unit quaternion, its squared length within 1e-3 of 1
} SjPlace;

// A grid of heights. Sample (i, j) stands at (i * spacing, height, j * spacing), and a height is
// height_min + value * (height_max - height_min) / 65535.
typedef struct SjField
{
    float spacing;    // above 0
    uint32_t columns; // samples along +X, at least 2
    uint32_t rows;    // samples along +Z, at least 2; with columns, at most 2^30 squares
    float height_min;
    float height_max; // above height_min
} SjField;

typedef struct SjEntry
{
    const SjShape *shape;
    SjPlace place;
    uint32_t memberships;
} SjEntry;

// A convex shape moving in a straight line, never turning. A direction of 0 moves nowhere: it meets what the shape
// overlaps where it stands.
typedef struct SjCast
{
    SjConvex shape; // a sphere of radius 0 is a ray
    SjPlace place;
    float direction[3]; // a unit vector, its squared length within 1e-3 of 1, or 0 for a shape
    float reach;        // metres, at least 0
    uint32_t take;      // entries with any of these memberships...
    uint32_t leave;     // ...and none of these
    uint32_t all;       // 1: what the caller returns bounds the rest of one entry, and not the rest of the cast
    // 1: a round shape that stays in place is told how deep it is, the way out and where, which a hit says nothing of
    // otherwise. A box can't ask.
    uint32_t depth;
} SjCast;

// What a cast met of one part of an entry, in the world.
typedef struct SjHit
{
    uint32_t entry;    // its place in the set
    uint32_t triangle; // or SJ_NO_TRIANGLE
    float distance;    // metres on the way, 0 where it starts
    float depth;       // metres the two overlap where the shape starts, and 0 for one met further on
    float normal[3];   // a unit vector from the part toward the shape: the way out of an overlap
    // How fast a box closes the slowest of the ways it was already touching the part, for a metre a second: about 0 for
    // one that slides flush along it. FLT_MAX for none, or a round shape.
    float pressed;
    // For sj_set_point and sj_convex_point, which say where the two touch, in the part's own space.
    double at[3], near[3], across[3];
} SjHit;

// Called for each part a cast meets. Returns how far, in metres, whatever comes next is still wanted, or less than 0 for
// no further. A part a hair past that may still be handed over. It must not unwind.
typedef float (*SjMeet)(void *context, const SjHit *hit);

#define SJ_NO_TRIANGLE 0xffffffffu

// Called for each part of an entry a ray may touch within its reach: for a convex shape once, with SJ_NO_TRIANGLE, and
// for a mesh or a field a triangle at a time. Returns how far, in metres, whatever comes next is still wanted, or less
// than 0 for no further. Every part the ray touches within that is handed over, and so are some it misses by a little:
// the caller has the triangles as they were given, and says what a ray along a shared edge meets. An entry's parts come
// one after another. It must not unwind.
typedef float (*SjVisit)(void *context, uint32_t entry, uint32_t triangle);

SjStatus sj_build_info(SjBuildInfo *out) noexcept;
SjStatus sj_memory(SjMemory *out) noexcept;

// Once a process. `version_id` and `abi_version` are what the caller expects of the build info.
SjStatus sj_start(uint64_t version_id, uint32_t abi_version) noexcept;
// Once every world is destroyed and every shape and set released.
SjStatus sj_stop(void) noexcept;

SjStatus sj_world_create(const SjWorldConfig *config, uint64_t *out_world) noexcept;
SjStatus sj_world_destroy(uint64_t world) noexcept;
// Moves the world on by `seconds`, 0.0001 to 0.1, on the calling thread and without the heap.
SjStatus sj_world_step(uint64_t world, float seconds, SjStepReport *out) noexcept;
// Goes over every pair, so it's for a test or a tool and not for each step. Changes nothing, without the heap.
SjStatus sj_world_counts(uint64_t world, SjWorldCounts *out) noexcept;
// Writes the whole state as bytes: the same bytes for the same state, in any process. `out_size` gets the bytes it
// takes, and `buffer` may be null when `capacity` is 0. Uses the heap.
SjStatus sj_world_state(uint64_t world, uint8_t *buffer, uint64_t capacity, uint64_t *out_size) noexcept;

// A dynamic body too small for Jolt to turn is SJ_INVALID_VALUE: one whose moments of inertia, as a vector, are no
// longer than 1e-6 kg m². That's a sphere under 1.3 cm in radius or a cube under about 2 cm a side, which Jolt would
// give the inertia of a sphere of 1 m radius. A static body may be 1 mm.
//
// Bodies go into the broadphase one at a time, which leaves its two trees, for static and dynamic bodies, out of order.
// Each step puts one in order, and until then awake bodies search it slowly. Measured on an Apple M5, the first step
// took 4.9 ms after 1,000 dynamic bodies and 123 ms after 5,000. After 5,000 static ones alone it took 0.1 ms.
SjStatus sj_body_add(uint64_t world, const SjBodyDesc *desc, uint64_t *out_body) noexcept;
SjStatus sj_body_pose(uint64_t world, uint64_t body, SjPose *out) noexcept;
SjStatus sj_body_velocity(uint64_t world, uint64_t body, SjVelocity *out) noexcept;
// Wakes a dynamic body.
SjStatus sj_body_set_pose(uint64_t world, uint64_t body, const SjPose *pose) noexcept;
// Wakes a dynamic body, unless the velocity is as good as zero.
SjStatus sj_body_set_velocity(uint64_t world, uint64_t body, const SjVelocity *velocity) noexcept;

SjStatus sj_shape_convex(const SjConvex *convex, const SjShape **out) noexcept;
// A triangle is three indices into the vertices, three floats each. It keeps a copy, and hands `visit` each triangle by
// its place here.
SjStatus sj_shape_mesh(const float *vertices, uint32_t vertex_count, const uint32_t *triangles, uint32_t triangle_count,
    const SjShape **out) noexcept;
// `heights` are columns * rows, row after row. `holes` has a bit a square in the same order, 32 to a word, set where
// there's no ground. Its triangles are two a square: (i, j), (i, j + 1), (i + 1, j + 1) and (i, j), (i + 1, j + 1),
// (i + 1, j).
SjStatus sj_shape_field(const SjField *field, const uint16_t *heights, const uint32_t *holes, const SjShape **out) noexcept;
// A set keeps the shapes it's made of, so they may go first.
SjStatus sj_shape_release(const SjShape *shape) noexcept;

// The same entries in the same order make the same set. At most 1,048,576.
SjStatus sj_set_create(const SjEntry *entries, uint32_t count, const SjSet **out) noexcept;
SjStatus sj_set_release(const SjSet *set) noexcept;
// A ray's cast, and a shape's. Neither touches the heap, and any number of threads may ask one set at once. Jolt's tree has a
// lock that each query holds as a reader. Only a change to the tree takes it as a writer, and a set that's made has none.
// `out_tested` gets how many entries it tested past their bounds and memberships.
SjStatus sj_set_cast(const SjSet *set, const SjCast *cast, SjVisit visit, void *context, uint32_t *out_tested) noexcept;
SjStatus sj_set_meet(const SjSet *set, const SjCast *cast, SjMeet meet, void *context, uint32_t *out_tested) noexcept;
// Either against one convex shape that's in no set, whatever the cast's memberships. `out_met` gets 1 if it met it.
// A ray at a ball or a capsule is in single precision from where it starts: from 15 m off, up to 9 mm out on a thin one.
SjStatus sj_convex_meet(const SjConvex *convex, const SjPlace *place, const SjCast *cast, SjHit *out,
    uint32_t *out_met) noexcept;

// Where a shape touches what it met, as three floats: on the part, to a millimetre, and where they touch along a line or over a
// face, the middle of it. A cast meets more than its caller keeps, so this is for the hits that are kept. `hit` is one that a
// cast of `shape` from `from` gave, of this set or this convex shape. A ray's is that far along it, and isn't asked.
SjStatus sj_set_point(const SjSet *set, const SjConvex *shape, const SjPlace *from, const SjHit *hit, float *out) noexcept;
SjStatus sj_convex_point(const SjConvex *convex, const SjPlace *place, const SjConvex *shape, const SjPlace *from,
    const SjHit *hit, float *out) noexcept;

#ifdef __cplusplus
}
#endif
