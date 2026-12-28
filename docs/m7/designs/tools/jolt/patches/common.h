// Shared scene code of the D7 patch prototypes. This is a kit test, not product code.
#pragma once

#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemThreadPool.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/PhysicsSettings.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/StateRecorder.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Character/CharacterVirtual.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/TaperedCapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/ConvexHullShape.h>
#include <Jolt/Physics/Collision/Shape/MeshShape.h>
#include <Jolt/Physics/Collision/Shape/StaticCompoundShape.h>
#include <Jolt/Physics/Collision/Shape/OffsetCenterOfMassShape.h>
#include <Jolt/Physics/Collision/Shape/RotatedTranslatedShape.h>
#include <Jolt/Physics/Collision/PhysicsMaterialSimple.h>
#include <Jolt/Physics/Constraints/SwingTwistConstraint.h>
#include <Jolt/Physics/SoftBody/SoftBodyCreationSettings.h>
#include <Jolt/Physics/SoftBody/SoftBodySharedSettings.h>
#include <Jolt/Physics/SoftBody/SoftBodyMotionProperties.h>
#include <Jolt/Physics/Vehicle/VehicleConstraint.h>
#include <Jolt/Physics/Vehicle/MotorcycleController.h>

#include <cinttypes>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <memory>
#include <set>
#include <tuple>
#include <vector>

using namespace JPH;

// Print the failed condition and stop: a test never continues after a failure.
#define CHECK(...) do { if (!(__VA_ARGS__)) { printf("FAILED %s:%d: %s\n", __FILE__, __LINE__, #__VA_ARGS__); fflush(stdout); _Exit(1); } } while (false)

// Counts every call that Jolt makes to its allocation functions
inline std::atomic<uint64> gAllocations { 0 };
inline void *CountAllocate(size_t inSize) { ++gAllocations; return malloc(inSize); }
inline void *CountReallocate(void *inBlock, size_t, size_t inNewSize) { ++gAllocations; return realloc(inBlock, inNewSize); }
inline void CountFree(void *inBlock) { free(inBlock); }
inline void *CountAlignedAllocate(size_t inSize, size_t inAlignment)
{
	++gAllocations;
	void *block = nullptr;
	return posix_memalign(&block, inAlignment < sizeof(void *)? sizeof(void *) : inAlignment, inSize) == 0? block : nullptr;
}

inline void PrintTrace(const char *inFormat, ...) { va_list list; va_start(list, inFormat); vfprintf(stderr, inFormat, list); va_end(list); fputc('\n', stderr); }

inline void InitJolt()
{
	Trace = PrintTrace;
	JPH_IF_ENABLE_ASSERTS(AssertFailed = [](const char *inExpression, const char *inMessage, const char *inFile, uint inLine) { printf("FAILED %s:%u: %s %s\n", inFile, inLine, inExpression, inMessage != nullptr? inMessage : ""); fflush(stdout); _Exit(1); return false; };)
	Allocate = CountAllocate;
	Reallocate = CountReallocate;
	Free = CountFree;
	AlignedAllocate = CountAlignedAllocate;
	AlignedFree = CountFree;
	Factory::sInstance = new Factory;
	RegisterTypes();
}

// FNV-1a over 8 byte words, the rest per byte
struct Digest
{
	uint64 mValue = 0xcbf29ce484222325;
	void Add(const void *inData, size_t inSize)
	{
		const uint8 *data = static_cast<const uint8 *>(inData);
		for (; inSize >= 8; data += 8, inSize -= 8)
		{
			uint64 word;
			memcpy(&word, data, 8);
			mValue = (mValue ^ word) * 0x100000001b3;
			mValue ^= mValue >> 32;
		}
		for (; inSize > 0; ++data, --inSize)
			mValue = (mValue ^ *data) * 0x100000001b3;
	}
};

// Hashes a saved state without storing it
class HashRecorder final : public StateRecorder
{
public:
	void WriteBytes(const void *inData, size_t inNumBytes) override { mDigest.Add(inData, inNumBytes); mNumBytes += inNumBytes; }
	void ReadBytes(void *, size_t) override { CHECK(false); }
	bool IsEOF() const override { return false; }
	bool IsFailed() const override { return false; }
	Digest mDigest;
	size_t mNumBytes = 0;
};

// A saved state in memory
class ByteRecorder final : public StateRecorder
{
public:
	void WriteBytes(const void *inData, size_t inNumBytes) override { const uint8 *d = static_cast<const uint8 *>(inData); mData.insert(mData.end(), d, d + inNumBytes); }
	void ReadBytes(void *outData, size_t inNumBytes) override
	{
		if (mRead + inNumBytes > mData.size()) { mFailed = true; memset(outData, 0, inNumBytes); return; }
		if (IsValidating()) mDifferent |= memcmp(outData, mData.data() + mRead, inNumBytes) != 0;
		memcpy(outData, mData.data() + mRead, inNumBytes);
		mRead += inNumBytes;
	}
	bool IsEOF() const override { return mRead >= mData.size(); }
	bool IsFailed() const override { return mFailed; }
	std::vector<uint8> mData;
	size_t mRead = 0;
	bool mFailed = false;
	bool mDifferent = false;	// When validating: a byte was not equal to the current state
};

namespace Layers { static constexpr ObjectLayer STATIC = 0, MOVING = 1; }

class BPLayers final : public BroadPhaseLayerInterface
{
public:
	uint GetNumBroadPhaseLayers() const override { return 2; }
	BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer inLayer) const override { return BroadPhaseLayer(BroadPhaseLayer::Type(inLayer)); }
};
class BPFilter final : public ObjectVsBroadPhaseLayerFilter { public: bool ShouldCollide(ObjectLayer inA, BroadPhaseLayer inB) const override { return inA == Layers::MOVING || inB == BroadPhaseLayer(1); } };
class PairFilter final : public ObjectLayerPairFilter { public: bool ShouldCollide(ObjectLayer inA, ObjectLayer inB) const override { return inA == Layers::MOVING || inB == Layers::MOVING; } };

// Temp allocator that keeps the high water mark
class PeakAllocator final : public TempAllocator
{
public:
	explicit PeakAllocator(size_t inSize) : mImpl(inSize) { }
	void *Allocate(uint inSize) override { void *p = mImpl.Allocate(inSize); mUsed += AlignUp(inSize, uint(JPH_RVECTOR_ALIGNMENT)); mPeak = max(mPeak, mUsed); return p; }
	void Free(void *inAddress, uint inSize) override { mImpl.Free(inAddress, inSize); if (inAddress != nullptr) mUsed -= AlignUp(inSize, uint(JPH_RVECTOR_ALIGNMENT)); }
	TempAllocatorImpl mImpl;
	size_t mUsed = 0, mPeak = 0;
};

struct World
{
	World(int inWorkers, uint inMaxBodies = 2048, uint inMaxPairs = 8192, uint inMaxContacts = 8192) :
		mTemp(64 << 20),
		mJobs(cMaxPhysicsJobs, cMaxPhysicsBarriers, inWorkers - 1)
	{
		mSystem.Init(inMaxBodies, 0, inMaxPairs, inMaxContacts, mBPLayers, mBPFilter, mPairFilter);
	}

	void Step(int inCollisionSteps = 1, EPhysicsUpdateError inExpected = EPhysicsUpdateError::None)
	{
		EPhysicsUpdateError error = mSystem.Update(inCollisionSteps / 60.0f, inCollisionSteps, &mTemp, &mJobs);
		CHECK(error == inExpected);
	}

	BodyID Add(const Shape *inShape, RVec3Arg inPosition, EMotionType inMotion = EMotionType::Dynamic, QuatArg inRotation = Quat::sIdentity(), float inMass = 0.0f)
	{
		BodyCreationSettings settings(inShape, inPosition, inRotation, inMotion, inMotion == EMotionType::Static? Layers::STATIC : Layers::MOVING);
		if (inMass > 0.0f)
		{
			settings.mOverrideMassProperties = EOverrideMassProperties::CalculateInertia;
			settings.mMassPropertiesOverride.mMass = inMass;
		}
		BodyID id = Bodies().CreateAndAddBody(settings, EActivation::Activate);
		CHECK(!id.IsInvalid());
		return id;
	}

	BodyInterface &Bodies() { return mSystem.GetBodyInterface(); }

	BPLayers mBPLayers;
	BPFilter mBPFilter;
	PairFilter mPairFilter;
	PeakAllocator mTemp;
	JobSystemThreadPool mJobs;
	PhysicsSystem mSystem;
};

inline uint64 StateDigest(const PhysicsSystem &inSystem, const StateRecorderFilter *inFilter = nullptr)
{
	HashRecorder recorder;
	inSystem.SaveState(recorder, EStateRecorderState::All, inFilter);
	return recorder.mDigest.mValue;
}
