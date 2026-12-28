// Tests of velocity-flush.patch. Without JPH_VELOCITY_FLUSH the velocities must become subnormal (negative control).
#include "common.h"

static bool IsSubnormal(float inV) { uint32 bits; memcpy(&bits, &inV, 4); return (bits & 0x7f800000) == 0 && (bits & 0x7fffff) != 0; }

int main()
{
	InitJolt();
	const float limit = 0x1.0p-52f;
	uint32 bits;
	memcpy(&bits, &limit, 4);
	CHECK(bits == 0x25800000);
#ifdef JPH_VELOCITY_FLUSH
	{
		Vec3 v = MotionProperties::sFlushVelocity(Vec3(limit, -limit, std::nextafter(limit, 0.0f)));
		CHECK(v.GetX() == limit && v.GetY() == -limit && v.GetZ() == 0.0f);
		v = MotionProperties::sFlushVelocity(Vec3(-0.0f, -1.0e-40f, std::numeric_limits<float>::infinity()));
		CHECK(!std::signbit(v.GetX()) && !std::signbit(v.GetY()) && v.GetY() == 0.0f && std::isinf(v.GetZ()));
		v = MotionProperties::sFlushVelocity(Vec3(std::nanf(""), 1, 1));
		CHECK(std::isnan(v.GetX()));
		printf("2^-52 stays, smaller values become +0, NaN and infinity stay\n");
	}
#endif
	uint64 reference = 0;
	for (int workers : { 1, 2, 3, 4, 8 })
	{
		World world(workers);
		world.mSystem.SetGravity(Vec3::sZero());
		std::vector<BodyID> ids;
		for (int i = 0; i < 20; ++i)
		{
			BodyCreationSettings settings(new BoxShape(Vec3::sReplicate(0.5f)), RVec3(5.0f * i, 0, 0), Quat::sIdentity(), EMotionType::Dynamic, Layers::MOVING);
			settings.mLinearDamping = settings.mAngularDamping = 5.0f + 0.1f * i;
			settings.mAllowSleeping = false;
			settings.mLinearVelocity = Vec3(1, -2, 3);
			settings.mAngularVelocity = Vec3(-1, 0.5f, 0.2f);
			ids.push_back(world.Bodies().CreateAndAddBody(settings, EActivation::Activate));
		}
		SoftBodyCreationSettings soft(SoftBodySharedSettings::sCreateCube(2, 1.0f), RVec3(0, 20, 0), Quat::sIdentity(), Layers::MOVING);
		soft.mLinearDamping = 20.0f;
		soft.mAllowSleeping = false;
		BodyID soft_id = world.Bodies().CreateAndAddSoftBody(soft, EActivation::Activate);
		{
			BodyLockWrite lock(world.mSystem.GetBodyLockInterface(), soft_id);
			for (SoftBodyVertex &v : static_cast<SoftBodyMotionProperties *>(lock.GetBody().GetMotionProperties())->GetVertices()) v.mVelocity = Vec3(1, 1, 1);
		}

		// One free vertex: Jolt moves it back to the local origin in every update, so its velocity decays without rounding to zero
		Ref<SoftBodySharedSettings> particle = new SoftBodySharedSettings;
		particle->mVertices.push_back(SoftBodySharedSettings::Vertex(Float3(0, 0, 0), Float3(1, -2, 3)));
		particle->Optimize();
		SoftBodyCreationSettings particle_settings(particle, RVec3(0, 40, 0), Quat::sIdentity(), Layers::MOVING);
		particle_settings.mLinearDamping = 20.0f;
		particle_settings.mAllowSleeping = false;
		BodyID particle_id = world.Bodies().CreateAndAddSoftBody(particle_settings, EActivation::Activate);

		// A rod between two fixed vertices. Its rotation rounds a decaying velocity to zero, so it starts with 1e-34 rad/s.
		Ref<SoftBodySharedSettings> rod = new SoftBodySharedSettings;
		rod->mVertices.push_back(SoftBodySharedSettings::Vertex(Float3(0, 0, -0.5f), Float3(0, 0, 0), 0.0f));
		rod->mVertices.push_back(SoftBodySharedSettings::Vertex(Float3(0, 0, 0.5f), Float3(0, 0, 0), 0.0f));
		rod->mRodStretchShearConstraints.push_back(SoftBodySharedSettings::RodStretchShear(0, 1));
		rod->mRodStretchShearConstraints[0].mBishop = Quat::sIdentity();
		rod->Optimize();
		SoftBodyCreationSettings rod_settings(rod, RVec3(0, 60, 0), Quat::sIdentity(), Layers::MOVING);
		rod_settings.mLinearDamping = 20.0f;
		rod_settings.mAllowSleeping = false;
		BodyID rod_id = world.Bodies().CreateAndAddSoftBody(rod_settings, EActivation::Activate);
		{
			// Only the saved state gives access to the velocity: it stands before the two bounding boxes of 24 B
			BodyLockWrite lock(world.mSystem.GetBodyLockInterface(), rod_id);
			ByteRecorder state;
			lock.GetBody().SaveState(state);
			Float3 velocity(0, 0, 1.0e-34f);
			memcpy(state.mData.data() + state.mData.size() - 48 - sizeof(Float3), &velocity, sizeof(Float3));
			lock.GetBody().RestoreState(state);
			CHECK(!state.mFailed && state.IsEOF() && static_cast<SoftBodyMotionProperties *>(lock.GetBody().GetMotionProperties())->GetRodAngularVelocity(0) == Vec3(velocity));
		}
		int subnormal = 0, vertex_subnormal = 0, rod_subnormal = 0, zero = 0;
		Digest digest;
		for (int tick = 0; tick < 1200; ++tick)
		{
			world.Step();
			uint64 state = StateDigest(world.mSystem);
			digest.Add(&state, 8);
			zero = 0;
			for (BodyID id : ids)
			{
				Vec3 v = world.Bodies().GetLinearVelocity(id), w = world.Bodies().GetAngularVelocity(id);
				for (int c = 0; c < 3; ++c) subnormal += IsSubnormal(v[c]) + IsSubnormal(w[c]);
				zero += v == Vec3::sZero() && w == Vec3::sZero();
			}
			auto count = [&](BodyID inID, int &ioVertices, int &ioRods) {
				BodyLockRead lock(world.mSystem.GetBodyLockInterface(), inID);
				const SoftBodyMotionProperties *mp = static_cast<const SoftBodyMotionProperties *>(lock.GetBody().GetMotionProperties());
				for (const SoftBodyVertex &v : mp->GetVertices()) for (int c = 0; c < 3; ++c) ioVertices += IsSubnormal(v.mVelocity[c]);
				for (uint r = 0; r < mp->GetSettings()->mRodStretchShearConstraints.size(); ++r) for (int c = 0; c < 3; ++c) ioRods += IsSubnormal(mp->GetRodAngularVelocity(r)[c]);
			};
			for (BodyID id : { soft_id, particle_id, rod_id }) count(id, vertex_subnormal, rod_subnormal);
		}
		if (workers == 1) reference = digest.mValue;
		CHECK(digest.mValue == reference);
		printf("W=%d: subnormal samples rigid %d, soft vertices %d, rods %d, bodies at exact zero %d of 20, digest %016" PRIx64 "\n", workers, subnormal, vertex_subnormal, rod_subnormal, zero, digest.mValue);
#ifdef JPH_VELOCITY_FLUSH
		CHECK(subnormal == 0 && vertex_subnormal == 0 && rod_subnormal == 0 && zero == 20);
#else
		CHECK(subnormal > 0 && vertex_subnormal > 0 && rod_subnormal > 0);
#endif
	}
	printf("PASS flush_test\n");
	return 0;
}
