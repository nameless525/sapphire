// Off-engine, unpatched Jolt 5.7.0. Single-threaded so the five hooks need no locks.
#include <Jolt/Jolt.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Character/CharacterVirtual.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/PhysicsUpdateContext.h>
#include <Jolt/RegisterTypes.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>

using namespace JPH;
#if !defined(JPH_CROSS_PLATFORM_DETERMINISTIC) || !defined(JPH_DOUBLE_PRECISION) || !defined(JPH_USE_NEON)
#error Expected the D7 arm64 slice
#endif
static_assert(JPH_CACHE_LINE_SIZE == 128 && sizeof(ObjectLayer) == 8);
static_assert(sizeof(PhysicsUpdateContext::Step) == 11824 && sizeof(BodyPair) == 8);
static_assert(sizeof(CharacterContact) == 160 && sizeof(CharacterContactKey) == 12);

namespace {
struct Layers : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
    uint GetNumBroadPhaseLayers() const override { return 4; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer layer) const override { return BroadPhaseLayer(uint8(layer)); }
    bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return a || b.GetValue(); }
    bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return a || b; }
};

struct Temp : TempAllocator {
    TempAllocatorImpl stack{1024 * 1024};  // headroom to measure the oversize control
    size_t peak = 0;
    uint first[4]{}, count = 0;
    void *Allocate(uint n) override {
        if (n && count < 4) first[count++] = n;
        void *ptr = stack.Allocate(n);
        peak = std::max(peak, stack.GetUsage());
        return ptr;
    }
    void Free(void *p, uint n) override { stack.Free(p, n); }
};

struct Counts {
    size_t requests = 0, bytes = 0, frees = 0, forwarded = 0;
    void request(size_t n) { ++requests; bytes += n; }
} calls;

// Only the two expected QuadTree allocations may reach this fixture's route.
// Reject nested reuse, other layouts and frees crossing a step boundary.
struct Slots {
    alignas(16) unsigned char ids[256], centers[1024];
    unsigned live = 0;
    bool active = false;
    void *take(size_t n) {
        unsigned bit = n == sizeof(ids) ? 1 : n == sizeof(centers) ? 2 : 0;
        if (!bit || (live & bit)) std::abort();
        live |= bit;
        return bit == 1 ? ids : centers;
    }
    void release(void *p) {
        unsigned bit = p == ids ? 1 : p == centers ? 2 : 0;
        if (!(live & bit)) std::abort();
        live &= ~bit;
    }
} slots;

void instrument() {
    RegisterDefaultAllocator();
    static auto alloc = JPH::Allocate;
    static auto realloc_fn = JPH::Reallocate;
    static auto free_fn = JPH::Free;
    static auto aligned = JPH::AlignedAllocate;
    static auto aligned_free = JPH::AlignedFree;
    JPH::Allocate = [](size_t n) {
        calls.request(n);
        if (slots.active) return slots.take(n);
        ++calls.forwarded;
        return alloc(n);
    };
    JPH::Free = [](void *p) {
        if (!p) return;
        ++calls.frees;
        if (slots.active) return slots.release(p);
        ++calls.forwarded;
        free_fn(p);
    };
    JPH::Reallocate = [](void *p, size_t old, size_t n) {
        if (slots.active) std::abort();
        ++calls.forwarded;
        calls.request(n);
        return realloc_fn(p, old, n);
    };
    JPH::AlignedAllocate = [](size_t n, size_t a) {
        if (slots.active) std::abort();
        ++calls.forwarded;
        calls.request(n);
        return aligned(n, a);
    };
    JPH::AlignedFree = [](void *p) {
        if (!p) return;
        if (slots.active) std::abort();
        ++calls.forwarded;
        ++calls.frees;
        aligned_free(p);
    };
}

// Off-step comparison buffer. Include no SIMD padding or hidden state.
struct Sample { double position[3]; float rotation[4], linear[3], angular[3]; };
static_assert(sizeof(Sample) == 64);
Sample baseline[1000][64];

// Same 8x8 grid in each trial. P=C. Stock Q is independent of PhysicsSystem::Init.
bool trial(int c, int steps, bool stock_q, bool prewarm, int ticks, size_t limit, bool reuse = false) {
    Layers layers;
    PhysicsSystem world;
    world.Init(512, 1, c, c, layers, layers, layers);
    auto settings = world.GetPhysicsSettings();
    settings.mAllowSleeping = settings.mUseLargeIslandSplitter = false;
    if (!stock_q) settings.mMaxInFlightBodyPairs = c;
    world.SetPhysicsSettings(settings);
    auto &bodies = world.GetBodyInterface();
    BodyID ids[65];
    ids[0] = bodies.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(20, 1, 20)),
        RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, 0), EActivation::DontActivate);
    Ref<BoxShape> cube = new BoxShape(Vec3::sReplicate(0.4f));
    for (int i = 0; i < 64; ++i)
        ids[i+1] = bodies.CreateAndAddBody(BodyCreationSettings(cube, RVec3(i%8 * 2, 1 + i/64.0, i/8 * 2),
            Quat::sIdentity(), EMotionType::Dynamic, 1), EActivation::Activate);
    for (auto id : ids) if (id.IsInvalid()) std::abort();
    world.OptimizeBroadPhase();
    Temp temp;
    JobSystemSingleThreaded jobs(cMaxPhysicsJobs);
    if (prewarm) jobs.CreateJob("touch page", Color::sRed, [] {});
    calls = {};
    slots.active = reuse;
    for (int i = 0; i < ticks; ++i) {
        if (world.Update(1.0f / 60, steps, &temp, &jobs) != EPhysicsUpdateError::None
            || !temp.stack.IsEmpty() || slots.live) std::abort();
        for (int k = 0; k < 64; ++k) {
            RVec3 p;
            Quat r;
            Vec3 v, w;
            bodies.GetPositionAndRotation(ids[k+1], p, r);
            bodies.GetLinearAndAngularVelocity(ids[k+1], v, w);
            Sample s{{p.GetX(), p.GetY(), p.GetZ()}, {r.GetX(), r.GetY(), r.GetZ(), r.GetW()},
                     {v.GetX(), v.GetY(), v.GetZ()}, {w.GetX(), w.GetY(), w.GetZ()}};
            if (reuse && std::memcmp(&s, &baseline[i][k], sizeof s)) std::abort();
            if (!reuse) baseline[i][k] = s;
        }
    }
    slots.active = false;
    const Counts measured = calls;
    const int q = settings.mMaxInFlightBodyPairs;
    auto &a = temp.first;
    std::printf("P=C=%d Q=%d steps=%d warm_job=%d ticks=%d first_bytes=%u+%u+%u+%u "
                "temp_peak=%zu limit=%zu JPH_requests=%zu bytes=%zu frees=%zu backing_calls=%zu route=%s\n",
                c, q, steps, prewarm, ticks, a[0], a[1], a[2], a[3], temp.peak, limit,
                measured.requests, measured.bytes, measured.frees, measured.forwarded, reuse ? "slots,matched" : "stock");
    bodies.RemoveBodies(ids, 65);
    bodies.DestroyBodies(ids, 65);
    const size_t builds = ticks == 1 ? 0 : ticks - (steps == 1);
    return a[0] == 11824u * steps && a[1] == 8u * q && a[2] == 504u * c && a[3] == 4u * c
        && measured.forwarded == (reuse ? 0 : measured.requests + measured.frees)
        && (temp.peak > limit) == stock_q && measured.requests == 2 * builds + !prewarm
        && measured.bytes == 1280 * builds + (prewarm ? 0 : 131072) && measured.frees == 2 * builds;
}
}

int main(int argc, char **argv) {
    if (argc != 2) return 1;
    auto *samples = std::fopen(argv[1], "wb");
    if (!samples) return 1;
    if (!VerifyJoltVersionID()) return 1;
    std::printf("ABI layer=%zu pair=%zu step=%zu contact=%zu key=%zu CCD=%zu\n",
                sizeof(ObjectLayer), sizeof(BodyPair), sizeof(PhysicsUpdateContext::Step),
                sizeof(CharacterContact), sizeof(CharacterContactKey), sizeof(PhysicsUpdateContext::Step::CCDBody));
    instrument();
    Factory::sInstance = new Factory;
    RegisterTypes();
    bool ok = trial(128, 1, true, true, 1, 128 * 1024);
    ok &= trial(128, 1, false, false, 1, 128 * 1024);
    for (int c : {128, 512, 1024}) {
        for (bool reuse : {false, true})
            ok &= trial(c, c == 512 ? 2 : 1, false, true, 1000, std::min(c, 768) * 1024, reuse);
        ok &= std::fwrite(baseline, sizeof baseline, 1, samples) == 1;
    }
    ok &= std::fclose(samples) == 0;
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
    return ok ? 0 : 1;
}
