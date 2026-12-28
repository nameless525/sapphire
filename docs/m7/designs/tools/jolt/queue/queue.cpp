// Offline D7 §2.2. Only the controlled interleavings use scheduler gates.
// Test traces, the stock thread pool and SaveState are outside the arena claim.
#include <Jolt/Jolt.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/JobSystemThreadPool.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/PhysicsUpdateContext.h>
#include <Jolt/Physics/StateRecorderImpl.h>
#include <Jolt/RegisterTypes.h>
#include <algorithm>
#include <memory>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <thread>
#include <vector>

using namespace JPH;
using Step = PhysicsUpdateContext::Step;
using Key = uint64;
static_assert(sizeof(Step) == 11824 && sizeof(BodyPair) == 8 && sizeof(ObjectLayer) == 8);
static_assert(JPH_CACHE_LINE_SIZE == 128);
#if !defined(JPH_CROSS_PLATFORM_DETERMINISTIC) || !defined(JPH_DOUBLE_PRECISION) || !defined(JPH_USE_NEON)
#error Expected the arm64 D7 control
#endif

namespace {
#define REQUIRE(c) do { if (!(c)) { std::fprintf(stderr, "queue.cpp:%d: %s\n", __LINE__, #c); std::exit(1); } } while (0)
constexpr uint maxPairs = 8192, maxQ = 16384;
enum Mode { Natural, Balanced, Fragment, Handoff };
Mode mode;
uint width, depth;
Key key(BodyID a, BodyID b) {
    return (Key(a.GetIndexAndSequenceNumber()) << 32) | b.GetIndexAndSequenceNumber();
}
Key key(BodyPair p) { return key(p.mBodyA, p.mBodyB); }

struct Counts {
    std::atomic<uint> size{0};
    Key keys[maxPairs];
    void append(Key k) {
        uint i = size.fetch_add(1, std::memory_order_relaxed);
        REQUIRE(i < maxPairs);
        keys[i] = k;
    }
    std::vector<Key> sorted() const {
        std::vector<Key> v(keys, keys + size.load());
        std::sort(v.begin(), v.end());
        REQUIRE(std::adjacent_find(v.begin(), v.end()) == v.end());
        return v;
    }
};
struct Trace {
    Counts produced, processed;
    std::atomic<uint> entered[8]{};
    std::atomic<bool> paused{false}, resumed{false};
    uint arrivals[8]{}, queued = 0, cached = 0, manifolds = 0;
    Key slots[maxQ]{};
};
Trace *traces;
thread_local Trace *current;
thread_local uint visit;
Trace &trace(Step *s) { return traces[s->mIsFirst ? 0 : 1]; }
template<class F> void until(F test) {
    // The external runner has a process timeout. Never install these waits in a game.
    while (!test()) std::this_thread::yield();
}
}

namespace JPH::QueueTest {
bool owner;

// Force one batch per queue by delaying entry, keeping the real active-body CAS.
// The hot fixture needs no gate: it has just one active-body batch.
void enter(Step *s, int job) {
    current = &trace(s);
    visit = ++current->entered[job];
    if (mode != Natural && visit == 1)
        until([&] { return s->mActiveBodyReadIdx == 16u * job; });
}
void batch(Step *s, int job, uint32 start) {
    if (mode == Natural || visit != 1) return;
    REQUIRE(start == 16u * job);
    until([&] { return s->mActiveBodyReadIdx >= s->mNumActiveBodiesAtStepStart; });
    if (mode == Fragment && job == 1)
        until([&] { return !(s->mActiveFindCollisionJobs.load() & 1); });
    if (mode != Handoff || job == 0) return;
    if (job == 1)
        until([&] { return s->mBodyPairQueues[0].mWriteIdx == s->mMaxBodyPairsPerQueue; });
    else if (uint(job + 1) == width)
        until([&] { return !(s->mActiveFindCollisionJobs.load() & 1); });
    else
        until([&] { return current->resumed.load(); });
}
void hit(Step *s, int job, const BodyPair &p, uint32 write, uint32 in_queue) {
    uint limit = s->mMaxBodyPairsPerQueue;
    uint n = current->arrivals[job]++;
    REQUIRE(in_queue <= limit && write <= n);
    if (in_queue < limit) current->slots[job * limit + (write % limit)] = key(p);
    current->produced.append(key(p));
}
void after(Step *s, int job) {
    if (mode != Handoff) return;
    if (job == 0 && visit == 1)
        until([&] { return current->paused.load(); });
    if (job == 0 && visit == 2) {
        // The respawn drained the other queue until an activation generated
        // new broadphase work. Circular ring reuse allows slot 0 to wrap safely.
        auto &q = s->mBodyPairQueues[0];
        REQUIRE(q.mReadIdx.load() >= s->mMaxBodyPairsPerQueue && q.mWriteIdx.load() >= q.mReadIdx.load());
        REQUIRE(current->arrivals[0] > s->mMaxBodyPairsPerQueue);
        current->resumed = true;
    }
    if (uint(job + 1) == width)
        until([&] { return current->resumed.load(); });
}
BodyPair copy(Step *s, int job, int queue, uint32 index, const PhysicsUpdateContext::AtomicBodyPair &slot) {
    if (owner) REQUIRE(job == queue);
    const uint64 packed = slot.mBits.load(std::memory_order_relaxed);
    if (mode == Handoff && job == 1 && queue == 0 && index == 0) {
        REQUIRE(!current->paused.exchange(true));
        until([&] { return current->resumed.load(); });
        REQUIRE(s->mBodyPairQueues[0].mReadIdx.load() > index); // subsequent CAS must lose
    }
    return {BodyID(uint32(packed)), BodyID(uint32(packed >> 32))};
}
void process(const BodyPair &p) { current->processed.append(key(p)); }
void finish(Step *s) {
    auto &t = trace(s);
    uint limit = depth / width;
    REQUIRE(s->mBodyPairQueues.size() == width && s->mMaxBodyPairsPerQueue == limit);
    REQUIRE(s->mActiveFindCollisionJobs.load() == 0);
    auto *slots = s->mContext->mBodyPairs;
    for (uint j = 0; j < width; ++j) {
        auto &q = s->mBodyPairQueues[j];
        uint queued_j = q.mWriteIdx.load();
        REQUIRE(q.mReadIdx.load() == queued_j && queued_j <= t.arrivals[j]);
        REQUIRE(queued_j >= std::min(t.arrivals[j], limit)); // the first L pairs always find a free slot
        uint written = std::min(queued_j, limit);
        for (uint i = j * limit; i < j * limit + written; ++i) {
            const uint64 packed = slots[i].mBits.load(std::memory_order_relaxed);
            BodyID a{uint32(packed)}, b{uint32(packed >> 32)};
            REQUIRE(key(a, b) == t.slots[i]);
        }
        t.queued += queued_j;
    }
    for (uint i = limit * width; i < depth; ++i) {
        Key bits;
        std::memcpy(&bits, &slots[i], sizeof(bits));
        REQUIRE(bits == 0xa5a5a5a5a5a5a5a5ULL);
    }
    t.cached = s->mNumBodyPairs;
    t.manifolds = s->mNumManifolds;
    if (mode == Handoff)
        REQUIRE(t.paused && t.resumed && t.entered[0] == 2);
}
}

namespace {
struct Temp : TempAllocator {
    TempAllocatorImpl stack{1024 * 1024};
    size_t peak = 0;
    uint requests[4]{}, count = 0;
    void *Allocate(uint size) override {
        void *p = stack.Allocate(size);
        if (size && count < 4) {
            requests[count++] = size;
            if (count == 2) std::memset(p, 0xa5, size);
        }
        peak = std::max(peak, stack.GetUsage());
        return p;
    }
    void Free(void *p, uint n) override { stack.Free(p, n); }
};

// Layers 0..1023 are static indices. A dynamic layer 1024+n tests the
// first n. Additional layers are exclusive to the activation fixture.
constexpr ObjectLayer dyn = 1024, mover = 2048, sleeper = 2049;
struct Layers : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
    uint GetNumBroadPhaseLayers() const override { return 2; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer a) const override { return BroadPhaseLayer(a >= dyn); }
    bool ShouldCollide(ObjectLayer, BroadPhaseLayer) const override { return true; }
    bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override {
        if (a < b) std::swap(a, b);
        if (a == sleeper) return b == mover || b == 0;
        if (a == mover) return b < 16;
        return a >= dyn && b < a - dyn;
    }
};

// Each fixture has one manifold per contacting pair. Compare event kind,
// body IDs and point count per collision step, plus the complete final
// SaveState byte stream (including sorted pair and manifold cache).
struct Contacts : ContactListener {
    void add(const Body &a, const Body &b, const ContactManifold &m, bool persisted) {
        REQUIRE(!persisted || current != traces);
        REQUIRE(m.mRelativeContactPointsOn1.size() == (boxes ? 4u : 1u));
        events[current != traces].append(key(a.GetID(), b.GetID()) | (Key(persisted) << 63));
    }
    void OnContactAdded(const Body &a, const Body &b, const ContactManifold &m, ContactSettings &) override {
        add(a, b, m, false);
    }
    void OnContactPersisted(const Body &a, const Body &b, const ContactManifold &m, ContactSettings &) override {
        add(a, b, m, true);
    }
    void OnContactRemoved(const SubShapeIDPair &p) override {
        removed.append(key(p.GetBody1ID(), p.GetBody2ID()));
    }
    Counts removed;
    bool boxes = false;
    Counts events[2];
};

struct Scene {
    uint groups, pairs;
    bool boxes = false, activation = false, empty = false;
};
struct Trial {
    std::string state;
    std::vector<Key> pairs[2], contacts[2], removed;
    uint queued, cached, error;
    size_t peak;
    void compare(const Trial &other) const {
        REQUIRE(error == 0 && other.error == 0 && state == other.state && removed == other.removed);
        for (int i = 0; i < 2; ++i)
            REQUIRE(pairs[i] == other.pairs[i] && contacts[i] == other.contacts[i]);
    }
};
struct Builder {
    BodyInterface &bodies;
    std::vector<BodyID> ids;
    Ref<SphereShape> ball = new SphereShape(.5f);
    Ref<BoxShape> cube = new BoxShape(Vec3::sReplicate(.5f));
    BodyID put(Shape *shape, RVec3 pos, ObjectLayer layer, bool asleep = false) {
        bool active = layer >= dyn;
        BodyCreationSettings spec(shape, pos, Quat::sIdentity(),
                                  active ? EMotionType::Dynamic : EMotionType::Static, layer);
        auto id = bodies.CreateAndAddBody(spec, active && !asleep ? EActivation::Activate : EActivation::DontActivate);
        REQUIRE(!id.IsInvalid());
        ids.push_back(id);
        return id;
    }
    void cascade(Scene scene) {
        // First batch fills lane zero. The last batch holds one moving sphere
        // which wakes a new neighbour each step. One of the 16 AABB-only
        // pairs for the mover also contacts the second neighbour when woken.
        for (uint i = 0; i < scene.pairs; ++i) put(ball, RVec3(.9, .5, .9), i);
        for (uint i = 0; i < 16; ++i) put(ball, RVec3(100.9, .5, .9), i);
        put(ball, RVec3(98.12, .5, .9), 0);
        put(ball, RVec3(102, .5, .9), 0);
        put(ball, RVec3(0, .5, 0), dyn + scene.pairs);
        for (uint i = 1; i < 16 * (scene.groups - 1); ++i)
            put(ball, RVec3(20, .5, 0), dyn);
        auto id = put(ball, RVec3(100, .5, 0), mover);
        bodies.SetLinearVelocity(id, Vec3(20, 0, 0));
        put(ball, RVec3(99.02, .5, 0), sleeper, true);
        put(ball, RVec3(101.1, .5, 0), sleeper, true);
    }
    std::vector<Key> make(Scene scene) {
        std::vector<Key> expected;
        uint n = 16 * scene.groups;
        uint count = scene.boxes ? scene.pairs - 1 : (scene.pairs + n - 1) / n;
        for (uint i = 0; i < count; ++i) {
            if ((i == 0 && !scene.empty) || scene.boxes) put(cube, RVec3(0, -.5, 0), i);
            else put(ball, RVec3(.9, .5, .9), i); // overlapping AABB, no contact
        }
        for (uint i = 0; i < n; ++i) {
            uint quota = scene.pairs / n + ((i % 16) * scene.groups + i / 16 < scene.pairs % n);
            if (scene.boxes) quota = i == 0 ? 1 : i == 16 ? count : 0;
            auto id = put(scene.boxes ? static_cast<Shape *>(cube) : static_cast<Shape *>(ball),
                          RVec3(0, .49, 0), dyn + quota);
            bodies.SetLinearVelocity(id, Vec3(.1f, -1, 0));
            for (uint j = 0; j < quota; ++j) expected.push_back(key(id, ids[j]));
        }
        std::sort(expected.begin(), expected.end());
        return expected;
    }
};

Trial run(Scene scene, JobSystem &jobs, uint p, uint c, uint q, uint steps, Mode schedule, bool owner = false) {
    width = jobs.GetMaxConcurrency();
    depth = q;
    REQUIRE(q >= 16 * width && q <= maxQ && width <= 8 && (steps == 1 || steps == 2));
    mode = schedule;
    QueueTest::owner = owner;
    auto logs = std::make_unique<Trace[]>(steps);
    traces = logs.get();
    Layers layers;
    Contacts listener;
    listener.boxes = scene.boxes;
    PhysicsSystem world;
    world.Init(2048, 1, p, c, layers, layers, layers);
    auto settings = world.GetPhysicsSettings();
    settings.mMaxInFlightBodyPairs = q;
    settings.mAllowSleeping = false;
    settings.mUseLargeIslandSplitter = true;
    settings.mSpeculativeContactDistance = .015f;
    world.SetPhysicsSettings(settings);
    world.SetContactListener(&listener);
    Builder build{world.GetBodyInterface(), {}};
    std::vector<Key> expected;
    if (scene.activation) build.cascade(scene);
    else expected = build.make(scene);
    world.OptimizeBroadPhase();
    Temp temp;
    Trial trial{};
    trial.error = uint(world.Update(1.f / 60, steps, &temp, &jobs));
    REQUIRE(temp.stack.IsEmpty());
    auto &a = temp.requests;
    REQUIRE(a[0] == 11824 * steps && a[1] == q * 8 && a[2] == 504 * c && a[3] == c * 4);
    trial.peak = temp.peak;
    trial.removed = listener.removed.sorted();
    trial.cached = traces[0].cached;
    trial.queued = traces[0].queued;
    for (uint i = 0; i < steps; ++i) {
        auto &t = traces[i];
        trial.pairs[i] = t.produced.sorted();
        trial.contacts[i] = listener.events[i].sorted();
        REQUIRE(trial.pairs[i] == t.processed.sorted());
        if (!scene.activation) {
            REQUIRE(trial.pairs[i] == expected);
            if (mode == Balanced || scene.groups == 1) {
                uint min_use = std::min(scene.pairs, scene.groups * (q / width));
                REQUIRE(t.queued >= min_use && t.queued <= scene.pairs);
                if (mode == Balanced)
                    for (uint j = 0; j < width; ++j)
                        REQUIRE(t.arrivals[j] == scene.pairs / width + (j < scene.pairs % width));
            }
            if (!trial.error) {
                uint demand = scene.empty ? 0 : scene.boxes ? scene.pairs : 16 * scene.groups;
                REQUIRE(trial.contacts[i].size() == demand && trial.removed.empty());
            }
        }
        if (!trial.error) {
            REQUIRE(t.cached == trial.pairs[i].size() && t.manifolds == trial.contacts[i].size());
        }
    }
    if (!trial.error) {
        StateRecorderImpl archive;
        world.SaveState(archive);
        trial.state = archive.GetData();
        REQUIRE(!trial.state.empty());
    }
    build.bodies.RemoveBodies(build.ids.data(), int(build.ids.size()));
    build.bodies.DestroyBodies(build.ids.data(), int(build.ids.size()));
    return trial;
}
unsigned long long signature(const std::string &state) {
    uint64 h = 14695981039346656037ULL;
    for (uint8 b : state) h = (h ^ b) * 1099511628211ULL;
    return h;
}

void exercise(uint w, JobSystem &serial) {
    JobSystemThreadPool jobs(cMaxPhysicsJobs, cMaxPhysicsBarriers, w - 1);
    for (bool hot : {true, false}) {
        Scene scene{hot ? 1u : w, maxPairs};
        Trial ref = run(scene, serial, 8192, 1024, maxQ, 2, Natural);
        for (uint q : {128, 512, 1024, 4096, 16384}) {
            auto forced = run(scene, jobs, 8192, 1024, q, 2, hot ? Natural : Balanced);
            ref.compare(forced);
            ref.compare(run(scene, jobs, 8192, 1024, q, 2, Natural));
            ref.compare(run(scene, jobs, 8192, 1024, q, 2, hot ? Natural : Balanced, true));
            std::printf("stress %u %s %u %u %u %zu %zu %016llx\n", w, hot ? "hot" : "even", q,
                        forced.queued, maxPairs - forced.queued, forced.contacts[0].size(), forced.peak,
                        signature(forced.state));
        }
    }
    for (uint c : {128, 512, 1024}) {
        Scene small{w, c};
        uint steps = c == 512 ? 2 : 1;
        auto ref = run(small, serial, c, c, maxQ, steps, Natural);
        // At width 8, a 128 x 204 B shared store cannot give each job
        // even one independent block. Owner-only exposes the shortfall
        // deterministically, where unconstrained stealing can hide it.
        auto t = run(small, jobs, c, c, c, steps, Balanced, true);
#ifndef M7_SEPARATE_STORES
        if (w == 8 && c == 128) {
            REQUIRE(ref.error == 0 && t.error != 0);
            REQUIRE(t.contacts[0].size() < c && t.cached <= c);
            std::printf("fragmented %u %u %zu %u %u\n", w, c, t.contacts[0].size(), t.cached, t.error);
            continue;
        }
#endif
        ref.compare(t);
        ref.compare(run(small, jobs, c, c, c, steps, Balanced));
        std::printf("profile %u %u %u %zu %zu %016llx\n", w, c, steps, t.contacts[0].size(),
                    t.peak, signature(t.state));
    }
    // A single real batch of 16 movers each admits 64 AABB-only pairs.
    // Repeat the collision step with its previous cache still available.
    Scene miss{1, 1024, false, false, true};
    auto baseline = run(miss, serial, 1024, 1024, maxQ, 2, Natural);
    auto production = run(miss, jobs, 1024, 1024, 1024, 2, Natural);
    baseline.compare(production);
    REQUIRE(production.cached == 1024 && production.queued >= 1024 / w && production.queued <= 1024);
    std::printf("miss %u %u %u %u %016llx\n", w, production.queued, 1024 - production.queued,
                production.cached, signature(production.state));

    auto fail = run({w, 8192}, jobs, 1024, 1024, 1024, 1, Balanced);
    REQUIRE((fail.error & 2) && fail.cached < 8192);
    std::printf("overflow %u 8192 1024 BodyPairCacheFull\n", w);
    if (w == 3 || w == 8) {
        Scene cascade{w, 1024 / w, false, true};
        auto ref = run(cascade, serial, 1024, 1024, maxQ, 2, Natural);
        auto t = run(cascade, jobs, 1024, 1024, 1024, 2, Handoff);
        ref.compare(t);
        // Pin the lifetimes from the builder. The second sleeper touches
        // both the mover and layer zero at x = 100.9.
        uint i = cascade.pairs + 18 + 16 * (w - 1);
        auto pair = [](uint a, uint b) { return key(BodyID(a, 1), BodyID(b, 1)); };
        std::vector<Key> first = {pair(i, i + 1)};
        std::vector<Key> second = {pair(cascade.pairs, i + 2), pair(i, i + 2)};
        REQUIRE(t.contacts[0] == first && t.contacts[1] == second && t.removed == first);
        std::printf("handoff %u %zu %zu %zu %016llx\n", w, t.pairs[0].size(), t.pairs[1].size(),
                    t.peak, signature(t.state));
    }
}
void fragment(JobSystem &serial) {
    JobSystemThreadPool jobs(cMaxPhysicsJobs, cMaxPhysicsBarriers, 1);
    for (uint c : {128, 512, 1024}) {
        // 40-byte pairs require 8-byte alignment after 164-byte manifolds.
        // The final record does not need the four bytes of trailing padding.
#ifdef M7_SEPARATE_STORES
        // M=C here. Retain 128/512/1024 as independent P and C limits.
        Scene boxes{2, c, true};
        auto ref = run(boxes, serial, c, c, maxQ, 1, Natural);
        auto t = run(boxes, jobs, c, c, c, 1, Fragment, true);
        ref.compare(t);
        REQUIRE(t.cached == c && t.contacts[0].size() == c);
        std::printf("isolated %u %zu %u %u\n", c, t.contacts[0].size(), t.cached, t.error);
#else
        auto limit = [](uint bytes) { return (bytes + 4) / 208; };
        uint full = limit(204 * c);
        uint split = 1 + limit(204 * c - 4096);
        for (uint n : {split, split + 1, full, full + 1}) {
            Scene boxes{2, n, true};
            auto ref = run(boxes, serial, c, c, maxQ, 1, Natural);
            REQUIRE(ref.contacts[0].size() == std::min(n, full));
            REQUIRE((ref.error == 0) == (n <= full));
            if (n > split + 1) {
                std::printf("contiguous %u %u %zu %u\n", c, n, ref.contacts[0].size(), ref.error);
                continue;
            }
            auto t = run(boxes, jobs, c, c, c, 1, Fragment, true);
            if (n == split) ref.compare(t);
            else REQUIRE(t.error == 1 && t.contacts[0].size() == split && t.cached == n);
            std::printf("split %u %u %zu %zu %u %u\n", c, n, ref.contacts[0].size(),
                        t.contacts[0].size(), t.cached, t.error);
        }
#endif
    }
}
}

int main() {
    std::setvbuf(stdout, nullptr, _IONBF, 0);
    REQUIRE(VerifyJoltVersionID());
    RegisterDefaultAllocator();
    Factory::sInstance = new Factory;
    RegisterTypes();
    {
        JobSystemSingleThreaded serial(cMaxPhysicsJobs);
        for (uint w : {1, 2, 3, 4, 8}) exercise(w, serial);
        fragment(serial);
    }
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
}
