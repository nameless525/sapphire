// Stand-in bridge for jolt_v2_ffi.rs without Jolt. It checks the driver: the FFI contract, the J1
// mirror comparison and its control, the labels, the JSON and the exit codes. It is not physics,
// and its numbers are not results. The bodies slide and stop, and a stopped body goes to sleep with
// its velocity set to zero, as in Jolt.
//
// JOLT_V2_CHECK_FAULT names one fault: "stale-sleeper" exports only bodies that are active after the
// step, "allocation" reports one heap allocation, "j5" fails one workload, "init" fails the start.

#include "jolt_v2_abi.h"

#include <cstdlib>
#include <cstring>
#include <vector>

struct J1World {
    std::vector<J1BodyPoseC> pose;
    std::vector<uint8_t> active, active_before;
};

static bool fault(const char *name) {
    const char *set = std::getenv("JOLT_V2_CHECK_FAULT");
    return set != nullptr && std::strcmp(set, name) == 0;
}

static JWorkloadResultC sample(double base_us, double opt_us, double work, double mem) {
    JWorkloadResultC r{};
    r.baseline_us = base_us;
    r.optimized_us = opt_us;
    r.cpu_saved_pct = (1.0 - opt_us / base_us) * 100.0;
    r.work_saved_pct = work;
    r.mem_saved_pct = mem;
    r.arena_hits = 3;
    r.state_digest = 1;
    r.passed = r.parity_ok = r.neg_control_ok = 1;
    return r;
}

extern "C" {

uint32_t jolt_v2_init_runtime(void) { return fault("init") ? 0u : 1u; }
void jolt_v2_shutdown_runtime(void) {}

J1World *j1_world_create(uint32_t num_bodies, uint32_t seed) {
    auto *w = new J1World{std::vector<J1BodyPoseC>(num_bodies), std::vector<uint8_t>(num_bodies), std::vector<uint8_t>(num_bodies)};
    for (uint32_t i = 0; i < num_bodies; ++i) {
        w->pose[i].px = static_cast<double>(seed % 7u) + i;
        w->pose[i].rw = 1.0f;
    }
    return w;
}
void j1_world_destroy(J1World *w) { delete w; }
uint32_t j1_world_get_body_id(const J1World *, uint32_t idx) { return idx; }
void j1_world_remove_all_dynamic(J1World *w) {
    w->active.assign(w->active.size(), 0);
    w->active_before = w->active;
}
void j1_world_add_body_single(J1World *, uint32_t) {}
void j1_world_add_bodies_batch(J1World *, const uint32_t *, uint32_t) {}
void j1_world_set_vel_single(J1World *w, uint32_t id, float vx, float vy, float vz) {
    w->pose[id].vx = vx;
    w->pose[id].vy = vy;
    w->pose[id].vz = vz;
    w->active[id] = 1;
}
void j1_world_get_pose_single(const J1World *w, uint32_t id, J1BodyPoseC *out) { *out = w->pose[id]; }
void j1_world_commit_commands_soa(J1World *w, const J1CmdSoaC *c) {
    for (uint32_t i = 0; i < c->count; ++i) j1_world_set_vel_single(w, c->body_ids[i], c->vx[i], c->vy[i], c->vz[i]);
}
uint32_t j1_world_export_dirty_soa(const J1World *w, J1DirtyRingOutC *out) {
    uint32_t n = 0;
    for (uint32_t i = 0; i < w->pose.size(); ++i) {
        if (!w->active[i] && (fault("stale-sleeper") || !w->active_before[i])) continue;
        const J1BodyPoseC &p = w->pose[i];
        out->entity_indices[n] = i;
        out->px[n] = p.px, out->py[n] = p.py, out->pz[n] = p.pz;
        out->rx[n] = p.rx, out->ry[n] = p.ry, out->rz[n] = p.rz, out->rw[n] = p.rw;
        out->vx[n] = p.vx, out->vy[n] = p.vy, out->vz[n] = p.vz;
        out->wx[n] = p.wx, out->wy[n] = p.wy, out->wz[n] = p.wz;
        ++n;
    }
    out->out_count = n;
    return n;
}
uint32_t j1_world_step_tick(J1World *w, uint32_t) {
    w->active_before = w->active;
    for (size_t i = 0; i < w->pose.size(); ++i) {
        if (!w->active[i]) continue;
        J1BodyPoseC &p = w->pose[i];
        p.px += static_cast<double>(p.vx) / 64.0;
        p.vx *= 0.5f;
        p.vy *= 0.5f;
        p.vz *= 0.5f;
        if (p.vx < 0.01f) {
            p.vx = p.vy = p.vz = 0.0f;
            w->active[i] = 0;
        }
    }
    return 1u;
}
uint32_t j1_world_num_active(const J1World *w) {
    uint32_t n = 0;
    for (uint8_t a : w->active) n += a;
    return n;
}
uint64_t j1_world_state_hash(const J1World *) { return 1; }
uint32_t j1_worlds_state_equal(const J1World *a, const J1World *b) {
    return std::memcmp(a->pose.data(), b->pose.data(), a->pose.size() * sizeof(J1BodyPoseC)) == 0 ? 1u : 0u;
}
uint64_t j1_world_steady_allocs(const J1World *) { return fault("allocation") ? 1 : 0; }
uint64_t j1_world_arena_hits(const J1World *) { return 5; }
uint64_t j1_world_temp_peak(const J1World *) { return 0; }

void jolt_v2_run_j2(J2DetResultC *out) {
    *out = {};
    out->base = sample(100.0, 10.0, 90.0, 80.0); // every cut is above the target
}
void jolt_v2_run_j3(JWorkloadResultC *out, J3SplitC *split) {
    *out = sample(100.0, 10.0, 90.0, -5.0); // memory grows
    *split = {};
}
void jolt_v2_run_j4(JWorkloadResultC *out, J4SplitC *split) {
    *out = sample(100.0, 10.0, 90.0, 80.0); // a synthetic baseline has no percentage label
    *split = {};
    split->contact_budget_bytes = 81920;
    split->lane_high_water_bytes = 56320;
}
void jolt_v2_run_j5(JWorkloadResultC *out) {
    *out = sample(100.0, 90.0, 10.0, 10.0); // a small saving is still a pass
    if (fault("j5")) out->passed = 0;
}
void jolt_v2_run_j6(J6RollbackResultC *out) {
    *out = {};
    out->base = sample(100.0, 10.0, 90.0, 80.0);
    out->group_tap_points = 190;
}

} // extern "C"
