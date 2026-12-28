// Sapphire Engine M7 — PhysicsCore v2 Real Upstream Jolt 5.7.0 C++17 Suite
// Workloads J1 (Rust <-> C++ FFI bridge), J2 (MT determinism + lock-free worker-slab contacts),
// J3 (3-layer isolation + QbvhWindow128 leaves cast with TransformedShape::CastRay + FlatRoadTile16V2),
// J4 (CharacterVirtual 2-tier LOD on an uneven mesh + MoverSupportSoa8V2),
// J5 (MutableCompoundShape edits + timed Steiner/Jacobi with I_min >= 0.25*I_max + BS2 octant swap).
// `passed` is correctness only. A saving is printed with a label and never fails a run.

#include "jolt_v2_common.h"
#include "jolt_v2_delta.h"

#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/JobSystemThreadPool.h>
#include <Jolt/Core/UnorderedSet.h>
#include <Jolt/Math/Trigonometry.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Body/BodyInterface.h>
#include <Jolt/Physics/Body/BodyLock.h>
#include <Jolt/Physics/Character/CharacterVirtual.h>
#include <Jolt/Physics/Collision/BroadPhase/BroadPhaseLayer.h>
#include <Jolt/Physics/Collision/CastResult.h>
#include <Jolt/Physics/Collision/CollidePointResult.h>
#include <Jolt/Physics/Collision/CollisionCollectorImpl.h>
#include <Jolt/Physics/Collision/ContactListener.h>
#include <Jolt/Physics/Collision/NarrowPhaseQuery.h>
#include <Jolt/Physics/Collision/RayCast.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/MeshShape.h>
#include <Jolt/Physics/Collision/Shape/MutableCompoundShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/Shape/StaticCompoundShape.h>
#include <Jolt/Physics/Collision/TransformedShape.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/StateRecorderImpl.h>
#include <Jolt/RegisterTypes.h>

#include <array>
#include <functional>
#include <memory>
#include <mutex>
#include <new>
#include <thread>

using namespace JPH;
using namespace sapphire::jolt_v2;

namespace sapphire::jolt_v2 {

AllocGuardState &alloc_guard() {
    static AllocGuardState g_guard;
    return g_guard;
}

static AllocateFunction g_orig_alloc = nullptr;
static ReallocateFunction g_orig_realloc = nullptr;
static FreeFunction g_orig_free = nullptr;
static AlignedAllocateFunction g_orig_aligned_alloc = nullptr;
static AlignedFreeFunction g_orig_aligned_free = nullptr;
static bool g_guard_installed = false;

static void *guarded_alloc(size_t n) {
    auto &g = alloc_guard();
    if (g.armed.load(std::memory_order_acquire)) {
        if (void *slot = g.try_take_slot(n)) {
            return slot;
        }
        g.note_backing(n);
    }
    return g_orig_alloc(n);
}

static void guarded_free(void *p) {
    if (!p) return;
    if (alloc_guard().try_release_slot(p)) {
        return;
    }
    g_orig_free(p);
}

static void *guarded_realloc(void *p, size_t old_n, size_t new_n) {
    auto &g = alloc_guard();
    if (p && g.owns_ptr(p)) {
        if (new_n <= AllocGuardState::kSlotSize) {
            AllocGuardState::resize_slot(p, new_n);
            return p; // Pre-committed 64 KiB arena slot satisfies growth in-place (0 OS allocs)
        }
        void *fresh = g_orig_alloc(new_n);
        if (fresh && old_n > 0) std::memcpy(fresh, p, std::min(old_n, new_n));
        g.try_release_slot(p);
        if (g.armed.load(std::memory_order_acquire)) {
            g.note_backing(new_n);
        }
        return fresh;
    }
    if (g.armed.load(std::memory_order_acquire)) {
        if (p == nullptr) {
            if (void *slot = g.try_take_slot(new_n)) {
                return slot;
            }
        }
        g.note_backing(new_n);
    }
    return g_orig_realloc(p, old_n, new_n);
}

static void *guarded_aligned_alloc(size_t n, size_t align) {
    auto &g = alloc_guard();
    if (g.armed.load(std::memory_order_acquire)) {
        if (align <= 128) {
            if (void *slot = g.try_take_slot(n)) {
                return slot;
            }
        }
        g.note_backing(n);
    }
    return g_orig_aligned_alloc(n, align);
}

static void guarded_aligned_free(void *p) {
    if (!p) return;
    if (alloc_guard().try_release_slot(p)) {
        return;
    }
    g_orig_aligned_free(p);
}

void install_jolt_alloc_guard_once() {
    if (g_guard_installed) return;
    RegisterDefaultAllocator();
    g_orig_alloc = JPH::Allocate;
    g_orig_realloc = JPH::Reallocate;
    g_orig_free = JPH::Free;
    g_orig_aligned_alloc = JPH::AlignedAllocate;
    g_orig_aligned_free = JPH::AlignedFree;

    JPH::Allocate = guarded_alloc;
    JPH::Reallocate = guarded_realloc;
    JPH::Free = guarded_free;
    JPH::AlignedAllocate = guarded_aligned_alloc;
    JPH::AlignedFree = guarded_aligned_free;
    g_guard_installed = true;
}

} // namespace sapphire::jolt_v2

// The guard must also see the standard library: a std::vector that grows inside an armed block is
// a heap allocation although JPH::Allocate never runs. Exceptions are off, so failure aborts.
static void *counted_new(std::size_t n, std::size_t align) {
    auto &g = alloc_guard();
    if (g.armed.load(std::memory_order_acquire)) g.note_backing(n);
    void *p = nullptr;
    if (align <= alignof(std::max_align_t)) {
        p = std::malloc(n ? n : 1);
    } else if (posix_memalign(&p, align, n ? n : 1) != 0) {
        p = nullptr;
    }
    if (!p) std::abort();
    return p;
}
void *operator new(std::size_t n) { return counted_new(n, 0); }
void *operator new[](std::size_t n) { return counted_new(n, 0); }
void *operator new(std::size_t n, std::align_val_t a) { return counted_new(n, static_cast<std::size_t>(a)); }
void *operator new[](std::size_t n, std::align_val_t a) { return counted_new(n, static_cast<std::size_t>(a)); }
void operator delete(void *p) noexcept { std::free(p); }
void operator delete[](void *p) noexcept { std::free(p); }
void operator delete(void *p, std::size_t) noexcept { std::free(p); }
void operator delete[](void *p, std::size_t) noexcept { std::free(p); }
void operator delete(void *p, std::align_val_t) noexcept { std::free(p); }
void operator delete[](void *p, std::align_val_t) noexcept { std::free(p); }
void operator delete(void *p, std::size_t, std::align_val_t) noexcept { std::free(p); }
void operator delete[](void *p, std::size_t, std::align_val_t) noexcept { std::free(p); }

namespace {

// Deterministic SplitMix64 PRNG
struct SplitMix64 {
    uint64_t state;
    explicit SplitMix64(uint64_t seed) : state(seed) {}
    uint64_t next_u64() {
        uint64_t z = (state += 0x9E3779B97F4A7C15ULL);
        z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ULL;
        z = (z ^ (z >> 27)) * 0x94D049BB133111EBULL;
        return z ^ (z >> 31);
    }
    float next_f32() {
        return static_cast<float>((next_u64() >> 40) & 0xFFFFFFULL) / static_cast<float>(1u << 24);
    }
    float range_f32(float lo, float hi) {
        return lo + (hi - lo) * next_f32();
    }
};

// 64-bit ObjectLayers and 3 BroadPhase layers for D7/D8 isolation.
namespace Layers {
static constexpr ObjectLayer STATIC = 0;
static constexpr ObjectLayer MOVING = 1;
static constexpr ObjectLayer DEBRIS = 2;
static constexpr ObjectLayer TIER2_PARKED = 3;
} // namespace Layers

namespace BPLayers {
static constexpr BroadPhaseLayer STATIC(0);
static constexpr BroadPhaseLayer MOVING(1);
static constexpr BroadPhaseLayer DEBRIS(2);
static constexpr uint NUM_LAYERS = 3;
} // namespace BPLayers

struct ThreeLayerTable final : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
    bool debris_self_collide = false;

    explicit ThreeLayerTable(bool debris_collide = false) : debris_self_collide(debris_collide) {}

    uint GetNumBroadPhaseLayers() const override { return BPLayers::NUM_LAYERS; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer layer) const override {
        if (layer == Layers::STATIC) return BPLayers::STATIC;
        if (layer == Layers::DEBRIS) return BPLayers::DEBRIS;
        return BPLayers::MOVING;
    }
    bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override {
        if (a == Layers::TIER2_PARKED) return false;
        if (a == Layers::STATIC) return b == BPLayers::MOVING || b == BPLayers::DEBRIS;
        if (a == Layers::DEBRIS) {
            if (b == BPLayers::DEBRIS) return debris_self_collide;
            return true;
        }
        return true;
    }
    bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override {
        if (a == Layers::TIER2_PARKED || b == Layers::TIER2_PARKED) return false;
        if (a == Layers::STATIC && b == Layers::STATIC) return false;
        if (a == Layers::DEBRIS && b == Layers::DEBRIS) return debris_self_collide;
        return true;
    }
};

// Naive 1-layer broadphase table (baseline for J3)
struct SingleLayerTable final : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
    uint GetNumBroadPhaseLayers() const override { return 1; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer) const override { return BroadPhaseLayer(0); }
    bool ShouldCollide(ObjectLayer, BroadPhaseLayer) const override { return true; }
    bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override {
        return !(a == Layers::STATIC && b == Layers::STATIC);
    }
};

// Terrain MeshShape patch of grid_n x grid_n quads (2 * grid_n^2 triangles) under height_at(x, z)
template <class Height>
Ref<Shape> create_height_mesh(int grid_n, float cell_size, Height &&height_at) {
    TriangleList tris;
    tris.reserve(static_cast<size_t>(grid_n * grid_n * 2));
    const float half = 0.5f * static_cast<float>(grid_n) * cell_size;
    for (int iz = 0; iz < grid_n; ++iz) {
        for (int ix = 0; ix < grid_n; ++ix) {
            float x0 = static_cast<float>(ix) * cell_size - half;
            float z0 = static_cast<float>(iz) * cell_size - half;
            float x1 = x0 + cell_size;
            float z1 = z0 + cell_size;
            Float3 v00(x0, height_at(x0, z0), z0);
            Float3 v10(x1, height_at(x1, z0), z0);
            Float3 v01(x0, height_at(x0, z1), z1);
            Float3 v11(x1, height_at(x1, z1), z1);
            tris.push_back(Triangle(v00, v01, v10));
            tris.push_back(Triangle(v10, v01, v11));
        }
    }
    MeshShapeSettings settings(tris);
    Shape::ShapeResult res = settings.Create();
    if (res.HasError()) std::abort();
    return res.Get();
}

Sample64 sample_body(const Body &b) {
    RVec3 p = b.GetPosition();
    Quat r = b.GetRotation();
    Vec3 v = b.GetLinearVelocity();
    Vec3 av = b.GetAngularVelocity();
    return Sample64{{p.GetX(), p.GetY(), p.GetZ()},
                    {r.GetX(), r.GetY(), r.GetZ(), r.GetW()},
                    {v.GetX(), v.GetY(), v.GetZ()},
                    {av.GetX(), av.GetY(), av.GetZ()}};
}

// Bytes of a shape and of everything it refers to, as Jolt counts them.
uint64_t shape_bytes(const Shape &shape, Shape::VisitedShapes &visited) {
    return shape.GetStatsRecursive(visited).mSizeBytes;
}

double saved_pct(double base, double opt) { return base > 0.0 ? (1.0 - opt / base) * 100.0 : 0.0; }

// Runs both arms AB, BA, AB, ... for 2 warm-up and 9 measured rounds; returns the median times.
// `before` runs before each arm and is not timed.
template <class Clock, class Before, class Base, class Opt>
void time_pair(Clock &&clock, Before &&before, Base &&base, Opt &&opt, double &base_us, double &opt_us) {
    std::vector<double> b_times, o_times;
    const auto lap = [&](auto &&arm) {
        before();
        const uint64_t t0 = clock();
        arm();
        return static_cast<double>(clock() - t0) / 1000.0;
    };
    for (int r = -2; r < 9; ++r) {
        double b, o;
        if ((r & 1) == 0) {
            b = lap(base);
            o = lap(opt);
        } else {
            o = lap(opt);
            b = lap(base);
        }
        if (r >= 0) {
            b_times.push_back(b);
            o_times.push_back(o);
        }
    }
    base_us = median_vec(b_times);
    opt_us = median_vec(o_times);
}

} // namespace

// ============================================================================
// J1 World Definition & Real extern "C" Rust <-> C++ FFI Primitives
// ============================================================================
struct J1World {
    ThreeLayerTable layers{false};
    PhysicsSystem system;
    PeakTempAllocator temp{4 * 1024 * 1024};
    JobSystemSingleThreaded jobs{cMaxPhysicsJobs};
    BodyID floor_id;
    std::vector<BodyID> dynamic_ids;
    std::vector<BodyID> scratch_batch_ids;
    std::vector<uint32_t> body_id_to_idx;
    std::vector<uint32_t> dirty_indices_scratch;
    std::vector<uint32_t> active_before; // entity indices that were active when the step began
    uint64_t steady_allocs = 0;
    uint64_t arena_hits = 0;
    uint64_t temp_peak = 0;
};

static bool g_runtime_initialized = false;

// Entity indices of the bodies that are active now.
static void append_active_entities(const J1World &w, std::vector<uint32_t> &out) {
    const uint32_t active_n = w.system.GetNumActiveBodies(EBodyType::RigidBody);
    const BodyID *active_ids = w.system.GetActiveBodiesUnsafe(EBodyType::RigidBody);
    for (uint32_t i = 0; i < active_n; ++i) {
        const uint32_t bidx = active_ids[i].GetIndex();
        if (bidx < w.body_id_to_idx.size() && w.body_id_to_idx[bidx] != UINT32_MAX) out.push_back(w.body_id_to_idx[bidx]);
    }
}

extern "C" {

__attribute__((noinline)) uint32_t jolt_v2_init_runtime(void) {
    if (g_runtime_initialized) return 1u;
    if (!VerifyJoltVersionID()) return 0u;
    install_jolt_alloc_guard_once();
    Factory::sInstance = new Factory();
    RegisterTypes();
    g_runtime_initialized = true;
    return 1u;
}

__attribute__((noinline)) void jolt_v2_shutdown_runtime(void) {
    if (!g_runtime_initialized) return;
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
    g_runtime_initialized = false;
}

__attribute__((noinline)) J1World *j1_world_create(uint32_t num_bodies, uint32_t seed) {
    ScopedDeterministicFpMode fp_guard;
    auto *w = new J1World();
    w->system.Init(num_bodies * 2 + 128, 0, 4096, 4096, w->layers, w->layers, w->layers);
    PhysicsSettings settings = w->system.GetPhysicsSettings();
    settings.mAllowSleeping = true;
    settings.mUseLargeIslandSplitter = true;
    w->system.SetPhysicsSettings(settings);

    BodyInterface &bi = w->system.GetBodyInterfaceNoLock();
    w->floor_id = bi.CreateAndAddBody(
        BodyCreationSettings(new BoxShape(Vec3(250.0f, 1.0f, 250.0f)),
                             RVec3(0.0, -1.0, 0.0), Quat::sIdentity(),
                             EMotionType::Static, Layers::STATIC),
        EActivation::DontActivate);

    Ref<BoxShape> box = new BoxShape(Vec3(0.4f, 0.4f, 0.4f));
    SplitMix64 rng(seed);
    w->dynamic_ids.resize(num_bodies);
    w->scratch_batch_ids.resize(num_bodies);
    w->dirty_indices_scratch.reserve(static_cast<size_t>(num_bodies) * 2);
    w->active_before.reserve(num_bodies);

    uint32_t max_idx = 0;
    for (uint32_t i = 0; i < num_bodies; ++i) {
        int gx = static_cast<int>(i % 32u);
        int gz = static_cast<int>(i / 32u);
        double x = static_cast<double>(gx - 16) * 2.5 + static_cast<double>(rng.range_f32(-0.05f, 0.05f));
        double z = static_cast<double>(gz - 16) * 2.5 + static_cast<double>(rng.range_f32(-0.05f, 0.05f));
        bool start_active = (i < 64u);
        double y = start_active ? (1.2 + static_cast<double>(i % 4u) * 0.4) : 0.4;
        BodyCreationSettings bcs(box, RVec3(x, y, z), Quat::sIdentity(), EMotionType::Dynamic, Layers::MOVING);
        Body *b = bi.CreateBody(bcs);
        if (!b) std::abort();
        w->dynamic_ids[i] = b->GetID();
        max_idx = std::max(max_idx, b->GetID().GetIndex());
    }
    w->body_id_to_idx.assign(max_idx + 1, UINT32_MAX);
    for (uint32_t i = 0; i < num_bodies; ++i) {
        w->body_id_to_idx[w->dynamic_ids[i].GetIndex()] = i;
    }

    std::memcpy(w->scratch_batch_ids.data(), w->dynamic_ids.data(), num_bodies * sizeof(BodyID));
    BodyInterface::AddState st = bi.AddBodiesPrepare(w->scratch_batch_ids.data(), static_cast<int>(num_bodies));
    bi.AddBodiesFinalize(w->scratch_batch_ids.data(), static_cast<int>(num_bodies), st, EActivation::DontActivate);
    bi.ActivateBodies(w->dynamic_ids.data(), std::min<int>(64, static_cast<int>(num_bodies)));

    w->system.OptimizeBroadPhase();
    w->jobs.CreateJob("warm", Color::sRed, [] {});
    return w;
}

__attribute__((noinline)) void j1_world_destroy(J1World *w) {
    if (!w) return;
    BodyInterface &bi = w->system.GetBodyInterfaceNoLock();
    std::vector<BodyID> to_remove;
    to_remove.reserve(w->dynamic_ids.size() + 1);
    for (BodyID id : w->dynamic_ids) {
        if (bi.IsAdded(id)) to_remove.push_back(id);
    }
    if (!to_remove.empty()) {
        bi.RemoveBodies(to_remove.data(), static_cast<int>(to_remove.size()));
    }
    bi.DestroyBodies(w->dynamic_ids.data(), static_cast<int>(w->dynamic_ids.size()));
    if (bi.IsAdded(w->floor_id)) {
        bi.RemoveBody(w->floor_id);
        bi.DestroyBody(w->floor_id);
    }
    delete w;
}

__attribute__((noinline)) uint32_t j1_world_get_body_id(const J1World *w, uint32_t idx) {
    return w->dynamic_ids[idx].GetIndexAndSequenceNumber();
}

__attribute__((noinline)) void j1_world_remove_all_dynamic(J1World *w) {
    BodyInterface &bi = w->system.GetBodyInterfaceNoLock();
    std::memcpy(w->scratch_batch_ids.data(), w->dynamic_ids.data(), w->dynamic_ids.size() * sizeof(BodyID));
    bi.RemoveBodies(w->scratch_batch_ids.data(), static_cast<int>(w->dynamic_ids.size()));
    w->system.OptimizeBroadPhase();
    w->active_before.clear();
}

__attribute__((noinline)) void j1_world_add_body_single(J1World *w, uint32_t body_id) {
    w->system.GetBodyInterface().AddBody(BodyID(body_id), EActivation::DontActivate);
}

__attribute__((noinline)) void j1_world_add_bodies_batch(J1World *w, const uint32_t *body_ids, uint32_t count) {
    BodyInterface &bi = w->system.GetBodyInterfaceNoLock();
    if (w->scratch_batch_ids.size() < count) w->scratch_batch_ids.resize(count);
    for (uint32_t i = 0; i < count; ++i) {
        w->scratch_batch_ids[i] = BodyID(body_ids[i]);
    }
    BodyInterface::AddState st = bi.AddBodiesPrepare(w->scratch_batch_ids.data(), static_cast<int>(count));
    bi.AddBodiesFinalize(w->scratch_batch_ids.data(), static_cast<int>(count), st, EActivation::DontActivate);
}

__attribute__((noinline)) void j1_world_set_vel_single(J1World *w, uint32_t body_id, float vx, float vy, float vz) {
    w->system.GetBodyInterface().SetLinearVelocity(BodyID(body_id), Vec3(vx, vy, vz));
}

__attribute__((noinline)) void j1_world_get_pose_single(const J1World *w, uint32_t body_id, J1BodyPoseC *out_pose) {
    const BodyInterface &bi = w->system.GetBodyInterface();
    RVec3 p;
    Quat r;
    Vec3 v, av;
    BodyID id(body_id);
    bi.GetPositionAndRotation(id, p, r);
    bi.GetLinearAndAngularVelocity(id, v, av);
    out_pose->px = p.GetX();
    out_pose->py = p.GetY();
    out_pose->pz = p.GetZ();
    out_pose->rx = r.GetX();
    out_pose->ry = r.GetY();
    out_pose->rz = r.GetZ();
    out_pose->rw = r.GetW();
    out_pose->vx = v.GetX();
    out_pose->vy = v.GetY();
    out_pose->vz = v.GetZ();
    out_pose->wx = av.GetX();
    out_pose->wy = av.GetY();
    out_pose->wz = av.GetZ();
}

__attribute__((noinline)) void j1_world_commit_commands_soa(J1World *w, const J1CmdSoaC *cmds) {
    BodyInterface &bi = w->system.GetBodyInterfaceNoLock();
    const uint32_t n = cmds->count;
    for (uint32_t i = 0; i < n; ++i) {
        bi.SetLinearVelocity(BodyID(cmds->body_ids[i]), Vec3(cmds->vx[i], cmds->vy[i], cmds->vz[i]));
    }
}

__attribute__((noinline)) uint32_t j1_world_export_dirty_soa(const J1World *w, J1DirtyRingOutC *out_ring) {
    // Active before or after the step. A body that fell asleep in the step is no longer active, but
    // its last pose and its zero velocity still have to reach the mirror.
    const BodyLockInterfaceNoLock &bli = w->system.GetBodyLockInterfaceNoLock();
    auto &indices = const_cast<J1World *>(w)->dirty_indices_scratch;
    indices.assign(w->active_before.begin(), w->active_before.end());
    append_active_entities(*w, indices);
    std::sort(indices.begin(), indices.end());
    indices.erase(std::unique(indices.begin(), indices.end()), indices.end());

    if (indices.size() > out_ring->capacity) std::abort(); // a lost row would leave a stale pose
    const uint32_t out_n = static_cast<uint32_t>(indices.size());
    for (uint32_t i = 0; i < out_n; ++i) {
        uint32_t eidx = indices[i];
        const Body *b = bli.TryGetBody(w->dynamic_ids[eidx]);
        if (!b) std::abort();
        RVec3 p = b->GetPosition();
        Quat r = b->GetRotation();
        Vec3 v = b->GetLinearVelocity();
        Vec3 av = b->GetAngularVelocity();
        out_ring->entity_indices[i] = eidx;
        out_ring->px[i] = p.GetX();
        out_ring->py[i] = p.GetY();
        out_ring->pz[i] = p.GetZ();
        out_ring->rx[i] = r.GetX();
        out_ring->ry[i] = r.GetY();
        out_ring->rz[i] = r.GetZ();
        out_ring->rw[i] = r.GetW();
        out_ring->vx[i] = v.GetX();
        out_ring->vy[i] = v.GetY();
        out_ring->vz[i] = v.GetZ();
        out_ring->wx[i] = av.GetX();
        out_ring->wy[i] = av.GetY();
        out_ring->wz[i] = av.GetZ();
    }
    out_ring->out_count = out_n;
    return out_n;
}

__attribute__((noinline)) uint32_t j1_world_step_tick(J1World *w, uint32_t arm_alloc_guard) {
    ScopedDeterministicFpMode fp_guard;
    w->active_before.clear();
    append_active_entities(*w, w->active_before);
    EPhysicsUpdateError err;
    if (arm_alloc_guard) {
        ArmedAllocGuard armed(w->steady_allocs, w->arena_hits);
        err = w->system.Update(1.0f / 60.0f, 1, &w->temp, &w->jobs);
    } else {
        err = w->system.Update(1.0f / 60.0f, 1, &w->temp, &w->jobs);
    }
    if (w->temp.peak > w->temp_peak) w->temp_peak = w->temp.peak;
    return err == EPhysicsUpdateError::None ? 1u : 0u;
}

__attribute__((noinline)) uint64_t j1_world_state_hash(const J1World *w) {
    const BodyLockInterfaceNoLock &bli = w->system.GetBodyLockInterfaceNoLock();
    uint64_t h = fnv1a_init();
    for (BodyID id : w->dynamic_ids) {
        const Body *b = bli.TryGetBody(id);
        if (!b) continue;
        h = hash_sample(h, sample_body(*b));
    }
    return h;
}

__attribute__((noinline)) uint32_t j1_worlds_state_equal(const J1World *a, const J1World *b) {
    StateRecorderImpl ra, rb;
    a->system.SaveState(ra, EStateRecorderState::All);
    b->system.SaveState(rb, EStateRecorderState::All);
    std::string sa = ra.GetData();
    std::string sb = rb.GetData();
    return (sa.size() == sb.size() && std::memcmp(sa.data(), sb.data(), sa.size()) == 0) ? 1u : 0u;
}

__attribute__((noinline)) uint64_t j1_world_steady_allocs(const J1World *w) { return w->steady_allocs; }
__attribute__((noinline)) uint64_t j1_world_arena_hits(const J1World *w) { return w->arena_hits; }
__attribute__((noinline)) uint64_t j1_world_temp_peak(const J1World *w) { return w->temp_peak; }
__attribute__((noinline)) uint32_t j1_world_num_active(const J1World *w) {
    return w->system.GetNumActiveBodies(EBodyType::RigidBody);
}

} // extern "C"

// ============================================================================
// J2: Multi-Worker Determinism (W in {1,2,3,4,8}, 1000 ticks, memcmp == 0)
//     + lock-free 128 B-aligned worker-slab ContactListener and LSD radix merge in fixed buffers,
//       against one std::vector per worker, one merge and std::sort. The BodyPair ring is not used
//       here; jolt/queue/ holds it with its multi-thread tests.
// ============================================================================
namespace {

inline RawManifoldInput extract_raw_manifold(uint8_t kind, const Body &b1, const Body &b2, const ContactManifold &m) {
    return RawManifoldInput{
        kind,
        b1.GetID().GetIndexAndSequenceNumber(),
        b2.GetID().GetIndexAndSequenceNumber(),
        m.mSubShapeID1.GetValue(),
        m.mSubShapeID2.GetValue(),
        m.mPenetrationDepth,
        m.mWorldSpaceNormal.GetX(),
        m.mWorldSpaceNormal.GetY(),
        m.mWorldSpaceNormal.GetZ(),
    };
}

uint64_t this_worker_id() {
    const uint64_t tid = static_cast<uint64_t>(std::hash<std::thread::id>{}(std::this_thread::get_id()));
    return tid == 0ULL ? 1ULL : tid;
}

// Reference listener: one locked vector, used only to check the slabs and to capture raw input.
struct MutexContactListener final : ContactListener {
    std::mutex mtx;
    std::vector<CanonicalContact> records;
    std::vector<RawManifoldInput> raw_capture;

    void add(uint8_t kind, const Body &b1, const Body &b2, const ContactManifold &m) {
        const RawManifoldInput raw = extract_raw_manifold(kind, b1, b2, m);
        std::lock_guard<std::mutex> lock(mtx);
        records.push_back(canonicalize_manifold(raw));
        raw_capture.push_back(raw);
    }
    void OnContactAdded(const Body &b1, const Body &b2, const ContactManifold &m, ContactSettings &) override { add(1, b1, b2, m); }
    void OnContactPersisted(const Body &b1, const Body &b2, const ContactManifold &m, ContactSettings &) override { add(2, b1, b2, m); }
};

struct PrewarmedSlabContactListener final : ContactListener {
    WorkerSlabSet slabs; // a full slab or a 17th thread sets slabs.overflow and fails the step

    void OnContactAdded(const Body &b1, const Body &b2, const ContactManifold &m, ContactSettings &) override {
        slabs.push(this_worker_id(), canonicalize_manifold(extract_raw_manifold(1, b1, b2, m)));
    }
    void OnContactPersisted(const Body &b1, const Body &b2, const ContactManifold &m, ContactSettings &) override {
        slabs.push(this_worker_id(), canonicalize_manifold(extract_raw_manifold(2, b1, b2, m)));
    }
};

// Pool whose workers run in the D7 floating-point mode, like the thread that calls Update(). Each
// worker is first put in a wrong mode, so that a missing entry shows on every CPU: ThreadCountListener
// reads the mode back while the worker solves.
struct DeterministicJobPool {
    std::atomic<uint32_t> fp_entries{0};
    JobSystemThreadPool jobs;

    explicit DeterministicJobPool(uint32_t threads) {
        jobs.SetThreadInitFunction([this](int) {
            enter_wrong_fp_mode();
            enter_deterministic_fp_mode();
            fp_entries.fetch_add(1, std::memory_order_acq_rel);
        });
        jobs.Init(cMaxPhysicsJobs, cMaxPhysicsBarriers, static_cast<int>(threads));
        jobs.CreateJob("warm", Color::sRed, [] {});
        while (fp_entries.load(std::memory_order_acquire) < threads) std::this_thread::yield();
    }
};

// Records which threads ran contact callbacks, and in which floating-point mode. It changes no contact.
struct ThreadCountListener final : ContactListener {
    std::array<std::atomic<uint64_t>, 16> ids{};
    std::atomic<uint64_t> wrong_mode{0}; // callbacks outside the D7 mode
    void note() {
        if (!in_deterministic_fp_mode()) wrong_mode.fetch_add(1, std::memory_order_relaxed);
        const uint64_t me = this_worker_id();
        for (auto &slot : ids) {
            uint64_t seen = slot.load(std::memory_order_relaxed);
            if (seen == me || (seen == 0 && (slot.compare_exchange_strong(seen, me, std::memory_order_relaxed) || seen == me))) return;
        }
    }
    void OnContactAdded(const Body &, const Body &, const ContactManifold &, ContactSettings &) override { note(); }
    void OnContactPersisted(const Body &, const Body &, const ContactManifold &, ContactSettings &) override { note(); }
    uint32_t count() const {
        uint32_t n = 0;
        for (const auto &slot : ids) n += slot.load(std::memory_order_relaxed) != 0 ? 1u : 0u;
        return n;
    }
};

// Contacts of the largest island of awake bodies, from Jolt's saved contact cache. Jolt splits an
// island over the worker threads from LargeIslandSplitter::cLargeIslandTreshold = 128 contacts on.
uint32_t largest_island(const PhysicsSystem &system, const std::string &contacts) {
    std::array<uint32_t, 512> parent, weight{};
    for (uint32_t i = 0; i < parent.size(); ++i) parent[i] = i;
    const auto root = [&](uint32_t i) {
        while (parent[i] != i) i = parent[i] = parent[parent[i]];
        return i;
    };
    const BodyLockInterfaceNoLock &bli = system.GetBodyLockInterfaceNoLock();
    ContactPairs pairs(reinterpret_cast<const uint8_t *>(contacts.data()), contacts.size());
    uint32_t largest = 0;
    while (!pairs.bad && pairs.left != 0) {
        const size_t len = pairs.length();
        if (len == 0) std::abort();
        uint32_t manifolds = 0;
        std::memcpy(&manifolds, pairs.data + pairs.pos + 32, 4);
        const Body *a = bli.TryGetBody(BodyID(pairs.body_a())), *b = bli.TryGetBody(BodyID(pairs.body_b()));
        const bool move_a = a != nullptr && !a->IsStatic() && a->IsActive(), move_b = b != nullptr && !b->IsStatic() && b->IsActive();
        if (move_a || move_b) {
            const uint32_t ra = root((move_a ? a : b)->GetID().GetIndex()), rb = root((move_b ? b : a)->GetID().GetIndex());
            if (ra != rb) weight[ra] += weight[rb];
            parent[rb] = ra;
            weight[ra] += manifolds;
            largest = std::max(largest, weight[ra]);
        }
        pairs.next(len);
    }
    return largest;
}

struct J2RunOutput {
    std::vector<uint64_t> tick_hashes; // the whole SaveState after every tick
    uint32_t awake_ticks = 0;
    uint32_t large_island_ticks = 0;
    uint32_t threads_seen = 0;
    std::vector<Sample64> samples;
    std::string state_bytes;
    uint64_t hash = 0;
    uint64_t steady_allocs = 0;
    uint64_t arena_hits = 0;
    uint64_t temp_peak = 0;
    uint32_t fp_entries = 0;
    uint32_t fp_expected = 0;
    uint64_t fp_wrong = 0;
};

// With `perturb` one start velocity differs by one unit in the last place.
J2RunOutput run_j2_determinism_sim(uint32_t workers, uint32_t num_ticks, bool perturb = false) {
    ScopedDeterministicFpMode fp_guard;
    ThreeLayerTable layers{true};
    PhysicsSystem system;
    system.Init(512, 0, 4096, 4096, layers, layers, layers);
    PhysicsSettings settings = system.GetPhysicsSettings();
    settings.mAllowSleeping = true;
    settings.mUseLargeIslandSplitter = true; // Stock cNumSplits = 32
    system.SetPhysicsSettings(settings);

    BodyInterface &bi = system.GetBodyInterfaceNoLock();
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(12.0f, 1.0f, 12.0f)),
                                             RVec3(0.0, -1.0, 0.0), Quat::sIdentity(),
                                             EMotionType::Static, Layers::STATIC),
                        EActivation::DontActivate);
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(0.5f, 6.0f, 12.0f)),
                                             RVec3(-8.0, 5.0, 0.0), Quat::sIdentity(),
                                             EMotionType::Static, Layers::STATIC),
                        EActivation::DontActivate);
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(0.5f, 6.0f, 12.0f)),
                                             RVec3(8.0, 5.0, 0.0), Quat::sIdentity(),
                                             EMotionType::Static, Layers::STATIC),
                        EActivation::DontActivate);
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(12.0f, 6.0f, 0.5f)),
                                             RVec3(0.0, 5.0, -8.0), Quat::sIdentity(),
                                             EMotionType::Static, Layers::STATIC),
                        EActivation::DontActivate);
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(12.0f, 6.0f, 0.5f)),
                                             RVec3(0.0, 5.0, 8.0), Quat::sIdentity(),
                                             EMotionType::Static, Layers::STATIC),
                        EActivation::DontActivate);

    Ref<BoxShape> box = new BoxShape(Vec3(0.45f, 0.45f, 0.45f));
    Ref<SphereShape> sphere = new SphereShape(0.42f);
    StaticCompoundShapeSettings comp_settings;
    comp_settings.AddShape(Vec3(-0.35f, 0.0f, 0.0f), Quat::sIdentity(), new BoxShape(Vec3(0.3f, 0.3f, 0.3f)));
    comp_settings.AddShape(Vec3(0.35f, 0.0f, 0.0f), Quat::sIdentity(), new BoxShape(Vec3(0.3f, 0.3f, 0.3f)));
    Ref<Shape> comp_shape = comp_settings.Create().Get();

    std::vector<BodyID> dyn_ids;
    dyn_ids.reserve(160);
    SplitMix64 rng(0x5A771E2026ULL);
    for (int i = 0; i < 160; ++i) {
        int ix = i % 5;
        int iz = (i / 5) % 5;
        int iy = i / 25;
        double x = (static_cast<double>(ix) - 2.0) * 1.15 + static_cast<double>(rng.range_f32(-0.08f, 0.08f));
        double z = (static_cast<double>(iz) - 2.0) * 1.15 + static_cast<double>(rng.range_f32(-0.08f, 0.08f));
        double y = 0.6 + static_cast<double>(iy) * 1.05;
        RefConst<Shape> s = (i % 5 == 0) ? RefConst<Shape>(comp_shape) : ((i % 3 == 0) ? RefConst<Shape>(sphere) : RefConst<Shape>(box));
        BodyCreationSettings bcs(s, RVec3(x, y, z), Quat::sIdentity(), EMotionType::Dynamic, Layers::MOVING);
        bcs.mLinearVelocity = Vec3(rng.range_f32(-1.5f, 1.5f), 0.0f, rng.range_f32(-1.5f, 1.5f));
        if (perturb && i == 80) bcs.mLinearVelocity.SetX(std::nextafter(bcs.mLinearVelocity.GetX(), 2.0f));
        dyn_ids.push_back(bi.CreateAndAddBody(bcs, EActivation::Activate));
    }
    system.OptimizeBroadPhase();

    PeakTempAllocator temp(4 * 1024 * 1024);
    std::unique_ptr<JobSystemSingleThreaded> single;
    std::unique_ptr<DeterministicJobPool> pool;
    JobSystem *jobs = nullptr;
    if (workers <= 1) {
        single = std::make_unique<JobSystemSingleThreaded>(cMaxPhysicsJobs);
        single->CreateJob("warm", Color::sRed, [] {});
        jobs = single.get();
    } else {
        pool = std::make_unique<DeterministicJobPool>(workers - 1);
        jobs = &pool->jobs;
    }

    for (int t = 0; t < 2; ++t) {
        system.Update(1.0f / 60.0f, 1, &temp, jobs);
    }
    temp.ResetPeak();

    J2RunOutput out;
    ThreadCountListener threads;
    system.SetContactListener(&threads);
    for (uint32_t t = 0; t < num_ticks; ++t) {
        // Push the pile, so that contacts come and go: a sleeping world is equal for any worker count.
        const float side = (t & 32u) != 0 ? 1.0f : -1.0f;
        for (uint32_t k = t % 16u; k < 160; k += 16u) bi.AddImpulse(dyn_ids[k], Vec3(150.0f * side, 200.0f, 120.0f * side));
        {
            ArmedAllocGuard armed(out.steady_allocs, out.arena_hits);
            if (system.Update(1.0f / 60.0f, 1, &temp, jobs) != EPhysicsUpdateError::None) std::abort();
        }
        out.awake_ticks += system.GetNumActiveBodies(EBodyType::RigidBody) != 0 ? 1u : 0u;
        StateRecorderImpl all, contacts;
        system.SaveState(all, EStateRecorderState::All);
        system.SaveState(contacts, EStateRecorderState::Contacts);
        const std::string bytes = all.GetData();
        out.tick_hashes.push_back(fnv1a_bytes(fnv1a_init(), bytes.data(), bytes.size()));
        out.large_island_ticks += largest_island(system, contacts.GetData()) >= 128u ? 1u : 0u;
    }
    system.SetContactListener(nullptr);
    out.threads_seen = threads.count();
    out.fp_wrong = threads.wrong_mode.load(std::memory_order_relaxed);
    out.fp_expected = workers <= 1 ? 0u : workers - 1;
    out.fp_entries = pool ? pool->fp_entries.load(std::memory_order_acquire) : 0u;
    out.temp_peak = temp.peak;
    out.samples.resize(dyn_ids.size());
    out.hash = fnv1a_bytes(fnv1a_init(), out.tick_hashes.data(), out.tick_hashes.size() * sizeof(uint64_t));
    const BodyLockInterfaceNoLock &bli = system.GetBodyLockInterfaceNoLock();
    for (size_t i = 0; i < dyn_ids.size(); ++i) {
        out.samples[i] = sample_body(*bli.TryGetBody(dyn_ids[i]));
        out.hash = hash_sample(out.hash, out.samples[i]);
    }
    StateRecorderImpl rec;
    system.SaveState(rec, EStateRecorderState::All);
    out.state_bytes = rec.GetData();
    return out;
}

} // namespace

extern "C" __attribute__((noinline)) void jolt_v2_run_j2(J2DetResultC *out) {
    std::memset(out, 0, sizeof(*out));
    ScopedDeterministicFpMode fp_guard;

    // Part A: 1,000-tick multi-worker determinism proof across W in {1, 2, 3, 4, 8}
    constexpr uint32_t kTicks = 1000;
    J2RunOutput r1 = run_j2_determinism_sim(1, kTicks);
    J2RunOutput r2 = run_j2_determinism_sim(2, kTicks);
    J2RunOutput r3 = run_j2_determinism_sim(3, kTicks);
    J2RunOutput r4 = run_j2_determinism_sim(4, kTicks);
    J2RunOutput r8 = run_j2_determinism_sim(8, kTicks);

    auto exact_eq = [&](const J2RunOutput &x) -> bool {
        if (x.tick_hashes != r1.tick_hashes) {
            const auto at = std::mismatch(x.tick_hashes.begin(), x.tick_hashes.end(), r1.tick_hashes.begin()).first - x.tick_hashes.begin();
            std::fprintf(stderr, "J2: the state differs from W = 1 after tick %d\n", static_cast<int>(at));
            return false;
        }
        if (x.samples.size() != r1.samples.size()) return false;
        if (std::memcmp(x.samples.data(), r1.samples.data(), r1.samples.size() * sizeof(Sample64)) != 0) return false;
        if (x.state_bytes.size() != r1.state_bytes.size()) return false;
        return std::memcmp(x.state_bytes.data(), r1.state_bytes.data(), r1.state_bytes.size()) == 0;
    };

    bool all_eq = exact_eq(r2) && exact_eq(r3) && exact_eq(r4) && exact_eq(r8);
    // Control: one start velocity that differs in its last bit must change the state.
    const bool perturbation_seen = run_j2_determinism_sim(4, 60, true).tick_hashes != std::vector<uint64_t>(r1.tick_hashes.begin(), r1.tick_hashes.begin() + 60);
    // The runs must contain what the claim is about: awake ticks, split islands, and callbacks on
    // more than one thread but never on more than W.
    const bool covered = r1.awake_ticks == kTicks && r1.large_island_ticks > kTicks / 2 && r1.threads_seen == 1 &&
                         r8.threads_seen >= 2 && r8.threads_seen <= 8 && r2.threads_seen <= 2 && r3.threads_seen <= 3 && r4.threads_seen <= 4;
    out->awake_ticks = r1.awake_ticks;
    out->large_island_ticks = r1.large_island_ticks;
    out->threads_seen_w8 = r8.threads_seen;
    out->perturbation_seen = perturbation_seen ? 1u : 0u;
    out->hash_w1 = r1.hash;
    out->hash_w2 = r2.hash;
    out->hash_w3 = r3.hash;
    out->hash_w4 = r4.hash;
    out->hash_w8 = r8.hash;
    out->memcmp_all_zero = all_eq ? 1u : 0u;
    out->ticks_verified = kTicks;
    for (const J2RunOutput *r : {&r1, &r2, &r3, &r4, &r8}) {
        out->worker_fp_entries += r->fp_entries;
        out->worker_fp_expected += r->fp_expected;
        out->callbacks_wrong_fp_mode += r->fp_wrong;
        out->base.steady_allocs += r->steady_allocs;
        out->base.arena_hits += r->arena_hits;
        out->base.temp_peak_bytes = std::max(out->base.temp_peak_bytes, r->temp_peak);
    }

    // Part B: Real Jolt ContactListener capture + 8-worker concurrent manifold canonicalization
    // & collection. The baseline is what a plain implementation does: one vector per worker, one
    // merge, std::sort. The candidate writes prewarmed slabs and merges in fixed buffers.
    ThreeLayerTable layers{true};
    PhysicsSystem contact_world;
    contact_world.Init(512, 0, 8192, 8192, layers, layers, layers);
    PhysicsSettings cs = contact_world.GetPhysicsSettings();
    cs.mAllowSleeping = false;
    contact_world.SetPhysicsSettings(cs);

    BodyInterface &bi = contact_world.GetBodyInterfaceNoLock();
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(20.0f, 1.0f, 20.0f)),
                                             RVec3(0.0, -1.0, 0.0), Quat::sIdentity(),
                                             EMotionType::Static, Layers::STATIC),
                        EActivation::DontActivate);
    Ref<BoxShape> bshape = new BoxShape(Vec3(0.5f, 0.5f, 0.5f));
    for (int i = 0; i < 320; ++i) {
        int ix = i % 8;
        int iz = (i / 8) % 8;
        int iy = i / 64;
        bi.CreateAndAddBody(BodyCreationSettings(bshape,
                                                 RVec3((ix - 4) * 1.01, 0.5 + iy * 1.01, (iz - 4) * 1.01),
                                                 Quat::sIdentity(), EMotionType::Dynamic, Layers::MOVING),
                            EActivation::Activate);
    }
    contact_world.OptimizeBroadPhase();
    PeakTempAllocator ctemp(8 * 1024 * 1024);
    DeterministicJobPool cjobs(7);

    for (int t = 0; t < 15; ++t) {
        contact_world.Update(1.0f / 60.0f, 1, &ctemp, &cjobs.jobs);
    }
    StateRecorderImpl snap;
    contact_world.SaveState(snap, EStateRecorderState::All);

    MutexContactListener mtx_listener;
    mtx_listener.records.reserve(16384);
    mtx_listener.raw_capture.reserve(16384);
    auto slab_listener = std::make_unique<PrewarmedSlabContactListener>();
    std::vector<CanonicalContact> slab_sorted(ContactMergeScratch::kCap);
    size_t slab_n = 0;
    uint64_t moves = 0;

    // The same tick through both listeners gives the same records, compared byte for byte.
    snap.Rewind();
    contact_world.RestoreState(snap);
    contact_world.SetContactListener(&mtx_listener);
    contact_world.Update(1.0f / 60.0f, 1, &ctemp, &cjobs.jobs);
    std::sort(mtx_listener.records.begin(), mtx_listener.records.end(), contact_less);

    snap.Rewind();
    contact_world.RestoreState(snap);
    contact_world.SetContactListener(slab_listener.get());
    bool slabs_ok = false;
    {
        ArmedAllocGuard armed(out->base.steady_allocs, out->base.arena_hits); // listener and merge
        contact_world.Update(1.0f / 60.0f, 1, &ctemp, &cjobs.jobs);
        slabs_ok = slab_listener->slabs.merge(slab_sorted.data(), slab_sorted.size(), slab_n, moves);
    }
    contact_world.SetContactListener(nullptr);
    const bool listener_parity = slabs_ok && slab_n != 0 &&
        contacts_identical(mtx_listener.records.data(), mtx_listener.records.size(), slab_sorted.data(), slab_n);

    // Negative control: one changed penetration depth, with the sort key untouched, must be seen.
    bool corruption_seen = false;
    if (slab_n != 0) {
        CanonicalContact &c = slab_sorted[slab_n / 2];
        c.penetration += 0.001f;
        corruption_seen = !contacts_identical(mtx_listener.records.data(), mtx_listener.records.size(), slab_sorted.data(), slab_n);
    }

    // 8 workers, each with 2,048 manifolds captured from Jolt; body IDs are redrawn to spread keys.
    // The listener saw them in thread order; sorted, the operation counts are the same in every run.
    std::sort(mtx_listener.raw_capture.begin(), mtx_listener.raw_capture.end(), [](const RawManifoldInput &a, const RawManifoldInput &b) {
        return contact_less(canonicalize_manifold(a), canonicalize_manifold(b));
    });
    const size_t base_n = mtx_listener.raw_capture.size();
    if (base_n == 0) std::abort();
    constexpr size_t kThreads = 8;
    constexpr size_t kPerThread = 2048;
    constexpr size_t kTotal = kThreads * kPerThread;
    std::array<std::vector<RawManifoldInput>, kThreads> worker_raw;
    SplitMix64 prng(0xC027AC7ULL);
    for (size_t w = 0; w < kThreads; ++w) {
        worker_raw[w].resize(kPerThread);
        for (size_t i = 0; i < kPerThread; ++i) {
            RawManifoldInput r = mtx_listener.raw_capture[(w * kPerThread + i) % base_n];
            r.id1 = static_cast<uint32_t>(prng.next_u64() & 0x1FFFFFu);
            worker_raw[w][i] = r;
        }
    }

    std::array<std::vector<CanonicalContact>, kThreads> base_parts;
    for (auto &v : base_parts) v.reserve(kPerThread);
    std::vector<CanonicalContact> base_out;
    base_out.reserve(kTotal);
    std::vector<CanonicalContact> opt_out(kTotal);
    auto bench_slabs = std::make_unique<std::array<WorkerContactSlab, kThreads>>();
    auto bench_scratch = std::make_unique<ContactMergeScratch>();
    size_t opt_n = 0;

    std::atomic<uint32_t> pool_epoch{0};
    std::atomic<uint32_t> pool_mode{0};
    std::atomic<uint32_t> pool_done{0};
    std::array<std::thread, kThreads> pool_threads;
    const auto relax = []() {
#if defined(__aarch64__)
        __asm__ volatile("yield" ::: "memory");
#else
        std::this_thread::yield();
#endif
    };
    for (size_t w = 0; w < kThreads; ++w) {
        pool_threads[w] = std::thread([&, w]() {
            ScopedDeterministicFpMode worker_fp;
            uint32_t seen_epoch = 0;
            while (true) {
                uint32_t cur = pool_epoch.load(std::memory_order_acquire);
                while (cur == seen_epoch) {
                    relax();
                    cur = pool_epoch.load(std::memory_order_acquire);
                }
                seen_epoch = cur;
                const uint32_t mode = pool_mode.load(std::memory_order_relaxed);
                if (mode == 3) break;
                const auto &raws = worker_raw[w];
                if (mode == 1) {
                    base_parts[w].clear();
                    for (const RawManifoldInput &r : raws) base_parts[w].push_back(canonicalize_manifold(r));
                } else {
                    auto &slab = (*bench_slabs)[w];
                    slab.count = 0;
                    for (const RawManifoldInput &r : raws) slab.buf[slab.count++] = canonicalize_manifold(r);
                }
                pool_done.fetch_add(1, std::memory_order_release);
            }
        });
    }
    auto dispatch_workers = [&](uint32_t mode) {
        pool_done.store(0, std::memory_order_relaxed);
        pool_mode.store(mode, std::memory_order_relaxed);
        pool_epoch.fetch_add(1, std::memory_order_release);
        while (pool_done.load(std::memory_order_acquire) < kThreads) relax();
    };
    auto merge_parts = [&]() {
        base_out.clear();
        for (const auto &v : base_parts) base_out.insert(base_out.end(), v.begin(), v.end());
    };

    volatile uint64_t sink = 0;
    auto run_vector_contact = [&]() {
        dispatch_workers(1);
        merge_parts();
        std::sort(base_out.begin(), base_out.end(), contact_less);
        sink = sink ^ base_out[base_out.size() / 2].key;
    };
    auto run_slab_contact = [&]() {
        dispatch_workers(2);
        if (!merge_and_radix_sort(bench_slabs->data(), kThreads, *bench_scratch, opt_out.data(), opt_out.size(), opt_n, moves)) std::abort();
        sink = sink ^ opt_out[opt_n / 2].key;
    };

    run_vector_contact();
    run_slab_contact();
    const bool sort_parity = contacts_identical(base_out.data(), base_out.size(), opt_out.data(), opt_n);
    // Work of one round, counted outside the timed arms: records moved plus records compared.
    uint64_t base_ops = kTotal;
    dispatch_workers(1);
    merge_parts();
    std::sort(base_out.begin(), base_out.end(), [&](const CanonicalContact &a, const CanonicalContact &b) {
        ++base_ops;
        return contact_less(a, b);
    });

    // Eight workers run in both arms, so this is elapsed time, not CPU time.
    double med_b = 0.0, med_o = 0.0;
    time_pair(now_wall_ns, [] {}, run_vector_contact, run_slab_contact, med_b, med_o);

    pool_mode.store(3, std::memory_order_relaxed);
    pool_epoch.fetch_add(1, std::memory_order_release);
    for (auto &t : pool_threads) t.join();

    out->base.baseline_us = med_b;
    out->base.optimized_us = med_o;
    out->base.cpu_saved_pct = saved_pct(med_b, med_o);
    out->base.baseline_work = base_ops;
    out->base.optimized_work = moves;
    out->base.work_saved_pct = saved_pct(static_cast<double>(base_ops), static_cast<double>(moves));
    // What each arm holds: the per-worker store, the sort buffers and the result.
    out->base.mem_baseline_bytes = 2 * kTotal * sizeof(CanonicalContact);
    out->base.mem_optimized_bytes = sizeof(*bench_slabs) + sizeof(ContactMergeScratch) + kTotal * sizeof(CanonicalContact);
    out->base.mem_saved_pct = saved_pct(static_cast<double>(out->base.mem_baseline_bytes), static_cast<double>(out->base.mem_optimized_bytes));
    out->base.state_digest = r1.hash;
    out->base.max_err = all_eq ? 0.0 : 1.0;
    out->base.parity_ok = (all_eq && covered && listener_parity && sort_parity && out->worker_fp_entries == out->worker_fp_expected && out->callbacks_wrong_fp_mode == 0) ? 1u : 0u;
    out->base.neg_control_ok = (corruption_seen && perturbation_seen) ? 1u : 0u;
    out->base.passed = (out->base.parity_ok && out->base.neg_control_ok && out->base.steady_allocs == 0) ? 1u : 0u;
}

// ============================================================================
// J3: 3-layer broadphase isolation + QbvhWindow128 leaves cast against the real Jolt shapes
//     + FlatRoadTile16V2 wheel height. The moving layer is always queried.
// ============================================================================
namespace {

struct ExcludeDebrisBPFilter final : BroadPhaseLayerFilter {
    bool ShouldCollide(BroadPhaseLayer inLayer) const override {
        return inLayer != BPLayers::DEBRIS;
    }
};
struct OnlyBPFilter final : BroadPhaseLayerFilter {
    BroadPhaseLayer only;
    explicit OnlyBPFilter(BroadPhaseLayer layer) : only(layer) {}
    bool ShouldCollide(BroadPhaseLayer inLayer) const override { return inLayer == only; }
};

struct ExcludeDebrisObjFilter final : ObjectLayerFilter {
    bool ShouldCollide(ObjectLayer inLayer) const override {
        return inLayer != Layers::DEBRIS && inLayer != Layers::TIER2_PARKED;
    }
};

struct QueryProbe {
    RVec3 origin;
    Vec3 dir;
    uint32_t window_slot;
};

struct WheelQuery {
    RVec3 hub_pos;
    Vec3 axle;
    float radius;
    float half_width;
    uint32_t tile_idx;
    bool certified_flat; // the static layer shows this tile, and nothing else, below the hub
    bool ch4_ice_oil;
};

constexpr float kWheelRayM = 6.0f;
constexpr double kJ3ParityGateM = 1e-4;

} // namespace

extern "C" __attribute__((noinline)) void jolt_v2_run_j3(JWorkloadResultC *out, J3SplitC *split) {
    std::memset(out, 0, sizeof(*out));
    std::memset(split, 0, sizeof(*split));
    ScopedDeterministicFpMode fp_guard;

    // 45 km from the origin, so DOUBLE_PRECISION is really used
    const RVec3 kOrigin(45000.0, 0.0, -45000.0);
    const float kSlopeX = 0.25f;
    const float kSlopeZ = -0.15f;
    const double slope_len = std::sqrt(1.0 + 0.25 * 0.25 + 0.15 * 0.15);
    const double source_normal[3] = {-0.25 / slope_len, 1.0 / slope_len, 0.15 / slope_len};

    // 64 tiled MeshShape terrain patches (each 4x4 quads = 32 triangles => 2,048 triangles total)
    // + 256 static BoxShape props + 640 BP_DEBRIS bodies in the same volume
    constexpr uint32_t kGridDim = 8;
    constexpr uint32_t kNumCells = kGridDim * kGridDim; // 64 spatial cells (16 m x 16 m each)
    constexpr float kCellSpan = 16.0f;
    Ref<Shape> tile_mesh = create_height_mesh(4, 4.0f, [&](float x, float z) { return x * kSlopeX + z * kSlopeZ; });
    Ref<BoxShape> prop_box = new BoxShape(Vec3(0.8f, 1.2f, 0.8f));
    Ref<BoxShape> debris_box = new BoxShape(Vec3(0.25f, 0.25f, 0.25f));
    Ref<BoxShape> moving_box = new BoxShape(Vec3(0.4f, 0.3f, 0.4f));

    SingleLayerTable naive_layers;
    ThreeLayerTable iso_layers{false};
    PhysicsSystem naive_sys, iso_sys;
    naive_sys.Init(2048, 0, 4096, 4096, naive_layers, naive_layers, naive_layers);
    iso_sys.Init(2048, 0, 4096, 4096, iso_layers, iso_layers, iso_layers);

    std::vector<BodyID> leaf_slab; // QbvhWindow128::leaf_ids index this table
    std::array<std::vector<uint32_t>, kNumCells> cell_leaves;
    std::array<RVec3, kNumCells> cell_centers;
    auto ground_y = [&](double x, double z) {
        return (x - kOrigin.GetX()) * static_cast<double>(kSlopeX) + (z - kOrigin.GetZ()) * static_cast<double>(kSlopeZ);
    };

    auto populate = [&](PhysicsSystem &sys, bool record_cells) {
        BodyInterface &bi = sys.GetBodyInterfaceNoLock();
        auto record = [&](uint32_t c, BodyID id) {
            if (!record_cells) return;
            cell_leaves[c].push_back(static_cast<uint32_t>(leaf_slab.size()));
            leaf_slab.push_back(id);
        };
        for (uint32_t c = 0; c < kNumCells; ++c) {
            int cx_i = static_cast<int>(c % kGridDim) - 4;
            int cz_i = static_cast<int>(c / kGridDim) - 4;
            double cx = kOrigin.GetX() + (static_cast<double>(cx_i) + 0.5) * static_cast<double>(kCellSpan);
            double cz = kOrigin.GetZ() + (static_cast<double>(cz_i) + 0.5) * static_cast<double>(kCellSpan);
            cell_centers[c] = RVec3(cx, ground_y(cx, cz), cz);
            record(c, bi.CreateAndAddBody(
                BodyCreationSettings(tile_mesh, cell_centers[c], Quat::sIdentity(),
                                     EMotionType::Static, Layers::STATIC),
                EActivation::DontActivate));
        }

        // 4 static BoxShape props strictly inside each cell (256 props total)
        SplitMix64 rng(0x33333333ULL);
        for (uint32_t c = 0; c < kNumCells; ++c) {
            for (int p = 0; p < 4; ++p) {
                double px = cell_centers[c].GetX() + static_cast<double>(rng.range_f32(-6.0f, 6.0f));
                double pz = cell_centers[c].GetZ() + static_cast<double>(rng.range_f32(-6.0f, 6.0f));
                record(c, bi.CreateAndAddBody(
                    BodyCreationSettings(prop_box, RVec3(px, ground_y(px, pz) + 1.2, pz), Quat::sIdentity(),
                                         EMotionType::Static, Layers::STATIC),
                    EActivation::DontActivate));
            }
        }

        // 640 dynamic debris bodies cluttering the volume (isolated to BP_DEBRIS in iso_sys)
        for (int i = 0; i < 640; ++i) {
            double px = kOrigin.GetX() + static_cast<double>(rng.range_f32(-60.0f, 60.0f));
            double pz = kOrigin.GetZ() + static_cast<double>(rng.range_f32(-60.0f, 60.0f));
            double py = ground_y(px, pz) + 2.0 + static_cast<double>(rng.range_f32(0.0f, 3.0f));
            bi.CreateAndAddBody(BodyCreationSettings(debris_box, RVec3(px, py, pz), Quat::sIdentity(),
                                                     EMotionType::Dynamic, Layers::DEBRIS),
                                EActivation::DontActivate);
        }
        sys.OptimizeBroadPhase();
    };

    populate(naive_sys, false);
    populate(iso_sys, true);
    const BodyLockInterfaceNoLock &iso_bli = iso_sys.GetBodyLockInterfaceNoLock();

    // One window and one tag per cell, filled from the world bounds of the real Jolt leaf bodies.
    // J3 excludes no body, so the exclusion hash is 0.
    constexpr uint64_t kCurrentEpoch = 42ULL;
    constexpr uint32_t kQueryMask = 1u;
    std::vector<QbvhWindow128> windows(kNumCells);
    std::vector<QbvhWindowTag24> tags(kNumCells);
    auto cell_key = [&](uint32_t c) { return WindowKey{(1ULL << 32) | (c + 1u), kCurrentEpoch, kQueryMask, 0u}; };
    auto fill_cell = [&](uint32_t c, const std::vector<uint32_t> &leaves, QbvhWindow128 &win, QbvhWindowTag24 &tag) {
        std::vector<LeafBounds> bounds;
        for (uint32_t leaf : leaves) {
            AABox bb = iso_bli.TryGetBody(leaf_slab[leaf])->GetWorldSpaceBounds();
            bounds.push_back(LeafBounds{{bb.mMin.GetX(), bb.mMin.GetY(), bb.mMin.GetZ()},
                                        {bb.mMax.GetX(), bb.mMax.GetY(), bb.mMax.GetZ()}, leaf});
        }
        const double center[3] = {cell_centers[c].GetX(), cell_centers[c].GetY(), cell_centers[c].GetZ()};
        return window_fill(center, bounds.data(), bounds.size(), cell_key(c), win, tag);
    };
    for (uint32_t c = 0; c < kNumCells; ++c) {
        if (!fill_cell(c, cell_leaves[c], windows[c], tags[c])) std::abort(); // every cell has 5 leaves
    }

    // 1,024 ray probes that hit both static props and terrain tiles
    constexpr uint32_t kNumProbes = 1024;
    std::vector<QueryProbe> probes(kNumProbes);
    SplitMix64 prng(0x730001ULL);
    for (uint32_t i = 0; i < kNumProbes; ++i) {
        uint32_t c = i % kNumCells;
        // Keep the probe strictly inside cell c
        double px = cell_centers[c].GetX() + static_cast<double>(prng.range_f32(-5.0f, 5.0f));
        double pz = cell_centers[c].GetZ() + static_cast<double>(prng.range_f32(-5.0f, 5.0f));
        probes[i] = QueryProbe{RVec3(px, ground_y(px, pz) + 10.0, pz), Vec3(0.0f, -20.0f, 0.0f), c};
    }

    // 256 vehicle wheel queries + FlatRoadTile16V2 table. road_tile_cook() certifies a tile only
    // when its stored plane is within 1e-4 m of the source plane.
    constexpr uint32_t kNumWheels = 256;
    std::vector<FlatRoadTile16V2> road_tiles(kNumCells);
    for (uint32_t c = 0; c < kNumCells; ++c) {
        const double above_center = cell_centers[c].GetY() - static_cast<double>(windows[c].center[1]);
        const double dx = static_cast<double>(windows[c].center[0]) - cell_centers[c].GetX();
        const double dz = static_cast<double>(windows[c].center[2]) - cell_centers[c].GetZ();
        const double at_center = above_center + dx * static_cast<double>(kSlopeX) + dz * static_cast<double>(kSlopeZ);
        const double from_window[3] = {0.0, at_center, 0.0}; // J3 measures every tile from the centre of its window
        if (!road_tile_cook(source_normal, from_window, 0.5f * kCellSpan, static_cast<uint16_t>(c), 1, road_tiles[c])) std::abort();
    }

    ExcludeDebrisBPFilter bp_no_debris;
    ExcludeDebrisObjFilter obj_no_debris;
    OnlyBPFilter bp_static(BPLayers::STATIC), bp_moving(BPLayers::MOVING);
    std::vector<WheelQuery> wheels(kNumWheels);
    for (uint32_t i = 0; i < kNumWheels; ++i) {
        uint32_t c = i % kNumCells;
        double px = cell_centers[c].GetX() + static_cast<double>(prng.range_f32(-6.5f, 6.5f));
        double pz = cell_centers[c].GetZ() + static_cast<double>(prng.range_f32(-6.5f, 6.5f));
        const RVec3 hub(px, ground_y(px, pz) + 3.0, pz);
        RayCastResult th;
        iso_sys.GetNarrowPhaseQueryNoLock().CastRay(RRayCast(hub, Vec3(0.0f, -kWheelRayM, 0.0f)), th, bp_static, obj_no_debris);
        const bool cert = th.mBodyID == leaf_slab[cell_leaves[c][0]];
        const float roll = 15.0f * (3.14159265358979323846f / 180.0f);
        wheels[i] = WheelQuery{hub, Vec3(Cos(roll), Sin(roll), 0.0f), 0.35f, 0.12f, c, cert, i % 32 == 0};
    }
    // Moving boxes on the road below 32 wheels. The static layer, and so the certificate, cannot
    // show them: a wheel that skips BP_MOVING drives through them.
    for (PhysicsSystem *sys : {&naive_sys, &iso_sys}) {
        for (uint32_t i = 5; i < kNumWheels; i += 8) {
            sys->GetBodyInterfaceNoLock().CreateAndAddBody(
                BodyCreationSettings(moving_box, wheels[i].hub_pos - RVec3(0.0, 1.8, 0.0), Quat::sIdentity(),
                                     EMotionType::Dynamic, Layers::MOVING),
                EActivation::DontActivate);
        }
        sys->OptimizeBroadPhase();
    }

    // All results are distances in metres. A miss is the full ray length in both arms.
    std::vector<float> base_hits(kNumProbes + kNumWheels, 0.0f);
    std::vector<float> opt_hits(kNumProbes + kNumWheels, 0.0f);
    uint64_t base_queries = 0, opt_queries = 0, opt_leaf_tests = 0;
    uint32_t moving_on_road = 0;

    auto suspension = [](const WheelQuery &wq, float ray_m, Vec3Arg normal) {
        const float n[3] = {normal.GetX(), normal.GetY(), normal.GetZ()};
        const float a[3] = {wq.axle.GetX(), wq.axle.GetY(), wq.axle.GetZ()};
        return ray_m - wheel_vertical_offset(n, a, wq.radius, wq.half_width);
    };
    auto digest_of = [](const std::vector<float> &hits) {
        uint64_t h = fnv1a_init();
        for (float v : hits) {
            const uint32_t bits = canon_f32_bits(v);
            h = fnv1a_bytes(h, &bits, sizeof(bits));
        }
        return h;
    };

    // Baseline: locked NarrowPhaseQuery::CastRay over one broadphase layer
    auto run_baseline = [&]() {
        const NarrowPhaseQuery &npq = naive_sys.GetNarrowPhaseQuery();
        base_queries = 0;
        for (uint32_t i = 0; i < kNumProbes; ++i) {
            RayCastResult hit;
            npq.CastRay(RRayCast(probes[i].origin, probes[i].dir), hit, {}, obj_no_debris);
            ++base_queries;
            base_hits[i] = std::min(hit.mFraction, 1.0f) * 20.0f;
        }
        for (uint32_t i = 0; i < kNumWheels; ++i) {
            const auto &wq = wheels[i];
            const RRayCast ray(wq.hub_pos, Vec3(0.0f, -kWheelRayM, 0.0f));
            RayCastResult hit;
            npq.CastRay(ray, hit, {}, obj_no_debris);
            ++base_queries;
            base_hits[kNumProbes + i] = kWheelRayM;
            if (hit.mBodyID.IsInvalid()) continue;
            BodyLockRead lock(naive_sys.GetBodyLockInterface(), hit.mBodyID);
            if (!lock.Succeeded()) std::abort();
            const Vec3 n = lock.GetBody().GetWorldSpaceSurfaceNormal(hit.mSubShapeID2, ray.GetPointOnRay(hit.mFraction));
            base_hits[kNumProbes + i] = suspension(wq, hit.mFraction * kWheelRayM, n);
        }
    };

    // Candidate: window lanes, then TransformedShape::CastRay on the real leaf shapes; certified
    // road tiles for wheels. A tag that does not match every field of the key takes the BVH path.
    // With `lose_f64` the wheels take their local position from f32 world coordinates.
    auto run_optimized = [&](bool query_moving, bool lose_f64 = false) {
        const NarrowPhaseQuery &npq = iso_sys.GetNarrowPhaseQueryNoLock();
        opt_queries = opt_leaf_tests = 0;
        moving_on_road = 0;
        for (uint32_t i = 0; i < kNumProbes; ++i) {
            const auto &p = probes[i];
            const auto &win = windows[p.window_slot];
            const RRayCast ray(p.origin, p.dir);
            RayCastResult hit;
            if (window_hit(tags[p.window_slot], cell_key(p.window_slot))) {
                const float ox = static_cast<float>(p.origin.GetX() - static_cast<double>(win.center[0]));
                const float oy = static_cast<float>(p.origin.GetY() - static_cast<double>(win.center[1]));
                const float oz = static_cast<float>(p.origin.GetZ() - static_cast<double>(win.center[2]));
                const float inv_dx = (std::fabs(p.dir.GetX()) > 1e-12f) ? (1.0f / p.dir.GetX()) : 1e30f;
                const float inv_dy = (std::fabs(p.dir.GetY()) > 1e-12f) ? (1.0f / p.dir.GetY()) : 1e30f;
                const float inv_dz = (std::fabs(p.dir.GetZ()) > 1e-12f) ? (1.0f / p.dir.GetZ()) : 1e30f;
                const uint32_t leaves = window_leaf_count(win);
                opt_leaf_tests += leaves;
                for (uint32_t k = 0; k < leaves; ++k) {
                    if (ray_hits_aabb_local(ox, oy, oz, inv_dx, inv_dy, inv_dz,
                                            f16_to_f32(win.min_x[k]), f16_to_f32(win.min_y[k]), f16_to_f32(win.min_z[k]),
                                            f16_to_f32(win.max_x[k]), f16_to_f32(win.max_y[k]), f16_to_f32(win.max_z[k]),
                                            hit.mFraction)) {
                        const Body *b = iso_bli.TryGetBody(leaf_slab[win.leaf_ids[k]]);
                        if (b) b->GetTransformedShape().CastRay(ray, hit);
                    }
                }
                // The window holds static leaves only: a nearer moving body must still win.
                if (query_moving) {
                    npq.CastRay(ray, hit, bp_moving, obj_no_debris);
                    ++opt_queries;
                }
            } else {
                npq.CastRay(ray, hit, bp_no_debris, obj_no_debris);
                ++opt_queries;
            }
            opt_hits[i] = std::min(hit.mFraction, 1.0f) * 20.0f;
        }

        for (uint32_t i = 0; i < kNumWheels; ++i) {
            const auto &wq = wheels[i];
            const auto &tile = road_tiles[wq.tile_idx];
            const RRayCast ray(wq.hub_pos, Vec3(0.0f, -kWheelRayM, 0.0f));
            RayCastResult hit;
            float ray_m = kWheelRayM;
            float n[3] = {0.0f, 1.0f, 0.0f};
            const bool fast = wq.certified_flat && !wq.ch4_ice_oil && (tile.flags_slope & kRoadTileUseMesh) == 0;
            if (fast) {
                const auto &win = windows[tile.support_lut_idx];
                float lx = static_cast<float>(wq.hub_pos.GetX() - static_cast<double>(win.center[0]));
                const float ly = static_cast<float>(wq.hub_pos.GetY() - static_cast<double>(win.center[1]));
                float lz = static_cast<float>(wq.hub_pos.GetZ() - static_cast<double>(win.center[2]));
                if (lose_f64) {
                    lx = static_cast<float>(wq.hub_pos.GetX()) - win.center[0];
                    lz = static_cast<float>(wq.hub_pos.GetZ()) - win.center[2];
                }
                road_tile_normal(tile, n);
                ray_m = ly - road_tile_height(tile, n, lx, lz);
                hit.mFraction = ray_m / kWheelRayM; // only a nearer moving body can replace the road
                if (query_moving) {
                    npq.CastRay(ray, hit, bp_moving, obj_no_debris);
                    ++opt_queries;
                }
            } else {
                npq.CastRay(ray, hit, bp_no_debris, obj_no_debris);
                ++opt_queries;
            }
            if (!hit.mBodyID.IsInvalid()) {
                const Body *b = iso_bli.TryGetBody(hit.mBodyID);
                if (!b) std::abort();
                const Vec3 bn = b->GetWorldSpaceSurfaceNormal(hit.mSubShapeID2, ray.GetPointOnRay(hit.mFraction));
                n[0] = bn.GetX(), n[1] = bn.GetY(), n[2] = bn.GetZ();
                ray_m = hit.mFraction * kWheelRayM;
                if (fast) ++moving_on_road;
            } else if (!fast) {
                opt_hits[kNumProbes + i] = kWheelRayM;
                continue;
            }
            opt_hits[kNumProbes + i] = suspension(wq, ray_m, Vec3(n[0], n[1], n[2]));
        }
    };
    auto parity_error_m = [&]() {
        double err = 0.0;
        for (size_t i = 0; i < base_hits.size(); ++i) fold_error_m(err, static_cast<double>(base_hits[i]), static_cast<double>(opt_hits[i]));
        return err;
    };

    {
        ArmedAllocGuard armed(out->steady_allocs, out->arena_hits);
        run_baseline();
        run_optimized(true);
    }
    const uint64_t digest = digest_of(opt_hits);
    const double baseline_err = parity_error_m();
    const uint64_t queries = opt_queries, leaf_tests = opt_leaf_tests;
    const uint32_t road_boxes = moving_on_road;
    // Independent f64 answer for a free wheel on a certified tile: the hub is 3 m above the plane.
    uint32_t checked = 0;
    auto formula_error_m = [&]() {
        double err = 0.0;
        checked = 0;
        for (uint32_t i = 0; i < kNumWheels; ++i) {
            const auto &wq = wheels[i];
            if (!wq.certified_flat || wq.ch4_ice_oil || i % 8 == 5) continue;
            const double axle[3] = {static_cast<double>(wq.axle.GetX()), static_cast<double>(wq.axle.GetY()), static_cast<double>(wq.axle.GetZ())};
            const double want = 3.0 - wheel_vertical_offset_f64(source_normal, axle, static_cast<double>(wq.radius), static_cast<double>(wq.half_width));
            fold_error_m(err, static_cast<double>(opt_hits[kNumProbes + i]), want);
            ++checked;
        }
        return err;
    };
    const double formula_err = formula_error_m();
    const double max_err = std::max(baseline_err, formula_err);

    // Controls. A tag that differs in one field, and a cell whose fill is refused, take the BVH
    // path (more queries, fewer leaf tests) and still give the right hits.
    auto rejected = [&]() {
        run_optimized(true);
        return opt_leaf_tests < leaf_tests && parity_error_m() <= kJ3ParityGateM;
    };
    bool neg_ok = checked > 0 && road_boxes > 0;
    const QbvhWindowTag24 good_tag = tags[0];
    const QbvhWindow128 good_window = windows[0];
    for (int field = 0; field < 4; ++field) {
        tags[0] = good_tag;
        if (field == 0) tags[0].handle_gen += 1ULL << 32;
        if (field == 1) tags[0].epoch += 1;
        if (field == 2) tags[0].query_mask ^= 2u;
        if (field == 3) tags[0].exclusion_hash = 1u;
        neg_ok = neg_ok && rejected();
    }
    std::vector<uint32_t> nine = cell_leaves[0];
    while (nine.size() < 9) nine.push_back(cell_leaves[1][nine.size() - cell_leaves[0].size()]);
    neg_ok = neg_ok && !fill_cell(0, nine, windows[0], tags[0]) && rejected();
    windows[0] = good_window;
    tags[0] = good_tag;
    // Without the moving layer the wheels sink through the boxes, and the comparison must say so.
    run_optimized(false);
    neg_ok = neg_ok && parity_error_m() > 0.1;
    // At 45 km an f32 coordinate has steps of 3.9 mm, and the f64 formula must see what that costs.
    run_optimized(true, true);
    split->f32_position_err_m = formula_error_m();
    neg_ok = neg_ok && split->f32_position_err_m > kJ3ParityGateM;
    split->baseline_err_m = baseline_err;
    split->formula_err_m = formula_err;
    split->formula_wheels = checked;
    split->wheels_on_moving_boxes = road_boxes;

    time_pair(now_thread_ns, [] {}, run_baseline, [&]() { run_optimized(true); }, out->baseline_us, out->optimized_us);

    // Both arms hold the same shapes; the candidate adds its windows, tags, leaf table and tiles.
    Shape::VisitedShapes visited;
    uint64_t shapes = 0;
    for (const Shape *s : {tile_mesh.GetPtr(), static_cast<Shape *>(prop_box.GetPtr()), static_cast<Shape *>(debris_box.GetPtr()), static_cast<Shape *>(moving_box.GetPtr())}) {
        shapes += shape_bytes(*s, visited);
    }
    out->cpu_saved_pct = saved_pct(out->baseline_us, out->optimized_us);
    out->baseline_work = base_queries;
    out->optimized_work = queries + leaf_tests;
    out->work_saved_pct = saved_pct(static_cast<double>(out->baseline_work), static_cast<double>(out->optimized_work));
    out->mem_baseline_bytes = shapes;
    out->mem_optimized_bytes = shapes + kNumCells * (sizeof(QbvhWindow128) + sizeof(QbvhWindowTag24) + sizeof(FlatRoadTile16V2)) +
                               leaf_slab.size() * sizeof(BodyID);
    out->mem_saved_pct = saved_pct(static_cast<double>(out->mem_baseline_bytes), static_cast<double>(out->mem_optimized_bytes));
    out->state_digest = digest;
    out->max_err = max_err;
    out->parity_ok = (max_err <= kJ3ParityGateM) ? 1u : 0u;
    out->neg_control_ok = neg_ok ? 1u : 0u;
    out->passed = (out->parity_ok && neg_ok && out->steady_allocs == 0) ? 1u : 0u;
}

// ============================================================================
// J4: CharacterVirtual 2-tier LOD on an uneven terrain MeshShape. Both arms step the 32 Tier-1
//     movers with ExtendedUpdate. The other 96 use the controller in the baseline and
//     MoverSupportSoa8V2 support planes in the candidate, so the difference is a smaller
//     simulation and not a faster controller. The split is reported for that reason.
// ============================================================================
namespace {

constexpr float kMoverRadius = 0.35f;
constexpr float kMoverSkin = 0.02f; // CharacterVirtualSettings::mCharacterPadding

struct SupportPlane {
    Vec3 normal = Vec3::sZero();
    uint32_t body = 0xFFFFFFFFu;
    float clearance = 0.0f; // radius of a disc in x and z that lies on this plane with nothing on it
};

struct GroundHit {
    bool hit = false;
    RVec3 point = RVec3::sZero();
    Vec3 normal = Vec3::sZero();
    BodyID body;
};

GroundHit cast_ground(const PhysicsSystem &world, double x, double z) {
    const RRayCast ray(RVec3(x, 60.0, z), Vec3(0.0f, -120.0f, 0.0f));
    RayCastResult r;
    GroundHit g;
    if (!world.GetNarrowPhaseQueryNoLock().CastRay(ray, r)) return g;
    g.hit = true;
    g.point = ray.GetPointOnRay(r.mFraction);
    g.body = r.mBodyID;
    g.normal = world.GetBodyLockInterfaceNoLock().TryGetBody(r.mBodyID)->GetWorldSpaceSurfaceNormal(r.mSubShapeID2, g.point);
    return g;
}

// Support plane by queries only: the plane under the mover and the largest tested disc on which 16
// more rays land on the same plane. Terrain cells are 8 m, so a feature cannot hide between them.
SupportPlane query_support(const PhysicsSystem &world, double x, double z) {
    SupportPlane s;
    const GroundHit c = cast_ground(world, x, z);
    if (!c.hit) return s;
    s.normal = c.normal;
    s.body = c.body.GetIndexAndSequenceNumber();
    static constexpr float kRadii[] = {3.5f, 2.5f, 1.5f, 1.0f, 0.75f};
    static constexpr double kQ[] = {0.0, 0.2, 0.4142, 0.66}; // rational points of a quarter circle
    for (float radius : kRadii) {
        bool flat = true;
        for (int k = 0; k < 16 && flat; ++k) {
            const double q = kQ[k & 3];
            double dx = (1.0 - q * q) / (1.0 + q * q), dz = 2.0 * q / (1.0 + q * q);
            for (int turn = 0; turn < (k >> 2); ++turn) {
                const double t = dx;
                dx = -dz;
                dz = t;
            }
            const GroundHit g = cast_ground(world, x + dx * static_cast<double>(radius), z + dz * static_cast<double>(radius));
            flat = g.hit && g.body == c.body && g.normal.Dot(c.normal) > 0.999999f &&
                   std::fabs(Vec3(g.point - c.point).Dot(c.normal)) < 1e-3f;
        }
        if (flat) {
            s.clearance = 0.97f * radius; // the disc inside the 16-gon
            return s;
        }
    }
    return s;
}

// What the stock controller takes from its TempAllocator in one ExtendedUpdate, on the ground that
// costs most, with and without Jolt's hit reduction: stairs, funnels of 360 thin triangles that all
// touch the capsule, and a step whose 60 degree edge is cut into 150 thin strips. Both dear paths end
// in MoveToContact, whose list of 256 is still held while UpdateSupportingContact copies it and builds
// two constraints for each steep contact. StickToFloor gets there when a support goes away above the
// steep funnel. WalkStairs gets there on the strips, and also holds one normal for each contact that
// was active before the step (steep_slope_normals), so it is the dearest.
//
// That is all that is live at once, so the source gives a ceiling. TempAllocator rounds each block up
// to 32 B, and a steep contact makes two constraints (64 B each, private to CharacterVirtual).
constexpr size_t up32(size_t bytes) { return (bytes + 31) / 32 * 32; }
constexpr size_t kMaxMoveContacts = FixedContactSpan256::kMaxQueryHits + 1; // and the contact that MoveToContact appends
static_assert(kMaxMoveContacts == FixedContactSpan256::kMaxContacts);
constexpr size_t kStickScratch = 2 * up32(kMaxMoveContacts * sizeof(CharacterContact)) + up32(2 * kMaxMoveContacts * 64) +
                                 up32(kMaxMoveContacts * sizeof(CharacterContactKey)) + up32(2 * kMaxMoveContacts * sizeof(void *)) +
                                 up32(15 * sizeof(void *));
constexpr size_t kMoveScratchCeiling = kStickScratch + up32(kMaxMoveContacts * sizeof(Vec3));
static_assert(kStickScratch == 121984 && kMoveScratchCeiling == 126080);

struct MoveScratch {
    uint32_t peak_bytes = 0;
    uint32_t stick_peak_bytes = 0; // the drop onto the funnel
    uint32_t stair_peak_bytes = 0; // the step with the steep, finely cut edge
    uint32_t steep_steps_climbed = 0;
    uint32_t contacts_max = 0; // active contacts after one move, refused moves included
    uint32_t accepted_contacts_max = 0; // the same without the moves in which a query found more than 255 hits
    bool limits_ok = true;
    uint32_t overflows = 0;    // moves in which Jolt met more than 255 hits
    uint32_t stairs_climbed = 0;
    uint32_t drops = 0; // the support went away and the mover stuck to the funnel below
};

MoveScratch measure_move_scratch() {
    ThreeLayerTable layers{false};
    PhysicsSystem world;
    world.Init(64, 0, 64, 64, layers, layers, layers);
    BodyInterface &bi = world.GetBodyInterfaceNoLock();
    const auto add_static = [&](const Shape *shape, RVec3Arg at) {
        bi.CreateAndAddBody(BodyCreationSettings(shape, at, Quat::sIdentity(), EMotionType::Static, Layers::STATIC), EActivation::DontActivate);
    };
    add_static(new BoxShape(Vec3(6.0f, 0.5f, 2.0f)), RVec3(-6.0, -0.5, 0.0));
    for (int i = 0; i < 10; ++i) add_static(new BoxShape(Vec3(0.2f, 0.5f, 2.0f)), RVec3(0.2 + 0.4 * i, -0.3 + 0.2 * i, 0.0)); // 20 cm steps
    // Funnels with walls of 40 and 60 degrees. The rim points are rational points of a circle.
    constexpr int kSides = 360;
    constexpr float kStepSpeed = 2.0f;
    for (int f = 0; f < 2; ++f) {
        const float depth = f == 0 ? 0.8391f * 3.0f : 1.7321f * 3.0f;
        const auto rim = [&](int i) {
            const double q = std::tan(3.14159265358979 * (static_cast<double>(i % kSides) / kSides - 0.5) * 0.999999);
            return Float3(static_cast<float>(3.0 * (1.0 - q * q) / (1.0 + q * q)), depth, static_cast<float>(3.0 * 2.0 * q / (1.0 + q * q)));
        };
        TriangleList tris;
        for (int i = 0; i < kSides; ++i) tris.push_back(Triangle(Float3(0.0f, 0.0f, 0.0f), rim(i + 1), rim(i)));
        MeshShapeSettings settings(tris);
        settings.mActiveEdgeCosThresholdAngle = -1.0f; // every edge active: nothing merges before the controller
        Shape::ShapeResult res = settings.Create();
        if (res.HasError()) std::abort();
        add_static(res.Get(), RVec3(20.0 + 20.0 * f, 0.0, 0.0));
    }
    // A step of 0.3 m at x = 60: a 60 degree edge in 150 strips of 4 mm, and a flat top.
    {
        add_static(new BoxShape(Vec3(5.0f, 0.5f, 5.0f)), RVec3(55.0, -0.5, 0.0));
        constexpr int kStrips = 150;
        constexpr float kFoot = 0.02f, kTop = 0.3f, kEdge = (kTop - kFoot) / 1.7320508f;
        TriangleList tris;
        for (int i = 0; i < kStrips; ++i) {
            const float a = -0.3f + 0.6f * static_cast<float>(i) / kStrips, b = -0.3f + 0.6f * static_cast<float>(i + 1) / kStrips;
            tris.push_back(Triangle(Float3(0.0f, kFoot, a), Float3(0.0f, kFoot, b), Float3(kEdge, kTop, a)));
            tris.push_back(Triangle(Float3(0.0f, kFoot, b), Float3(kEdge, kTop, b), Float3(kEdge, kTop, a)));
        }
        tris.push_back(Triangle(Float3(kEdge, kTop, -1.0f), Float3(kEdge, kTop, 1.0f), Float3(3.0f, kTop, -1.0f)));
        tris.push_back(Triangle(Float3(kEdge, kTop, 1.0f), Float3(3.0f, kTop, 1.0f), Float3(3.0f, kTop, -1.0f)));
        Shape::ShapeResult res = MeshShapeSettings(tris).Create();
        if (res.HasError()) std::abort();
        add_static(res.Get(), RVec3(60.0, 0.0, 0.0));
    }
    world.OptimizeBroadPhase();

    MoveScratch out;
    PeakTempAllocator temp(4 * 1024 * 1024);
    DefaultBroadPhaseLayerFilter bp_filter(layers, Layers::MOVING);
    DefaultObjectLayerFilter obj_filter(layers, Layers::MOVING);
    for (float cos_reduction : {0.999f, -1.0f}) {
        for (int place = 0; place < 5; ++place) {
            SpanCharacterSettings cvs;
            cvs.mShape = new CapsuleShape(0.6f, kMoverRadius);
            cvs.mSupportingVolume = Plane(Vec3::sAxisY(), -kMoverRadius);
            cvs.mMaxSlopeAngle = DegreesToRadians(45.0f);
            cvs.mCharacterPadding = kMoverSkin;
            cvs.mHitReductionCosMaxAngle = cos_reduction;
            const RVec3 start = place == 0 ? RVec3(-1.5, 0.97, 0.0) : place == 3 ? RVec3(40.0, 1.5, 0.0) : place == 4 ? RVec3(59.4, 0.97, 0.0) : RVec3(20.0 * place, 2.2, 0.0);
            BodyID support;
            if (place == 3) {
                support = bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3::sReplicate(0.1f)), RVec3(40.0, 0.43, 0.0), Quat::sIdentity(), EMotionType::Static, Layers::STATIC),
                                              EActivation::DontActivate);
            }
            Ref<CharacterVirtual> ch = new CharacterVirtual(&cvs, start, Quat::sIdentity(), &world);
            CharacterVirtual::ExtendedUpdateSettings ext;
            ext.mStickToFloorStepDown = Vec3(0.0f, -0.5f, 0.0f);
            ext.mWalkStairsStepUp = Vec3(0.0f, 0.4f, 0.0f);
            out.limits_ok = out.limits_ok && fits_span(*ch);
            temp.ResetPeak();
            const int ticks = place == 4 ? 90 : 180; // before the end of the flat top
            for (int t = 0; t < ticks; ++t) {
                const bool falling = !ch->IsSupported();
                const bool drop = place == 3 && t == 20 && ch->IsSupported();
                if (place == 3 && t == 20) {
                    bi.RemoveBody(support);
                    bi.DestroyBody(support);
                }
                const double y_before = ch->GetPosition().GetY();
                const float side = place == 3 ? 0.0f : place == 0 ? 2.0f : place == 4 ? kStepSpeed : ((t / 12) % 2 == 0 ? 0.8f : -0.8f);
                ch->SetLinearVelocity(Vec3(side, falling ? ch->GetLinearVelocity().GetY() - 0.1635f : 0.0f, place == 0 || place == 4 ? 0.0f : 0.3f * side));
                ch->ExtendedUpdate(1.0f / 60.0f, Vec3(0.0f, -9.81f, 0.0f), ext, bp_filter, obj_filter, BodyFilter(), ShapeFilter(), temp);
                out.drops += drop && y_before - ch->GetPosition().GetY() > 0.1 ? 1u : 0u;
                const uint32_t contacts = static_cast<uint32_t>(ch->GetActiveContacts().size());
                out.contacts_max = std::max(out.contacts_max, contacts);
                if (!ch->GetMaxHitsExceeded()) out.accepted_contacts_max = std::max(out.accepted_contacts_max, contacts);
                out.overflows += ch->GetMaxHitsExceeded() ? 1u : 0u;
            }
            if (place == 0 && ch->GetPosition().GetY() > 2.0) ++out.stairs_climbed;
            if (place == 4 && ch->GetPosition().GetY() > 1.2) ++out.steep_steps_climbed;
            const uint32_t peak = static_cast<uint32_t>(temp.peak);
            out.peak_bytes = std::max(out.peak_bytes, peak);
            if (place == 3) out.stick_peak_bytes = std::max(out.stick_peak_bytes, peak);
            if (place == 4) out.stair_peak_bytes = std::max(out.stair_peak_bytes, peak);
        }
    }
    return out;
}

} // namespace

extern "C" __attribute__((noinline)) void jolt_v2_run_j4(JWorkloadResultC *out, J4SplitC *split) {
    std::memset(out, 0, sizeof(*out));
    std::memset(split, 0, sizeof(*split));
    ScopedDeterministicFpMode fp_guard;

    ThreeLayerTable layers{false};
    PhysicsSystem world;
    world.Init(512, 0, 2048, 2048, layers, layers, layers);
    BodyInterface &bi = world.GetBodyInterfaceNoLock();

    // Every 8 m cell corner has its own height on top of a 5.4 degree slope
    constexpr float kSlopeX = 0.08f;
    constexpr float kSlopeZ = -0.05f;
    Ref<Shape> ground = create_height_mesh(32, 8.0f, [&](float x, float z) {
        const int ix = static_cast<int>(x / 8.0f + 64.5f), iz = static_cast<int>(z / 8.0f + 64.5f);
        return x * kSlopeX + z * kSlopeZ + 0.12f * static_cast<float>((ix * 7 + iz * 13) % 5);
    });
    bi.CreateAndAddBody(BodyCreationSettings(ground, RVec3::sZero(), Quat::sIdentity(),
                                             EMotionType::Static, Layers::STATIC),
                        EActivation::DontActivate);
    world.OptimizeBroadPhase();

    constexpr uint32_t kTotalChars = 128;
    constexpr uint32_t kTier1 = 32;
    constexpr uint32_t kContested = 8;
    constexpr uint32_t kTier2 = kTotalChars - kTier1;
    constexpr uint32_t kBlocks = kTier2 / 8;
    constexpr int kSteps = 8;
    std::vector<RVec3> init_pos(kTotalChars);
    for (uint32_t i = 0; i < kTotalChars; ++i) {
        double px, pz;
        if (i < kContested) {
            px = 1.2;
            pz = -14.0 + static_cast<double>(i) * 4.0;
        } else if (i < kTier1) {
            px = -25.0 + static_cast<double>((i - kContested) % 6) * 4.0;
            pz = -20.0 + static_cast<double>((i - kContested) / 6) * 4.0;
        } else {
            px = 50.0 + static_cast<double>((i - kTier1) % 12) * 3.0;
            pz = 50.0 + static_cast<double>((i - kTier1) / 12) * 3.0;
        }
        init_pos[i] = cast_ground(world, px, pz).point + RVec3(0.0, 0.98, 0.0);
    }

    // 8 obstacle walls in front of the contested Tier-1 movers
    Ref<BoxShape> wall = new BoxShape(Vec3(0.5f, 2.5f, 2.5f));
    for (int i = 0; i < 8; ++i) {
        const RVec3 foot = cast_ground(world, 2.2, -14.0 + i * 4.0).point;
        bi.CreateAndAddBody(BodyCreationSettings(wall, foot + RVec3(0.0, 2.0, 0.0),
                                                 Quat::sIdentity(), EMotionType::Static, Layers::STATIC),
                            EActivation::DontActivate);
    }
    world.OptimizeBroadPhase();

    Ref<CapsuleShape> cap = new CapsuleShape(0.6f, kMoverRadius);
    SpanCharacterSettings cvs;
    cvs.mShape = cap;
    cvs.mSupportingVolume = Plane(Vec3::sAxisY(), -kMoverRadius);
    cvs.mMaxSlopeAngle = DegreesToRadians(45.0f);
    cvs.mCharacterPadding = kMoverSkin;

    PeakTempAllocator temp(2 * 1024 * 1024);
    DefaultBroadPhaseLayerFilter bp_filter(layers, Layers::MOVING);
    DefaultObjectLayerFilter obj_filter(layers, Layers::MOVING);
    BodyFilter body_filter;
    ShapeFilter shape_filter;
    CharacterVirtual::ExtendedUpdateSettings ext_settings;
    ext_settings.mStickToFloorStepDown = Vec3(0.0f, -0.5f, 0.0f);
    ext_settings.mWalkStairsStepUp = Vec3(0.0f, 0.4f, 0.0f);
    const float dt = 1.0f / 60.0f;
    const Vec3 gravity(0.0f, -9.81f, 0.0f);
    constexpr uint64_t kBpEpoch = 7ULL;

    using Characters = std::vector<Ref<CharacterVirtual>>;
    auto step_controller = [&](CharacterVirtual &ch, Vec3Arg velocity) {
        ch.SetLinearVelocity(velocity);
        ch.ExtendedUpdate(dt, gravity, ext_settings, bp_filter, obj_filter, body_filter, shape_filter, temp);
    };
    // Create, and settle for 15 ticks so that every mover rests on the mesh
    auto create = [&](Characters &chars) {
        chars.resize(kTotalChars);
        for (uint32_t i = 0; i < kTotalChars; ++i) chars[i] = new CharacterVirtual(&cvs, init_pos[i], Quat::sIdentity(), &world);
        for (int t = 0; t < 15; ++t) {
            for (auto &ch : chars) step_controller(*ch, Vec3::sZero());
        }
    };
    Characters base_chars, opt_chars;
    // Requested bytes, measured. A Tier-2 mover keeps a stock controller for the fallback path, so
    // the candidate holds more memory than the baseline until CharacterVirtual is patched.
    out->mem_baseline_bytes = measure_requested_bytes([&]() { create(base_chars); });
    out->mem_optimized_bytes = measure_requested_bytes([&]() { create(opt_chars); }) + kBlocks * sizeof(MoverSupportSoa8V2);
    split->contact_budget_bytes = kTier1 * 16ULL * sizeof(CharacterContact);
    // The lane mark. mActiveContacts takes the span. The measured scratch of the worst move fills the
    // 64 KiB hot prefix, then the spill, then the nested part, and must stop before the end of the lane.
    constexpr size_t kHotPrefix = 65536;
    const MoveScratch scratch = measure_move_scratch();
    split->move_scratch_peak_bytes = scratch.peak_bytes;
    split->stick_scratch_peak_bytes = scratch.stick_peak_bytes;
    split->move_contacts_max = scratch.contacts_max;
    split->move_hit_overflows = scratch.overflows;
    auto lane_scratch = std::make_unique<LaneAllocator>();
    const size_t beyond_hot = scratch.peak_bytes > kHotPrefix ? scratch.peak_bytes - kHotPrefix : 0;
    const size_t spilled = std::min(beyond_hot, sizeof(LaneContinuation128K::spill));
    bool lane_ok = lane_scratch->spill(spilled) != nullptr && scratch.stairs_climbed == 2 && scratch.drops == 2 && scratch.limits_ok &&
                   scratch.contacts_max == FixedContactSpan256::kMaxContacts && scratch.accepted_contacts_max == FixedContactSpan256::kMaxQueryHits &&
                   scratch.steep_steps_climbed == 2 && scratch.peak_bytes == scratch.stair_peak_bytes &&
                   scratch.stick_peak_bytes == kStickScratch && scratch.stair_peak_bytes > kStickScratch && scratch.peak_bytes <= kMoveScratchCeiling;
    LaneNestedGuard rest(*lane_scratch, beyond_hot - spilled);
    lane_ok = lane_ok && rest.data() != nullptr;
    for (uint32_t i = 0; i < kTier1; ++i) {
        LaneSpanGuard guard(*lane_scratch);
        FixedContactSpan256 *span = guard.span();
        for (const CharacterContact &c : base_chars[i]->GetActiveContacts()) {
            lane_ok = lane_ok && span != nullptr &&
                      span->push(c.mBodyB.GetIndexAndSequenceNumber(), c.mSubShapeIDB.GetValue(), -c.mDistance, c.mSurfaceNormal.GetY() > 0.5f);
        }
    }
    lane_ok = lane_ok && !lane_scratch->failed();
    for (const Characters *chars : {&base_chars, &opt_chars}) {
        for (const auto &ch : *chars) lane_ok = lane_ok && fits_span(*ch);
    }
    split->lane_high_water_bytes = static_cast<uint32_t>(lane_scratch->high_water_bytes());

    std::vector<Vec3> init_vel(kTotalChars);
    std::vector<SupportPlane> support(kTotalChars);
    for (uint32_t i = 0; i < kTotalChars; ++i) {
        init_pos[i] = base_chars[i]->GetPosition();
        support[i] = query_support(world, init_pos[i].GetX(), init_pos[i].GetZ());
        const float vx = (i < kContested) ? 2.5f : 1.5f;
        const float vz = (i < kContested) ? 0.0f : 0.5f;
        const Vec3 n = support[i].normal;
        if (!(n.GetY() > 0.5f)) std::abort();
        init_vel[i] = Vec3(vx, -(n.GetX() * vx + n.GetZ() * vz) / n.GetY(), vz); // along the ground
    }

    // Block b holds the Tier-2 movers 8b .. 8b + 7, in a cell frame at their first mover.
    std::array<MoverSupportSoa8V2, kBlocks> blocks;
    auto init_blocks = [&]() {
        for (uint32_t b = 0; b < kBlocks; ++b) {
            MoverSupportSoa8V2 &m = blocks[b];
            std::memset(&m, 0, sizeof(m));
            const RVec3 origin = init_pos[kTier1 + b * 8];
            m.cell_origin_f64[0] = origin.GetX(), m.cell_origin_f64[1] = origin.GetY(), m.cell_origin_f64[2] = origin.GetZ();
            m.static_bp_epoch = kBpEpoch;
            for (uint32_t k = 0; k < 8; ++k) {
                const uint32_t i = kTier1 + b * 8 + k;
                const Vec3 p(init_pos[i] - origin), v = init_vel[i], n = support[i].normal;
                m.px[k] = p.GetX(), m.py[k] = p.GetY(), m.pz[k] = p.GetZ();
                m.vx[k] = v.GetX(), m.vy[k] = v.GetY(), m.vz[k] = v.GetZ();
                m.safe_disk_cx[k] = p.GetX(), m.safe_disk_cz[k] = p.GetZ();
                m.safe_radius_m[k] = support[i].clearance;
                m.support_nx[k] = n.GetX(), m.support_ny[k] = n.GetY(), m.support_nz[k] = n.GetZ();
                m.support_d[k] = n.Dot(p); // the plane through the settled capsule position
                m.ground_body_id[k] = support[i].body;
            }
        }
    };
    auto reset = [&]() {
        for (Characters *chars : {&base_chars, &opt_chars}) {
            for (uint32_t i = 0; i < kTotalChars; ++i) {
                (*chars)[i]->SetPosition(init_pos[i]);
                (*chars)[i]->SetLinearVelocity(init_vel[i]);
            }
        }
        init_blocks();
    };

    auto run_tier1 = [&](Characters &chars) {
        for (int step = 0; step < kSteps; ++step) {
            for (uint32_t i = 0; i < kTier1; ++i) step_controller(*chars[i], init_vel[i]);
        }
    };
    auto run_tier2_controller = [&]() {
        for (int step = 0; step < kSteps; ++step) {
            for (uint32_t i = kTier1; i < kTotalChars; ++i) step_controller(*base_chars[i], init_vel[i]);
        }
    };
    uint32_t fallbacks = 0;
    auto lane_position = [](const MoverSupportSoa8V2 &m, uint32_t k) {
        return RVec3(m.cell_origin_f64[0] + static_cast<double>(m.px[k]), m.cell_origin_f64[1] + static_cast<double>(m.py[k]),
                     m.cell_origin_f64[2] + static_cast<double>(m.pz[k]));
    };
    auto run_tier2_batch = [&]() {
        fallbacks = 0;
        for (int step = 0; step < kSteps; ++step) {
            for (uint32_t b = 0; b < kBlocks; ++b) {
                MoverSupportSoa8V2 &m = blocks[b];
                for (uint32_t k = 0; k < 8; ++k) {
                    const float nx = m.px[k] + m.vx[k] * dt;
                    const float nz = m.pz[k] + m.vz[k] * dt;
                    if (mover_fast_path(m, k, nx, nz, kMoverRadius, kMoverSkin, kBpEpoch)) {
                        m.px[k] = nx;
                        m.pz[k] = nz;
                        m.py[k] = mover_support_height(m, k, nx, nz);
                        continue;
                    }
                    CharacterVirtual &ch = *opt_chars[kTier1 + b * 8 + k];
                    ch.SetPosition(lane_position(m, k));
                    step_controller(ch, Vec3(m.vx[k], m.vy[k], m.vz[k]));
                    const RVec3 p = ch.GetPosition();
                    m.px[k] = static_cast<float>(p.GetX() - m.cell_origin_f64[0]);
                    m.py[k] = static_cast<float>(p.GetY() - m.cell_origin_f64[1]);
                    m.pz[k] = static_cast<float>(p.GetZ() - m.cell_origin_f64[2]);
                    ++fallbacks;
                }
            }
        }
    };
    auto opt_position = [&](uint32_t i) {
        return i < kTier1 ? opt_chars[i]->GetPosition() : lane_position(blocks[(i - kTier1) / 8], (i - kTier1) % 8);
    };
    auto parity_error_m = [&]() {
        double err = 0.0;
        for (uint32_t i = 0; i < kTotalChars; ++i) fold_error_m(err, (base_chars[i]->GetPosition() - opt_position(i)).Length(), 0.0);
        return err;
    };
    auto run_baseline = [&]() {
        run_tier1(base_chars);
        run_tier2_controller();
    };
    auto run_optimized = [&]() {
        run_tier1(opt_chars);
        run_tier2_batch();
    };

    reset();
    {
        ArmedAllocGuard armed(out->steady_allocs, out->arena_hits);
        run_baseline();
        run_optimized();
    }
    const double max_err = parity_error_m();
    const uint32_t normal_fallbacks = fallbacks;
    uint64_t digest = fnv1a_init();
    double climbed = 0.0;
    for (uint32_t i = 0; i < kTotalChars; ++i) {
        const RVec3 p = opt_position(i);
        for (double v : {p.GetX(), p.GetY(), p.GetZ()}) {
            const uint64_t bits = canon_f64_bits(v);
            digest = fnv1a_bytes(digest, &bits, sizeof(bits));
        }
        climbed = std::max(climbed, std::fabs(p.GetY() - init_pos[i].GetY()));
    }

    // Controls: a disc too small for the capsule, a stale epoch and each flag send lanes to Jolt,
    // and the result is still right. A support plane that is wrong by 5 cm must be seen.
    auto falls_back = [&](uint32_t at_least) {
        run_optimized();
        return fallbacks >= at_least && parity_error_m() < 2e-3;
    };
    reset();
    run_baseline();
    uint32_t lane = 0;
    while (lane < 8 && !mover_fast_path(blocks[0], lane, blocks[0].px[lane], blocks[0].pz[lane], kMoverRadius, kMoverSkin, kBpEpoch)) ++lane;
    bool neg_ok = lane < 8 && normal_fallbacks < kTier2 * kSteps;
    for (int c = 0; c < 5 && neg_ok; ++c) {
        reset();
        run_baseline();
        MoverSupportSoa8V2 &m = blocks[0];
        if (c == 0) m.safe_radius_m[lane] = kMoverRadius;
        if (c == 1) m.static_bp_epoch = kBpEpoch + 1;
        if (c == 2) m.flags[lane] = 1u;
        if (c == 3) m.flags[lane] = 2u;
        if (c < 4) {
            neg_ok = falls_back(normal_fallbacks + 1);
        } else {
            m.support_d[lane] += 0.05f;
            run_optimized();
            neg_ok = parity_error_m() > 0.02;
        }
    }

    time_pair(now_thread_ns, reset, run_baseline, run_optimized, out->baseline_us, out->optimized_us);
    time_pair(now_thread_ns, reset, run_tier2_controller, run_tier2_batch, split->tier2_controller_us, split->tier2_batch_us);
    double same = 0.0;
    time_pair(now_thread_ns, reset, [&]() { run_tier1(base_chars); }, [&]() { run_tier1(opt_chars); }, split->tier1_us, same);
    split->tier2_fallbacks = normal_fallbacks;

    out->cpu_saved_pct = saved_pct(out->baseline_us, out->optimized_us);
    out->baseline_work = static_cast<uint64_t>(kTotalChars) * kSteps;
    out->optimized_work = static_cast<uint64_t>(kTier1) * kSteps + normal_fallbacks;
    out->work_saved_pct = saved_pct(static_cast<double>(out->baseline_work), static_cast<double>(out->optimized_work));
    out->mem_saved_pct = saved_pct(static_cast<double>(out->mem_baseline_bytes), static_cast<double>(out->mem_optimized_bytes));
    out->temp_peak_bytes = temp.peak;
    out->state_digest = digest;
    out->max_err = max_err;
    out->parity_ok = (max_err < 2e-3 && climbed > 0.01 && lane_ok) ? 1u : 0u;
    out->neg_control_ok = neg_ok ? 1u : 0u;
    out->passed = (out->parity_ok && neg_ok && out->steady_allocs == 0) ? 1u : 0u;
}

// ============================================================================
// J5: M9 destruction. Both arms start from the same damaged parts and the same carved voxels:
//     the baseline rebuilds a StaticCompoundShape and a voxel MeshShape, the candidate edits a
//     MutableCompoundShape in place, sums the inertia itself (I_min >= 0.25 * I_max) and swaps one
//     BS2 octant box. Rays and points then compare the two worlds.
// ============================================================================
namespace {

struct CountingContactListener final : ContactListener {
    std::atomic<uint64_t> pairs{0};
    void OnContactAdded(const Body &, const Body &, const ContactManifold &, ContactSettings &) override {
        pairs.fetch_add(1, std::memory_order_relaxed);
    }
    void OnContactPersisted(const Body &, const Body &, const ContactManifold &, ContactSettings &) override {
        pairs.fetch_add(1, std::memory_order_relaxed);
    }
};

// Contact callbacks of 64 debris shards that fall for 20 ticks
uint64_t run_debris_pile(bool debris_collide) {
    ThreeLayerTable layers{debris_collide};
    PhysicsSystem sys;
    sys.Init(256, 0, 2048, 2048, layers, layers, layers);
    CountingContactListener cl;
    sys.SetContactListener(&cl);
    BodyInterface &bi = sys.GetBodyInterfaceNoLock();
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(10.0f, 1.0f, 10.0f)),
                                             RVec3(0.0, -1.0, 0.0), Quat::sIdentity(),
                                             EMotionType::Static, Layers::STATIC),
                        EActivation::DontActivate);
    Ref<BoxShape> shard = new BoxShape(Vec3(0.35f, 0.35f, 0.35f));
    for (int i = 0; i < 64; ++i) {
        int ix = i % 4;
        int iz = (i / 4) % 4;
        int iy = i / 16;
        bi.CreateAndAddBody(BodyCreationSettings(shard,
                                                 RVec3((ix - 1.5) * 0.72, 0.4 + iy * 0.72, (iz - 1.5) * 0.72),
                                                 Quat::sIdentity(), EMotionType::Dynamic, Layers::DEBRIS),
                            EActivation::Activate);
    }
    sys.OptimizeBroadPhase();
    PeakTempAllocator temp(2 * 1024 * 1024);
    JobSystemSingleThreaded jobs(cMaxPhysicsJobs);
    for (int t = 0; t < 20; ++t) {
        sys.Update(1.0f / 60.0f, 1, &temp, &jobs);
    }
    sys.SetContactListener(nullptr);
    return cl.pairs.load(std::memory_order_relaxed);
}

} // namespace

extern "C" __attribute__((noinline)) void jolt_v2_run_j5(JWorkloadResultC *out) {
    std::memset(out, 0, sizeof(*out));
    ScopedDeterministicFpMode fp_guard;

    // DEBRIS x DEBRIS is off in both arms, so it saves nothing here. This checks the layer rule.
    const uint64_t debris_floor_only = run_debris_pile(false);
    const bool debris_ok = debris_floor_only > 0 && run_debris_pile(true) > debris_floor_only;

    constexpr uint32_t kNumProps = 16;
    constexpr uint32_t kParts = 16;
    constexpr uint32_t kIntact = 8;  // parts 0..7 stay, 8..11 are damaged, 12..15 are destroyed
    constexpr uint32_t kRemaining = 12;
    const Vec3 full_half(0.25f, 0.25f, 0.25f), damaged_half(0.25f, 0.15f, 0.25f);
    Ref<BoxShape> full_part = new BoxShape(full_half);
    Ref<BoxShape> damaged_part = new BoxShape(damaged_half);
    Ref<BoxShape> octant_full = new BoxShape(Vec3(2.0f, 2.0f, 2.0f));
    Ref<BoxShape> octant_carved = new BoxShape(Vec3(2.0f, 1.5f, 2.0f));

    ThreeLayerTable layers{false};
    PhysicsSystem base_sys, opt_sys;
    base_sys.Init(128, 0, 1024, 1024, layers, layers, layers);
    opt_sys.Init(128, 0, 1024, 1024, layers, layers, layers);
    BodyInterface &base_bi = base_sys.GetBodyInterfaceNoLock();
    BodyInterface &opt_bi = opt_sys.GetBodyInterfaceNoLock();
    const BodyLockInterfaceNoLock &opt_bli = opt_sys.GetBodyLockInterfaceNoLock();

    std::vector<BodyID> base_prop_ids(kNumProps), opt_prop_ids(kNumProps);
    std::vector<BodyID> base_terrain_ids(kNumProps), opt_terrain_ids(kNumProps);
    std::vector<Ref<MutableCompoundShape>> opt_compounds(kNumProps), opt_terrains(kNumProps);
    // Props 2, 6, 10 and 14 are columns: their long axis has less than a quarter of the largest
    // moment, so the inertia floor acts. The other even props are flat plates. Odd props lean and have
    // depth, so their inertia has off-diagonal terms and a lost eigenvector shows.
    std::array<std::array<Vec3, kParts>, kNumProps> part_pos;
    for (uint32_t p = 0; p < kNumProps; ++p) {
        for (uint32_t s = 0; s < kParts; ++s) {
            const float lean = (p & 1u) ? 0.25f * static_cast<float>(s / 4) : 0.0f;
            const float depth = (p & 1u) ? 0.2f * static_cast<float>((s * 3) % 4) : 0.0f;
            if (p % 4 == 2) {
                part_pos[p][s] = Vec3(0.0f, (static_cast<float>(s) - 7.5f) * 0.55f, 0.0f);
                continue;
            }
            part_pos[p][s] = Vec3((static_cast<float>(s % 4) - 1.5f) * 0.55f + lean, (static_cast<float>(s / 4) - 1.5f) * 0.55f, depth);
        }
    }

    auto voxel_mesh = [](const PropVoxels &v, uint64_t &triangles) {
        TriangleList tris;
        tris.reserve(4096);
        using P = std::array<float, 3>;
        v.for_each_face([&](const P &a, const P &b, const P &c, const P &d) {
            const Float3 fa(a[0], a[1], a[2]), fb(b[0], b[1], b[2]), fc(c[0], c[1], c[2]), fd(d[0], d[1], d[2]);
            tris.push_back(Triangle(fa, fb, fc));
            tris.push_back(Triangle(fa, fc, fd));
        });
        triangles += tris.size();
        MeshShapeSettings settings(tris);
        Shape::ShapeResult res = settings.Create();
        if (res.HasError()) std::abort();
        return res.Get();
    };

    PropVoxels solid;
    for (auto &o : solid.octants) o.fill_solid();
    std::vector<PropVoxels> base_voxels(kNumProps, solid), opt_voxels(kNumProps, solid);
    uint64_t ignored = 0;
    Ref<Shape> solid_mesh = voxel_mesh(solid, ignored);
    for (uint32_t p = 0; p < kNumProps; ++p) {
        const RVec3 prop_at(p * 4.0, 4.0, 0.0), terrain_at(p * 12.0, 0.0, 20.0);
        StaticCompoundShapeSettings scs;
        MutableCompoundShapeSettings mcs, tcs;
        for (uint32_t s = 0; s < kParts; ++s) {
            scs.AddShape(part_pos[p][s], Quat::sIdentity(), full_part);
            mcs.AddShape(part_pos[p][s], Quat::sIdentity(), full_part);
        }
        for (uint32_t o = 0; o < 8; ++o) {
            float c[3];
            octant_center(o, c);
            tcs.AddShape(Vec3(c[0], c[1], c[2]), Quat::sIdentity(), octant_full);
        }
        opt_compounds[p] = StaticCast<MutableCompoundShape>(mcs.Create().Get());
        opt_terrains[p] = StaticCast<MutableCompoundShape>(tcs.Create().Get());
        auto add = [&](BodyInterface &bi, const Shape *shape, RVec3Arg at, bool dynamic) {
            return bi.CreateAndAddBody(BodyCreationSettings(shape, at, Quat::sIdentity(),
                                                            dynamic ? EMotionType::Dynamic : EMotionType::Static,
                                                            dynamic ? Layers::MOVING : Layers::STATIC),
                                       EActivation::DontActivate);
        };
        base_prop_ids[p] = add(base_bi, scs.Create().Get(), prop_at, true);
        opt_prop_ids[p] = add(opt_bi, opt_compounds[p], prop_at, true);
        base_terrain_ids[p] = add(base_bi, solid_mesh, terrain_at, false);
        opt_terrain_ids[p] = add(opt_bi, opt_terrains[p], terrain_at, false);
    }
    base_sys.OptimizeBroadPhase();
    opt_sys.OptimizeBroadPhase();

    uint64_t base_elements = 0, opt_elements = 0;
    auto run_baseline = [&]() {
        base_elements = 0;
        for (uint32_t p = 0; p < kNumProps; ++p) {
            StaticCompoundShapeSettings scs;
            for (uint32_t s = 0; s < kRemaining; ++s) {
                scs.AddShape(part_pos[p][s], Quat::sIdentity(), s < kIntact ? full_part : damaged_part);
            }
            base_bi.SetShape(base_prop_ids[p], scs.Create().Get(), true, EActivation::DontActivate);
            base_elements += kRemaining;
            base_voxels[p].octants[p & 7u].clear_layers(6, 7);
            base_bi.SetShape(base_terrain_ids[p], voxel_mesh(base_voxels[p], base_elements), false, EActivation::DontActivate);
        }
    };

    std::array<Quat, 4> mod_rot;
    std::array<const Shape *, 4> damaged_shapes, full_shapes;
    for (size_t i = 0; i < 4; ++i) {
        mod_rot[i] = Quat::sIdentity();
        damaged_shapes[i] = damaged_part.GetPtr();
        full_shapes[i] = full_part.GetPtr();
    }
    auto box_part = [](Vec3Arg at, Vec3Arg half) {
        const double h[3] = {static_cast<double>(half.GetX()), static_cast<double>(half.GetY()), static_cast<double>(half.GetZ())};
        const double m = 8.0 * h[0] * h[1] * h[2] * 1000.0; // Jolt's default density
        return PartMass{m, {static_cast<double>(at.GetX()), static_cast<double>(at.GetY()), static_cast<double>(at.GetZ())},
                        {m / 3.0 * (h[1] * h[1] + h[2] * h[2]), m / 3.0 * (h[0] * h[0] + h[2] * h[2]), m / 3.0 * (h[0] * h[0] + h[1] * h[1]), 0.0, 0.0, 0.0}};
    };
    std::vector<PrincipalInertia> principal(kNumProps);
    std::vector<std::array<double, 3>> island_com(kNumProps);
    std::vector<std::array<std::array<double, 3>, 3>> summed(kNumProps);
    auto run_optimized = [&]() {
        opt_elements = 0;
        for (uint32_t p = 0; p < kNumProps; ++p) {
            // 1) Edit the compound in place: 4 damaged parts, 4 destroyed parts. AdjustCenterOfMass
            //    and NotifyShapeChanged move the body's centre of mass and leave its parts in place.
            MutableCompoundShape &shape = *opt_compounds[p];
            const Vec3 com = shape.GetCenterOfMass();
            shape.ModifyShapes(kIntact, 4, &part_pos[p][kIntact], mod_rot.data(), damaged_shapes.data());
            for (uint32_t s = kParts; s > kRemaining; --s) shape.RemoveShape(s - 1);
            shape.AdjustCenterOfMass();
            opt_bi.NotifyShapeChanged(opt_prop_ids[p], com, false, EActivation::DontActivate);

            // 2) Inertia of what remains, about its own centre of mass, as principal moments and axes.
            std::array<PartMass, kRemaining> parts;
            for (uint32_t s = 0; s < kRemaining; ++s) parts[s] = box_part(part_pos[p][s], s < kIntact ? full_half : damaged_half);
            double about[3];
            centre_of_mass(parts.data(), parts.size(), about);
            island_com[p] = {about[0], about[1], about[2]};
            double inertia[3][3];
            const double mass = sum_inertia_about(parts.data(), parts.size(), about, inertia);
            std::memcpy(summed[p].data(), inertia, sizeof(inertia));
            const PrincipalInertia pi = principal_inertia(mass, inertia, kPropInertiaFloor);
            principal[p] = pi;
            // These two calls take the solved pair as it is; SetMassProperties would run Jolt's own
            // f32 eigensolver on a matrix.
            MotionProperties *mp = opt_bli.TryGetBody(opt_prop_ids[p])->GetMotionProperties();
            mp->SetInverseMass(static_cast<float>(1.0 / pi.mass));
            mp->SetInverseInertia(Vec3(static_cast<float>(1.0 / pi.diag[0]), static_cast<float>(1.0 / pi.diag[1]), static_cast<float>(1.0 / pi.diag[2])),
                                  Quat(static_cast<float>(pi.quat[0]), static_cast<float>(pi.quat[1]), static_cast<float>(pi.quat[2]), static_cast<float>(pi.quat[3])));

            // 3) BS2: carve the voxels of one octant and swap in the box that they form.
            const uint32_t o = p & 7u;
            opt_voxels[p].octants[o].clear_layers(6, 7);
            float c[3], h[3];
            if (!octant_as_box(opt_voxels[p].octants[o], o, c, h) || h[0] != 2.0f || h[1] != 1.5f || h[2] != 2.0f) std::abort();
            const Vec3 tcom = opt_terrains[p]->GetCenterOfMass();
            opt_terrains[p]->ModifyShape(o, Vec3(c[0], c[1], c[2]), Quat::sIdentity(), octant_carved.GetPtr());
            opt_bi.NotifyShapeChanged(opt_terrain_ids[p], tcom, false, EActivation::DontActivate);
            opt_elements += 4 + 4 + 1;
        }
    };
    // Undo both arms, outside the timed and armed blocks.
    auto reset = [&]() {
        for (uint32_t p = 0; p < kNumProps; ++p) {
            base_voxels[p] = opt_voxels[p] = solid;
            MutableCompoundShape &shape = *opt_compounds[p];
            const Vec3 com = shape.GetCenterOfMass();
            shape.ModifyShapes(kIntact, 4, &part_pos[p][kIntact], mod_rot.data(), full_shapes.data());
            for (uint32_t s = shape.GetNumSubShapes(); s < kParts; ++s) shape.AddShape(part_pos[p][s], Quat::sIdentity(), full_part);
            shape.AdjustCenterOfMass();
            opt_bi.NotifyShapeChanged(opt_prop_ids[p], com, false, EActivation::DontActivate);
            const uint32_t o = p & 7u;
            float c[3];
            octant_center(o, c);
            const Vec3 tcom = opt_terrains[p]->GetCenterOfMass();
            opt_terrains[p]->ModifyShape(o, Vec3(c[0], c[1], c[2]), Quat::sIdentity(), octant_full.GetPtr());
            opt_bi.NotifyShapeChanged(opt_terrain_ids[p], tcom, false, EActivation::DontActivate);
        }
    };

    // Compares the two worlds: rays from above and from both sides, and points inside the volume.
    // Points and side rays also see the cavities under the upper octants.
    uint64_t digest = 0;
    auto compare_worlds = [&](double &err) {
        const NarrowPhaseQuery &bq = base_sys.GetNarrowPhaseQueryNoLock(), &oq = opt_sys.GetNarrowPhaseQueryNoLock();
        digest = fnv1a_init();
        uint32_t hits = 0;
        auto cast = [&](RVec3Arg from, Vec3Arg dir) {
            RayCastResult b, o;
            bq.CastRay(RRayCast(from, dir), b);
            oq.CastRay(RRayCast(from, dir), o);
            const double len = static_cast<double>(dir.Length());
            fold_error_m(err, static_cast<double>(b.mFraction) * len, static_cast<double>(o.mFraction) * len);
            const uint32_t bits = canon_f32_bits(o.mFraction);
            digest = fnv1a_bytes(digest, &bits, sizeof(bits));
            hits += o.mBodyID.IsInvalid() ? 0u : 1u;
        };
        for (uint32_t p = 0; p < kNumProps; ++p) {
            const RVec3 t(p * 12.0, 0.0, 20.0), q(p * 4.0, 4.0, 0.0);
            for (int i = 0; i < 32; ++i) {
                for (int k = 0; k < 32; ++k) {
                    // Offsets keep the rays off voxel edges and triangle diagonals.
                    const double u = -4.0 + (i + 0.37) * 0.25, v = -4.0 + (k + 0.61) * 0.25;
                    cast(t + RVec3(u, 6.0, v), Vec3(0.0f, -12.0f, 0.0f));
                    cast(t + RVec3(-6.0, u, v), Vec3(12.0f, 0.0f, 0.0f));
                    cast(t + RVec3(6.0, u, v), Vec3(-12.0f, 0.0f, 0.0f));
                    cast(q + RVec3(u * 0.5, 3.0, v * 0.5), Vec3(0.0f, -6.0f, 0.0f));
                    cast(q + RVec3(u * 0.5, v * 0.5, 3.0), Vec3(0.0f, 0.0f, -6.0f));
                }
            }
            for (int y = 0; y < 16; ++y) {
                for (int z = 0; z < 16; ++z) {
                    for (int x = 0; x < 16; ++x) {
                        const RVec3 at = t + RVec3(-4.0 + (x + 0.41) * 0.5, -4.0 + (y + 0.5) * 0.5, -4.0 + (z + 0.73) * 0.5);
                        AnyHitCollisionCollector<CollidePointCollector> b, o;
                        bq.CollidePoint(at, b);
                        oq.CollidePoint(at, o);
                        const bool want = opt_voxels[p].is_solid(x, y, z);
                        if (b.HadHit() != want || o.HadHit() != want) fold_error_m(err, 0.0, 0.5);
                    }
                }
            }
        }
        return hits;
    };

    // One full cycle first, so that Jolt's own arrays have their final capacity.
    run_optimized();
    reset();
    run_baseline();
    {
        ArmedAllocGuard armed(out->steady_allocs, out->arena_hits);
        run_optimized();
    }
    double max_err = 0.0;
    const bool rays_hit = compare_worlds(max_err) > 0;

    // Inertia: against Jolt's own sum over the same compound, and back from what the body holds.
    double inertia_err = 0.0;
    bool leaned = false;
    uint32_t floored = 0;
    double com_moved = 0.0, floor_change = 0.0;
    for (uint32_t p = 0; p < kNumProps; ++p) {
        const PrincipalInertia &pi = principal[p];
        const MassProperties jolt = opt_compounds[p]->GetMassProperties();
        double want[3][3], scale = std::max({pi.diag[0], pi.diag[1], pi.diag[2]});
        inertia_from_principal(pi, want);
        const Body &base_body = *base_sys.GetBodyLockInterfaceNoLock().TryGetBody(base_prop_ids[p]), &opt_body = *opt_bli.TryGetBody(opt_prop_ids[p]);
        const Mat44 inv = opt_body.GetMotionProperties()->GetLocalSpaceInverseInertia();
        // The centre of mass: the f64 sum, the edited shape and the body that Jolt rebuilt.
        const Vec3 opt_com = opt_compounds[p]->GetCenterOfMass(), base_com = base_body.GetShape()->GetCenterOfMass();
        fold_error_m(inertia_err, (opt_body.GetCenterOfMassPosition() - base_body.GetCenterOfMassPosition()).Length(), 0.0);
        double shift = 0.0;
        for (uint32_t c = 0; c < 3; ++c) {
            fold_error_m(inertia_err, static_cast<double>(opt_com[c]), island_com[p][c]);
            fold_error_m(inertia_err, static_cast<double>(base_com[c]), island_com[p][c]);
            double before = 0.0;
            for (uint32_t s = 0; s < kParts; ++s) before += static_cast<double>(part_pos[p][s][c]) / kParts;
            shift += (before - island_com[p][c]) * (before - island_com[p][c]);
        }
        com_moved = std::max(com_moved, std::sqrt(shift));
        // The body that Jolt rebuilt holds the same tensor, except where the floor acts.
        const Mat44 base_inv = base_body.GetMotionProperties()->GetLocalSpaceInverseInertia();
        double tensor_diff = 0.0;
        for (uint32_t r = 0; r < 3; ++r) {
            for (uint32_t c = 0; c < 3; ++c) tensor_diff = std::max(tensor_diff, std::fabs(static_cast<double>(inv(r, c) - base_inv(r, c))) * scale);
        }
        if (pi.floored) {
            ++floored;
            floor_change = std::max(floor_change, tensor_diff);
            const double lowest = std::min({pi.diag[0], pi.diag[1], pi.diag[2]});
            fold_error_m(inertia_err, lowest / scale, kPropInertiaFloor);
        } else {
            fold_error_m(inertia_err, tensor_diff, 0.0);
        }
        fold_error_m(inertia_err, static_cast<double>(jolt.mMass) / pi.mass, 1.0);
        for (uint32_t r = 0; r < 3; ++r) {
            for (uint32_t c = 0; c < 3; ++c) {
                fold_error_m(inertia_err, static_cast<double>(jolt.mInertia(r, c)) / scale, summed[p][r][c] / scale);
                if (!pi.floored) fold_error_m(inertia_err, want[r][c] / scale, summed[p][r][c] / scale);
                double unit = 0.0;
                for (uint32_t k = 0; k < 3; ++k) unit += static_cast<double>(inv(r, k)) * want[k][c];
                fold_error_m(inertia_err, unit, r == c ? 1.0 : 0.0);
                if (r != c && std::fabs(summed[p][r][c]) > 0.01 * scale) leaned = true;
            }
        }
        for (double v : {pi.mass, pi.diag[0], pi.diag[1], pi.diag[2], pi.quat[0], pi.quat[1], pi.quat[2], pi.quat[3]}) {
            const uint64_t bits = canon_f64_bits(v);
            digest = fnv1a_bytes(digest, &bits, sizeof(bits));
        }
    }
    const uint64_t final_digest = digest;

    Shape::VisitedShapes base_seen, opt_seen;
    uint64_t base_bytes = kNumProps * sizeof(PropVoxels), opt_bytes = kNumProps * sizeof(PropVoxels);
    for (uint32_t p = 0; p < kNumProps; ++p) {
        base_bytes += shape_bytes(*base_bi.GetShape(base_prop_ids[p]), base_seen) + shape_bytes(*base_bi.GetShape(base_terrain_ids[p]), base_seen);
        opt_bytes += shape_bytes(*opt_compounds[p], opt_seen) + shape_bytes(*opt_terrains[p], opt_seen);
    }

    // Controls: an octant moved to the wrong corner and an inertia without its axes are both seen.
    const Vec3 tcom = opt_terrains[0]->GetCenterOfMass();
    opt_terrains[0]->ModifyShape(0, Vec3(2.0f, 1.5f, 2.0f), Quat::sIdentity(), octant_carved.GetPtr());
    opt_bi.NotifyShapeChanged(opt_terrain_ids[0], tcom, false, EActivation::DontActivate);
    double wrong_corner = 0.0;
    compare_worlds(wrong_corner);
    PrincipalInertia no_axes = principal[1];
    no_axes.quat[0] = no_axes.quat[1] = no_axes.quat[2] = 0.0;
    no_axes.quat[3] = 1.0;
    double diag_only[3][3], axes_err = 0.0;
    inertia_from_principal(no_axes, diag_only);
    for (int r = 0; r < 3; ++r) {
        for (int c = 0; c < 3; ++c) fold_error_m(axes_err, diag_only[r][c] / no_axes.diag[0], summed[1][static_cast<size_t>(r)][static_cast<size_t>(c)] / no_axes.diag[0]);
    }
    const bool neg_ok = wrong_corner > 0.1 && axes_err > 0.01 && leaned && floored == 4 && floor_change > 0.1 && com_moved > 0.1;

    time_pair(now_thread_ns, reset, run_baseline, run_optimized, out->baseline_us, out->optimized_us);

    out->cpu_saved_pct = saved_pct(out->baseline_us, out->optimized_us);
    out->baseline_work = base_elements;
    out->optimized_work = opt_elements;
    out->work_saved_pct = saved_pct(static_cast<double>(base_elements), static_cast<double>(opt_elements));
    out->mem_baseline_bytes = base_bytes;
    out->mem_optimized_bytes = opt_bytes;
    out->mem_saved_pct = saved_pct(static_cast<double>(base_bytes), static_cast<double>(opt_bytes));
    out->state_digest = final_digest;
    out->max_err = std::max(max_err, inertia_err); // metres, or a relative inertia error
    out->parity_ok = (max_err <= 1e-4 && inertia_err <= 1e-4 && rays_hit && debris_ok) ? 1u : 0u;
    out->neg_control_ok = neg_ok ? 1u : 0u;
    out->passed = (out->parity_ok && neg_ok && out->steady_allocs == 0) ? 1u : 0u;
}
