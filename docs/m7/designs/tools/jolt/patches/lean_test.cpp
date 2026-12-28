// Test of lean-state.patch: a restored motorcycle must continue like the original. With -DSTOCK the result must differ.
#include "common.h"

int main()
{
	InitJolt();
	uint64 reference = 0;
	for (int workers : { 1, 2, 3, 4, 8 })
	{
		World world(workers);
		StaticCompoundShapeSettings floor;
		for (int x = 0; x < 8; ++x)
			for (int z = 0; z < 8; ++z)
			{
				Ref<BoxShape> tile = new BoxShape(Vec3(10, 0.5f, 10));
				floor.AddShape(Vec3(20.0f * x - 70, -0.5f, 20.0f * z - 70), Quat::sIdentity(), tile);
			}
		world.Add(floor.Create().Get(), RVec3::sZero(), EMotionType::Static);
		BodyID id = world.Add(OffsetCenterOfMassShapeSettings(Vec3(0, -0.3f, 0), new BoxShape(Vec3(0.2f, 0.3f, 0.4f))).Create().Get(), RVec3(0, 0.8f, 0), EMotionType::Dynamic, Quat::sIdentity(), 240.0f);
		VehicleConstraintSettings vehicle;
		vehicle.mMaxPitchRollAngle = DegreesToRadians(60.0f);
		for (float z : { 0.75f, -0.75f })
		{
			WheelSettingsWV *wheel = new WheelSettingsWV;
			wheel->mPosition = Vec3(0, -0.27f, z);
			wheel->mMaxSteerAngle = z > 0? DegreesToRadians(30.0f) : 0.0f;
			wheel->mRadius = 0.31f;
			wheel->mWidth = 0.05f;
			vehicle.mWheels.push_back(wheel);
		}
		MotorcycleControllerSettings *controller = new MotorcycleControllerSettings;
		vehicle.mController = controller;
		controller->mLeanSpringIntegrationCoefficient = 500.0f;	// 0 by default, then the integral has no effect
		controller->mDifferentials.resize(1);
		controller->mDifferentials[0].mLeftWheel = -1;
		controller->mDifferentials[0].mRightWheel = 1;
		Ref<VehicleConstraint> constraint;
		{
			BodyLockWrite lock(world.mSystem.GetBodyLockInterface(), id);
			constraint = new VehicleConstraint(lock.GetBody(), vehicle);
		}
		constraint->SetVehicleCollisionTester(new VehicleCollisionTesterRay(Layers::MOVING));
		world.mSystem.AddConstraint(constraint);
		world.mSystem.AddStepListener(constraint);

		auto drive = [&](int inFrom, int inTo) {
			Digest digest;
			for (int tick = inFrom; tick < inTo; ++tick)
			{
				static_cast<MotorcycleController *>(constraint->GetController())->SetDriverInput(1.0f, tick < 60? 0.0f : 0.5f * Sin(0.03f * tick), 0, 0);
				world.Bodies().ActivateBody(id);
				world.Step();
				uint64 state = StateDigest(world.mSystem);
				digest.Add(&state, 8);
			}
			return digest.mValue;
		};
		drive(0, 150);
		ByteRecorder saved;
		world.mSystem.SaveState(saved);
		SubShapeID wheel_sub_shape = constraint->GetWheel(0)->GetContactSubShapeID();
		uint64 first = drive(150, 350);
		CHECK((world.Bodies().GetRotation(id) * Vec3::sAxisY()).GetY() > 0.3f);
		CHECK(world.mSystem.RestoreState(saved));
		bool path = constraint->GetWheel(0)->GetContactSubShapeID() == wheel_sub_shape;
		uint64 second = drive(150, 350);
		printf("W=%d: wheel path after a restore %s, replay of 200 ticks %s (%016" PRIx64 " / %016" PRIx64 ")\n", workers, path? "equal" : "stale", first == second? "equal" : "different", first, second);
#ifdef STOCK
		CHECK(first != second && !path); // Negative control
#else
		CHECK(first == second && path);
		if (workers == 1) reference = first;
		CHECK(first == reference);
#endif
		world.mSystem.RemoveStepListener(constraint);
	}
	(void)reference;
	printf("PASS lean_test\n");
	return 0;
}
