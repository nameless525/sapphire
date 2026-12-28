// Offline test only. Compile this translation unit with Clang -fno-access-control.
#include <Jolt/Jolt.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/PhysicsUpdateContext.h>
#include <Jolt/Physics/StateRecorderImpl.h>
#include <Jolt/RegisterTypes.h>
#include <algorithm>
#include <array>
#include <cstdio>
#include <cstdlib>
#include <thread>
#include <vector>

using namespace JPH;
using Manager = ContactConstraintManager;
using Cache = Manager::ManifoldCache;
using Slots = Cache::PackedSlots;
constexpr uint32 writers = PhysicsUpdateContext::cMaxConcurrency;
constexpr uint32 maxM = UINT32_MAX / 164 - writers;
static_assert(writers == 32 && maxM == 26188792 && sizeof(Slots) == 16);
static_assert(sizeof(Cache) == 96 && sizeof(Manager) == 288 && sizeof(PhysicsSystem) == 1296);
static_assert(M7_EXTRA_POINTS == 6);
#define CHECK(c) do { if (!(c)) { std::fprintf(stderr, "bounds.cpp:%d: %s\n", __LINE__, #c); std::exit(1); } } while (0)

// Every worker starts together. With two four-point slots the next
// reservation must fail without publishing an offset, despite races.
static void race(uint32 rounds, bool overflow=false) {
    Slots slots;
    slots.mRecords = writers * rounds;
    slots.mExtras = overflow ? 6 : slots.mRecords / 2 * 3;
    std::array<std::vector<std::pair<uint32, uint32>>, writers> results;
    std::array<std::thread, writers> threads;
    std::atomic<uint32> ready{0};
    for (uint32 i=0; i<writers; ++i) {
        threads[i] = std::thread([&, i] {
            ++ready;
            while (ready != writers) std::this_thread::yield();
            for (uint32 j=0; j<rounds; ++j) {
                uint32 offset = UINT32_MAX, size = overflow ? 164 : 80 + 28 * ((j + i) % 4);
                if (!slots.Allocate(size, 4, offset)) {
                    CHECK(overflow && offset == UINT32_MAX);
                    continue;
                }
                results[i].emplace_back(offset, size);
            }
        });
    }
    std::vector<std::pair<uint32, uint32>> records;
    for (uint32 i=0; i<writers; ++i) {
        threads[i].join();
        records.insert(records.end(), results[i].begin(), results[i].end());
    }
    uint32 end = 0;
    std::sort(records.begin(), records.end());
    for (auto [offset, size] : records) {
        CHECK(offset == end);
        end += size;
    }
    if (overflow) {
        CHECK(records.size() == 2 && end == 328);
        // CAS-based Allocate must NEVER overshoot or poison mUsed > mExtras.
        CHECK(slots.mUsed.load() == (uint64(2) << 32) + 6);
        return;
    }
    CHECK(end == slots.mRecords * 80 + slots.mExtras * 28);
    CHECK(slots.mUsed == (uint64(slots.mRecords) << 32) + slots.mExtras);
    CHECK(!slots.Allocate(80, 4, end));
}

// A cache error is sticky. Do not serialize or publish the failed generation.
static void refusal() {
    PhysicsSettings settings;
    Manager manager(settings);
    manager.Init(4, 5);
    auto &cache = manager.mCache[0];
    auto context = cache.GetContactAllocator();
    for (int i=0; i<3; ++i) {
        SubShapeIDPair key{BodyID(i, 1), {}, BodyID(i+10, 1), {}};
        auto *entry = cache.Create(context, key, key.GetHash(), 4);
        CHECK(bool(entry) == (i < 2));
        if (!entry) CHECK(!cache.Find(key, key.GetHash()));
    }
    CHECK(uint(context.mErrors) == 1 && context.mNumManifolds == 2);
}

static void quotas() {
    Slots slots;
    slots.mRecords = 3;
    slots.mExtras = 3;
    uint32 offset = UINT32_MAX;
    for (uint32 bad : {0, 79, 81, 165}) CHECK(!slots.Allocate(bad, 4, offset));
    CHECK(!slots.Allocate(80, 8, offset));
    CHECK(slots.Allocate(164, 4, offset) && offset == 0);
    CHECK(!slots.Allocate(108, 4, offset));
    CHECK(slots.Allocate(80, 4, offset) && offset == 164);
    CHECK(slots.Allocate(80, 4, offset) && offset == 244);
    CHECK(!slots.Allocate(80, 4, offset));
    slots.mUsed = 0;
    for (int i=0; i<3; ++i) CHECK(slots.Allocate(80, 4, offset));
    CHECK(!slots.Allocate(80, 4, offset)); // 84 B left, but no fourth record
    slots.mRecords = maxM;
    slots.mExtras = 3 * maxM;
    slots.mUsed = (uint64(maxM - 1) << 32) + 3 * (maxM - 1);
    CHECK(slots.Allocate(164, 4, offset) && offset == (maxM - 1) * 164);
    CHECK(!slots.Allocate(164, 4, offset));
}

// The final CCD key is the fifth manifold. Observe the pinned Jolt
// manager's cache rotation on failure only in a disposable destination.
static void failed_last_part(StateRecorderImpl &before) {
    PhysicsSettings settings;
    Manager staging(settings);
    staging.Init(4, 4);
    CHECK(staging.mCacheWriteIdx == 0);
    auto &old = staging.mCache[1];
    auto context = old.GetContactAllocator();
    SubShapeIDPair key{BodyID(50, 1), {}, BodyID(51, 1), {}};
    auto *record = old.Create(context, key, key.GetHash(), 0);
    CHECK(record && old.mPacked.mUsed != 0);
    record->GetValue().mFlags |= uint16(Manager::CachedManifold::EFlags::CCDContact);
    before.Rewind();
    CHECK(before.IsLastPart() && !staging.RestoreState(before, nullptr));
    CHECK(staging.mCacheWriteIdx == 1 && old.mPacked.mUsed == 0);
    CHECK(staging.mCache[0].mPacked.mUsed == (uint64(4) << 32) + 6);
}

// Fill four pairs and five manifolds. One CCD key needs no pair.
void roundtrip() {
    PhysicsSettings settings;
    Manager manager(settings);
    manager.Init(4, 5);
    auto &source = manager.mCache[0];
    auto &destination = manager.mCache[1];
    for (int cycle = 0; cycle < 2; ++cycle) {
        auto context = source.GetContactAllocator();
        CHECK(source.mManifoldAllocator.mObjectStoreSizeBytes == 568);
        for (int i = 0; i <= 4; ++i) {
            BodyPair pair(BodyID(i, 1), BodyID(i + 10, 1));
            SubShapeIDPair key{pair.mBodyA, {}, pair.mBodyB, {}};
            auto found = source.FindOrCreate(context, key, key.GetHash(), i);
            CHECK(found.first && found.second && source.FromHandle(source.ToHandle(found.first)) == found.first);
            auto duplicate = source.FindOrCreate(context, key, key.GetHash(), i);
            CHECK(duplicate.first == found.first && !duplicate.second);
            auto &value = found.first->GetValue();
            if (!i) {
                value.mFlags |= uint16(Manager::CachedManifold::EFlags::CCDContact);
                continue;
            }
            auto *b = source.Create(context, pair, pair.GetHash());
            CHECK(b);
            auto &data = b->GetValue();
            data.mDeltaPosition = {0, 0, 0};
            data.mDeltaRotation = {0, 0, 0};
            data.mFirstCachedManifold = source.ToHandle(found.first);
            value.mNextWithSameBodyPair = UINT32_MAX;
            value.mContactNormal = {0, 1, 0};
            value.mFrictionLambda.SetZero();
            value.mAngularFrictionLambda = 0;
            for (int j = 0; j < i; ++j) {
                value.mContactPoints[j].mPosition1 = {1, 0, 0};
                value.mContactPoints[j].mPosition2 = {0, 0, 1};
                value.mContactPoints[j].mNonPenetrationLambda = float(i + j);
            }
        }
        CHECK(context.mNumBodyPairs == 4 && context.mNumManifolds == 5 && !uint(context.mErrors));
        BodyPair extra(BodyID(20, 1), BodyID(21, 1));
        SubShapeIDPair key{extra.mBodyA, {}, extra.mBodyB, {}};
        StateRecorderImpl before, after;
        source.SaveState(before, nullptr);
        failed_last_part(before);
        before.Rewind();
        CHECK(destination.RestoreState(source, before, nullptr));
        destination.SaveState(after, nullptr);
        CHECK(!before.IsFailed() && before.GetDataSize() == 616 && before.GetData() == after.GetData());
        CHECK(!source.Create(context, extra, extra.GetHash()) && uint(context.mErrors) == 2);
        CHECK(!source.Create(context, key, key.GetHash(), 0) && uint(context.mErrors) == 3);
        source.Clear();
        destination.Clear();
    }
}

// Positive idle time retires old contacts. A zero delta does not.
static void turnover() {
    struct Filter : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
        uint GetNumBroadPhaseLayers() const override { return 1; }
        BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer) const override { return BroadPhaseLayer(0); }
        bool ShouldCollide(ObjectLayer, BroadPhaseLayer) const override { return true; }
        bool ShouldCollide(ObjectLayer, ObjectLayer) const override { return true; }
    } filter;
    struct Removals : ContactListener {
        unsigned count = 0;
        void OnContactRemoved(const SubShapeIDPair &) override { ++count; }
    } listener;
    JobSystemSingleThreaded jobs(cMaxPhysicsJobs);
    TempAllocatorImpl temp(2 * 1024 * 1024);
    PhysicsSystem world;
    world.Init(16, 1, 16, 16, filter, filter, filter);
    world.SetContactListener(&listener);
    auto &bodies = world.GetBodyInterface();
    Ref<SphereShape> ball = new SphereShape(.5f);
    BodyCreationSettings a(ball, RVec3::sZero(), Quat::sIdentity(), EMotionType::Static, 0);
    BodyCreationSettings b(ball, RVec3(0, .99, 0), Quat::sIdentity(), EMotionType::Dynamic, 0);
    BodyID ids[] = {bodies.CreateAndAddBody(a, EActivation::DontActivate),
                    bodies.CreateAndAddBody(b, EActivation::Activate)};
    CHECK(!ids[0].IsInvalid() && !ids[1].IsInvalid());
    constexpr float dt = 1.f / 60;
    auto update = [&](float delta, bool retained) {
        CHECK(world.Update(delta, 1, &temp, &jobs) == EPhysicsUpdateError::None && temp.IsEmpty());
        CHECK(world.WereBodiesInContact(ids[0], ids[1]) == retained);
        CHECK(listener.count == unsigned(!retained));
    };
    update(dt, true);
    bodies.DeactivateBody(ids[1]);
    CHECK(world.GetNumActiveBodies(EBodyType::RigidBody) == 0);
    update(0, true);
    update(0, true);
    update(dt, false);
    update(dt, false);
    bodies.RemoveBodies(ids, 2);
    bodies.DestroyBodies(ids, 2);
}

// Regression test for B-02: mixed 4-point overflow race must NEVER poison
// mUsed > mExtras and starve subsequent 1-point (extra=0) contacts.
static void mixed_overflow_no_poison() {
    Slots slots;
    slots.mRecords = 512;
    slots.mExtras = 512;
    slots.mUsed.store((uint64(170) << 32) | 508u, std::memory_order_relaxed);
    std::array<std::thread, writers> threads;
    std::atomic<uint32> ready{0}, ok4{0};
    for (uint32 i = 0; i < writers; ++i) {
        threads[i] = std::thread([&] {
            ++ready;
            while (ready != writers) std::this_thread::yield();
            uint32 offset = UINT32_MAX;
            if (slots.Allocate(164, 4, offset)) ++ok4;
            else CHECK(offset == UINT32_MAX);
        });
    }
    for (auto &t : threads) t.join();
    CHECK(ok4.load() == 1);
    const uint64 after = slots.mUsed.load();
    CHECK((after >> 32) == 171 && uint32(after) == 511 && uint32(after) <= slots.mExtras);
    // All remaining 341 1-point (extra=0) records MUST still succeed!
    for (uint32 k = 0; k < 512 - 171; ++k) {
        uint32 offset = UINT32_MAX;
        CHECK(slots.Allocate(80, 4, offset));
    }
    uint32 extra_off = UINT32_MAX;
    CHECK(!slots.Allocate(80, 4, extra_off));
}

int main() {
    RegisterDefaultAllocator();
    Factory::sInstance = new Factory;
    RegisterTypes();
    quotas();
    for (uint32 n : {1, 4, 33, 256}) race(n);
    race(128, true);
    mixed_overflow_no_poison();
    refusal();
    roundtrip();
    turnover();
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
    std::puts("Packed quotas, 32 writers, mixed overflow, CCD restore, failed restore and idle turnover passed.");
}
