// Test of ccd-tie.patch: a fast ball hits the corner of four tiles in the middle of a step, and two fast balls cross. With -DSTOCK the body that is hit
// must depend on the tree.
#include "ties.h"

struct FirstTouch final : ContactListener
{
	void OnContactAdded(const Body &inBody1, const Body &inBody2, const ContactManifold &, ContactSettings &) override { mTouched.push_back((inBody1.IsStatic()? inBody1 : inBody2).GetID()); }
	std::vector<BodyID> mTouched;
};

int main()
{
	InitJolt();
	std::set<uint32> results = ResultsOnAllTrees([](World &ioWorld, const BodyID *) {
		FirstTouch listener;
		ioWorld.mSystem.SetContactListener(&listener);
		BodyCreationSettings settings(new SphereShape(0.1f), RVec3(0, 2, 0), Quat::sIdentity(), EMotionType::Dynamic, Layers::MOVING);
		settings.mMotionQuality = EMotionQuality::LinearCast;
		settings.mLinearVelocity = Vec3(0, -200, 0);
		CHECK(!ioWorld.Bodies().CreateAndAddBody(settings, EActivation::Activate).IsInvalid());
		ioWorld.Step();
		CHECK(listener.mTouched.size() == 1); // Continuous collision solves one hit for each body
		return listener.mTouched[0].GetIndex();
	});
	CheckLowestWins("continuous collision", results);

	// Two fast balls that cross. The second was moved over the path of the first, so its widened box in the tree covers that path and its own bounds do
	// not. The contact must not depend on the box.
	size_t touched[2];
	for (int fresh = 0; fresh < 2; ++fresh)
	{
		World world(1);
		FirstTouch listener;
		world.mSystem.SetContactListener(&listener);
		world.mSystem.SetGravity(Vec3::sZero());
		BodyID balls[2];
		for (int i = 0; i < 2; ++i)
		{
			BodyCreationSettings settings(new SphereShape(0.1f), i == 0? RVec3(0, 0, 0) : RVec3(1.65, -1.65, 0), Quat::sIdentity(), EMotionType::Dynamic, Layers::MOVING);
			settings.mMotionQuality = EMotionQuality::LinearCast;
			settings.mLinearVelocity = i == 0? Vec3(200, 0, 0) : Vec3(0, -200, 0);
			balls[i] = world.Bodies().CreateAndAddBody(settings, EActivation::Activate);
			CHECK(!balls[i].IsInvalid());
		}
		world.mSystem.OptimizeBroadPhase();
		world.Bodies().SetPosition(balls[1], RVec3(1.65, 1.65, 0), EActivation::Activate);
		if (fresh)
			world.mSystem.OptimizeBroadPhase();
		world.Add(new SphereShape(0.1f), RVec3(0, 0, 50), EMotionType::Static); // A step rebuilds one changed tree: now the static one
		world.Step();
		touched[fresh] = listener.mTouched.size();
	}
	printf("crossing balls: %d contacts on the widened tree, %d on a fresh one\n", int(touched[0]), int(touched[1]));
#ifdef STOCK
	CHECK(touched[0] != touched[1]); // Negative control
#else
	CHECK(touched[0] == touched[1]);
#endif
	printf("PASS ccd_tie_test\n");
	return 0;
}
