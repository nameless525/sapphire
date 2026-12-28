// Tests of character-span.patch
#include "common.h"

using Lane = CharacterVirtual::ContactLane;
using Scope = CharacterVirtual::ContactScope;

struct Listener final : CharacterContactListener
{
	using Key = std::tuple<uint32, uint32>;
	void OnContactAdded(const CharacterVirtual *, const CharacterContact &c, CharacterContactSettings &) override { ++mAdded; CHECK(mActive.insert({ c.mBodyB.GetIndex(), c.mSubShapeIDB.GetValue() }).second || !mStrict); }
	void OnContactRemoved(const CharacterVirtual *, const BodyID &b, const SubShapeID &s) override { ++mRemoved; CHECK(mActive.erase({ b.GetIndex(), s.GetValue() }) == 1 || !mStrict); }
	std::set<Key> mActive;
	uint64 mAdded = 0, mRemoved = 0;
	bool mStrict = true;
};

struct Slice { alignas(16) uint8 mBytes[16 * sizeof(CharacterContact)]; CharacterContact *Get() { return reinterpret_cast<CharacterContact *>(mBytes); } };
// The limit of a query. The span has one place more, for the contact that MoveToContact can add.
static constexpr uint cMaxHits = 255, cSpan = 256;
struct Span { alignas(16) uint8 mBytes[cSpan * sizeof(CharacterContact)]; CharacterContact *Get() { return reinterpret_cast<CharacterContact *>(mBytes); } };

static Ref<CharacterVirtual> MakeCharacter(World &ioWorld, RVec3Arg inPosition, uint32 inID, float inReduction = Cos(DegreesToRadians(2.5f)))
{
	Ref<CharacterVirtualSettings> settings = new CharacterVirtualSettings;
	settings->mID = CharacterID(inID);
	settings->mHitReductionCosMaxAngle = inReduction;
	settings->mMaxNumHits = cMaxHits;
	settings->mShape = RotatedTranslatedShapeSettings(Vec3(0, 0.9f, 0), Quat::sIdentity(), new CapsuleShape(0.6f, 0.3f)).Create().Get();
	return new CharacterVirtual(settings, inPosition, Quat::sIdentity(), 0, &ioWorld.mSystem);
}

static void Move(World &ioWorld, CharacterVirtual &ioCharacter, Vec3Arg inHorizontal)
{
	Vec3 velocity = inHorizontal;
	velocity.SetY(ioCharacter.GetGroundState() == CharacterVirtual::EGroundState::OnGround? 0.0f : ioCharacter.GetLinearVelocity().GetY() - 9.81f / 60.0f);
	ioCharacter.SetLinearVelocity(velocity);
	ioCharacter.ExtendedUpdate(1.0f / 60.0f, Vec3(0, -9.81f, 0), {}, { }, { }, { }, { }, ioWorld.mTemp);
}

static uint64 CharacterDigest(const CharacterVirtual &inCharacter) { HashRecorder r; inCharacter.SaveState(r); return r.mDigest.mValue; }

// A character inside inCount flat boxes that all touch it. Each box is a body.
static std::vector<BodyID> Crowd(World &ioWorld, RVec3Arg inCenter, int inCount)
{
	std::vector<BodyID> ids;
	for (int i = 0; i < inCount; ++i)
	{
		float angle = 2.0f * JPH_PI * i / inCount;
		Quat rotation = Quat::sRotation(Vec3::sAxisY(), -angle);
		ids.push_back(ioWorld.Add(new BoxShape(Vec3(0.1f, 0.5f, 0.002f), 0.0f), inCenter + Vec3(0, 0.9f, 0) + rotation * Vec3(0.3f + 0.1f + 0.0205f, 0, 0), EMotionType::Static, rotation));
	}
	return ids;
}

int main()
{
	InitJolt();
	CHECK(sizeof(CharacterContact) == 160 && std::is_trivially_copyable_v<CharacterContact>);
	static Span span;
	printf("contact %zu B, span %zu B, slice %zu B, character %zu B\n", sizeof(CharacterContact), sizeof(Span), sizeof(Slice), sizeof(CharacterVirtual));

	// 1. The scoped character is equal to a stock character in every tick, with a listener and without allocations
	{
		World world(1);
		TriangleList triangles;
		auto vertex = [](int x, int z) { return Float3(0.7f * x, 0.25f * Sin(0.8f * x) + 0.2f * ((x / 4) % 2), 0.7f * z); };
		for (int x = -40; x < 40; ++x)
			for (int z = -40; z < 40; ++z)
			{
				triangles.push_back(Triangle(vertex(x, z), vertex(x, z + 1), vertex(x + 1, z + 1)));
				triangles.push_back(Triangle(vertex(x, z), vertex(x + 1, z + 1), vertex(x + 1, z)));
			}
		world.Add(MeshShapeSettings(triangles).Create().Get(), RVec3::sZero(), EMotionType::Static);
		for (int i = 0; i < 60; ++i)
			world.Add(new BoxShape(Vec3(0.3f, 0.15f, 0.3f)), RVec3((i % 10) * 1.7f - 8.0f, 0.4f, (i / 10) * 2.1f - 6.0f), EMotionType::Static, Quat::sRotation(Vec3::sAxisY(), 0.3f * i));
		Lane lane(span.Get(), cSpan, 512);
		std::vector<Ref<CharacterVirtual>> stock, scoped;
		std::vector<Listener> stock_listeners(8), scoped_listeners(8);
		static Slice slices[8];
		for (int i = 0; i < 8; ++i)
		{
			stock.push_back(MakeCharacter(world, RVec3(1.3f * i - 5, 1.5f, 0.4f * i), i + 1));
			scoped.push_back(MakeCharacter(world, RVec3(1.3f * i - 5, 1.5f, 0.4f * i), i + 1));
			stock[i]->SetListener(&stock_listeners[i]);
			scoped[i]->SetListener(&scoped_listeners[i]);
			CHECK(scoped[i]->SetRestingContactStorage(slices[i].Get(), 16));
		}
		uint most = 0;
		uint64 allocations = 0, stock_allocations = 0;
		Digest digest;
		for (int tick = 0; tick < 1000; ++tick)
			for (int i = 0; i < 8; ++i)
			{
				Vec3 velocity(3.0f * Cos(0.011f * tick + i), 0, 3.0f * Sin(0.017f * tick + 2 * i));
				uint64 before = gAllocations;
				Move(world, *stock[i], velocity);
				stock_allocations += gAllocations - before;
				before = gAllocations;
				{
					Scope scope(*scoped[i], lane);
					Move(world, *scoped[i], velocity);
					CHECK(!scope.HasFailed() && scope.GetNumTrimmed() == 0);
				}
				allocations += gAllocations - before;
				uint64 state = CharacterDigest(*scoped[i]);
				CHECK(state == CharacterDigest(*stock[i]));
				CHECK(stock_listeners[i].mActive == scoped_listeners[i].mActive && stock_listeners[i].mAdded == scoped_listeners[i].mAdded && stock_listeners[i].mRemoved == scoped_listeners[i].mRemoved);
				most = max(most, uint(stock[i]->GetActiveContacts().size()));
				digest.Add(&state, 8);
			}
		printf("8 characters, 1000 ticks: equal to stock in every tick, digest %016" PRIx64 ", most contacts %u, allocations stock %" PRIu64 " scoped %" PRIu64 "\n", digest.mValue, most, stock_allocations, allocations);
		CHECK(allocations == 0 && most > 2);
	}

	// 2. 254 and 255 contacts are accepted, 256 are refused, and an empty query afterwards doesn't hide it
	for (int count : { 254, 255, 256 })
	{
		World world(1);
		Crowd(world, RVec3::sZero(), count);
		world.mSystem.OptimizeBroadPhase();
		Ref<CharacterVirtual> character = MakeCharacter(world, RVec3(20, 0, 0), 1, -1.0f), stock = MakeCharacter(world, RVec3::sZero(), 2, -1.0f);
		static Slice slice;
		CHECK(character->SetRestingContactStorage(slice.Get(), 16));
		Lane lane(span.Get(), cSpan, 512);
		stock->RefreshContacts({ }, { }, { }, { }, world.mTemp);
		bool stock_flag = stock->GetMaxHitsExceeded();
		stock->SetPosition(RVec3(20, 0, 0));
		stock->RefreshContacts({ }, { }, { }, { }, world.mTemp);
		bool stock_flag_after = stock->GetMaxHitsExceeded();
		{
			Scope scope(*character, lane);
			CHECK(!scope.HasFailed());
			character->SetPosition(RVec3::sZero());
			character->StartTrackingContactChanges();	// The end of the tracking trims the list to 16
			character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
			CHECK(scope.HasFailed() == (count > 255) && character->GetActiveContacts().size() == min(uint(count), cMaxHits));
			character->FinishTrackingContactChanges();
			character->SetPosition(RVec3(20, 0, 0));
			character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
			CHECK(character->GetActiveContacts().empty());
			CHECK(scope.HasFailed() == (count > 255));
		}
		printf("%d contacts: %s; stock flag %d, after an empty query %d\n", count, count > 255? "refused" : "accepted", stock_flag, stock_flag_after);
		CHECK(stock_flag == (count > 255) && !stock_flag_after);
	}

	// MoveToContact adds the contact it moved to when its query doesn't return it. After a full query that is contact 256, which is legal.
	for (int count : { 254, 255, 256 })
	{
		World world(1);
		Crowd(world, RVec3::sZero(), count);
		BodyID far_away = world.Add(new BoxShape(Vec3::sReplicate(0.5f)), RVec3(30, 0, 0), EMotionType::Static);
		Ref<CharacterVirtual> character = MakeCharacter(world, RVec3::sZero(), 1, -1.0f);
		static Slice slice;
		CHECK(character->SetRestingContactStorage(slice.Get(), 16));
		Lane lane(span.Get(), cSpan, 512);
		Scope scope(*character, lane);
		character->StartTrackingContactChanges();
		character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
		CharacterContact extra = character->GetActiveContacts()[0];
		extra.mBodyB = far_away;
		character->MoveToContact(RVec3::sZero(), extra, { }, { }, { }, { }, world.mTemp);
		uint size = character->GetActiveContacts().size();
		bool added = false;
		for (const CharacterContact &c : character->GetActiveContacts()) added |= c.mBodyB == far_away && c.mHadCollision;
		character->FinishTrackingContactChanges();
		printf("%d contacts and the one of MoveToContact: %u in the span, %s\n", count, size, scope.HasFailed()? "refused" : "accepted");
		CHECK(scope.HasFailed() == (count > 255) && size == min(uint(count), cMaxHits) + 1 && added);
	}

	// The span itself takes 256 entries and never writes entry 257
	{
		static CharacterContact many[cSpan + 1], places[cSpan + 1];
		for (uint i = 0; i <= cSpan; ++i) many[i].mBodyB = BodyID(i);
		CharacterVirtual::ContactList list;
		list.SetFixed(places, cSpan);
		CHECK(list.Assign(many, cSpan) && list.size() == cSpan && places[cSpan - 1].mBodyB == BodyID(cSpan - 1));
		CHECK(!list.Assign(many, cSpan + 1) && list.size() == cSpan && places[cSpan].mBodyB.IsInvalid());
		printf("the span takes 256 entries and refuses 257\n");
	}

	// 3. More than 16 contacts: ground first, then depth, then the IDs; the order of the list stays; the listener stays balanced
	uint64 first_digest = 0;
	for (int order = 0; order < 2; ++order)
	{
		World world(1);
		if (order == 1) { BodyID dummy = world.Add(new SphereShape(1), RVec3(100, 0, 0), EMotionType::Static); world.Bodies().RemoveBody(dummy); world.Bodies().AddBody(dummy, EActivation::DontActivate); }
		else world.Add(new SphereShape(1), RVec3(100, 0, 0), EMotionType::Static);
		world.Add(new BoxShape(Vec3(5, 0.5f, 5)), RVec3(0, -0.5f, 0), EMotionType::Static);
		std::vector<BodyID> crowd = Crowd(world, RVec3::sZero(), 40);
		if (order == 1)	// Another broadphase order
			for (size_t i = crowd.size(); i-- > 0; ) { world.Bodies().RemoveBody(crowd[i]); world.Bodies().AddBody(crowd[i], EActivation::DontActivate); }
		// Push some of them deeper
		for (int i = 0; i < 40; i += 3)
			world.Bodies().SetPosition(crowd[i], world.Bodies().GetPosition(crowd[i]) * 1.0f - Vec3(world.Bodies().GetRotation(crowd[i]) * Vec3(0.0004f * i, 0, 0)), EActivation::DontActivate);
		Ref<CharacterVirtual> character = MakeCharacter(world, RVec3::sZero(), 1, -1.0f);
		Listener listener;
		character->SetListener(&listener);
		static Slice slice;
		CHECK(character->SetRestingContactStorage(slice.Get(), 16));
		Lane lane(span.Get(), cSpan, 512);
		Digest digest;
		for (int tick = 0; tick < 5; ++tick)
		{
			std::vector<CharacterContact> all;
			uint trimmed;
			{
				Scope scope(*character, lane);
				character->StartTrackingContactChanges();
				character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
				for (const CharacterContact &c : character->GetActiveContacts()) if (c.mHadCollision) all.push_back(c);
				character->FinishTrackingContactChanges();
				CHECK(!scope.HasFailed());
				trimmed = scope.GetNumTrimmed();
			}
			const CharacterVirtual::ContactList &kept = character->GetActiveContacts();
			CHECK(all.size() > 30 && kept.size() == 16 && trimmed == all.size() - 16);
			bool ground = false;
			for (uint i = 0; i < kept.size(); ++i)
			{
				ground |= kept[i].mBodyB == character->GetGroundBodyID();
				if (i > 0) CHECK(kept[i - 1].mBodyB < kept[i].mBodyB);	// The order of stock
			}
			CHECK(ground);
			for (const CharacterContact &c : all)
			{
				bool is_kept = false;
				for (const CharacterContact &k : kept) is_kept |= k == c;
				if (!is_kept)
					for (const CharacterContact &k : kept)
						CHECK(k.mBodyB == character->GetGroundBodyID() || k.mDistance < c.mDistance || (k.mDistance == c.mDistance && k.mBodyB < c.mBodyB));
			}
			CHECK(listener.mActive.size() == 16);
			for (const CharacterContact &k : kept) CHECK(listener.mActive.count({ k.mBodyB.GetIndex(), k.mSubShapeIDB.GetValue() }) == 1);
			uint64 state = CharacterDigest(*character);
			digest.Add(&state, 8);
			if (tick == 4) printf("%zu contacts, 16 kept, %u trimmed; listener after 5 ticks: %" PRIu64 " added, %" PRIu64 " removed\n", all.size(), trimmed, listener.mAdded, listener.mRemoved);
		}
		if (order == 0) first_digest = digest.mValue;
		CHECK(digest.mValue == first_digest);

		// Restore keeps the slice
		ByteRecorder saved;
		character->SaveState(saved);
		uint64 state = CharacterDigest(*character);
		{ Scope scope(*character, lane); character->SetPosition(RVec3(30, 0, 0)); character->RefreshContacts({ }, { }, { }, { }, world.mTemp); }
		CHECK(CharacterDigest(*character) != state && listener.mActive.empty());
		uint64 before = gAllocations;
		character->RestoreState(saved);
		CHECK(gAllocations == before && CharacterDigest(*character) == state);
	}
	printf("same 16 contacts for another broadphase order; restore into the slice without an allocation\n");

	// The supporting contact is the shallowest and has the highest BodyID, so only the ground rule keeps it
	{
		World world(1);
		std::vector<BodyID> crowd = Crowd(world, RVec3::sZero(), 40);
		BodyID floor = world.Add(new BoxShape(Vec3(5, 0.5f, 5)), RVec3(0, -0.5f - 0.0008f, 0), EMotionType::Static);
		Ref<CharacterVirtual> character = MakeCharacter(world, RVec3::sZero(), 1, -1.0f);
		static Slice slice;
		CHECK(character->SetRestingContactStorage(slice.Get(), 16));
		Lane lane(span.Get(), cSpan, 512);
		bool last = true;
		{
			Scope scope(*character, lane);
			character->StartTrackingContactChanges();
			character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
			CHECK(!scope.HasFailed() && character->GetGroundBodyID() == floor && character->GetActiveContacts().size() == 41);
			float depth = 0;
			for (const CharacterContact &c : character->GetActiveContacts()) if (c.mBodyB == floor) depth = c.mDistance;
			for (const CharacterContact &c : character->GetActiveContacts()) { CHECK(c.mHadCollision); last &= c.mBodyB == floor || (c.mDistance < depth && c.mBodyB < floor); }
			character->FinishTrackingContactChanges();
		}
		CHECK(last && character->GetActiveContacts().size() == 16);
		bool ground = false;
		for (const CharacterContact &c : character->GetActiveContacts()) ground |= c.mBodyB == floor;
		CHECK(ground);
		printf("the shallowest contact with the highest BodyID stays when it is the ground\n");
	}

	// Contacts are never dropped without a sign when the storage changes or a state is restored
	{
		World world(1);
		world.Add(new BoxShape(Vec3(5, 0.5f, 5)), RVec3(0, -0.5f, 0), EMotionType::Static);
		Crowd(world, RVec3::sZero(), 40);
		Ref<CharacterVirtual> heap = MakeCharacter(world, RVec3::sZero(), 1, -1.0f), fixed = MakeCharacter(world, RVec3::sZero(), 1, -1.0f);
		static Slice slices[2];
		ByteRecorder few, many;
		CHECK(fixed->SetRestingContactStorage(slices[0].Get(), 16));
		fixed->SaveState(few);
		heap->RefreshContacts({ }, { }, { }, { }, world.mTemp);
		heap->SaveState(many);
		uint64 state = CharacterDigest(*heap);
		CHECK(heap->GetActiveContacts().size() == 41 && !heap->SetRestingContactStorage(slices[1].Get(), 16) && CharacterDigest(*heap) == state && heap->GetActiveContacts().size() == 41);
		Lane lane(span.Get(), cSpan, 512);
		fixed->RestoreState(many);
		CHECK(!many.mFailed && many.IsEOF() && fixed->GetActiveContacts().size() == 16 && !fixed->HasRestoredAllContacts());
		for (int i = 0; i < 2; ++i) { Scope scope(*fixed, lane); CHECK(scope.HasFailed()); }
		fixed->RestoreState(few);
		CHECK(fixed->HasRestoredAllContacts());
		{ Scope scope(*fixed, lane); CHECK(!scope.HasFailed()); }
		printf("41 contacts for 16 places: the storage is refused and nothing changes; after a restore every scope fails until a state fits\n");
	}

	// 4. Refusal keeps the old contacts and gives the lane back; a lane serves one character
	{
		World world(1);
		world.Add(new BoxShape(Vec3(5, 0.5f, 5)), RVec3(20, -0.5f, 0), EMotionType::Static);
		Crowd(world, RVec3::sZero(), 300);
		Ref<CharacterVirtual> character = MakeCharacter(world, RVec3(20, 0, 0), 1, -1.0f), other = MakeCharacter(world, RVec3(20, 0, 0), 2, -1.0f);
		static Slice slices[2];
		CHECK(character->SetRestingContactStorage(slices[0].Get(), 16));
		CHECK(other->SetRestingContactStorage(slices[1].Get(), 16));
		Lane lane(span.Get(), cSpan, 512), small(span.Get(), cSpan - 1, 512), few(span.Get(), cSpan, 20);
		{ Scope scope(*character, lane); character->RefreshContacts({ }, { }, { }, { }, world.mTemp); CHECK(!scope.HasFailed()); }
		CHECK(character->GetActiveContacts().size() == 1);
		{
			Scope scope(*character, lane), second(*other, lane);
			CHECK(!scope.HasFailed() && second.HasFailed());
			character->SetPosition(RVec3::sZero());
			character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
			CHECK(scope.HasFailed());
		}
		CHECK(character->GetActiveContacts().size() == 1);
		{ Scope scope(*other, lane); CHECK(!scope.HasFailed()); }
		{ Scope scope(*other, small); CHECK(scope.HasFailed()); }	// 255 places can't serve mMaxNumHits = 255
		other->SetMaxNumHits(cSpan);
		{ Scope scope(*other, lane); CHECK(scope.HasFailed()); }	// 256 places can't serve mMaxNumHits = 256, the default of Jolt
		other->SetMaxNumHits(cMaxHits);
		{ Scope scope(*other, lane); CHECK(!scope.HasFailed()); }

		// The listener map may not grow
		World crowded(1);
		Crowd(crowded, RVec3::sZero(), 40);
		Ref<CharacterVirtual> third = MakeCharacter(crowded, RVec3::sZero(), 3, -1.0f);
		static Slice slice;
		CHECK(third->SetRestingContactStorage(slice.Get(), 16));
		Listener listener;
		listener.mStrict = false;
		third->SetListener(&listener);
		{
			Scope scope(*third, few);
			uint64 before = gAllocations;
			third->RefreshContacts({ }, { }, { }, { }, crowded.mTemp);
			CHECK(gAllocations == before && scope.HasFailed() && listener.mAdded == 20);
		}
		printf("refusal keeps the old contact, a taken or too small lane and listener contact 21 of 20 are refused\n");
	}

	// 5. A refused move has already pushed dynamic bodies, so it can't be undone for the character alone
	{
		World world(1);
		std::vector<BodyID> crowd = Crowd(world, RVec3(1.0f, 0, 0), 300);
		BodyID crate = world.Add(new BoxShape(Vec3::sReplicate(0.3f)), RVec3(0.63f, 0.9f, 0), EMotionType::Dynamic);
		Ref<CharacterVirtual> character = MakeCharacter(world, RVec3::sZero(), 1, -1.0f);
		static Slice slice;
		CHECK(character->SetRestingContactStorage(slice.Get(), 16));
		Lane lane(span.Get(), cSpan, 512);
		Scope scope(*character, lane);
		character->SetLinearVelocity(Vec3(60, 0, 0));
		character->Update(1.0f / 60.0f, Vec3::sZero(), { }, { }, { }, { }, world.mTemp);
		float before = world.Bodies().GetLinearVelocity(crate).GetX();
		character->SetPosition(RVec3(1.0f, 0, 0));
		character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
		printf("refused step: failed %d, the crate already has %.2f m/s\n", scope.HasFailed(), before);
		CHECK(scope.HasFailed() && before > 0.0f);
	}

	// 6. Temporary memory of one ExtendedUpdate with the most contacts
	for (int count : { 1, 16, 128, 254, 255 })
	{
		World world(1);
		if (count < 255) world.Add(new BoxShape(Vec3(5, 0.5f, 5)), RVec3(0, -0.5f, 0), EMotionType::Static);
		Crowd(world, RVec3::sZero(), count);
		Ref<CharacterVirtual> character = MakeCharacter(world, RVec3::sZero(), 1, -1.0f);
		static Slice slice;
		CHECK(character->SetRestingContactStorage(slice.Get(), 16));
		Lane lane(span.Get(), cSpan, 512);
		world.mTemp.mPeak = 0;
		bool failed;
		{
			Scope scope(*character, lane);
			character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
			Move(world, *character, Vec3(1, 0, 0.3f));
			failed = scope.HasFailed();
		}
		printf("%s%d contacts: temp allocator peak %zu B outside the span, failed %d\n", count < 255? "ground and " : "", count, world.mTemp.mPeak, failed);
		CHECK(!failed);
	}
	{
		uint64 before = gAllocations;
		size_t kv = sizeof(CharacterContactKey) + sizeof(CharacterContactSettings) + 6;
		Lane lane(span.Get(), cSpan, 512);
		printf("listener map: %" PRIu64 " allocations in the constructor, about %zu B for 512 contacts\n", uint64(gAllocations - before), 1024 * (kv + 1) + 16);
	}
	printf("PASS character_test\n");
	return 0;
}
