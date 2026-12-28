// Test of wheel-tie.patch: a wheel above the corner of four tiles, with each stock tester. With -DSTOCK the ground body must depend on the tree.
#include "ties.h"

int main()
{
	InitJolt();
	const char *names[] = { "ray", "sphere", "cylinder" };
	for (int tester = 0; tester < 3; ++tester)
	{
		std::set<float> lengths;
		bool level = true;
		std::set<uint32> results = ResultsOnAllTrees([&](World &ioWorld, const BodyID *) {
			BodyID id = ioWorld.Add(new BoxShape(Vec3(0.5f, 0.2f, 0.5f)), RVec3(0, 1, 0));
			VehicleConstraintSettings vehicle;
			WheelSettingsWV *wheel = new WheelSettingsWV;
			wheel->mPosition = Vec3::sZero();
			wheel->mRadius = 0.3f;
			vehicle.mWheels.push_back(wheel);
			vehicle.mController = new WheeledVehicleControllerSettings;
			Ref<VehicleConstraint> constraint;
			{
				BodyLockWrite lock(ioWorld.mSystem.GetBodyLockInterface(), id);
				constraint = new VehicleConstraint(lock.GetBody(), vehicle);
			}
			Ref<VehicleCollisionTester> testers[] = { new VehicleCollisionTesterRay(Layers::MOVING), new VehicleCollisionTesterCastSphere(Layers::MOVING, 0.05f), new VehicleCollisionTesterCastCylinder(Layers::MOVING) };
			Body *ground = nullptr;
			SubShapeID sub_shape;
			RVec3 position;
			Vec3 normal;
			float length = 0.0f;
			CHECK(testers[tester]->Collide(ioWorld.mSystem, *constraint, 0, RVec3(0, 0.6f, 0), Vec3(0, -1, 0), id, ground, sub_shape, position, normal, length));
			lengths.insert(length);
			level &= normal.IsClose(Vec3::sAxisY());
			return ground->GetID().GetIndex();
		});
		printf("%s: %d different suspension lengths, every normal up: %s\n", names[tester], int(lengths.size()), level? "yes" : "no");
#ifndef STOCK
		CHECK(level && lengths.size() == 1);
#endif
		CheckLowestWins(names[tester], results);
	}
	printf("PASS wheel_tie_test\n");
	return 0;
}
