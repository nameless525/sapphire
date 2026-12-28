// D7 serial post-solve commit, offline unpatched Jolt 5.7.0, macOS / arm64.
//  1) Guards actors <= 0 before indexing (eliminates size_t underflow OOB read).
//  2) Tracks per-actor mutations in a 16-byte DirtyMask128. In the timed path the producer sets
//     the bit of every row that it moves, without comparing it. Rows passed in by a test go
//     through a byte-exact comparison against committed state instead.
#include <Jolt/Jolt.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/StateRecorderImpl.h>
#include <Jolt/RegisterTypes.h>
#include <chrono>
#include <cmath>
#include <string>
#include <cstdio>
#include <cstdlib>
#include <cstring>

using namespace JPH;
#if !defined(JPH_CROSS_PLATFORM_DETERMINISTIC) || !defined(JPH_DOUBLE_PRECISION) || !defined(JPH_USE_NEON)
#error Expected D7 arm64 slice
#endif
static_assert(JPH_CACHE_LINE_SIZE == 128 && sizeof(ObjectLayer) == 8);

namespace {
constexpr int capacity = 96, warmup = 128, steps = 1024, rounds = 8;
struct Row {
    double x, y, z;
    float qx, qy, qz, qw;
    uint64 handle, lease, geometry;
};
static_assert(sizeof(Row) == 64 && sizeof(double) == 8 && sizeof(float) == 4 && sizeof(uint64) == 8);

// 16-byte PoseMovedBitset supporting up to 128 actors (P1-08 fix: replaces 12,288 B
// double buffer and avoids full-roster memcmp polling when producers mark moved slots).
struct PoseMovedBitset {
    uint64 lo = 0;
    uint64 hi = 0;
    void clear() { lo = hi = 0; }
    void set(int idx) {
        if (idx < 0 || idx >= 128) return;
        if (idx < 64) lo |= (uint64(1) << idx);
        else hi |= (uint64(1) << (idx - 64));
    }
    void set_all(int actors) {
        if (actors <= 0) { lo = hi = 0; return; }
        if (actors > 128) actors = 128;
        if (actors >= 64) {
            lo = ~uint64(0);
            int rem = actors - 64;
            hi = rem >= 64 ? ~uint64(0) : (rem > 0 ? ((uint64(1) << rem) - 1) : 0);
        } else {
            lo = (uint64(1) << actors) - 1;
            hi = 0;
        }
    }
    bool empty() const { return (lo | hi) == 0; }
};
using DirtyMask128 = PoseMovedBitset;
static_assert(sizeof(PoseMovedBitset) == 16);

struct Profile {
    const char *name;
    int actors, movers, boxes;
    double base;
    bool churn = false, sampled = false;
};
constexpr Profile profiles[] = {
    {"stationary24",24,0,0,0}, {"stationary64",64,0,0,0}, {"stationary96",96,0,0,0},
    {"moving8",64,8,0,0}, {"moving32",64,32,0,0}, {"moving63",64,63,0,0},
    {"moving64",64,64,0,0}, {"sample4",64,4,0,0,false,true},
    {"onebox",64,0,1,0}, {"solver",64,8,64,0}, {"solver64",64,64,64,0}, {"refresh",64,0,0,50000,true}
};

struct Layers : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
    uint GetNumBroadPhaseLayers() const override { return 4; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer layer) const override { return BroadPhaseLayer(uint8(layer)); }
    // Layer 2 is an exclusively owned, inactive, query-only kinematic mirror.
    bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return (a || b) && a < 2 && b < 2; }
    bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return ShouldCollide(a, b.GetValue()); }
};
struct Results : CollideShapeBodyCollector {
    uint32 ids[capacity];
    int count = 0;
    void AddHit(const BodyID &id) override {
        if (count == capacity) std::abort();
        ids[count++] = id.GetIndexAndSequenceNumber();
    }
};
struct Measure { long long ns; int writes; };

// Command generator that also marks the 16 B PoseMovedBitset on producer write (zero memcmp poll).
void inputs(Profile p, int tick, Row *rows, PoseMovedBitset *moved = nullptr) {
    const int n = p.actors < capacity ? p.actors : capacity;
    for (int i = 0; i < n; ++i) {
        // Adversarial sample4 changes only the four selector rows. moving63 leaves only one unchanged.
        bool moving = p.sampled ? (i == 0 || i == 21 || i == 42 || i == 63) : i < p.movers;
        int phase = moving ? (tick + i) % 128 : 0;
        rows[i] = {p.base + i%8*2 + std::min(phase,128-phase)/128.0, 0.81, double(i/8*2),
                   0,0,0,1, (uint64(1)<<32) + i, uint64(1 + (p.churn ? tick : 0)), 1};
        if (moved && (moving || p.churn)) moved->set(i);
    }
    if (n > 0 && p.churn && (tick&1)) {
        rows[0].x = std::nextafter(rows[0].x, INFINITY);
        if (moved) moved->set(0);
    }
}

struct Fixture {
    Layers layers;
    PhysicsSystem world;
    JobSystemSingleThreaded jobs{cMaxPhysicsJobs};
    TempAllocatorImpl temp{1024 * 1024};
    BodyID ids[capacity + 65];
    int total = 0;
    alignas(64) Row committed[capacity]{};
    alignas(64) Row incoming[capacity]{};
    DirtyMask128 dirty{};
    bool primed = false;
    explicit Fixture(Profile p) {
        world.Init(512, 1, 1024, 1024, layers, layers, layers);
        auto settings = world.GetPhysicsSettings();
        settings.mAllowSleeping = false;
        settings.mUseLargeIslandSplitter = true;
        settings.mMaxInFlightBodyPairs = 1024;
        settings.mSpeculativeContactDistance = 0.015f;
        world.SetPhysicsSettings(settings);
        auto add = [&](const Shape *shape, RVec3 pos, EMotionType type, ObjectLayer layer) {
            BodyCreationSettings c(shape, pos, Quat::sIdentity(), type, layer);
            BodyID id = world.GetBodyInterface().CreateAndAddBody(c,
                type == EMotionType::Dynamic ? EActivation::Activate : EActivation::DontActivate);
            if (id.IsInvalid()) std::abort();
            ids[total++] = id;
        };
        Ref<CapsuleShape> capsule = new CapsuleShape(0.5f, 0.3f);
        for (int i = 0; i < p.actors; ++i)
            add(capsule, RVec3(p.base + i%8*2, 0.81, i/8*2), EMotionType::Kinematic, 2);
        add(new BoxShape(Vec3(20,1,20)), RVec3(p.base,-1,0), EMotionType::Static, 0);
        Ref<BoxShape> cube = new BoxShape(Vec3::sReplicate(0.4f));
        for (int i = 0; i < p.boxes; ++i)
            add(cube, RVec3(i%8*2, 1+i/64.0, i/8*2), EMotionType::Dynamic, 1);
        world.OptimizeBroadPhase();
        jobs.CreateJob("preload", Color::sRed, [] {});
    }
    ~Fixture() {
        auto &b = world.GetBodyInterface();
        b.RemoveBodies(ids, total);
        b.DestroyBodies(ids, total);
    }
    void invalidate(int idx) { dirty.set(idx); }
    void invalidate_all(int actors) { dirty.set_all(actors); primed = false; }
    // Derive dirty bits genuinely by byte-exact Row comparison against committed state.
    void stage_rows(int actors, const Row *rows) {
        if (actors <= 0) return;
        const int n = actors < capacity ? actors : capacity;
        if (!primed) {
            std::memcpy(committed, rows, size_t(n) * sizeof(Row));
            dirty.set_all(n);
            return;
        }
        for (int i = 0; i < n; ++i) {
            if (std::memcmp(&committed[i], &rows[i], sizeof(Row)) != 0) {
                committed[i] = rows[i];
                dirty.set(i);
            }
        }
    }
    // Zero-poll u128 PoseMovedBitset commit: visits ONLY set bits via portable CountTrailingZeros.
    // N-14 fix: clamps actors <= capacity identically on both dense and sparse paths.
    template<bool sparse>
    __attribute__((noinline)) int publish(int actors, const Row *rows) {
        if (actors <= 0) return 0;
        const int n = actors < capacity ? actors : capacity;
        int writes = 0;
        auto &b = world.GetBodyInterfaceNoLock();
        if constexpr (!sparse) {
            for (int i = 0; i < n; ++i) {
                const Row &r = rows[i];
                committed[i] = r;
                b.SetPositionRotationAndVelocity(ids[i], RVec3(r.x, r.y, r.z), Quat(r.qx, r.qy, r.qz, r.qw),
                                                 Vec3::sZero(), Vec3::sZero());
                ++writes;
            }
        } else {
            uint64 words[2] = {dirty.lo, dirty.hi};
            dirty.clear();
            for (int w = 0; w < 2; ++w) {
                for (uint64 bits = words[w]; bits; bits &= bits - 1) {
                    const uint32 lo = uint32(bits);
                    const int bit = lo ? int(CountTrailingZeros(lo)) : 32 + int(CountTrailingZeros(uint32(bits >> 32)));
                    const int i = (w << 6) + bit;
                    if (i >= n) break;
                    const Row &r = rows[i];
                    committed[i] = r;
                    b.SetPositionRotationAndVelocity(ids[i], RVec3(r.x, r.y, r.z), Quat(r.qx, r.qy, r.qz, r.qw),
                                                     Vec3::sZero(), Vec3::sZero());
                    ++writes;
                }
            }
        }
        primed = true;
        return writes;
    }
    template<bool sparse>
    Measure run(Profile p, int tick, Results &results, const Row *custom = nullptr) {
        using Clock = std::chrono::steady_clock;
        const auto start = Clock::now();
        if (world.Update(1.0f/60, 1, &temp, &jobs) != EPhysicsUpdateError::None || !temp.IsEmpty())
            std::abort();
        const Row *src = custom;
        if (p.actors > 0) {
            if (!src) {
                if constexpr (sparse) {
                    if (!primed) {
                        inputs(p, tick, incoming, nullptr);
                        dirty.set_all(p.actors < capacity ? p.actors : capacity);
                    } else {
                        // Producer marks PoseMovedBitset directly — zero full-roster memcmp poll!
                        inputs(p, tick, incoming, &dirty);
                    }
                } else {
                    inputs(p, tick, incoming, nullptr);
                }
                src = incoming;
            } else if constexpr (sparse) {
                stage_rows(p.actors, src);
            }
        }
        int writes = publish<sparse>(p.actors, src);
        float x = float(p.base) + (tick % 64)*0.25f;
        world.GetBroadPhaseQuery().CollideAABox(AABox(Vec3(x-1,0,-1), Vec3(x+1,2,25)), results,
                                                SpecifiedBroadPhaseLayerFilter(BroadPhaseLayer(2)));
        return {std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now() - start).count(), writes};
    }
    std::string snapshot() const {
        // Test oracle only. Includes sleep timers, sleep spheres, active bits and solver caches.
        StateRecorderImpl recorder;
        world.SaveState(recorder);
        return recorder.GetData();
    }
};
void compare(const Results &a, const Results &b) {
    if (a.count != b.count || std::memcmp(a.ids, b.ids, a.count*sizeof(uint32))) std::abort();
}
// Exercise actors==0 guard, out-of-range set() guard, stale backing after lease/geometry/handle
// change, precision loss and orientation only.
void negative() {
    {
        DirtyMask128 dm{};
        dm.set(-1);
        dm.set(128);
        dm.set(255);
        if (!dm.empty()) std::abort();
        Profile empty{"empty0", 0, 0, 0, 0};
        Fixture f_empty(empty);
        Results r_empty;
        Measure m0 = f_empty.run<true>(empty, 0, r_empty);
        if (m0.writes != 0) std::abort();
    }
    Profile p{"negative",24,0,0,50000};
    Fixture full(p), sparse(p);
    Row rows[capacity];
    inputs(p, 0, rows);
    for (int t=0; t<8; ++t) {
        if (t == 1) rows[0].x = std::nextafter(rows[0].x, INFINITY);
        if (t == 2) { rows[1].qy = 1; rows[1].qw = 0; }
        if (t >= 3) {
            for (Fixture *f : {&full,&sparse})
                f->world.GetBodyInterface().SetPositionRotationAndVelocity(f->ids[2], RVec3::sZero(),
                    Quat::sIdentity(), Vec3::sZero(), Vec3::sZero());
            if (t == 3) ++rows[2].lease;
            if (t == 4) ++rows[2].geometry;
            if (t == 5) rows[2].handle += uint64(1)<<32;
            if (t == 6) sparse.invalidate(2); // explicit restore invalidation
            // t=7 deliberately omits row change and invalidation on a stale row. Require detection.
        }
        Results a, b;
        full.run<false>(p, t, a, rows);
        Measure m = sparse.run<true>(p, t, b, rows);
        if (m.writes != (t==0 ? p.actors : t==7 ? 0 : 1) || (full.snapshot()==sparse.snapshot()) == (t==7))
            std::abort();
        if (t<7) compare(a,b);
    }
}
struct Pair { Measure full, sparse; int count; };
Pair samples[rounds][steps];
void test(Profile p) {
    // Run -1 first for every-tick byte parity, avoiding state serialization in timings.
    for (int round = -1; round < rounds; ++round) {
        Fixture left(p), right(p);
        Fixture &full = (round&2) ? right : left;
        Fixture &sparse = (round&2) ? left : right;
        for (int t = 0; t < warmup+steps; ++t) {
            Results a,b;
            Pair pair{};
            auto baseline = [&]() { pair.full = full.run<false>(p,t,a); };
            auto candidate = [&]() { pair.sparse = sparse.run<true>(p,t,b); };
            if ((t+round)&1) { baseline(); candidate(); } else { candidate(); baseline(); }
            pair.count = a.count;
            compare(a,b);
            int expected = t == 0 || p.churn ? p.actors : (p.sampled ? 4 : p.movers);
            if (pair.full.writes != p.actors || pair.sparse.writes != expected)
                std::abort();
            if ((round < 0 || t == warmup+steps-1) && full.snapshot() != sparse.snapshot()) std::abort();
            if (round >= 0 && t >= warmup) samples[round][t-warmup] = pair;
        }
    }
    for (int r=0; r<rounds; ++r)
        for (int t=0; t<steps; ++t) {
            auto &s = samples[r][t];
            std::printf("%s,%d,%d,%lld,%lld,%d,%d,%d\n",p.name,r,t,s.full.ns,s.sparse.ns,
                        s.full.writes,s.sparse.writes,s.count);
        }
}
}
int main() {
    RegisterDefaultAllocator();
    if (!VerifyJoltVersionID()) return 1;
    Factory::sInstance = new Factory;
    RegisterTypes();
    negative();
    std::puts("profile,round,step,full_ns,sparse_ns,full_writes,sparse_writes,candidates");
    for (Profile p : profiles) test(p);
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
}
