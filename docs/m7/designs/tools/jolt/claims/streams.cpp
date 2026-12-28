// Bytes that each saveable object writes
#include "common.h"
#include <Jolt/Physics/Constraints/ConeConstraint.h>
#include <Jolt/Physics/Constraints/DistanceConstraint.h>
#include <Jolt/Physics/Constraints/HingeConstraint.h>
#include <Jolt/Physics/Constraints/SixDOFConstraint.h>
#include <Jolt/Physics/Constraints/SliderConstraint.h>
#include <Jolt/Physics/Vehicle/WheeledVehicleController.h>

template <class T> static size_t Saved(const T &inObject) { ByteRecorder r; inObject.SaveState(r); return r.mData.size(); }

int main()
{
	InitJolt();
	ClaimWorld world(1);
	Print("stream.global", world.State(EStateRecorderState::Global).size());
	Print("stream.no_contacts", world.State(EStateRecorderState::Contacts).size());

	Ref<Shape> box = new BoxShape(Vec3::sReplicate(0.5f));
	Body &a = world.Get(world.Add(box, RVec3(0, 5, 0))), &b = world.Get(world.Add(box, RVec3(2, 5, 0)));
	Body &wall = world.Get(world.Add(box, RVec3(20, 5, 0), EMotionType::Static));
	Print("stream.static_body", Saved(wall));
	Print("stream.moving_body", Saved(a));

	// The sleep test is what differs after its values were overwritten
	ByteRecorder before, after;
	a.SaveState(before);
	MotionProperties &motion = *a.GetMotionProperties();
	auto invert = [](void *ioData, size_t inSize) { for (size_t i = 0; i < inSize; ++i) static_cast<uint8 *>(ioData)[i] ^= 0xff; };
	invert(&motion.mSleepTestOffset, sizeof(motion.mSleepTestOffset));
	invert(static_cast<void *>(motion.mSleepTestSpheres), sizeof(motion.mSleepTestSpheres));
	invert(&motion.mSleepTestTimer, sizeof(motion.mSleepTestTimer));
	motion.mAllowSleeping = !motion.mAllowSleeping;
	a.SaveState(after);
	size_t differ = 0, first = before.mData.size();
	for (size_t i = 0; i < before.mData.size(); ++i)
		if (before.mData[i] != after.mData[i]) { ++differ; first = min(first, i); }
	motion.mAllowSleeping = true;
	a.ResetSleepTimer();
	Print("stream.sleep_test", differ);
	Print("stream.sleep_test_offset", first);

	auto constraint = [&](const char *inKey, const TwoBodyConstraintSettings &inSettings) { Ref<TwoBodyConstraint> c = inSettings.Create(a, b); Print(inKey, Saved(*c)); };
	{ FixedConstraintSettings s; s.SetEmbedded(); s.mAutoDetectPoint = true; constraint("stream.fixed", s); }
	{ PointConstraintSettings s; s.SetEmbedded(); constraint("stream.point", s); }
	{ DistanceConstraintSettings s; s.SetEmbedded(); constraint("stream.distance", s); }
	{ HingeConstraintSettings s; s.SetEmbedded(); constraint("stream.hinge", s); }
	{ SliderConstraintSettings s; s.SetEmbedded(); s.mAutoDetectPoint = true; constraint("stream.slider", s); }
	{ ConeConstraintSettings s; s.SetEmbedded(); constraint("stream.cone", s); }
	{ SwingTwistConstraintSettings s; s.SetEmbedded(); constraint("stream.swing_twist", s); }
	{ SixDOFConstraintSettings s; s.SetEmbedded(); constraint("stream.six_dof", s); }
	for (bool motorcycle : { false, true })
	{
		VehicleConstraintSettings s;
		s.SetEmbedded();
		for (int i = 0; i < (motorcycle? 2 : 4); ++i)
			s.mWheels.push_back(new WheelSettingsWV);
		WheeledVehicleControllerSettings *controller = motorcycle? new MotorcycleControllerSettings : new WheeledVehicleControllerSettings;
		controller->mDifferentials.resize(1);
		controller->mDifferentials[0].mLeftWheel = 0;
		controller->mDifferentials[0].mRightWheel = 1;
		s.mController = controller;
		Ref<VehicleConstraint> vehicle = new VehicleConstraint(a, s);
		Print(motorcycle? "stream.motorcycle" : "stream.vehicle_4_wheels", Saved(*vehicle));
	}

	CharacterVirtualSettings s;
	s.SetEmbedded();
	s.mShape = new CapsuleShape(0.6f, 0.3f);
	Ref<CharacterVirtual> character = new CharacterVirtual(&s, RVec3(-20, 0.9f, 0), Quat::sIdentity(), 0, &world.mSystem);
	size_t empty = Saved(*character);
	Print("stream.character", empty);
	character->RefreshContacts({ }, { }, { }, { }, world.mTemp);
	CHECK(character->GetActiveContacts().size() == 1 && character->GetActiveContacts()[0].mHadCollision);
	Print("stream.character_contact", Saved(*character) - empty);
	return 0;
}
