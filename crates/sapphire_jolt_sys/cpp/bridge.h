// The C ABI between Sapphire and Jolt Physics. `src/lib.rs` declares the same types and functions in Rust, and the
// build info's sizes hold the two together.
//
// Rules for every function here:
//   - It returns a status and never throws, traps or aborts on what it was given. The one abort is running out of memory.
//   - A null pointer, a dead or foreign handle and a value outside its range each return an error and change nothing.
//   - A pointer that isn't null must point to its type, as in any C function: that can't be checked.
//   - A world is used by one thread at a time. A call that finds another one inside the world returns SJ_BUSY.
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
    SJ_WORLD_FULL = 12,        // max_bodies are in it
    SJ_STATIC_BODY = 13,       // a velocity for a static body
    SJ_STEP_OVERFLOW = 14,     // the step ran, but dropped contacts that didn't fit: SjStepReport::overflow says which
    SJ_BUFFER_TOO_SMALL = 15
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
} SjBuildInfo;

#define SJ_ABI_VERSION 1u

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
    uint32_t max_body_pairs;          // 4 to 262,144: pairs with touching bounds
    uint32_t max_contact_constraints; // 4 to 131,072: touching pairs the solver takes, 504 bytes each
    float gravity[3];                 // m/s², each at most 1,000 either way
} SjWorldConfig;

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
enum { SJ_STATIC = 0, SJ_DYNAMIC = 1 };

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

SjStatus sj_build_info(SjBuildInfo *out) noexcept;
SjStatus sj_memory(SjMemory *out) noexcept;

// Once a process. `version_id` and `abi_version` are what the caller expects of the build info.
SjStatus sj_start(uint64_t version_id, uint32_t abi_version) noexcept;
// Once every world is destroyed.
SjStatus sj_stop(void) noexcept;

SjStatus sj_world_create(const SjWorldConfig *config, uint64_t *out_world) noexcept;
SjStatus sj_world_destroy(uint64_t world) noexcept;
// Moves the world on by `seconds`, 0.0001 to 0.1, on the calling thread and without the heap.
SjStatus sj_world_step(uint64_t world, float seconds, SjStepReport *out) noexcept;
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

#ifdef __cplusplus
}
#endif
