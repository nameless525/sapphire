// Tests of contact-identity.patch: InvalidateContactCache can end the old contacts of a body.
#include "common.h"

struct Listener final : ContactListener
{
	void OnContactAdded(const Body &inBody1, const Body &inBody2, const ContactManifold &inManifold, ContactSettings &) override
	{
		std::lock_guard lock(mMutex);
		CHECK(mRemoved == 0);	// All removed calls of one collision step come after its last added call
		mAddedPairs.push_back(SubShapeIDPair(inBody1.GetID(), inManifold.mSubShapeID1, inBody2.GetID(), inManifold.mSubShapeID2));
		++mAdded;
	}
	void OnContactPersisted(const Body &, const Body &, const ContactManifold &, ContactSettings &) override { ++mPersisted; }
	void OnContactRemoved(const SubShapeIDPair &inPair) override { std::lock_guard lock(mMutex); mRemovedPairs.push_back(inPair); ++mRemoved; }
	void Reset() { mAdded = mPersisted = mRemoved = 0; mAddedPairs.clear(); mRemovedPairs.clear(); }
	bool SamePairs() { std::sort(mAddedPairs.begin(), mAddedPairs.end()); std::sort(mRemovedPairs.begin(), mRemovedPairs.end()); return mAddedPairs == mRemovedPairs; }
	bool Is(int inAdded, int inPersisted, int inRemoved) const { return mAdded == inAdded && mPersisted == inPersisted && mRemoved == inRemoved; }
	std::atomic<int> mAdded { 0 }, mPersisted { 0 }, mRemoved { 0 };
	std::mutex mMutex;
	std::vector<SubShapeIDPair> mAddedPairs, mRemovedPairs;
};

// The rule for a game listener: +1 for each added call, -1 for each removed call. A pair touches while its count is above 0.
struct CountListener final : ContactListener
{
	void OnContactAdded(const Body &inBody1, const Body &inBody2, const ContactManifold &inManifold, ContactSettings &) override
	{
		std::lock_guard lock(mMutex);
		SubShapeIDPair pair(inBody1.GetID(), inManifold.mSubShapeID1, inBody2.GetID(), inManifold.mSubShapeID2);
		++mCounts[pair]; mSet.insert(pair); mCalls += '+';
	}
	void OnContactRemoved(const SubShapeIDPair &inPair) override { std::lock_guard lock(mMutex); CHECK(--mCounts[inPair] >= 0); mSet.erase(inPair); mCalls += '-'; }
	int Touching() const { int n = 0; for (const auto &c : mCounts) n += c.second > 0; return n; }
	std::mutex mMutex;
	std::map<SubShapeIDPair, int> mCounts;
	std::set<SubShapeIDPair> mSet;	// What a listener without counts would believe
	std::string mCalls;
};

// The D8 rule with logical identities: a removed call belongs to the oldest open contact of its native key
struct IdentityListener final : ContactListener
{
	void OnContactAdded(const Body &inBody1, const Body &inBody2, const ContactManifold &inManifold, ContactSettings &) override
	{
		std::lock_guard lock(mMutex);
		std::vector<int> &open = mOpen[SubShapeIDPair(inBody1.GetID(), inManifold.mSubShapeID1, inBody2.GetID(), inManifold.mSubShapeID2)];
		open.push_back(mNow);
		CHECK(open.size() <= 2);
		++mCounts[mNow]; ++mOldMap[mNow]; mCalls += '+';
	}
	void OnContactRemoved(const SubShapeIDPair &inPair) override
	{
		std::lock_guard lock(mMutex);
		std::vector<int> &open = mOpen[inPair];
		CHECK(!open.empty());
		--mCounts[open.front()]; open.erase(open.begin());
		--mOldMap[mBefore]; mCalls += '-';
	}
	void Tick(int inIdentity) { mBefore = mNow; mNow = inIdentity; mCalls.clear(); }	// The ball has this identity from now on
	std::mutex mMutex;
	int mBefore = 0, mNow = 0;
	std::map<SubShapeIDPair, std::vector<int>> mOpen;
	int mCounts[4] = { }, mOldMap[4] = { };	// mOldMap: every removed call of a tick goes to the identity from before the swap
	std::string mCalls;
};

struct Scene
{
	Scene(int inWorkers, bool inForget) : mWorld(inWorkers)
	{
		PhysicsSettings settings = mWorld.mSystem.GetPhysicsSettings();
		settings.mForgetInvalidatedContacts = inForget;
		mWorld.mSystem.SetPhysicsSettings(settings);
		mWorld.mSystem.SetContactListener(&mListener);
		mIDs.push_back(mWorld.Add(new BoxShape(Vec3(50, 1, 50)), RVec3(0, -1, 0), EMotionType::Static));
		for (int i = 0; i < 5; ++i)
			mIDs.push_back(mWorld.Add(new BoxShape(Vec3::sReplicate(0.5f)), RVec3(0.1f * i, 0.5f + i, 0)));
		for (int i = 0; i < 10; ++i) Step();
	}
	void Step(int inSteps = 1) { mListener.Reset(); mWorld.Bodies().ActivateBody(mIDs.back()); mWorld.Step(inSteps); }
	void Swap(BodyID inID) { mWorld.Bodies().SetShape(inID, new BoxShape(Vec3::sReplicate(0.5f)), false, EActivation::Activate); }	// Same pose and same sub shape IDs, invalidates the cache
	void WarmStart(bool inOn) { PhysicsSettings s = mWorld.mSystem.GetPhysicsSettings(); s.mConstraintWarmStart = inOn; mWorld.mSystem.SetPhysicsSettings(s); }
	uint64 Replay(int inSteps) { Digest d; for (int i = 0; i < inSteps; ++i) { Step(); uint64 state = StateDigest(mWorld.mSystem); d.Add(&state, 8); } return d.mValue; }
	uint64 Bodies() { HashRecorder r; mWorld.mSystem.SaveState(r, EStateRecorderState::Bodies); return r.mDigest.mValue; }
	Listener mListener;
	World mWorld;
	std::vector<BodyID> mIDs;
};

int main()
{
	InitJolt();
	uint64 reference = 0;
	for (int workers : { 1, 2, 3, 4, 8 })
	{
		// Discrete path. Body 2 of the stack has two contacts. Negative control: stock reports the new shape as persisted.
		Scene stock(workers, false), patched(workers, true);
		CHECK(stock.Bodies() == patched.Bodies());
		stock.Swap(stock.mIDs[2]); stock.Step();
		CHECK(stock.mListener.Is(0, 5, 0));
		patched.Swap(patched.mIDs[2]); patched.Step();
		CHECK(patched.mListener.Is(2, 3, 2));
		CHECK(patched.mListener.SamePairs());	// The added call and the later removed call can't be told apart by their IDs
		uint64 digest = StateDigest(patched.mWorld.mSystem);

		// Two swaps in successive ticks, then a tick without a swap
		patched.Swap(patched.mIDs[2]); patched.Step(); CHECK(patched.mListener.Is(2, 3, 2));
		patched.Step(); CHECK(patched.mListener.Is(0, 5, 0));

		// No inherited impulse: equal to stock without a warm start when every contact is invalidated
		Scene no_impulse(workers, true), no_warm_start(workers, false), inherited(workers, false);
		for (Scene *s : { &no_impulse, &no_warm_start, &inherited }) for (BodyID id : s->mIDs) s->mWorld.Bodies().InvalidateContactCache(id);
		no_warm_start.WarmStart(false);
		for (Scene *s : { &no_impulse, &no_warm_start, &inherited }) s->Step();
		CHECK(no_impulse.mListener.Is(5, 0, 5));
		CHECK(no_impulse.Bodies() == no_warm_start.Bodies());
		CHECK(no_impulse.Bodies() != inherited.Bodies()); // Negative control
		if (workers == 1) reference = digest;
		CHECK(digest == reference);
		printf("W=%d swap at the same pose: stock 0 added 5 persisted 0 removed, patched 2/3/2, no inherited impulse, state %016" PRIx64 "\n", workers, digest);
	}

	// CCD path: a ball that only the linear cast finds, twice in a row
	for (bool forget : { false, true })
	{
		World world(4);
		Listener listener;
		world.mSystem.SetContactListener(&listener);
		PhysicsSettings settings = world.mSystem.GetPhysicsSettings();
		settings.mForgetInvalidatedContacts = forget;
		world.mSystem.SetPhysicsSettings(settings);
		BodyID wall = world.Add(new BoxShape(Vec3(0.05f, 5, 5)), RVec3::sZero(), EMotionType::Static);
		BodyID ball = world.Add(new SphereShape(0.1f), RVec3::sZero());
		world.Bodies().SetMotionQuality(ball, EMotionQuality::LinearCast);
		auto fire = [&]() { world.Bodies().SetPosition(ball, RVec3(-1.2f, 0, 0), EActivation::Activate); world.Bodies().SetLinearVelocity(ball, Vec3(150, 0, 0)); listener.Reset(); world.Step(); };
		fire(); CHECK(listener.mAdded == 1);
		fire(); CHECK(listener.Is(0, 1, 0));
		world.Bodies().InvalidateContactCache(wall);
		fire();
		printf("CCD contact after an invalidate, patch %s: added %d persisted %d removed %d\n", forget? "on" : "off", int(listener.mAdded), int(listener.mPersisted), int(listener.mRemoved));
		CHECK(forget? listener.Is(1, 0, 1) : listener.Is(0, 1, 0));
	}

	// Both orders of the calls for one pair in one update
	{
		World world(4);
		CountListener listener;
		world.mSystem.SetContactListener(&listener);
		PhysicsSettings settings = world.mSystem.GetPhysicsSettings();
		settings.mForgetInvalidatedContacts = true;
		world.mSystem.SetPhysicsSettings(settings);
		world.Add(new BoxShape(Vec3(5, 1, 5)), RVec3(0, -1, 0), EMotionType::Static);
		BodyID ball = world.Add(new SphereShape(0.5f), RVec3(0, 0.5f, 0));
		world.Step();
		CHECK(listener.mCalls == "+" && listener.Touching() == 1);

		// A swap at the same place in one collision step: added, then removed
		listener.mCalls.clear();
		world.Bodies().InvalidateContactCache(ball);
		world.Step();
		CHECK(listener.mCalls == "+-" && listener.Touching() == 1 && listener.mSet.empty());	// Negative control: the set loses the pair
		printf("swap in one collision step: calls %s, a count says %d touching, a set %zu\n", listener.mCalls.c_str(), listener.Touching(), listener.mSet.size());

		// The ball is above the floor in the first of two collision steps and back in the second: removed, then added
		listener.mCalls.clear();
		world.Bodies().SetPosition(ball, RVec3(0, 0.55f, 0), EActivation::Activate);
		world.Bodies().SetLinearVelocity(ball, Vec3(0, -3, 0));
		world.Step(2);
		CHECK(listener.mCalls == "-+" && listener.Touching() == 1);
		printf("apart and back in two collision steps: calls %s, a count says %d touching\n", listener.mCalls.c_str(), listener.Touching());
	}

	// A swap to a new logical identity, then two collision steps: the ball touches in the first and is apart in the second
	for (bool resting : { false, true })
	{
		World world(4);
		IdentityListener listener;
		world.mSystem.SetContactListener(&listener);
		PhysicsSettings settings = world.mSystem.GetPhysicsSettings();
		settings.mForgetInvalidatedContacts = true;
		world.mSystem.SetPhysicsSettings(settings);
		BodyID floor = world.Add(new BoxShape(Vec3(5, 1, 5)), RVec3(0, -1, 0), EMotionType::Static);
		BodyID ball = world.Add(new SphereShape(0.5f), RVec3(0, resting? 0.5f : 3.0f, 0));
		world.Step();
		CHECK(listener.mCounts[0] == int(resting));
		if (resting)
		{
			// One collision step at the same place: the touch moves from identity 0 to identity 1
			listener.Tick(1);
			world.Bodies().SetShape(ball, new SphereShape(0.5f), false, EActivation::Activate);
			world.Step();
			CHECK(listener.mCalls == "+-" && listener.mCounts[0] == 0 && listener.mCounts[1] == 1);
		}
		int before = listener.mNow, now = before + 1;
		listener.Tick(now);
		world.Bodies().SetShape(ball, new SphereShape(0.5f), false, EActivation::Activate);
		world.Bodies().SetRestitution(ball, 1.0f);
		world.Bodies().SetPosition(ball, RVec3(0, 0.51f, 0), EActivation::Activate);
		world.Bodies().SetLinearVelocity(ball, Vec3(0, -10, 0));
		world.Step(2);
		CHECK(!world.mSystem.WereBodiesInContact(floor, ball));
		CHECK(listener.mCalls == (resting? "+--" : "+-"));
		CHECK(listener.mCounts[before] == 0 && listener.mCounts[now] == 0);
		CHECK(listener.mOldMap[before] == -1 && listener.mOldMap[now] == 1);	// Negative control: the old map alone is wrong
		printf("swap %s, touch, then apart in the second collision step: calls %s, counts %d and %d, by the old map alone %d and %d\n", resting? "at rest" : "in the air", listener.mCalls.c_str(),
			listener.mCounts[before], listener.mCounts[now], listener.mOldMap[before], listener.mOldMap[now]);
	}

	// A step without active bodies ends the old contact, the mark does no harm afterwards
	{
		Scene scene(4, true);
		for (BodyID id : scene.mIDs) scene.mWorld.Bodies().DeactivateBody(id);
		scene.mListener.Reset();
		scene.mWorld.Bodies().InvalidateContactCache(scene.mIDs[2]);
		scene.mWorld.Step();
		int removed = scene.mListener.mRemoved;
		scene.Step(); // Wakes the top body, that wakes the rest of the stack
		int added = scene.mListener.mAdded, persisted = scene.mListener.mPersisted;
		printf("zero work step after an invalidate: %d removed, then %d added %d persisted\n", removed, added, persisted);
		CHECK(removed == 5 && persisted == 0 && added > 0);
	}

	// Restore between two swaps: the mark of the second swap must not survive the restore
	for (bool forget : { false, true })
	{
		Scene scene(4, forget);
		scene.Swap(scene.mIDs[2]); scene.Step();
		ByteRecorder saved;
		scene.mWorld.mSystem.SaveState(saved);
		uint64 expected = scene.Replay(3);
		scene.Swap(scene.mIDs[2]);	// Marked, but not stepped
		CHECK(scene.mWorld.mSystem.RestoreState(saved));
		bool equal = scene.Replay(3) == expected;
		printf("mark newer than the snapshot, patch %s: replay is %s\n", forget? "on" : "off", equal? "equal" : "different");
		CHECK(equal == forget);
	}

	// Save between a swap and the next step: the mark belongs to the snapshot
	for (int workers : { 1, 2, 3, 4, 8 })
	{
		Scene scene(workers, true), other(workers, true);
		scene.Swap(scene.mIDs[2]); scene.Swap(scene.mIDs[4]);
		other.Swap(other.mIDs[4]); other.Swap(other.mIDs[2]);
		uint64 state = StateDigest(scene.mWorld.mSystem);
		CHECK(state == StateDigest(other.mWorld.mSystem));	// The order of the calls is not in the state
		ByteRecorder saved, part;
		scene.mWorld.mSystem.SaveState(saved);
		uint64 expected = scene.Replay(3);
		CHECK(scene.mWorld.mSystem.RestoreState(saved) && StateDigest(scene.mWorld.mSystem) == state);
		CHECK(scene.Replay(3) == expected);

		// The same with another mark in place, in two parts, and with a validating recorder
		scene.Swap(scene.mIDs[1]);
		saved.mRead = 0;
		CHECK(scene.mWorld.mSystem.RestoreState(saved) && StateDigest(scene.mWorld.mSystem) == state);
		struct None final : StateRecorderFilter { bool ShouldSaveBody(const Body &) const override { return false; } bool ShouldSaveConstraint(const Constraint &) const override { return false; } bool ShouldSaveContact(const BodyID &, const BodyID &) const override { return false; } } none;
		scene.mWorld.mSystem.SaveState(part, EStateRecorderState::All, &none);
		scene.Step();
		part.SetIsLastPart(false);
		saved.mRead = 0;
		CHECK(scene.mWorld.mSystem.RestoreState(part) && scene.mWorld.mSystem.RestoreState(saved) && StateDigest(scene.mWorld.mSystem) == state);
		saved.mRead = 0;
		saved.SetValidating(true);
		CHECK(scene.mWorld.mSystem.RestoreState(saved) && !saved.mDifferent && StateDigest(scene.mWorld.mSystem) == state);
		CHECK(scene.Replay(3) == expected);

		// A stream that ends inside the marks is refused
		ByteRecorder contacts;
		scene.Swap(scene.mIDs[2]);
		scene.mWorld.mSystem.SaveState(contacts, EStateRecorderState::Contacts);
		contacts.mData.resize(contacts.mData.size() - 1);
		CHECK(!scene.mWorld.mSystem.RestoreState(contacts));
		if (workers == 1) reference = expected;
		CHECK(expected == reference);
		printf("W=%d mark pending in the snapshot: replay is equal, %016" PRIx64 "\n", workers, expected);
	}

	// Roll back over a swap: the caller restores the shape first, because RestoreState drops the mark that this makes
	{
		Scene scene(4, true);
		ByteRecorder saved;
		scene.mWorld.mSystem.SaveState(saved);
		RefConst<Shape> old_shape = scene.mWorld.Bodies().GetShape(scene.mIDs[2]);
		auto play = [&]() { uint64 a = scene.Replay(2); scene.Swap(scene.mIDs[2]); return std::make_pair(a, scene.Replay(3)); };
		auto expected = play();
		scene.mWorld.Bodies().SetShape(scene.mIDs[2], old_shape, false, EActivation::Activate);
		CHECK(scene.mWorld.mSystem.RestoreState(saved));
		CHECK(play() == expected);
		saved.mRead = 0;
		CHECK(scene.mWorld.mSystem.RestoreState(saved));
		scene.mWorld.Bodies().SetShape(scene.mIDs[2], old_shape, false, EActivation::Activate);
		CHECK(play() != expected);	// Negative control: the wrong order
		printf("rollback over a swap: replay is equal when the shape is restored before the state\n");
	}
	printf("PASS identity_test\n");
	return 0;
}
