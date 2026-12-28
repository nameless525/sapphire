// D7 warm contact store comparison. Keep callbacks, probes and serialization out of Update.
#include <Jolt/Jolt.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/JobSystemThreadPool.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/StateRecorderImpl.h>
#include <Jolt/RegisterTypes.h>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

using namespace JPH;
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr, "bench.cpp:%d: %s\n", __LINE__, #x); std::exit(1); } } while (0)

namespace {
struct Layers : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
    uint GetNumBroadPhaseLayers() const override { return 2; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer layer) const override { return BroadPhaseLayer(uint8(layer)); }
    bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return a != b.GetValue(); }
    bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return a != b; }
};

// Inspect the pinned Jolt 5.7.0 Contacts stream. One floor key and one
// one-point manifold per sphere. No other pairs or CCD manifolds.
void checkContacts(const PhysicsSystem &world, const std::vector<BodyID> &ids) {
    StateRecorderImpl stream;
    world.SaveState(stream, EStateRecorderState::Contacts);
    CHECK(!stream.IsFailed() && stream.GetDataSize() == 9 + 106 * (ids.size() - 1));
    stream.Rewind();
    EStateRecorderState mask;
    uint32 n;
    stream.Read(mask);
    stream.Read(n);
    CHECK(mask == EStateRecorderState::Contacts && n + 1 == ids.size());
    for (uint i = 1; i <= n; ++i) {
        BodyPair pair;
        SubShapeIDPair key;
        uint32 manifolds;
        uint16 points;
        char skip[52];
        stream.Read(pair);
        stream.ReadBytes(skip, 24); // relative position and rotation
        stream.Read(manifolds);
        stream.Read(key);
        stream.Read(points);
        stream.ReadBytes(skip, 52); // manifold and one point
        CHECK(!stream.IsFailed() && pair.mBodyA == ids[0] && pair.mBodyB == ids[i]);
        CHECK(manifolds == 1 && key.GetBody1ID() == ids[0] && key.GetBody2ID() == ids[i] && points == 1);
    }
    uint32 ccd;
    stream.Read(ccd);
    CHECK(!stream.IsFailed() && ccd == 0);
}

void run(JobSystem &jobs, uint n, int warm, int ticks, bool timed, std::FILE *file) {
    Layers layers;
    PhysicsSystem world;
    world.Init(2048, 1, 1024, 1024, layers, layers, layers);
    auto settings = world.GetPhysicsSettings();
    settings.mMaxInFlightBodyPairs = 1024;
    settings.mAllowSleeping = false;
    settings.mSpeculativeContactDistance = .015f;
    world.SetPhysicsSettings(settings);
    auto &bodies = world.GetBodyInterface();
    std::vector<BodyID> ids;
    Ref<BoxShape> floor = new BoxShape(Vec3(40, .5f, 40));
    Ref<SphereShape> ball = new SphereShape(.5f);
    BodyCreationSettings ground(floor, RVec3(0, -.5, 0), Quat::sIdentity(), EMotionType::Static, 0);
    ids.push_back(bodies.CreateAndAddBody(ground, EActivation::DontActivate));
    CHECK(!ids.back().IsInvalid());
    for (uint i = 0; i < n; ++i) {
        RVec3 pos(2.0 * (i % 32) - 31, .49, 2.0 * (i / 32) - 31);
        BodyCreationSettings body(ball, pos, Quat::sIdentity(), EMotionType::Dynamic, 1);
        body.mLinearVelocity = Vec3(.08f, -1, 0);
        ids.push_back(bodies.CreateAndAddBody(body, EActivation::Activate));
        CHECK(!ids.back().IsInvalid());
    }
    world.OptimizeBroadPhase();
    TempAllocatorImpl temp(4 * 1024 * 1024);
    std::vector<long long> times(ticks);
    using Clock = std::chrono::steady_clock;
    for (int i = -warm; i < ticks; ++i) {
        auto start = Clock::now();
        auto error = world.Update(1.f / 60, 1, &temp, &jobs);
        auto end = Clock::now();
        CHECK(error == EPhysicsUpdateError::None && temp.IsEmpty());
        CHECK(world.GetNumActiveBodies(EBodyType::RigidBody) == n);
        if (i >= 0) times[i] = std::chrono::duration_cast<std::chrono::nanoseconds>(end - start).count();
        if (!timed || i == ticks - 1) {
            checkContacts(world, ids);
            StateRecorderImpl state;
            world.SaveState(state);
            auto data = state.GetData();
            CHECK(!state.IsFailed() && !data.empty() && data.size() < UINT32_MAX);
            uint32 len = uint32(data.size());
            CHECK(std::fwrite(&len, sizeof(len), 1, file) == 1);
            CHECK(std::fwrite(data.data(), 1, len, file) == len);
        }
    }
    if (timed) for (auto time : times) std::printf("%lld\n", time);
    bodies.RemoveBodies(ids.data(), int(ids.size()));
    bodies.DestroyBodies(ids.data(), int(ids.size()));
}
}

int main(int argc, char **argv) {
    CHECK(argc == 7 && VerifyJoltVersionID());
    int width = std::atoi(argv[1]), count = std::atoi(argv[2]);
    int warm = std::atoi(argv[3]), ticks = std::atoi(argv[4]);
    bool timed = std::string(argv[5]) == "time";
    CHECK(timed || std::string(argv[5]) == "check");
    CHECK(width >= 0 && width <= 8 && count > 0 && count <= 1024);
    CHECK(warm >= 0 && warm <= 128 && ticks > 0 && ticks <= 256);
    auto *file = std::fopen(argv[6], "wb");
    CHECK(file);
    RegisterDefaultAllocator();
    Factory::sInstance = new Factory;
    RegisterTypes();
    if (width == 0) {
        JobSystemSingleThreaded jobs(cMaxPhysicsJobs);
        run(jobs, count, warm, ticks, timed, file);
    } else {
        JobSystemThreadPool jobs(cMaxPhysicsJobs, cMaxPhysicsBarriers, width - 1);
        CHECK(jobs.GetMaxConcurrency() == width);
        run(jobs, count, warm, ticks, timed, file);
    }
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
    CHECK(std::fclose(file) == 0);
}
