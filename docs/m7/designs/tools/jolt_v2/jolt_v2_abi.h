// Sapphire Engine M7 — PhysicsCore v2 Real Upstream Jolt 5.7.0 C++17 Suite
#pragma once

#include <cstdint>

// extern "C" FFI ABI between Rust (jolt_v2_ffi.rs) and C++ (libjolt_v2_bridge.a)
// Compiled with -fno-lto and __attribute__((noinline)) so cross-language FFI
// boundaries are real and cannot be inlined away.
extern "C" {

struct J1World;

struct J1BodyPoseC {
    double px, py, pz;
    float rx, ry, rz, rw;
    float vx, vy, vz;
    float wx, wy, wz;
};

struct J1CmdSoaC {
    const uint32_t *body_ids;
    const float *vx;
    const float *vy;
    const float *vz;
    uint32_t count;
};

struct J1DirtyRingOutC {
    uint32_t *entity_indices;
    double *px;
    double *py;
    double *pz;
    float *rx;
    float *ry;
    float *rz;
    float *rw;
    float *vx;
    float *vy;
    float *vz;
    float *wx;
    float *wy;
    float *wz;
    uint32_t capacity;
    uint32_t out_count;
};

struct JWorkloadResultC {
    double baseline_us;
    double optimized_us;
    double cpu_saved_pct;
    double work_saved_pct;
    double mem_saved_pct;
    uint64_t baseline_work;
    uint64_t optimized_work;
    uint64_t mem_baseline_bytes;
    uint64_t mem_optimized_bytes;
    uint64_t steady_allocs; // backing heap allocations inside the armed blocks
    uint64_t arena_hits;    // Jolt allocations that the pre-committed arena served instead
    uint64_t temp_peak_bytes;
    uint64_t state_digest;
    double max_err;
    uint32_t passed; // correctness only: a saving never changes it
    uint32_t parity_ok;
    uint32_t neg_control_ok;
    uint32_t reserved_u32;
};
static_assert(sizeof(JWorkloadResultC) == 128, "JWorkloadResultC must match jolt_v2_ffi.rs");

struct J2DetResultC {
    JWorkloadResultC base;
    uint64_t hash_w1;
    uint64_t hash_w2;
    uint64_t hash_w3;
    uint64_t hash_w4;
    uint64_t hash_w8;
    uint32_t memcmp_all_zero;
    uint32_t ticks_verified;
    uint32_t worker_fp_entries; // pool threads that entered the deterministic FP mode
    uint32_t worker_fp_expected;
    uint32_t awake_ticks;        // of the 1,000 ticks
    uint32_t large_island_ticks; // ticks with an island of 128 or more contacts, which Jolt splits
    uint32_t threads_seen_w8;    // threads that ran contact callbacks with W = 8
    uint32_t perturbation_seen;  // a start velocity one unit off in the last place changed the state
    uint64_t callbacks_wrong_fp_mode; // contact callbacks on a thread that was not in the D7 mode
};

// J3 compares the candidate with Jolt and, for free wheels on certified tiles, with an f64 formula.
struct J3SplitC {
    double baseline_err_m;
    double formula_err_m;
    double f32_position_err_m; // control: the same formula when the hub position is rounded to f32
    uint32_t formula_wheels;
    uint32_t wheels_on_moving_boxes;
};

// J4 is a smaller simulation, not a faster kernel, so its parts are reported on their own.
struct J4SplitC {
    double tier1_us;            // the 32 movers that both arms step with ExtendedUpdate
    double tier2_controller_us; // the other 96 with ExtendedUpdate
    double tier2_batch_us;      // the same 96 on stored support planes
    uint64_t contact_budget_bytes; // 16 stored contacts per Tier-1 mover: a plan for a patched CharacterVirtual
    uint32_t tier2_fallbacks;
    uint32_t lane_high_water_bytes; // LaneAllocator: the contact span and the measured scratch
    uint32_t move_scratch_peak_bytes; // most TempAllocator bytes of one ExtendedUpdate: WalkStairs onto a steep, finely cut edge
    uint32_t move_contacts_max;
    uint32_t move_hit_overflows;      // moves in which Jolt met more than 255 hits
    uint32_t stick_scratch_peak_bytes; // the same for StickToFloor onto a steep mesh funnel
};

// One scene as a session: a peer that knows the inputs of the others five ticks late, against the run without prediction.
struct J6SceneC {
    uint32_t ticks;
    uint32_t frames;             // after the first five
    uint32_t awake_max;          // most active bodies in one tick
    uint32_t pairs_max;          // most body pairs in a saved contact stream
    uint32_t points;             // deltas made
    uint32_t delta_min;          // bytes of a delta
    uint32_t delta_p50;
    uint32_t delta_p95;
    uint32_t delta_max;
    uint32_t gap_max;            // most ticks between two points
    uint32_t pool_high;          // most bytes in use in the pool, the image and the phase overlay
    uint32_t image_high;
    uint32_t overlay_high;
    uint32_t late_frames;        // frames that end behind the present tick
    uint32_t unpredicted_frames; // of these, frames without any predicted tick
    uint32_t steps_max;          // most steps in one frame, at most 8
    uint32_t back_past_confirmed_max; // most confirmed ticks that ran again in one correction
    uint32_t exact;              // every confirmed tick and every restored one equals the reference
};

struct J6RollbackResultC {
    JWorkloadResultC base;
    uint64_t group_scratch_peak_bytes;
    uint64_t stock_snapshot_bytes;
    uint64_t delta_snapshot_bytes; // largest of the eight ticks
    uint64_t delta_wakes_bytes;    // the same with 24 more bodies awake in every tick
    uint64_t pool_bytes;           // in use after eight ticks: deltas and gameplay logs
    uint64_t restore_image_bytes;  // the newest point as plain bytes
    uint64_t overlay_bytes;        // scratch of one point or restore
    double restore_m8_us;          // eight deltas applied and the world restored
    uint32_t eq_m1_k_k1_k60;
    uint32_t eq_m4_k_k1_k60;
    uint32_t eq_m8_k_k1_k60;
    uint32_t eq_wakes;             // the same three with 24 more bodies awake in every tick
    uint32_t limit_kept;           // a delta one byte over its limit is refused and changes nothing
    uint32_t damage_refused;       // a flipped bit in the pool or the image stops the restore before the first write
    uint32_t slept_in_window;      // one body slept in a speculative tick and woke by the rollback, one slept by K + 60
    uint32_t group_tap_points;     // summed point bound of the admitted arrangement, at most 256
    uint32_t contacts_at_k;        // saved character contacts at K, so contact records are tested
    uint32_t force_refused;        // a pending force and a pending torque at the boundary were refused
    uint32_t character_records;    // character records compared with the controller and with a restored twin
    uint32_t character_fields_missing; // bit per saved field that never changed in them, so a loss would not show
    uint32_t session_controls;     // bit per rule of a session that was left out and seen; 127 means all
    uint32_t reserved_u32;
    J6SceneC scenes[10];           // see J6_SCENES in jolt_v2_ffi.rs
};

static_assert(sizeof(J1BodyPoseC) == 64, "J1BodyPoseC must match jolt_v2_ffi.rs");
static_assert(sizeof(J2DetResultC) == 208, "J2DetResultC must match jolt_v2_ffi.rs");
static_assert(sizeof(J3SplitC) == 32, "J3SplitC must match jolt_v2_ffi.rs");
static_assert(sizeof(J4SplitC) == 56, "J4SplitC must match jolt_v2_ffi.rs");
static_assert(sizeof(J6SceneC) == 72, "J6SceneC must match jolt_v2_ffi.rs");
static_assert(sizeof(J6RollbackResultC) == 968, "J6RollbackResultC must match jolt_v2_ffi.rs");

// Runtime lifecycle
__attribute__((noinline)) uint32_t jolt_v2_init_runtime(void);
__attribute__((noinline)) void jolt_v2_shutdown_runtime(void);

// J1 real Rust <-> C++ FFI primitives
__attribute__((noinline)) J1World *j1_world_create(uint32_t num_bodies, uint32_t seed);
__attribute__((noinline)) void j1_world_destroy(J1World *w);
__attribute__((noinline)) uint32_t j1_world_get_body_id(const J1World *w, uint32_t idx);
__attribute__((noinline)) void j1_world_remove_all_dynamic(J1World *w);
__attribute__((noinline)) void j1_world_add_body_single(J1World *w, uint32_t body_id);
__attribute__((noinline)) void j1_world_add_bodies_batch(J1World *w, const uint32_t *body_ids, uint32_t count);
__attribute__((noinline)) void j1_world_set_vel_single(J1World *w, uint32_t body_id, float vx, float vy, float vz);
__attribute__((noinline)) void j1_world_get_pose_single(const J1World *w, uint32_t body_id, J1BodyPoseC *out_pose);
__attribute__((noinline)) void j1_world_commit_commands_soa(J1World *w, const J1CmdSoaC *cmds);
__attribute__((noinline)) uint32_t j1_world_export_dirty_soa(const J1World *w, J1DirtyRingOutC *out_ring);
__attribute__((noinline)) uint32_t j1_world_step_tick(J1World *w, uint32_t arm_alloc_guard);
__attribute__((noinline)) uint32_t j1_world_num_active(const J1World *w);
__attribute__((noinline)) uint64_t j1_world_state_hash(const J1World *w);
__attribute__((noinline)) uint32_t j1_worlds_state_equal(const J1World *a, const J1World *b);
__attribute__((noinline)) uint64_t j1_world_steady_allocs(const J1World *w);
__attribute__((noinline)) uint64_t j1_world_arena_hits(const J1World *w);
__attribute__((noinline)) uint64_t j1_world_temp_peak(const J1World *w);

// J2..J6 runners
__attribute__((noinline)) void jolt_v2_run_j2(J2DetResultC *out);
__attribute__((noinline)) void jolt_v2_run_j3(JWorkloadResultC *out, J3SplitC *split);
__attribute__((noinline)) void jolt_v2_run_j4(JWorkloadResultC *out, J4SplitC *split);
__attribute__((noinline)) void jolt_v2_run_j5(JWorkloadResultC *out);
__attribute__((noinline)) void jolt_v2_run_j6(J6RollbackResultC *out);

} // extern "C"
