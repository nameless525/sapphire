// What RestoreState needs and what it does not notice
#include "common.h"

using States = std::vector<uint64>;

static States Run(ClaimWorld &ioWorld, int inTicks)
{
	States states;
	for (int i = 0; i < inTicks; ++i)
	{
		ioWorld.Step();
		states.push_back(HashBytes(ioWorld.State()));
	}
	return states;
}

// Counted from 1, 0 when all are equal
static int FirstDifference(const States &inA, const States &inB)
{
	for (size_t i = 0; i < inA.size(); ++i)
		if (inA[i] != inB[i])
			return int(i) + 1;
	return 0;
}

static ByteRecorder Save(const ClaimWorld &inWorld, EStateRecorderState inState = EStateRecorderState::All, const StateRecorderFilter *inFilter = nullptr)
{
	ByteRecorder r;
	inWorld.mSystem.SaveState(r, inState, inFilter);
	return r;
}

static void SleepTest()
{
	constexpr int cSave = 60, cEnd = 300;
	auto active = [](const ClaimWorld &inWorld) { std::vector<bool> a; for (BodyID id : inWorld.mPile) a.push_back(inWorld.Get(id).IsActive()); return a; };
	ClaimWorld world(4);
	world.Pile(24);
	for (int i = 0; i < cSave; ++i) world.Step();
	ByteRecorder saved = Save(world);
	std::vector<std::vector<bool>> expected;
	for (int i = cSave; i < cEnd; ++i) { world.Step(); expected.push_back(active(world)); }
	for (bool reset : { false, true })
	{
		ByteRecorder copy = saved;
		CHECK(world.mSystem.RestoreState(copy));
		if (reset)
			for (BodyID id : world.mPile)
				if (world.Get(id).IsActive())
					world.Get(id).ResetSleepTimer();
		bool same = true;
		for (int i = cSave; i < cEnd; ++i) { world.Step(); same &= active(world) == expected[i - cSave]; }
		Print(reset? "restore.sleep_ticks_equal_with_reset_sleep_test" : "restore.sleep_ticks_equal", same);
	}
}

static void ActiveConstraintsOnly()
{
	struct OnlyActive final : StateRecorderFilter { bool ShouldSaveConstraint(const Constraint &inConstraint) const override { return inConstraint.IsActive(); } } only_active;
	ClaimWorld world(1);
	Ref<Shape> box = new BoxShape(Vec3(0.5f, 0.1f, 0.1f));
	BodyID a = world.Add(box, RVec3(0, 3, 0)), b = world.Add(box, RVec3(0, 3, 0.25f));
	FixedConstraintSettings settings;
	settings.SetEmbedded();
	settings.mAutoDetectPoint = true;
	world.mSystem.AddConstraint(settings.Create(Body::sFixedToWorld, world.Get(a)));
	world.mSystem.AddConstraint(settings.Create(world.Get(a), world.Get(b)));
	for (int i = 0; i < 600 && (world.Get(a).IsActive() || world.Get(b).IsActive()); ++i) world.Step();
	CHECK(!world.Get(a).IsActive() && !world.Get(b).IsActive());
	world.Bodies().SetLinearVelocity(world.Add(new SphereShape(0.2f), RVec3(0, 3.34f, 0.1f)), Vec3(0, -3, 0));

	ByteRecorder every = Save(world), active = Save(world, EStateRecorderState::All, &only_active);
	States expected = Run(world, 60);
	CHECK(world.mSystem.RestoreState(every));
	Print("restore.first_difference_every_constraint", FirstDifference(Run(world, 60), expected));
	CHECK(world.mSystem.RestoreState(active));
	Print("restore.first_difference_active_constraints_only", FirstDifference(Run(world, 60), expected));
}

static void GlobalState()
{
	EStateRecorderState parts = EStateRecorderState::Bodies | EStateRecorderState::Contacts | EStateRecorderState::Constraints;
	ClaimWorld world(4);
	Print("restore.step_time_of_new_world", double(world.mSystem.mPreviousStepDeltaTime));
	world.Pile(60);
	for (int i = 0; i < 100; ++i) world.Step();
	ByteRecorder saved = Save(world, parts), global = Save(world, EStateRecorderState::Global);
	States expected = Run(world, 60);
	for (bool restore_global : { false, true })
	{
		ClaimWorld fresh(4);
		fresh.Pile(60);
		ByteRecorder s = saved, g = global;
		CHECK((!restore_global || fresh.mSystem.RestoreState(g)) && fresh.mSystem.RestoreState(s));
		Print(restore_global? "restore.first_difference_new_world_with_global" : "restore.first_difference_new_world_without_global", FirstDifference(Run(fresh, 60), expected));
	}
}

// A body that sleeps before and after a tick is not always unchanged
static void MovedSleeper()
{
	ClaimWorld world(1);
	BodyID id = world.Add(new BoxShape(Vec3::sReplicate(0.25f)), RVec3(0, 0.3f, 0));
	for (int i = 0; i < 600 && world.Get(id).IsActive(); ++i) world.Step();
	CHECK(!world.Get(id).IsActive());
	std::vector<uint8> before = world.State(EStateRecorderState::Bodies);
	world.Step();
	CHECK(world.State(EStateRecorderState::Bodies) == before);
	RVec3 position = world.Get(id).GetPosition() + Vec3(2, 0, 0);
	world.Bodies().SetPosition(id, position, EActivation::DontActivate);
	bool asleep = !world.Get(id).IsActive();
	world.Step();
	asleep &= !world.Get(id).IsActive() && world.Get(id).GetPosition() == position;
	Print("restore.moved_sleeper_stays_asleep", asleep && world.State(EStateRecorderState::Bodies) != before);
}

static void Identity()
{
	ClaimWorld world(1);
	Ref<Shape> sphere = new SphereShape(0.3f);
	BodyID first_body = world.Add(sphere, RVec3(5, 3, 0));
	BodyID old = world.Add(sphere, RVec3(0, 3, 0));
	world.Step();
	ByteRecorder saved = Save(world);
	world.Bodies().RemoveBody(old);
	world.Bodies().DestroyBody(old);
	BodyID replacement = world.Add(sphere, RVec3(0, 3, 0));
	CHECK(replacement.GetIndex() == old.GetIndex() && replacement != old);
	RVec3 saved_position = world.Get(first_body).GetPosition();
	world.Bodies().SetPosition(first_body, RVec3(5, 9, 0), EActivation::Activate);
	bool accepts = world.mSystem.RestoreState(saved);
	Print("restore.accepts_replaced_body", accepts);
	Print("restore.changes_bodies_before_failure", !accepts && world.Get(first_body).GetPosition() == saved_position);

	ClaimWorld other(1);
	BodyID a = other.Add(sphere, RVec3(0, 3, 0)), b = other.Add(sphere, RVec3(3, 3, 0));
	auto pin = [&other](BodyID inID)
	{
		PointConstraintSettings settings;
		settings.SetEmbedded();
		settings.mPoint1 = settings.mPoint2 = other.Get(inID).GetPosition() + Vec3(0.5f, 0, 0);
		PointConstraint *constraint = static_cast<PointConstraint *>(settings.Create(Body::sFixedToWorld, other.Get(inID)));
		other.mSystem.AddConstraint(constraint);
		return constraint;
	};
	PointConstraint *first = pin(a);
	for (int i = 0; i < 20; ++i) other.Step();
	Vec3 impulse = first->GetTotalLambdaPosition();
	ByteRecorder with_first = Save(other);
	other.mSystem.RemoveConstraint(first);
	PointConstraint *second = pin(b);
	bool accepted = other.mSystem.RestoreState(with_first);
	Print("restore.gives_impulse_to_other_constraint", accepted && impulse != Vec3::sZero() && second->GetTotalLambdaPosition() == impulse);
}

int main()
{
	InitJolt();
	SleepTest();
	ActiveConstraintsOnly();
	GlobalState();
	MovedSleeper();
	Identity();
	return 0;
}
