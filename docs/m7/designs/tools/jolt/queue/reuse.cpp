// Slot reuse without any hook. Every producer has far more pairs than its queue has slots, so it writes
// a slot again while a slower reader can still copy it. ThreadSanitizer must report plain.patch here, and
// without it relaxed.patch must give some runs another state than one thread.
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
#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

using namespace JPH;
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr, "reuse.cpp:%d: %s\n", __LINE__, #x); std::exit(1); } } while (0)

namespace {
constexpr uint movers = 256, statics = 32, slots = 4;
struct Layers : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
    uint GetNumBroadPhaseLayers() const override { return 2; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer layer) const override { return BroadPhaseLayer(uint8(layer)); }
    bool ShouldCollide(ObjectLayer a, BroadPhaseLayer b) const override { return a != b.GetValue(); }
    bool ShouldCollide(ObjectLayer a, ObjectLayer b) const override { return a != b; }
};

// 16 batches of 16 movers. Each mover touches the floor and overlaps 31 more boxes without a contact.
// 8,192 pairs a step pass through queues of 4 slots.
std::string run(JobSystem &jobs, int steps) {
    Layers layers;
    PhysicsSystem world;
    world.Init(1024, 1, movers * statics, 1024, layers, layers, layers);
    auto settings = world.GetPhysicsSettings();
    settings.mMaxInFlightBodyPairs = slots * jobs.GetMaxConcurrency();
    settings.mAllowSleeping = false;
    settings.mSpeculativeContactDistance = .015f;
    world.SetPhysicsSettings(settings);
    auto &bodies = world.GetBodyInterface();
    std::vector<BodyID> ids;
    Ref<Shape> cube = new BoxShape(Vec3::sReplicate(.5f)), ball = new SphereShape(.5f);
    auto put = [&](const Shape *shape, RVec3 pos, bool moves) {
        BodyCreationSettings spec(shape, pos, Quat::sIdentity(), moves ? EMotionType::Dynamic : EMotionType::Static, moves);
        spec.mLinearVelocity = moves ? Vec3(.1f, -1, 0) : Vec3::sZero();
        ids.push_back(bodies.CreateAndAddBody(spec, moves ? EActivation::Activate : EActivation::DontActivate));
        CHECK(!ids.back().IsInvalid());
    };
    put(cube, RVec3(0, -.5, 0), false);
    for (uint i = 1; i < statics; ++i) put(ball, RVec3(.9, .5, .9), false);
    for (uint i = 0; i < movers; ++i) put(ball, RVec3(0, .49, 0), true);
    world.OptimizeBroadPhase();
    TempAllocatorImpl temp(8 * 1024 * 1024);
    std::string states;
    for (int i = 0; i < steps; ++i) {
        CHECK(world.Update(1.f / 60, 1, &temp, &jobs) == EPhysicsUpdateError::None && temp.IsEmpty());
        StateRecorderImpl state;
        world.SaveState(state);
        CHECK(!state.IsFailed() && state.GetDataSize() > movers * statics * sizeof(BodyPair)); // all pairs are cached
        states += state.GetData();
    }
    bodies.RemoveBodies(ids.data(), int(ids.size()));
    bodies.DestroyBodies(ids.data(), int(ids.size()));
    return states;
}
}

int main(int argc, char **argv) {
    CHECK(argc == 3 && VerifyJoltVersionID());
    int width = std::atoi(argv[1]), steps = std::atoi(argv[2]);
    CHECK(width >= 1 && width <= 8 && steps > 0 && steps <= 16);
    RegisterDefaultAllocator();
    Factory::sInstance = new Factory;
    RegisterTypes();
    {
        JobSystemSingleThreaded one(cMaxPhysicsJobs);
        JobSystemThreadPool pool(cMaxPhysicsJobs, cMaxPhysicsBarriers, width - 1);
        CHECK(pool.GetMaxConcurrency() == width);
        CHECK(run(one, steps) == run(pool, steps));
    }
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
}
