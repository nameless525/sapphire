// Tests of pair-ring.patch. Build it with -fsanitize=thread as well. With -DSTOCK it is the control for that.
#include "common.h"
#include <Jolt/Physics/PhysicsUpdateContext.h>
#include <random>

// Fills new memory with a pattern and remembers the block of the pair ring
class PoisonAllocator final : public TempAllocator
{
public:
	explicit PoisonAllocator(uint inRingSize) : mImpl(64 << 20), mRingSize(inRingSize) { }
	void *Allocate(uint inSize) override
	{
		void *p = mImpl.Allocate(inSize);
		if (p != nullptr) memset(p, 0xcd, inSize);
		if (inSize == mRingSize && mArmed) { mRing = static_cast<uint8 *>(p); mArmed = false; }
		return p;
	}
	void Free(void *inAddress, uint inSize) override
	{
		if (inAddress != nullptr && inAddress == mRing)
		{
			for (uint i = mUsedSize; i < mRingSize; ++i) CHECK(mRing[i] == 0xcd);
			for (uint i = 0; i < mUsedSize; ++i) mWritten += mRing[i] != 0xcd;
			++mChecked;
			mRing = nullptr;
		}
		mImpl.Free(inAddress, inSize);
	}
	TempAllocatorImpl mImpl;
	uint mRingSize, mUsedSize = 0;
	uint8 *mRing = nullptr;
	bool mArmed = false;	// The ring is the first block of this size in an update
	uint64 mWritten = 0;
	int mChecked = 0;
};

int main(int inCount, char **)
{
	InitJolt();
	const bool quick = inCount > 1;	// For the thread sanitizer

#ifndef STOCK
	// The slot equals the remainder
	{
		std::mt19937 random(1);
		uint64 checked = 0;
		for (uint32 length = 1; length <= 16384; ++length)
		{
			uint64 reciprocal = ~uint64(0) / length + 1;
			for (uint32 base : { 0u, 1u, length - 1, length, length + 1, 2 * length - 1, ~0u, ~0u - length, ~0u / length * length, ~0u / length * length - 1, uint32(random()), uint32(random()) })
			{
				CHECK(PhysicsUpdateContext::sGetRingSlot(base, length, reciprocal) == base % length);
				++checked;
			}
		}
		CHECK(PhysicsUpdateContext::sGetRingSlot(5, 0, 0) == 0);
		printf("%" PRIu64 " slots equal to index %% length, lengths 1 to 16,384\n", checked);
	}
#endif

	RefConst<Shape> ball = new SphereShape(0.5f);
	std::map<uint, uint64> digests;
	for (int workers = 1; workers <= 8; ++workers)
		for (uint q : { 4u, 16u, 128u, 1021u, 1024u, 16384u })	// 4: some rings have no slot
		{
			PoisonAllocator allocator(q * 8);
			allocator.mUsedSize = q / workers * workers * 8;
			World world(workers);
			PhysicsSettings settings = world.mSystem.GetPhysicsSettings();
			settings.mMaxInFlightBodyPairs = q;
			world.mSystem.SetPhysicsSettings(settings);
			world.Add(new BoxShape(Vec3(50, 1, 50)), RVec3(0, -1, 0), EMotionType::Static);
			for (int i = 0; i < 600; ++i)
				world.Add(ball, RVec3((i % 10) * 0.97f, 0.5f + (i / 100) * 0.9f, ((i / 10) % 10) * 0.97f));
			for (int tick = 0; tick < (quick? 10 : 60); ++tick)
			{
				allocator.mArmed = true;
				CHECK(world.mSystem.Update(1.0f / 60.0f, 1, &allocator, &world.mJobs) == EPhysicsUpdateError::None);
			}
			CHECK(allocator.mChecked == (quick? 10 : 60));
			CHECK(q / workers == 0 || allocator.mWritten > 0);
			uint64 digest = StateDigest(world.mSystem);
			if (digests.empty()) digests[0] = digest;
			CHECK(digest == digests[0]);	// The queue length and the number of workers don't change the result
			printf("W=%d Q=%u L=%u: %u of %u slots constructed, the rest untouched, state %016" PRIx64 "\n", workers, q, q / workers, allocator.mUsedSize / 8, q, digest);
		}
	printf("PASS ring_test\n");
	return 0;
}
