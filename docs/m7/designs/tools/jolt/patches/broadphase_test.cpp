// Tests of broadphase-reserve.patch: no allocation by the maintenance of the tree. Without JPH_BROADPHASE_RESERVE it must allocate (negative control).
#include "common.h"
#include <sys/wait.h>
#include <unistd.h>

static void NoTrace(const char *, ...) { }

// Runs in a child process, returns true when it did not abort
template <class F> static bool Survives(const F &inFunction)
{
	fflush(stdout);
	pid_t child = fork();
	if (child == 0)
	{
		Trace = NoTrace;
		inFunction();
		_Exit(0);
	}
	int status = 0;
	waitpid(child, &status, 0);
	return WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

int main()
{
	InitJolt();
	RefConst<Shape> ball = new SphereShape(0.2f);
	uint64 reference = 0;
	for (int workers : { 1, 2, 3, 4, 8 })
	{
		const uint max_bodies = 1024;
		World world(workers, max_bodies);
		std::vector<BodyID> ids;
		for (uint i = 0; i < max_bodies; ++i)
			ids.push_back(world.Add(ball, RVec3(1.0f * (i % 32), 1.0f * (i / 32), 0), i % 2? EMotionType::Dynamic : EMotionType::Static));
		world.mSystem.SetGravity(Vec3::sZero());
		for (int i = 0; i < 4; ++i) world.Step();
		uint64 allocations = 0;
		Digest digest;
		for (int tick = 0; tick < 200; ++tick)
		{
			uint64 before = gAllocations;

			// Remove and add, one body at a time, so that both layers stay dirty. Every fourth tick all bodies get the same place.
			for (int i = 0; i < 64; ++i)
			{
				BodyID id = ids[(tick * 37 + i * 5) % max_bodies];
				world.Bodies().RemoveBody(id);
				if (tick % 4 == 0) world.Bodies().SetPosition(id, i % 7? RVec3(100, 100, 100) : RVec3(1.0e6f, 0, 0), EActivation::DontActivate);
				world.Bodies().AddBody(id, EActivation::DontActivate);
			}
			world.Step();
			allocations += gAllocations - before;
			uint64 state = StateDigest(world.mSystem);
			digest.Add(&state, 8);
		}
		if (workers == 1) reference = digest.mValue;
		CHECK(digest.mValue == reference);
		printf("W=%d: %" PRIu64 " allocations in 200 updates of a full world, digest %016" PRIx64 "\n", workers, allocations, digest.mValue);
#ifdef JPH_BROADPHASE_RESERVE
		CHECK(allocations == 0);
#else
		CHECK(allocations > 0);
#endif
	}

	// A batch still builds its own subtree with memory from the heap
	{
		World world(1, 1024);
		std::vector<BodyID> ids;
		for (int i = 0; i < 100; ++i)
			ids.push_back(world.Bodies().CreateBody(BodyCreationSettings(ball, RVec3(i, 0, 0), Quat::sIdentity(), EMotionType::Static, Layers::STATIC))->GetID());
		for (int run = 0; run < 2; ++run)
		{
			uint64 before = gAllocations;
			BodyInterface::AddState state = world.Bodies().AddBodiesPrepare(ids.data(), 100);
			if (run == 0) world.Bodies().AddBodiesAbort(ids.data(), 100, state); else world.Bodies().AddBodiesFinalize(ids.data(), 100, state, EActivation::DontActivate);
			printf("batch of 100 bodies, %s: %" PRIu64 " allocations\n", run == 0? "abort" : "finalize", uint64(gAllocations - before));
		}

		// More open batches than prepared states
		std::vector<BodyID> more;
		std::vector<BodyInterface::AddState> states;
		for (int i = 0; i < 40; ++i) more.push_back(world.Bodies().CreateBody(BodyCreationSettings(ball, RVec3(i, 5, 0), Quat::sIdentity(), EMotionType::Static, Layers::STATIC))->GetID());
		for (BodyID &id : more) states.push_back(world.Bodies().AddBodiesPrepare(&id, 1));
		CHECK(std::set<void *>(states.begin(), states.end()).size() == 40);
		for (size_t i = 0; i < more.size(); ++i) if (i % 2) world.Bodies().AddBodiesFinalize(&more[i], 1, states[i], EActivation::DontActivate); else world.Bodies().AddBodiesAbort(&more[i], 1, states[i]);
		for (size_t i = 0; i < more.size(); ++i) CHECK(world.Bodies().IsAdded(more[i]) == (i % 2 != 0));
	}

	// Limits of the node pool
	for (uint max_bodies : { 64u, 1024u })
	{
		auto fill = [&](World &ioWorld) { std::vector<BodyID> ids; for (uint i = 0; i < max_bodies; ++i) ids.push_back(ioWorld.Add(ball, RVec3(1.0f * i, 0, 0), EMotionType::Static)); return ids; };
		CHECK(Survives([&]() { World world(1, max_bodies); fill(world); world.mSystem.OptimizeBroadPhase(); for (int i = 0; i < 8; ++i) world.mSystem.OptimizeBroadPhase(); }));
		auto survives = [&](uint inCycles) { return Survives([&]() { World world(1, max_bodies); std::vector<BodyID> ids = fill(world); for (uint i = 0; i < inCycles; ++i) { world.Bodies().RemoveBody(ids[i % max_bodies]); world.Bodies().AddBody(ids[i % max_bodies], EActivation::DontActivate); } }); };
		uint last = 0, first_abort = 16 * max_bodies;
		CHECK(!survives(first_abort));
		while (first_abort - last > 1)
		{
			uint middle = (last + first_abort) / 2;
			(survives(middle)? last : first_abort) = middle;
		}
		printf("max_bodies %u: a full tree survives %u single remove and add pairs without maintenance, pair %u aborts\n", max_bodies, last, first_abort);
#ifdef JPH_BROADPHASE_RESERVE
		CHECK(last == (max_bodies == 64? 702 : 5118));
#endif
	}
	printf("PASS broadphase_test\n");
	return 0;
}
