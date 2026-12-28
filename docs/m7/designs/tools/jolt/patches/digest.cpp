// State digests over 1,000 ticks for each worker count. The scene uses every part of Jolt that a patch touches:
// a pile (one large island), a triangle mesh, chains, fast bodies with a linear cast, a soft body, a motorcycle and characters.
#include "common.h"

struct NoVehicles final : StateRecorderFilter { bool ShouldSaveConstraint(const Constraint &inConstraint) const override { return inConstraint.GetSubType() != EConstraintSubType::Vehicle; } };

static Ref<VehicleConstraint> AddMotorcycle(World &ioWorld, RVec3Arg inPosition)
{
	RefConst<Shape> shape = OffsetCenterOfMassShapeSettings(Vec3(0, -0.3f, 0), new BoxShape(Vec3(0.2f, 0.3f, 0.4f))).Create().Get();
	BodyID id = ioWorld.Add(shape, inPosition, EMotionType::Dynamic, Quat::sIdentity(), 240.0f);
	VehicleConstraintSettings vehicle;
	vehicle.mMaxPitchRollAngle = DegreesToRadians(60.0f);
	for (float z : { 0.75f, -0.75f })
	{
		WheelSettingsWV *wheel = new WheelSettingsWV;
		wheel->mPosition = Vec3(0, -0.27f, z);
		wheel->mMaxSteerAngle = z > 0? DegreesToRadians(30.0f) : 0.0f;
		wheel->mRadius = 0.31f;
		wheel->mWidth = 0.05f;
		wheel->mSuspensionMinLength = 0.3f;
		wheel->mSuspensionMaxLength = 0.5f;
		vehicle.mWheels.push_back(wheel);
	}
	MotorcycleControllerSettings *controller = new MotorcycleControllerSettings;
	vehicle.mController = controller;
	controller->mDifferentials.resize(1);
	controller->mDifferentials[0].mLeftWheel = -1;
	controller->mDifferentials[0].mRightWheel = 1;
	BodyLockWrite lock(ioWorld.mSystem.GetBodyLockInterfaceNoLock(), id);
	Ref<VehicleConstraint> constraint = new VehicleConstraint(lock.GetBody(), vehicle);
	constraint->SetVehicleCollisionTester(new VehicleCollisionTesterRay(Layers::MOVING));
	ioWorld.mSystem.AddConstraint(constraint);
	ioWorld.mSystem.AddStepListener(constraint);
	return constraint;
}

int main(int inCount, char **inArguments)
{
	const int ticks = inCount > 1? atoi(inArguments[1]) : 1000;
	InitJolt();
	for (int workers = 1; workers <= 8; ++workers)
	{
		World world(workers);

		// Ground: a wavy triangle mesh
		TriangleList triangles;
		auto vertex = [](int inX, int inZ) { return Float3(4.0f * inX, 0.4f * Sin(0.9f * inX) * Cos(0.7f * inZ), 4.0f * inZ); };
		for (int x = -16; x < 16; ++x)
			for (int z = -16; z < 16; ++z)
			{
				triangles.push_back(Triangle(vertex(x, z), vertex(x, z + 1), vertex(x + 1, z + 1)));
				triangles.push_back(Triangle(vertex(x, z), vertex(x + 1, z + 1), vertex(x + 1, z)));
			}
		world.Add(MeshShapeSettings(triangles).Create().Get(), RVec3::sZero(), EMotionType::Static);

		// Pile
		RefConst<Shape> box = new BoxShape(Vec3(0.4f, 0.3f, 0.5f)), sphere = new SphereShape(0.35f), capsule = new CapsuleShape(0.4f, 0.25f);
		StaticCompoundShapeSettings compound_settings;
		compound_settings.AddShape(Vec3(-0.5f, 0, 0), Quat::sIdentity(), new BoxShape(Vec3::sReplicate(0.25f)));
		compound_settings.AddShape(Vec3(0.5f, 0, 0), Quat::sIdentity(), new BoxShape(Vec3::sReplicate(0.25f)));
		RefConst<Shape> compound = compound_settings.Create().Get();
		const Shape *shapes[] = { box, sphere, capsule, compound };
		for (int i = 0; i < 240; ++i)
			world.Add(shapes[i % 4], RVec3((i % 6) * 0.9f + 0.05f * (i % 5), 2.0f + (i / 36) * 0.9f, ((i / 6) % 6) * 1.0f), EMotionType::Dynamic, Quat::sRotation(Vec3::sAxisY(), 0.37f * i));

		// Chains
		for (int chain = 0; chain < 6; ++chain)
		{
			BodyID previous;
			for (int link = 0; link < 8; ++link)
			{
				BodyID id = world.Add(capsule, RVec3(-10.0f + 2.0f * chain, 3.0f + 1.4f * link, -6.0f));
				if (link > 0)
				{
					SwingTwistConstraintSettings settings;
					settings.mPosition1 = settings.mPosition2 = RVec3(-10.0f + 2.0f * chain, 2.3f + 1.4f * link, -6.0f);
					settings.mTwistAxis1 = settings.mTwistAxis2 = Vec3::sAxisY();
					settings.mPlaneAxis1 = settings.mPlaneAxis2 = Vec3::sAxisX();
					settings.mNormalHalfConeAngle = settings.mPlaneHalfConeAngle = 0.6f;
					settings.mTwistMinAngle = -0.3f;
					settings.mTwistMaxAngle = 0.3f;
					world.mSystem.AddConstraint(world.Bodies().CreateConstraint(&settings, previous, id));
				}
				previous = id;
			}
		}

		// Fast bodies
		std::vector<BodyID> bullets;
		for (int i = 0; i < 8; ++i)
		{
			bullets.push_back(world.Add(new SphereShape(0.1f), RVec3(-20.0f, 1.5f + 0.3f * i, 0.6f * i)));
			world.Bodies().SetMotionQuality(bullets.back(), EMotionQuality::LinearCast);
		}

		// Soft body
		SoftBodyCreationSettings soft(SoftBodySharedSettings::sCreateCube(5, 0.3f), RVec3(8, 4, 4), Quat::sIdentity(), Layers::MOVING);
		CHECK(!world.Bodies().CreateAndAddSoftBody(soft, EActivation::Activate).IsInvalid());

		Ref<VehicleConstraint> motorcycle = AddMotorcycle(world, RVec3(20, 2, -20));

		// Characters
		std::vector<Ref<CharacterVirtual>> characters;
		Ref<CharacterVirtualSettings> character_settings = new CharacterVirtualSettings;
		character_settings->mShape = RotatedTranslatedShapeSettings(Vec3(0, 0.9f, 0), Quat::sIdentity(), new CapsuleShape(0.6f, 0.3f)).Create().Get();
		for (int i = 0; i < 8; ++i)
		{
			character_settings->mID = CharacterID(i + 1);
			characters.push_back(new CharacterVirtual(character_settings, RVec3(-3.0f + 1.5f * i, 1.0f, 9.0f), Quat::sIdentity(), 0, &world.mSystem));
		}
		world.mSystem.OptimizeBroadPhase();

		Digest digest, vehicle;
		uint64 allocations = 0;
		NoVehicles filter;
		for (int tick = 0; tick < ticks; ++tick)
		{
			if (tick % 100 == 0)
				for (BodyID id : bullets)
				{
					world.Bodies().SetPosition(id, RVec3(-20.0f, 1.0f + 0.01f * tick / 10, 0.7f * (id.GetIndex() % 8)), EActivation::Activate);
					world.Bodies().SetLinearVelocity(id, Vec3(150, 0, 5));
				}
			static_cast<MotorcycleController *>(motorcycle->GetController())->SetDriverInput(1.0f, 0.4f * Sin(0.02f * tick), 0, 0);
			world.Bodies().ActivateBody(motorcycle->GetVehicleBody()->GetID());
			for (size_t i = 0; i < characters.size(); ++i)
			{
				CharacterVirtual &c = *characters[i];
				Vec3 velocity(1.5f * Cos(0.013f * tick + i), 0, -2.0f * Sin(0.007f * tick));
				velocity.SetY(c.GetGroundState() == CharacterVirtual::EGroundState::OnGround? 0.0f : c.GetLinearVelocity().GetY() - 9.81f / 60.0f);
				c.SetLinearVelocity(velocity);
				c.ExtendedUpdate(1.0f / 60.0f, Vec3(0, -9.81f, 0), {}, { }, { }, { }, { }, world.mTemp);
			}
			uint64 before = gAllocations;
			world.Step();
			if (tick > 100)
				allocations += gAllocations - before;
			HashRecorder recorder, vehicle_recorder;
			world.mSystem.SaveState(recorder, EStateRecorderState::All, &filter);
			for (const CharacterVirtual *c : characters)
				c->SaveState(recorder);
			motorcycle->SaveState(vehicle_recorder);
			digest.Add(&recorder.mDigest.mValue, 8);
			vehicle.Add(&vehicle_recorder.mDigest.mValue, 8);
		}
		printf("W=%d ticks=%d state=%016" PRIx64 " vehicle=%016" PRIx64 "\n", workers, ticks, digest.mValue, vehicle.mValue);
		fprintf(stderr, "W=%d update allocations after tick 100: %" PRIu64 "\n", workers, allocations);
		world.mSystem.RemoveStepListener(motorcycle);
	}
	return 0;
}
