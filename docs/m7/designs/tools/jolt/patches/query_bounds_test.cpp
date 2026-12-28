// Test of query-bounds.patch: a body that moved away leaves its old place inside the box of the tree. A query there must test the same bodies as on a
// fresh tree. With -DSTOCK it must test one more.
#include "common.h"
#include <Jolt/Physics/Collision/CastResult.h>
#include <Jolt/Physics/Collision/CollisionCollectorImpl.h>
#include <Jolt/Physics/Collision/RayCast.h>
#include <Jolt/Physics/Collision/ShapeCast.h>

struct Tested final : BodyFilter
{
	bool ShouldCollideLocked(const Body &inBody) const override { mIDs.push_back(inBody.GetID()); return true; }
	mutable std::vector<BodyID> mIDs;
};

int main()
{
	InitJolt();
	const char *names[] = { "CastRay", "CollideShape", "CastShape" };
	std::vector<BodyID> tested[2][3];
	size_t hits[2][3];
	for (int fresh = 0; fresh < 2; ++fresh)
	{
		World world(1);
		RefConst<Shape> ball = new SphereShape(0.5f);
		BodyID moved = world.Add(ball, RVec3(0, 0, 0), EMotionType::Kinematic);
		world.Add(ball, RVec3(0, 0, 4), EMotionType::Static);
		world.mSystem.OptimizeBroadPhase();
		world.Bodies().SetPosition(moved, RVec3(6, 0, 0), EActivation::DontActivate);
		if (fresh)
			world.mSystem.OptimizeBroadPhase();
		const NarrowPhaseQuery &query = world.mSystem.GetNarrowPhaseQuery();
		Tested filters[3];
		AllHitCollisionCollector<CastRayCollector> ray;
		query.CastRay(RRayCast(RVec3(0, 0, -3), Vec3(0, 0, 10)), RayCastSettings(), ray, {}, {}, filters[0]);
		AllHitCollisionCollector<CollideShapeCollector> collide;
		query.CollideShape(new BoxShape(Vec3(0.6f, 0.6f, 4)), Vec3::sReplicate(1), RMat44::sIdentity(), CollideShapeSettings(), RVec3::sZero(), collide, {}, {}, filters[1]);
		AllHitCollisionCollector<CastShapeCollector> cast;
		query.CastShape(RShapeCast(ball, Vec3::sReplicate(1), RMat44::sTranslation(RVec3(0, 0, -3)), Vec3(0, 0, 10)), ShapeCastSettings(), RVec3::sZero(), cast, {}, {}, filters[2]);
		for (int i = 0; i < 3; ++i)
			tested[fresh][i] = filters[i].mIDs;
		hits[fresh][0] = ray.mHits.size(), hits[fresh][1] = collide.mHits.size(), hits[fresh][2] = cast.mHits.size();
	}
	for (int i = 0; i < 3; ++i)
	{
		printf("%s: %d bodies tested on the widened tree, %d on a fresh one\n", names[i], int(tested[0][i].size()), int(tested[1][i].size()));
		CHECK(hits[0][i] != 0 && hits[0][i] == hits[1][i] && tested[1][i].size() == 1);
#ifdef STOCK
		CHECK(tested[0][i].size() == 2); // Negative control
#else
		CHECK(tested[0][i] == tested[1][i]);
#endif
	}
	// At x = 32,768 m, the middle of realm slot 2, the f32 step grows from 2 to 4 mm. A fixed margin of 1 mm then widens only one side of a cast box
	// there, and its center can move by more than that.
	{
		World fresh(1), wide(1);
		RefConst<Shape> ball = new SphereShape(0.5f);
		BodyID ids[] = { fresh.Add(ball, RVec3(32768, 0, 0), EMotionType::Kinematic), wide.Add(ball, RVec3(32768, 0, 0), EMotionType::Kinematic) };
		wide.mSystem.OptimizeBroadPhase();
		for (double x : { 32763.0, 32773.0 })
			wide.Bodies().SetPosition(ids[1], RVec3(x, 0, 0), EActivation::DontActivate);
		int differ = 0;
		for (int i = 0; i < 20000; ++i)
		{
			double center = 32768 - 0.6 + 1.2 * fmod(i * 0.6180339887, 1.0), body = center + (i % 2 == 0? -1 : 1) + 0.024 * (fmod(i * 0.7548776662, 1.0) - 0.5);
			Tested filters[2];
			for (World *world : { &fresh, &wide })
			{
				int k = world == &wide;
				world->Bodies().SetPosition(ids[k], RVec3(body, 0, 0), EActivation::DontActivate);
				if (k == 0)
					world->mSystem.OptimizeBroadPhase();
				AllHitCollisionCollector<CastShapeCollector> cast;
				world->mSystem.GetNarrowPhaseQuery().CastShape(RShapeCast(ball, Vec3::sReplicate(1), RMat44::sTranslation(RVec3(center, 0, -3)), Vec3(0, 0, 6)), ShapeCastSettings(), RVec3(center, 0, 0), cast, {}, {}, filters[k]);
			}
			differ += filters[0].mIDs != filters[1].mIDs;
		}
		printf("CastShape at 32,768 m: %d of 20000 casts test other bodies on the widened tree\n", differ);
#ifdef STOCK
		CHECK(differ != 0); // Negative control
#else
		CHECK(differ == 0);
#endif
	}
	printf("PASS query_bounds_test\n");
	return 0;
}
