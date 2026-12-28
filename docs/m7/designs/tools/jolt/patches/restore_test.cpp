// Tests of restore-preflight.patch. With -DSTOCK it shows what stock Jolt does when the contacts don't fit.
#include "common.h"

struct Removed final : ContactListener { void OnContactRemoved(const SubShapeIDPair &) override { ++mCount; } std::atomic<int> mCount { 0 }; };

struct Scene
{
	Scene(uint inMaxPairs, uint inMaxContacts, int inWorkers = 4) : mWorld(inWorkers, 512, inMaxPairs, inMaxContacts)
	{
		mWorld.Add(new BoxShape(Vec3(50, 1, 50)), RVec3(0, -1, 0), EMotionType::Static);
		mWorld.Add(new BoxShape(Vec3(0.05f, 20, 20)), RVec3(30, 20, 0), EMotionType::Static);
		for (int i = 0; i < 60; ++i)
			mWorld.Add(i % 3? (const Shape *)new BoxShape(Vec3::sReplicate(0.5f)) : new SphereShape(0.5f), RVec3((i % 5) * 1.02f, 0.6f + (i / 20) * 1.05f, ((i / 5) % 4) * 1.02f));
		for (int i = 0; i < 5; ++i)
		{
			mBullets.push_back(mWorld.Add(new SphereShape(0.1f), RVec3(28.0f, 5, 2.0f * i)));
			mWorld.Bodies().SetMotionQuality(mBullets.back(), EMotionQuality::LinearCast);
		}
	}
	void Fire() { for (BodyID id : mBullets) { mWorld.Bodies().SetPosition(id, RVec3(28.7f, 5, mWorld.Bodies().GetPosition(id).GetZ()), EActivation::Activate); mWorld.Bodies().SetLinearVelocity(id, Vec3(160, 0, 0)); } }
	World mWorld;
	std::vector<BodyID> mBullets;
};

int main()
{
	InitJolt();
	Scene source(4096, 4096);
	Removed listener;
	source.mWorld.mSystem.SetContactListener(&listener);	// Without a listener Jolt doesn't keep the contacts of continuous collision
	for (int i = 0; i < 40; ++i) source.mWorld.Step(1);
	source.Fire();
	source.mWorld.Step();
	ByteRecorder saved;
	source.mWorld.mSystem.SaveState(saved);
	{
		// The contacts end with the number of continuous contacts and their IDs
		ByteRecorder contacts;
		source.mWorld.mSystem.SaveState(contacts, EStateRecorderState::Contacts);
		uint32 num_continuous = 0;
		memcpy(&num_continuous, contacts.mData.data() + contacts.mData.size() - 5 * sizeof(SubShapeIDPair) - 4, 4);
		CHECK(num_continuous == 5);
	}

#ifndef STOCK
	uint64 before = gAllocations;
	uint32 size = source.mWorld.mSystem.GetContactsRestoreSize();
	CHECK(gAllocations == before);
	printf("contacts need %u B\n", size);

	// The check agrees with a real restore for every store size around the limit
	int accepted = 0, refused = 0, smallest_ok = 1 << 30;
	for (uint contacts = (size - 44 * 40) / 164, end = contacts + 12; contacts < end; ++contacts)
		for (uint pairs = 4; pairs < 60; ++pairs)
		{
			int delta = int(40 * pairs + 164 * contacts) - int(size);
			if (delta < -200 || delta > 60) continue;
			Scene target(pairs, contacts, 1);
			bool fits = target.mWorld.mSystem.CanRestoreContacts(size);
			CHECK(fits == (delta >= 0));
			saved.mRead = 0;
			bool restored = target.mWorld.mSystem.RestoreState(saved);
			CHECK(!fits || restored);				// Never accepts what doesn't fit
			CHECK(fits || !restored || delta >= -4);	// Refuses too much by at most one alignment gap
			if (restored) smallest_ok = min(smallest_ok, delta);
			if (fits) { ++accepted; CHECK(StateDigest(target.mWorld.mSystem) == StateDigest(source.mWorld.mSystem)); } else ++refused;
		}
	printf("%d store sizes accepted, %d refused, smallest store that a restore accepted: needed size %+d B\n", accepted, refused, smallest_ok);
	CHECK(accepted > 5 && refused > 5);

	// Refusal by the check changes nothing at all
	{
		Scene target(32, 32, 4);
		uint64 state = StateDigest(target.mWorld.mSystem);
		CHECK(!target.mWorld.mSystem.CanRestoreContacts(size) && StateDigest(target.mWorld.mSystem) == state);
		printf("refused by the check: state digest unchanged %016" PRIx64 "\n", state);
	}
#endif

	// A restore that fails without the check: the bodies have changed, and what happened to the contacts of the target?
	{
		World target(1, 512, 60, 16);	// One worker: each job takes a block of 4 KiB of the store, so more of them can run out of space
		target.Add(new BoxShape(Vec3(50, 1, 50)), RVec3(0, -1, 0), EMotionType::Static);
		Removed removed;
		std::vector<BodyID> ids;
		for (int i = 0; i < 6; ++i) ids.push_back(target.Add(new BoxShape(Vec3::sReplicate(0.5f)), RVec3(3.0f * i, 0.5f, 0)));
		for (int i = 0; i < 5; ++i) target.Step();
		ByteRecorder own;
		target.mSystem.SaveState(own, EStateRecorderState::Contacts);
		StateRecorderFilter *no_filter = nullptr;

		// Only the contacts part of the foreign snapshot, so that the bodies of the target stay valid
		ByteRecorder contacts;
		source.mWorld.mSystem.SaveState(contacts, EStateRecorderState::Contacts);
		bool restored = target.mSystem.RestoreState(contacts, no_filter);
		CHECK(!restored);
		ByteRecorder after;
		target.mSystem.SaveState(after, EStateRecorderState::Contacts);
		bool kept = after.mData == own.mData;
		printf("failed restore: contacts of the last update %s (%zu B before, %zu B after)\n", kept? "kept" : "lost", own.mData.size(), after.mData.size());
#ifndef STOCK
		CHECK(kept);

		// The write cache is clean again: the target can go on
		for (int i = 0; i < 5; ++i) target.Step();
#else
		CHECK(!kept); // Negative control
#endif
	}
	{
		// PhysicsSystem::RestoreState restores the bodies before the contacts
		Scene target(32, 32, 1);
		ByteRecorder bodies_before, bodies_after;
		target.mWorld.mSystem.SaveState(bodies_before, EStateRecorderState::Bodies);
		saved.mRead = 0;
		saved.mFailed = false;
		CHECK(!target.mWorld.mSystem.RestoreState(saved));
		target.mWorld.mSystem.SaveState(bodies_after, EStateRecorderState::Bodies);
		CHECK(bodies_before.mData != bodies_after.mData);
		printf("failed RestoreState without the check: the bodies already have the new state\n");
	}
	printf("PASS restore_test\n");
	return 0;
}
