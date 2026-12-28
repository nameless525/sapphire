// Tests of manifold-key.patch
#include "common.h"

// User data of a leaf shape: chunk << 32 | material. That is what the bridge would look up.
static uint64 LeafKey(const Body &inBody, const SubShapeID &inID) { return inBody.GetShape()->GetSubShapeUserData(inID); }
static uint64 MaterialKey(const Body &inBody, const SubShapeID &inID) { return uint32(LeafKey(inBody, inID)); }

struct Listener final : ContactListener
{
	std::mutex mMutex;
	std::vector<std::tuple<uint32, uint32, uint32, uint32>> mKeys;
	int mMixedMaterial = 0, mMixedChunk = 0;

	void Check(const Body &inBody1, const Body &inBody2, const ContactManifold &inManifold)
	{
		std::lock_guard lock(mMutex);
		mKeys.push_back({ inBody1.GetID().GetIndex(), inBody2.GetID().GetIndex(), inManifold.mSubShapeID1.GetValue(), inManifold.mSubShapeID2.GetValue() });

		// Every point must lie in a tile with the key of the manifold
		if (!inBody1.IsStatic() && !inBody2.IsStatic())
			return;
		const Body &ground = inBody1.IsStatic()? inBody1 : inBody2;
		uint64 key = LeafKey(ground, inBody1.IsStatic()? inManifold.mSubShapeID1 : inManifold.mSubShapeID2);
		bool material = false, chunk = false;
		for (uint i = 0; i < inManifold.mRelativeContactPointsOn1.size(); ++i)
		{
			RVec3 p = inManifold.GetWorldSpaceContactPointOn1(i);
			bool found = false, found_chunk = false;
			for (const auto &tile : *mTiles)
				if (abs(float(p.GetX()) - tile.first.GetX()) < 0.51f && abs(float(p.GetZ()) - tile.first.GetZ()) < 0.51f)
				{
					found |= uint32(tile.second) == uint32(key);
					found_chunk |= tile.second == key;
				}
			material |= !found;
			chunk |= !found_chunk;
		}
		mMixedMaterial += material;
		mMixedChunk += chunk;
	}
	void OnContactAdded(const Body &a, const Body &b, const ContactManifold &m, ContactSettings &) override { Check(a, b, m); }
	void OnContactPersisted(const Body &a, const Body &b, const ContactManifold &m, ContactSettings &) override { Check(a, b, m); }
	const std::vector<std::pair<Vec3, uint64>> *mTiles = nullptr;
};

struct RunResult { size_t mManifolds; int mMixedMaterial, mMixedChunk; uint64 mDigest; float mHeight; };

// A plate on a floor of inSize x inSize coplanar tiles
static RunResult Run(int inWorkers, int inSize, bool inReduce, PhysicsSystem::ManifoldKeyFunction inFunction, uint64 (*inTileKey)(int, int), int inTicks = 120)
{
	std::vector<std::pair<Vec3, uint64>> tiles;
	StaticCompoundShapeSettings floor;
	for (int x = 0; x < inSize; ++x)
		for (int z = 0; z < inSize; ++z)
		{
			Vec3 position(x - 0.5f * (inSize - 1), -0.5f, z - 0.5f * (inSize - 1));
			Ref<BoxShape> tile = new BoxShape(Vec3::sReplicate(0.5f));
			tile->SetUserData(inTileKey(x, z));
			tiles.push_back({ position, inTileKey(x, z) });
			floor.AddShape(position, Quat::sIdentity(), tile);
		}
	World world(inWorkers);
	Listener listener;
	listener.mTiles = &tiles;
	world.mSystem.SetContactListener(&listener);
	world.mSystem.SetManifoldKeyFunction(inFunction);
	BodyCreationSettings ground(floor.Create().Get(), RVec3::sZero(), Quat::sIdentity(), EMotionType::Static, Layers::STATIC);
	ground.mUseManifoldReduction = inReduce;
	world.Bodies().CreateAndAddBody(ground, EActivation::DontActivate);
	BodyID plate = world.Add(new BoxShape(Vec3(0.5f * inSize - 0.1f, 0.1f, 0.5f * inSize - 0.1f)), RVec3(0, 0.11f, 0));
	for (int i = 0; i < 24; ++i)
		world.Add(new BoxShape(Vec3::sReplicate(0.2f)), RVec3(0.3f * (i % 5) - 0.6f, 0.6f + 0.45f * (i / 5), 0.1f * (i % 3)));
	Digest digest;
	size_t manifolds = 0;
	for (int tick = 0; tick < inTicks; ++tick)
	{
		listener.mKeys.clear();
		world.Bodies().ActivateBody(plate);
		world.Step();
		std::sort(listener.mKeys.begin(), listener.mKeys.end());
		digest.Add(listener.mKeys.data(), listener.mKeys.size() * sizeof(listener.mKeys[0]));
		uint64 state = StateDigest(world.mSystem);
		digest.Add(&state, 8);
		manifolds = 0;
		for (const auto &key : listener.mKeys)
			manifolds += (std::get<0>(key) == 0 && std::get<1>(key) == plate.GetIndex()) || (std::get<1>(key) == 0 && std::get<0>(key) == plate.GetIndex());
	}
	return { manifolds, listener.mMixedMaterial, listener.mMixedChunk, digest.mValue, float(world.Bodies().GetCenterOfMassPosition(plate).GetY()) };
}

// Collects the keys on both bodies of every manifold of the last tick
struct KeyListener final : ContactListener
{
	void Add(const Body &a, const Body &b, const ContactManifold &m) { std::lock_guard lock(mMutex); mKeys.push_back({ LeafKey(a, m.mSubShapeID1), LeafKey(b, m.mSubShapeID2) }); }
	void OnContactAdded(const Body &a, const Body &b, const ContactManifold &m, ContactSettings &) override { Add(a, b, m); }
	void OnContactPersisted(const Body &a, const Body &b, const ContactManifold &m, ContactSettings &) override { Add(a, b, m); }
	std::mutex mMutex;
	std::vector<std::pair<uint64, uint64>> mKeys;
};

// A row or grid of boxes in one body. inTop gives the height of each box.
static Ref<StaticCompoundShapeSettings> MakeTiles(int inX, int inZ, uint64 (*inKey)(int, int), float (*inTop)(int, int))
{
	Ref<StaticCompoundShapeSettings> tiles = new StaticCompoundShapeSettings;
	for (int x = 0; x < inX; ++x)
		for (int z = 0; z < inZ; ++z)
		{
			Ref<BoxShape> tile = new BoxShape(Vec3::sReplicate(0.5f));
			tile->SetUserData(inKey(x, z));
			tiles->AddShape(Vec3(x - 0.5f * (inX - 1), inTop(x, z) - 0.5f, z - 0.5f * (inZ - 1)), Quat::sIdentity(), tile);
		}
	return tiles;
}

int main()
{
	InitJolt();
	auto one = [](int, int) -> uint64 { return 1; };
	auto checker = [](int x, int z) -> uint64 { return 1 + (x + z) % 2; };								// Two materials
	auto chunks = [](int x, int) -> uint64 { return (uint64(x / 2) << 32) | 1; };							// One material, a chunk every two columns
	auto unique = [](int x, int z) -> uint64 { return (uint64(1 + x) << 32) | uint64(1 + z); };		// Every tile differs

	struct { const char *mName; uint64 (*mKey)(int, int); int mSize; } floors[] = { { "one material", one, 4 }, { "two materials", checker, 4 }, { "one material, two chunks", chunks, 4 }, { "36 different tiles", unique, 6 } };
	for (auto &f : floors)
	{
		RunResult unreduced = Run(4, f.mSize, false, nullptr, f.mKey), stock = Run(4, f.mSize, true, nullptr, f.mKey), material = Run(4, f.mSize, true, MaterialKey, f.mKey), leaf = Run(4, f.mSize, true, LeafKey, f.mKey);
		printf("%-26s manifolds under the plate: unreduced %zu, stock %zu, material key %zu, material and chunk key %zu; mixed material/chunk: stock %d/%d, material %d/%d, both %d/%d\n",
			f.mName, unreduced.mManifolds, stock.mManifolds, material.mManifolds, leaf.mManifolds,
			stock.mMixedMaterial, stock.mMixedChunk, material.mMixedMaterial, material.mMixedChunk, leaf.mMixedMaterial, leaf.mMixedChunk);
		CHECK(unreduced.mManifolds == size_t(f.mSize * f.mSize) && stock.mManifolds == 1);
		CHECK(material.mMixedMaterial == 0 && leaf.mMixedMaterial == 0 && leaf.mMixedChunk == 0);
		if (f.mKey == +one) { CHECK(material.mDigest == stock.mDigest && leaf.mDigest == stock.mDigest); }
		if (f.mKey == +checker) { CHECK(stock.mMixedMaterial > 0 && material.mManifolds == 2); }	// Negative control: stock mixes them
		if (f.mKey == +chunks) { CHECK(material.mMixedChunk > 0 && material.mManifolds == 1 && leaf.mManifolds == 2); }	// The material alone is not enough
		if (f.mKey == +unique) { CHECK(leaf.mManifolds == 32); }	// Jolt keeps at most 32 manifolds for a body pair and drops the rest
	}

	// The keys of the dynamic body count too: a plank of two materials on a floor of one material
	for (bool keyed : { false, true })
	{
		World world(4);
		KeyListener listener;
		world.mSystem.SetContactListener(&listener);
		world.mSystem.SetManifoldKeyFunction(keyed? LeafKey : nullptr);
		world.Add(new BoxShape(Vec3(10, 0.5f, 10)), RVec3(0, -0.5f, 0), EMotionType::Static);
		BodyID plank = world.Add(MakeTiles(4, 1, [](int x, int) -> uint64 { return 1 + x / 2; }, [](int, int) { return 0.5f; })->Create().Get(), RVec3(0, 0.5f, 0));
		size_t manifolds = 0;
		for (int tick = 0; tick < 60; ++tick) { listener.mKeys.clear(); world.Bodies().ActivateBody(plank); world.Step(); manifolds = max(manifolds, listener.mKeys.size()); }
		std::set<std::pair<uint64, uint64>> different(listener.mKeys.begin(), listener.mKeys.end());
		printf("dynamic plank of two materials, %s: %zu manifolds, %zu keys\n", keyed? "keyed" : "stock", manifolds, different.size());
		CHECK(manifolds == (keyed? 2u : 1u) && different.size() == manifolds);
	}

	// 40 keys on two tiles each, at different heights: a deeper hit replaces the shallowest of 32 manifolds, and the second tile must join it by its key
	{
		World world(4);
		KeyListener listener;
		world.mSystem.SetContactListener(&listener);
		world.mSystem.SetManifoldKeyFunction(LeafKey);
		world.Bodies().CreateAndAddBody(BodyCreationSettings(MakeTiles(10, 8, [](int x, int z) -> uint64 { return 1 + x + 10 * (z / 2); }, [](int x, int z) { return 0.001f * ((x * 7 + (z / 2) * 3) % 10); })->Create().Get(), RVec3::sZero(), Quat::sIdentity(), EMotionType::Static, Layers::STATIC), EActivation::DontActivate);
		BodyID plate = world.Add(new BoxShape(Vec3(4.9f, 0.1f, 3.9f)), RVec3(0, 0.105f, 0));
		size_t least = 32;
		for (int tick = 0; tick < 60; ++tick)
		{
			listener.mKeys.clear();
			world.Bodies().ActivateBody(plate);
			world.Step();
			least = min(least, listener.mKeys.size());
			CHECK(std::set<std::pair<uint64, uint64>>(listener.mKeys.begin(), listener.mKeys.end()).size() == listener.mKeys.size());
		}
		printf("40 keys on 80 tiles of different height: %zu manifolds, no key twice\n", least);
		CHECK(least == 32);
	}

	uint64 reference = 0;
	for (int workers = 1; workers <= 8; ++workers)
	{
		RunResult result = Run(workers, 6, true, LeafKey, checker, 300);
		if (workers == 1) reference = result.mDigest;
		printf("keyed W=%d digest %016" PRIx64 "\n", workers, result.mDigest);
		CHECK(result.mDigest == reference);
	}
	printf("PASS manifold_key_test\n");
	return 0;
}
