// Offline test only. Compile this translation unit with Clang -fno-access-control.
#include <Jolt/Jolt.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/PhysicsUpdateContext.h>
#include <Jolt/Physics/StateRecorderImpl.h>
#include <algorithm>
#include <array>
#include <cstdio>
#include <cstdlib>
#include <thread>
#include <vector>

using namespace JPH;
using Manager = ContactConstraintManager;
using Cache = Manager::ManifoldCache;
using Stripe = Cache::Stripe;
constexpr uint32 writers = PhysicsUpdateContext::cMaxConcurrency;
constexpr uint32 maxP = UINT32_MAX / 40 - writers;
constexpr uint32 maxM = UINT32_MAX / 164 - writers;

static_assert(writers == 32 && maxP == 107374150 && maxM == 26188792);
static_assert(Manager::cNumStripes == 8 && sizeof(Stripe) == 128 && alignof(Stripe) == 8);
static_assert(offsetof(Stripe, mPairs) == 0 && offsetof(Stripe, mManifolds) == 4);
static_assert(Cache::Boundary(8, maxP) == maxP && Cache::Boundary(8, maxM) == maxM);
static_assert(Cache::Boundary(7, 1) == 0 && Cache::Boundary(8, 1) == 1);
static_assert(sizeof(Cache) == 1232 && sizeof(Manager) == 2560 && sizeof(Manager::ContactAllocator) == 20);
static_assert(sizeof(PhysicsSystem) == 3568 && alignof(PhysicsSystem) == 16);
static_assert(2 * (40 + 164 + 4 + 4) * 1024 + sizeof(PhysicsSystem) - 1232 + 8 * 16 <= 27 * 16384);

#define CHECK(c) do { if (!(c)) { std::fprintf(stderr, "bounds.cpp:%d: %s\n", __LINE__, #c); std::exit(1); } } while (0)

// A suspended reservation holds one slot. All other slots remain reachable, even by a restarted job.
void suspended(uint32 count, uint32 job) {
    Stripe stripes[8];
    for (uint32 i = 0; i < 8; ++i)
        stripes[i].mPairs = Cache::Boundary(i, count);
    using Slot = Cache::Slot<&Stripe::mPairs, 40>;
    std::vector<bool> seen(count);
    for (uint32 n = 0; n <= count; ++n) {
        auto context = Manager::ContactAllocator(job);
        Slot slot{stripes, count, context.mPairStripe};
        uint32 offset = UINT32_MAX;
        CHECK(slot.Allocate(40, 8, offset) == (n < count));
        if (n == count) break;
        uint32 start = (job % 8) * count / 8;
        CHECK(offset == 40 * ((start + n) % count));
        CHECK(!seen[offset / 40]);
        seen[offset / 40] = true;
    }
}

// All contexts prefer the same stripe. Every successful offset must appear once.
void race(uint32 count) {
    Stripe stripes[8];
    for (uint32 i = 0; i < 8; ++i)
        stripes[i].mManifolds = Cache::Boundary(i, count);
    std::array<std::vector<uint32>, writers> results;
    std::array<std::thread, writers> workers;
    std::atomic<uint32> ready{0};
    for (uint32 i = 0; i < writers; ++i) {
        workers[i] = std::thread([&, i] {
            uint32 index = 5;
            Cache::Slot<&Stripe::mManifolds, 164> slot{stripes, count, index};
            uint32 offset;
            ++ready;
            while (ready != writers) std::this_thread::yield();
            while (slot.Allocate(80, 4, offset)) results[i].push_back(offset);
            for (int r = 0; r < 1000; ++r) CHECK(!slot.Allocate(164, 4, offset));
        });
    }
    std::vector<uint32> offsets;
    for (uint32 i = 0; i < writers; ++i) {
        workers[i].join();
        offsets.insert(offsets.end(), results[i].begin(), results[i].end());
    }
    std::sort(offsets.begin(), offsets.end());
    CHECK(offsets.size() == count);
    for (uint32 i = 0; i < count; ++i) CHECK(offsets[i] == 164 * i);
    for (uint32 i = 0; i < 8; ++i) {
        auto end = Cache::Boundary(i + 1, count);
        CHECK(stripes[i].mManifolds >= end && stripes[i].mManifolds <= end + writers);
        CHECK(stripes[i].mPairs == 0);
    }
}

// Fill four pairs and five manifolds. One CCD key needs no pair.
void roundtrip() {
    PhysicsSettings settings;
    Manager manager(settings);
    manager.Init(4, 5);
    auto &source = manager.mCache[0];
    auto &destination = manager.mCache[1];
    for (int cycle = 0; cycle < 2; ++cycle) {
        auto context = source.GetContactAllocator(31);
        CHECK(context.mPairStripe == 7 && context.mManifoldStripe == 7);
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
        CHECK(!source.Create(context, extra, extra.GetHash()) && uint(context.mErrors) == 2);
        CHECK(!source.Create(context, key, key.GetHash(), 0) && uint(context.mErrors) == 3);
        StateRecorderImpl before, after;
        source.SaveState(before, nullptr);
        before.Rewind();
        CHECK(destination.RestoreState(source, before, nullptr));
        source.Clear();
        destination.SaveState(after, nullptr);
        CHECK(!before.IsFailed() && before.GetDataSize() == 616 && before.GetData() == after.GetData());
        destination.Clear();
    }
}

int main() {
    RegisterDefaultAllocator();
    for (uint32 count = 1; count <= 33; ++count)
        for (uint32 job = 0; job < writers; ++job)
            suspended(count, job);
    for (uint32 count : {1, 4, 7, 8, 13, 128, 513, 1024, 8192}) race(count);
    roundtrip();
    std::puts("Stripe bounds, 1056 restarted cases, 9 concurrent sweeps and two 616-byte restores passed.");
}
