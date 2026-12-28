// Finished jobs stay in the queue of JobSystemThreadPool until a worker takes them out, and keep their places in the pool
#include "common.h"
#include <thread>

int main()
{
	InitJolt();
	ClaimWorld world(4);
	world.Pile(24);
	for (BodyID id : world.mPile)
		world.Get(id).SetAllowSleeping(false);

	std::atomic<bool> go { false };
	std::atomic<int> held { 0 };
	for (int i = 0; i < 3; ++i)
		world.mJobs.CreateJob("hold", Color::sRed, [&]() { ++held; while (!go) std::this_thread::yield(); });
	while (held < 3)
		std::this_thread::yield();
	auto queued = [&jobs = world.mJobs]()
	{
		// The queue is a linked list that starts with a dummy
		auto next = [&jobs](uint64 inPointer) { return jobs.mJobs.Get(JobSystemThreadPool::sGetIndex(inPointer)).mNext.load(); };
		uint count = 0;
		for (uint64 p = next(jobs.mHead.load()); JobSystemThreadPool::sGetIndex(p) != JobSystemThreadPool::cNullIndex; p = next(p))
			++count;
		return count;
	};
	uint start = queued();
	constexpr int cSteps = 20;
	for (int i = 0; i < cSteps; ++i)
		world.Step();
	uint left = queued() - start;

	// Go on while the pool has room for one more step. Without room the step would wait for a held worker.
	// No job was freed, so each one has a new place in the pool.
	auto used = [&jobs = world.mJobs]()
	{
		CHECK(uint32(jobs.mJobs.mFirstFreeObjectAndTag.load()) == JobSystemThreadPool::cNullIndex);
		return jobs.mJobs.mFirstFreeObjectInNewPage.load();
	};
	int steps = cSteps;
	for (uint per_step = (left + cSteps - 1) / cSteps; used() + per_step <= cMaxPhysicsJobs; ++steps)
	{
		uint before = used();
		world.Step();
		per_step = max(per_step, used() - before);
	}
	go = true;
	Print("jobs.left_in_queue_per_step", double(left) / cSteps);
	Print("jobs.steps_until_full", steps);
	return 0;
}
