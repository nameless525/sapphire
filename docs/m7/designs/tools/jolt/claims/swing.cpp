// A SwingTwist constraint has one half angle for each swing axis. An uneven range needs a turned frame.
#include "common.h"

// Degrees at which the constraint stops a body that is turned about the swing axis
static int Stop(float inFrameDegrees, float inHalfDegrees, float inTorque)
{
	ClaimWorld world(1);
	world.mSystem.SetGravity(Vec3::sZero());
	Ref<Shape> sphere = new SphereShape(0.2f);
	BodyID fixed = world.Add(sphere, RVec3(0, 5, 0), EMotionType::Static), id = world.Add(sphere, RVec3(0, 7, 0));
	Body &body = world.Get(id);
	body.SetAllowSleeping(false);
	body.GetMotionProperties()->SetAngularDamping(0.9f);
	Quat frame = Quat::sRotation(Vec3::sAxisY(), DegreesToRadians(inFrameDegrees));
	SwingTwistConstraintSettings settings;
	settings.SetEmbedded();
	settings.mSpace = EConstraintSpace::LocalToBodyCOM;
	settings.mPosition1 = RVec3(0, 2, 0);
	settings.mTwistAxis1 = frame * Vec3::sAxisX();
	settings.mPlaneAxis1 = frame * Vec3::sAxisZ();
	settings.mTwistAxis2 = Vec3::sAxisX();
	settings.mPlaneAxis2 = Vec3::sAxisZ();
	settings.mSwingType = ESwingType::Pyramid;
	settings.mPlaneHalfConeAngle = DegreesToRadians(inHalfDegrees);
	settings.mNormalHalfConeAngle = DegreesToRadians(30);
	settings.mTwistMinAngle = -DegreesToRadians(10);
	settings.mTwistMaxAngle = DegreesToRadians(10);
	world.mSystem.AddConstraint(settings.Create(world.Get(fixed), body));
	for (int i = 0; i < 600; ++i)
	{
		body.AddTorque(Vec3(0, inTorque, 0));
		world.Step();
	}
	Quat q = body.GetRotation();
	return int(std::lround(RadiansToDegrees(2.0f * std::atan2(q.GetY(), q.GetW()))));
}

int main()
{
	InitJolt();
	// The range -20 to 120 degrees: its middle is 50 and half its width is 70
	Print("swing.plain_frame_low", Stop(0, 70, -2));
	Print("swing.plain_frame_high", Stop(0, 70, 2));
	Print("swing.turned_frame_low", Stop(50, 70, -2));
	Print("swing.turned_frame_high", Stop(50, 70, 2));
	return 0;
}
