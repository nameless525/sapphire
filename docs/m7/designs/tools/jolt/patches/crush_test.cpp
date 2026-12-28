// Tests of crush-load.patch with crush_load.h
#include "common.h"
#include "crush_load.h"

using Visitor = SapphireStateVisitor;

struct Reader
{
	std::vector<Visitor::Entry> mScratch { 16384 };
	CrushLoad16 mRecords[64];
	uint32 mCount = 0, mCursor = 0, mErrors = 0;
	std::set<uint32> mDestructible;	// Body index

	Visitor::EResult Read(const PhysicsSystem &inSystem, uint32 inCap, uint32 inScratch = 16384)
	{
		auto get = [this](const Body &inBody, uint32 &outSlot, uint32 &outGen) { outSlot = inBody.GetID().GetIndex(); outGen = inBody.GetID().GetSequenceNumber(); return mDestructible.count(outSlot) != 0; };
		uint64 before = gAllocations;
		Visitor::EResult result = Visitor::sReadCrushLoads(inSystem, get, inCap, mCursor, mScratch.data(), inScratch, mRecords, mCount, mErrors);
		CHECK(gAllocations == before);
		return result;
	}
	const CrushLoad16 *Find(BodyID inID) const { for (uint32 i = 0; i < mCount; ++i) if (mRecords[i].mBodySlot == inID.GetIndex()) return &mRecords[i]; return nullptr; }
};

int main()
{
	InitJolt();
	RefConst<Shape> cube = new BoxShape(Vec3::sReplicate(0.5f));

	// 1. A box at rest: 2 % of m g dt over 30 ticks. The read doesn't change the state.
	{
		World world(4);
		world.Add(new BoxShape(Vec3(50, 1, 50)), RVec3(0, -1, 0), EMotionType::Static);
		BodyID box = world.Add(cube, RVec3(0, 0.5f, 0), EMotionType::Dynamic, Quat::sIdentity(), 1000.0f);
		Reader reader;
		reader.mDestructible = { box.GetIndex() };
		for (int i = 0; i < 20; ++i) world.Step();
		double worst = 0.0;
		const double expected = 1000.0 * 9.81 / 60.0;
		for (int i = 0; i < 30; ++i)
		{
			world.Bodies().ActivateBody(box);
			world.Step();
			uint64 digest = StateDigest(world.mSystem);
			CHECK(reader.Read(world.mSystem, 32) == Visitor::EResult::Success);
			CHECK(StateDigest(world.mSystem) == digest);
			CHECK(reader.mCount == 1 && reader.mRecords[0].mContactPoints == 4 && reader.mCursor == 0);
			worst = max(worst, abs(reader.mRecords[0].mNormalImpulse / expected - 1.0));
		}
		printf("box at rest: impulse within %.4f %% of m g dt (limit 2 %%)\n", 100.0 * worst);
		CHECK(worst < 0.02);

		// The records stop when the box sleeps, because sleeping pairs leave the cache
		int ticks = 0;
		for (; world.Bodies().IsActive(box); ++ticks) { CHECK(ticks < 300); world.Step(); }
		world.Step();
		CHECK(reader.Read(world.mSystem, 32) == Visitor::EResult::Success && reader.mCount == 0);
		printf("box asleep: no record\n");
	}

	// 2. A 5 t load on an intact static prop. The prop is never awake, so a rule that wants an awake prop misses it.
	{
		World world(4);
		BodyID bridge = world.Add(new BoxShape(Vec3(5, 0.2f, 2)), RVec3(0, 2, 0), EMotionType::Static);
		BodyID truck = world.Add(cube, RVec3(0, 2.7f, 0), EMotionType::Dynamic, Quat::sIdentity(), 5000.0f);
		Reader reader;
		reader.mDestructible = { bridge.GetIndex() };
		for (int i = 0; i < 20; ++i) world.Step();
		CHECK(world.Bodies().IsActive(truck) && !world.Bodies().IsActive(bridge));
		CHECK(reader.Read(world.mSystem, 32) == Visitor::EResult::Success && reader.mCount == 1);
		double ratio = reader.mRecords[0].mNormalImpulse / (5000.0 * 9.81 / 60.0);
		printf("static prop under 5 t: IsActive=0, impulse %.4f of m g dt\n", ratio);
		CHECK(abs(ratio - 1.0) < 0.02);
	}

	// 3. 40 candidates with a cap of 32 are all read inside two ticks, also after a rollback
	{
		World world(4);
		world.Add(new BoxShape(Vec3(100, 1, 100)), RVec3(0, -1, 0), EMotionType::Static);
		Reader reader;
		for (int i = 0; i < 40; ++i)
			reader.mDestructible.insert(world.Add(cube, RVec3(2.0f * i - 40.0f, 0.5f, 0)).GetIndex());
		for (int i = 0; i < 5; ++i) world.Step();
		ByteRecorder saved;
		world.mSystem.SaveState(saved);
		std::vector<uint8> bytes[2];
		for (int run = 0; run < 2; ++run)
		{
			if (run == 1) { CHECK(world.mSystem.RestoreState(saved)); reader.mCursor = 0; }
			for (int pair = 0; pair < 6; ++pair)
			{
				std::set<uint32> seen;
				for (int tick = 0; tick < 2; ++tick)
				{
					world.Step();
					CHECK(reader.Read(world.mSystem, 32) == Visitor::EResult::Success && reader.mCount == 32);
					for (uint32 i = 0; i < 32; ++i) seen.insert(reader.mRecords[i].mBodySlot);
					const uint8 *data = reinterpret_cast<const uint8 *>(reader.mRecords);
					bytes[run].insert(bytes[run].end(), data, data + 32 * sizeof(CrushLoad16));
				}
				CHECK(seen == reader.mDestructible);
			}
		}
		CHECK(bytes[0] == bytes[1]);
		printf("40 candidates, cap 32: all read inside 2 ticks, same %zu bytes after a rollback\n", bytes[0].size());

		// Refusal leaves the cursor
		uint32 cursor = reader.mCursor;
		CHECK(reader.Read(world.mSystem, 32, 39) == Visitor::EResult::ScratchTooSmall && reader.mCount == 0 && reader.mCursor == cursor);
		CHECK(reader.Read(world.mSystem, 32, 40) == Visitor::EResult::Success);
		printf("scratch of 39 entries for 40 manifolds refused, 40 accepted\n");
	}

	// 4. Same bytes for every number of workers in a pile
	{
		uint64 reference = 0;
		for (int workers = 1; workers <= 8; ++workers)
		{
			World world(workers);
			world.Add(new BoxShape(Vec3(50, 1, 50)), RVec3(0, -1, 0), EMotionType::Static);
			Reader reader;
			for (int i = 0; i < 300; ++i)
			{
				BodyID id = world.Add(cube, RVec3((i % 6) * 1.05f, 1.0f + (i / 36) * 1.1f, ((i / 6) % 6) * 1.05f));
				if (i % 5 == 0) reader.mDestructible.insert(id.GetIndex());
			}
			Digest digest;
			uint64 records = 0;
			for (int tick = 0; tick < 300; ++tick)
			{
				world.Step();
				CHECK(reader.Read(world.mSystem, 16) == Visitor::EResult::Success);
				digest.Add(reader.mRecords, reader.mCount * sizeof(CrushLoad16));
				records += reader.mCount;
			}
			if (workers == 1) reference = digest.mValue;
			CHECK(digest.mValue == reference);
			CHECK(records > 3000);
			printf("pile W=%d: %" PRIu64 " records, digest %016" PRIx64 "\n", workers, records, digest.mValue);
		}
	}

	// 5. Limits of a record
	{
		CrushLoad16 record;
		CHECK(Visitor::sMakeRecord(1, 2, 3.0, 65535, record) && record.mContactPoints == 65535 && record.mFlags == 0);
		CHECK(Visitor::sMakeRecord(1, 2, 3.0, 65536, record) && record.mContactPoints == 65535 && record.mFlags == 1);
		CHECK(!Visitor::sMakeRecord(1, 2, std::nan(""), 1, record));
		CHECK(!Visitor::sMakeRecord(1, 2, 1.0e39, 1, record)); // Finite as f64, not as f32
		printf("point counter stops at 65,535 with bit 0, non-finite sums refused\n");
	}

	// 6. A hard hit that only CCD finds has no points in the cache
	{
		World world(4);
		BodyID wall = world.Add(new BoxShape(Vec3(0.05f, 5, 5)), RVec3::sZero(), EMotionType::Static);
		BodyID ball = world.Add(new SphereShape(0.1f), RVec3(-1.2f, 0, 0));
		world.Bodies().SetMotionQuality(ball, EMotionQuality::LinearCast);
		world.Bodies().SetLinearVelocity(ball, Vec3(150, 0, 0));
		Reader reader;
		reader.mDestructible = { wall.GetIndex() };
		world.Step();
		CHECK(world.Bodies().GetLinearVelocity(ball).GetX() < 1.0f);
		CHECK(reader.Read(world.mSystem, 32) == Visitor::EResult::Success);
		printf("CCD hit at 150 m/s stopped the ball: %u records\n", reader.mCount);
		CHECK(reader.mCount == 0);
	}
	printf("PASS crush_test\n");
	return 0;
}
