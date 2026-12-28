// Tests of group-tap.patch with group_tap.h
#include "common.h"
#include "group_tap.h"
#include <Jolt/Physics/Collision/CollideShape.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/ManifoldBetweenTwoFaces.h>
#include <Jolt/Physics/Collision/Shape/CylinderShape.h>
#include <Jolt/Physics/Collision/Shape/TaperedCylinderShape.h>
#include <random>

using Key = std::tuple<uint32, uint32, uint32, uint32>;
static Key ToKey(const SubShapeIDPair &inKey) { return { inKey.GetBody1ID().GetIndex(), inKey.GetBody2ID().GetIndex(), inKey.GetSubShapeID1().GetValue(), inKey.GetSubShapeID2().GetValue() }; }

// Keeps everything
struct RecordAll final : SolvedContactTap
{
	void OnManifoldSolved(uint32 inStep, const SubShapeIDPair &inKey, const SolvedContactPoint *inPoints, uint32 inNumPoints) override
	{
		std::lock_guard lock(mMutex);
		double sum = 0;
		for (uint32 i = 0; i < inNumPoints; ++i) sum += inPoints[i].mNonPenetrationLambda;
		mSolved.push_back({ inStep, ToKey(inKey), inNumPoints, sum });
	}
	struct Entry { uint32 mStep; Key mKey; uint32 mPoints; double mSum; };
	std::mutex mMutex;
	std::vector<Entry> mSolved;
};

// Counts the manifolds that Jolt made
struct Listener final : ContactListener
{
	void Add(const Body &a, const Body &b, const ContactManifold &m) { std::lock_guard lock(mMutex); mKeys.insert({ a.GetID().GetIndex(), b.GetID().GetIndex(), m.mSubShapeID1.GetValue(), m.mSubShapeID2.GetValue() }); }
	void OnContactAdded(const Body &a, const Body &b, const ContactManifold &m, ContactSettings &) override { Add(a, b, m); }
	void OnContactPersisted(const Body &a, const Body &b, const ContactManifold &m, ContactSettings &) override { Add(a, b, m); }
	std::mutex mMutex;
	std::multiset<Key> mKeys;
};

static std::vector<BodyID> AddPile(World &ioWorld, int inCount)
{
	std::vector<BodyID> ids { ioWorld.Add(new BoxShape(Vec3(50, 1, 50)), RVec3(0, -1, 0), EMotionType::Static) };
	for (int i = 0; i < inCount; ++i)
		ids.push_back(ioWorld.Add(new BoxShape(Vec3::sReplicate(0.5f)), RVec3((i % 5) * 0.98f, 0.6f + (i / 25) * 1.02f, ((i / 5) % 5) * 0.98f)));
	return ids;
}

int main()
{
	InitJolt();
	printf("GroupTap %zu B, contact %zu B\n", sizeof(GroupTap), sizeof(TapContact));

	// 1. Every solved manifold arrives once per collision step, with and without the large island splitter
	uint64 state_digest[2] = { };
	for (int split = 0; split < 2; ++split)
		for (int workers : { 1, 2, 3, 4, 8 })
		{
			World world(workers);
			PhysicsSettings settings = world.mSystem.GetPhysicsSettings();
			settings.mUseLargeIslandSplitter = split != 0;
			world.mSystem.SetPhysicsSettings(settings);
			Listener listener;
			RecordAll tap;
			world.mSystem.SetContactListener(&listener);
			world.mSystem.SetSolvedContactTap(&tap);
			std::vector<BodyID> ids = AddPile(world, 200);
			size_t total = 0, largest = 0;
			for (int tick = 0; tick < 60; ++tick)
			{
				listener.mKeys.clear();
				tap.mSolved.clear();
				world.Step(2);
				std::multiset<Key> tapped;
				std::set<std::pair<uint32, Key>> unique;
				for (const RecordAll::Entry &e : tap.mSolved) { CHECK(e.mStep < 2); tapped.insert(e.mKey); unique.insert({ e.mStep, e.mKey }); }
				CHECK(tapped == listener.mKeys && unique.size() == tapped.size());
				total += tapped.size();
				largest = max(largest, tapped.size() / 2);
			}
			uint64 digest = StateDigest(world.mSystem);
			if (workers == 1) state_digest[split] = digest;
			CHECK(digest == state_digest[split] && largest > 300);
			// The tap doesn't change the simulation
			World control(workers);
			control.mSystem.SetPhysicsSettings(settings);
			AddPile(control, 200);
			for (int tick = 0; tick < 60; ++tick) control.Step(2);
			CHECK(StateDigest(control.mSystem) == digest);
			printf("splitter %d W=%d: %zu solved manifolds, each once, up to %zu in a step, state %016" PRIx64 " with and without the tap\n", split, workers, total, largest, digest);
		}
	CHECK(state_digest[0] != state_digest[1]); // So the splitter was used

	// 2. The bounded tap: impulses carry the weight, unmatched contacts are skipped, same bytes for every number of workers
	uint64 reference = 0;
	for (int workers = 1; workers <= 8; ++workers)
	{
		World world(workers);
		BodyID floor = world.Add(new BoxShape(Vec3(50, 1, 50)), RVec3(0, -1, 0), EMotionType::Static);
		std::vector<TapContact> contacts;
		RefConst<Shape> cube = new BoxShape(Vec3::sReplicate(0.5f)), ball = new SphereShape(0.5f);
		for (int i = 0; i < 60; ++i)
		{
			bool sphere = i % 3 == 0;
			BodyID id = world.Add(sphere? ball : cube, RVec3(1.5f * (i % 8), 0.5f, 1.5f * (i / 8)), EMotionType::Dynamic, Quat::sIdentity(), 60.0f);
			world.Bodies().SetFriction(id, 1.0f);
			if (i % 2 == 0)
				contacts.push_back({ SubShapeIDPair(floor, SubShapeID(), id, SubShapeID()), 1, uint16(2 + i), GroupTap::sPointBound(EShapeSubType::Box, sphere? EShapeSubType::Sphere : EShapeSubType::Box) });
		}
		std::unique_ptr<GroupTap> tap(new GroupTap);
		CHECK(tap->Freeze(contacts.data(), uint32(contacts.size())).Fits());
		world.mSystem.SetSolvedContactTap(tap.get());
		Digest digest;
		for (int tick = 0; tick < 25; ++tick)
		{
			tap->Clear();
			world.Step(2);
			for (uint32 step = 0; step < 2; ++step)
			{
				uint32 count;
				uint64 before = gAllocations;
				const TapRecord *records = tap->Finish(step, count);
				CHECK(gAllocations == before && records != nullptr && count == 10 * 1 + 20 * 4);
				double sum = 0;
				for (uint32 i = 0; i < count; ++i) { CHECK(records[i].mEndpoint1 == 1 && records[i].mEndpoint2 % 2 == 0); sum += records[i].mImpulse; }
				if (tick > 15) { CHECK(abs(sum / (30 * 60.0 * 9.81 / 60.0) - 1.0) < 0.02); }
				digest.Add(records, count * sizeof(TapRecord));
			}
		}
		if (workers == 1) reference = digest.mValue;
		CHECK(digest.mValue == reference);
		printf("bounded tap W=%d: 30 of 60 contacts, 90 points in each of 2 steps, digest %016" PRIx64 "\n", workers, digest.mValue);
	}

	// 3. Limits
	{
		std::unique_ptr<GroupTap> tap(new GroupTap);
		auto make = [](uint32 inPoints) {
			std::vector<TapContact> contacts;
			for (uint32 left = inPoints, i = 1; left > 0; ++i) { uint8 n = uint8(min(left, 4u)); contacts.push_back({ SubShapeIDPair(BodyID(0), SubShapeID(), BodyID(i), SubShapeID()), 1, uint16(i + 1), n }); left -= n; }
			return contacts;
		};
		std::vector<TapContact> fits = make(256), too_many = make(257);
		CHECK(tap->Freeze(fits.data(), uint32(fits.size())).Fits());
		tap->Clear();
		GroupTap::Capacity refused = tap->Freeze(too_many.data(), uint32(too_many.size()));
		CHECK(!refused.Fits() && refused.needed == 257 && refused.limit == 256);

		// The refused group changed nothing: the old group still works, up to its last point
		SolvedContactPoint points[4] = { };
		for (SolvedContactPoint &p : points) p.mNonPenetrationLambda = 1.0f;
		for (const TapContact &c : fits) tap->OnManifoldSolved(0, c.mKey, points, 4);
		uint32 count;
		CHECK(tap->Finish(0, count) != nullptr && count == 256);
		printf("admission: 256 points accepted, 257 refused with needed=257 limit=256, all 256 slots written\n");

		tap->OnManifoldSolved(0, SubShapeIDPair(BodyID(0), SubShapeID(), BodyID(1000), SubShapeID()), points, 4);
		CHECK(tap->GetErrors() == 0);
		tap->OnManifoldSolved(0, fits[0].mKey, points, 4);
		CHECK(tap->GetErrors() == GroupTap::Duplicate && tap->Finish(0, count) == nullptr && count == 0);

		tap->Clear();
		points[3].mNonPenetrationLambda = std::nanf("");
		tap->OnManifoldSolved(1, fits[0].mKey, points, 4);
		CHECK(tap->GetErrors() == GroupTap::NonFinite && tap->Finish(1, count) == nullptr);
		points[3].mNonPenetrationLambda = 1.0f;

		tap->Clear();
		tap->OnManifoldSolved(2, fits[0].mKey, points, 4);
		CHECK(tap->GetErrors() == GroupTap::TooManySteps);

		// More points than the admitted bound: refused, also where the array still has room, and at the end of the array
		std::vector<TapContact> spheres = make(256);
		for (TapContact &c : spheres) c.mMaxPoints = 1;
		CHECK(tap->Freeze(spheres.data(), uint32(spheres.size())).Fits());
		tap->Clear();
		tap->OnManifoldSolved(0, spheres[0].mKey, points, 2);
		CHECK(tap->GetErrors() == GroupTap::MoreThanBound && tap->Finish(0, count) == nullptr);
		printf("duplicate, non-finite, third step and too many points: not published; unmatched contact skipped\n");
	}
	{
		std::vector<TapContact> contacts;
		for (uint32 i = 0; i < 65; ++i) contacts.push_back({ SubShapeIDPair(BodyID(0), SubShapeID(), BodyID(i + 1), SubShapeID()), 1, uint16(i + 2), 3 });
		std::unique_ptr<GroupTap> tap(new GroupTap);
		CHECK(tap->Freeze(contacts.data(), 65).Fits());
		tap->Clear();
		SolvedContactPoint points[4] = { };
		for (const TapContact &c : contacts) tap->OnManifoldSolved(0, c.mKey, points, 4);
		CHECK((tap->GetErrors() & GroupTap::Overflow) != 0);
		printf("point 257 at run time: overflow, not published\n");
	}

	// 4. The point bounds of the leaf pairs, measured on the manifolds that Jolt solves
	{
		std::vector<Vec3> hull_points;
		for (int i = 0; i < 10; ++i) hull_points.push_back(Vec3(0.5f * Cos(0.628f * i), i % 2? 0.3f : -0.3f, 0.5f * Sin(0.628f * i)));
		struct { const char *mName; RefConst<Shape> mShape; } leaves[] = {
			{ "sphere", new SphereShape(0.4f) }, { "capsule", new CapsuleShape(0.4f, 0.2f) }, { "tapered capsule", TaperedCapsuleShapeSettings(0.4f, 0.25f, 0.15f).Create().Get() },
			{ "box", new BoxShape(Vec3(0.5f, 0.3f, 0.4f)) }, { "cylinder", new CylinderShape(0.3f, 0.4f) }, { "hull", ConvexHullShapeSettings(hull_points.data(), int(hull_points.size())).Create().Get() } };
		constexpr int cNum = 6;
		uint32 highest[cNum][cNum] = { };
		std::mt19937 random(1234);
		std::uniform_real_distribution<float> angle(-JPH_PI, JPH_PI), offset(-0.35f, 0.35f);
		for (int round = 0; round < 40; ++round)
		{
			World world(4);
			world.mSystem.SetGravity(Vec3::sZero());
			RecordAll tap;
			world.mSystem.SetSolvedContactTap(&tap);
			std::map<uint32, int> types;
			for (int i = 0; i < cNum; ++i)
				for (int j = i; j < cNum; ++j)
					for (int n = 0; n < 12; ++n)
					{
						RVec3 at(10.0f * n, 10.0f * i, 10.0f * j);
						// A part of the pairs is aligned, so that faces and edges touch over their whole length
						auto rotation = [&]() { return n < 6? Quat::sEulerAngles(Vec3(0.5f * JPH_PI * (random() % 4), n < 3? angle(random) : 0.0f, 0.5f * JPH_PI * (random() % 4))) : Quat::sEulerAngles(Vec3(angle(random), angle(random), angle(random))); };
						types[world.Add(leaves[i].mShape, at, EMotionType::Dynamic, rotation()).GetIndex()] = i;
						types[world.Add(leaves[j].mShape, at + Vec3(offset(random), offset(random), offset(random)), EMotionType::Dynamic, rotation()).GetIndex()] = j;
					}
			for (int tick = 0; tick < 5; ++tick)
				world.Step();
			for (const RecordAll::Entry &e : tap.mSolved)
			{
				int a = types[std::get<0>(e.mKey)], b = types[std::get<1>(e.mKey)];
				uint32 &h = highest[min(a, b)][max(a, b)];
				h = max(h, e.mPoints);
			}
		}
		for (int i = 0; i < cNum; ++i)
			for (int j = i; j < cNum; ++j)
			{
				uint8 bound = GroupTap::sPointBound(leaves[i].mShape->GetSubType(), leaves[j].mShape->GetSubType());
				printf("%s / %s: most points %u, bound %u\n", leaves[i].mName, leaves[j].mName, highest[i][j], bound);
				CHECK(highest[i][j] > 0 && highest[i][j] <= bound);
			}
	}
	printf("PASS group_tap_test\n");
	return 0;
}
