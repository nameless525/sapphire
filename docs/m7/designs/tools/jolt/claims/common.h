// Shared code of the claim programs. Each program prints lines of "key value". check.py compares them.
#pragma once

#include "../patches/common.h"
#include <Jolt/Physics/Constraints/FixedConstraint.h>
#include <Jolt/Physics/Constraints/PointConstraint.h>
#include <string>

inline void Print(const char *inKey, long long inValue) { printf("%s %lld\n", inKey, inValue); }
inline void Print(const char *inKey, double inValue) { printf("%s %g\n", inKey, inValue); }
inline void Print(const char *inKey, const std::string &inValue) { printf("%s %s\n", inKey, inValue.c_str()); }
template <class T> std::enable_if_t<std::is_integral_v<T>> Print(const char *inKey, T inValue) { Print(inKey, (long long)inValue); }

// FNV-1a over single bytes
inline uint64 HashBytes(const std::vector<uint8> &inData, uint64 inHash = 1469598103934665603ull)
{
	for (uint8 b : inData)
		inHash = (inHash ^ b) * 1099511628211ull;
	return inHash;
}

inline std::string Hex(uint64 inValue) { char text[17]; snprintf(text, sizeof(text), "%016" PRIx64, inValue); return text; }

class EmptyListener final : public ContactListener { };

// A floor, and on request a pile and fast spheres. The start poses come from a fixed generator.
struct ClaimWorld : World
{
	explicit ClaimWorld(int inWorkers, ContactListener *inListener = nullptr, uint inMaxContacts = 8192) : World(inWorkers, 2048, 8192, inMaxContacts)
	{
		PhysicsSettings settings = mSystem.GetPhysicsSettings();
		settings.mNumVelocitySteps = 8;
		settings.mSpeculativeContactDistance = 0.015f;
		mSystem.SetPhysicsSettings(settings);
		mSystem.SetContactListener(inListener);
		Add(new BoxShape(Vec3(60, 1, 60)), RVec3(0, -1, 0), EMotionType::Static);
	}

	void Pile(int inCount)
	{
		Ref<Shape> box = new BoxShape(Vec3::sReplicate(0.25f)), sphere = new SphereShape(0.2f);
		uint32 seed = 777;
		auto random = [&seed]() { seed = seed * 1664525u + 1013904223u; return float(seed >> 8) / float(1 << 24) - 0.5f; };
		for (int i = 0; i < inCount; ++i)
		{
			int layer = i / 16, k = i % 16;
			double x = (k % 4) * 0.6 + random() * 0.1, z = (k / 4) * 0.6 + random() * 0.1;
			float ax = random() + 0.01f, ay = random(), az = random(), angle = random();
			mPile.push_back(Add(i % 3? box : sphere, RVec3(x, 0.4 + layer * 0.6, z), EMotionType::Dynamic, Quat::sRotation(Vec3(ax, ay, az).Normalized(), angle)));
		}
	}

	void Bullets(int inCount)
	{
		Ref<Shape> sphere = new SphereShape(0.1f);
		for (int i = 0; i < inCount; ++i)
		{
			BodyCreationSettings settings(sphere, RVec3(-15 - 3 * i, 0.4 + 0.25 * (i % 5), 0.2 * (i % 9)), Quat::sIdentity(), EMotionType::Dynamic, Layers::MOVING);
			settings.mMotionQuality = EMotionQuality::LinearCast;
			settings.mLinearVelocity = Vec3(90, 0, 0);
			settings.mRestitution = 0.5f;
			settings.mGravityFactor = 0.05f;
			Bodies().CreateAndAddBody(settings, EActivation::Activate);
		}
	}

	std::vector<uint8> State(EStateRecorderState inState = EStateRecorderState::All) const { ByteRecorder r; mSystem.SaveState(r, inState); return r.mData; }
	Body &Get(BodyID inID) const { return *mSystem.GetBodyLockInterfaceNoLock().TryGetBody(inID); }

	std::vector<BodyID> mPile;
};

// Reads the contact part of a saved state. The four sizes are the claim: a stream that does not end exactly is not valid.
struct ContactStream
{
	static constexpr size_t cPair = 36, cManifold = 42, cPoint = 28, cKey = 16;
	struct Manifold { std::array<uint32, 4> mKey; const uint8 *mData; uint16 mNumPoints; };
	struct Pair { uint32 mBodyA, mBodyB; const uint8 *mPose; std::vector<Manifold> mManifolds; };

	// inData starts with the pair count
	ContactStream(const uint8 *inData, size_t inSize)
	{
		const uint8 *p = inData, *end = inData + inSize;
		auto take = [&](size_t inBytes) { const uint8 *at = p; if (size_t(end - p) < inBytes) { mValid = false; return (const uint8 *)nullptr; } p += inBytes; return at; };
		auto number = [&](auto &outValue) { if (const uint8 *at = take(sizeof(outValue))) memcpy(&outValue, at, sizeof(outValue)); };
		uint32 num_pairs = 0;
		number(num_pairs);
		for (uint32 i = 0; i < num_pairs && mValid; ++i)
		{
			Pair pair { };
			uint32 num_manifolds = 0;
			number(pair.mBodyA); number(pair.mBodyB);
			pair.mPose = take(cPair - 12);
			number(num_manifolds);
			for (uint32 j = 0; j < num_manifolds && mValid; ++j)
			{
				Manifold manifold { };
				number(manifold.mKey);
				number(manifold.mNumPoints);
				manifold.mData = take(cManifold - 18 + cPoint * manifold.mNumPoints);
				pair.mManifolds.push_back(manifold);
			}
			mPairs.push_back(pair);
		}
		uint32 num_keys = 0;
		number(num_keys);
		for (uint32 i = 0; i < num_keys && mValid; ++i)
		{
			std::array<uint32, 4> key { };
			number(key);
			mKeys.push_back(key);
		}
		mValid &= p == end;
	}

	bool mValid = true;
	std::vector<Pair> mPairs;
	std::vector<std::array<uint32, 4>> mKeys;	// Manifolds of continuous collision detection
};
