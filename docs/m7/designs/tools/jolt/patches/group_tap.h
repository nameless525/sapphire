// Prototype of the D7 bounded group impulse tap. It receives solved manifolds through group-tap.patch.
#pragma once

#include <Jolt/Physics/PhysicsSystem.h>
#include <algorithm>
#include <cmath>

JPH_NAMESPACE_BEGIN

/// Impulse of one contact point in one collision step. The witnesses are in the local space of body 1 and 2 of the native key.
struct TapRecord
{
	Float3			mWitness1;
	Float3			mWitness2;
	float			mImpulse;
	uint16			mEndpoint1;	// 0 = unused
	uint16			mEndpoint2;
};
static_assert(sizeof(TapRecord) == 32);

/// A contact between two leaves that the group wants to measure
struct TapContact
{
	SubShapeIDPair	mKey;		// As Jolt reports it: body 1 has the lowest ID
	uint16			mEndpoint1;	// Index in the endpoint table of the group, not 0
	uint16			mEndpoint2;
	uint8			mMaxPoints;	// sPointBound of the two leaves
};

class GroupTap final : public SolvedContactTap
{
public:
	static constexpr uint32	cMaxPoints = 256, cMaxSteps = 2, cHashSize = 512, cMaxContacts = 512;

	enum EError : uint32 { Overflow = 1, Duplicate = 2, NonFinite = 4, TooManySteps = 8, MoreThanBound = 16 };

	/// Admission of a group: needed > limit is a refusal
	struct Capacity { uint32 needed; uint32 limit; bool Fits() const { return needed <= limit; } };

	/// Max number of points of a pair of leaves
	static uint8			sPointBound(EShapeSubType inType1, EShapeSubType inType2)
	{
		auto bound = [](EShapeSubType inType) { return inType == EShapeSubType::Sphere? 1 : inType == EShapeSubType::Capsule || inType == EShapeSubType::TaperedCapsule? 2 : 4; };
		return uint8(min(bound(inType1), bound(inType2)));
	}

	static Capacity			sNeeded(const TapContact *inContacts, uint32 inNumContacts)
	{
		uint32 needed = 0;
		for (uint32 i = 0; i < inNumContacts; ++i)
			needed += inContacts[i].mMaxPoints;
		return { needed, cMaxPoints };
	}

	/// Builds the hash table. Changes nothing when the group is refused. inContacts must stay valid.
	Capacity				Freeze(const TapContact *inContacts, uint32 inNumContacts)
	{
		Capacity capacity = sNeeded(inContacts, inNumContacts);
		if (!capacity.Fits() || inNumContacts > cMaxContacts / 2)
			return { max(capacity.needed, inNumContacts > cMaxContacts / 2? cMaxPoints + 1 : 0), cMaxPoints };
		mContacts = inContacts;
		std::fill(std::begin(mHash), std::end(mHash), 0);
		for (uint32 i = 0; i < inNumContacts; ++i)
		{
			JPH_ASSERT(inContacts[i].mEndpoint1 != 0 && inContacts[i].mEndpoint2 != 0);
			uint32 slot = uint32(inContacts[i].mKey.GetHash()) % cHashSize;
			while (mHash[slot] != 0)
				slot = (slot + 1) % cHashSize;
			mHash[slot] = i + 1;
		}
		return capacity;
	}

	/// Call before every PhysicsSystem::Update
	void					Clear()
	{
		for (uint32 step = 0; step < cMaxSteps; ++step)
		{
			mNumPoints[step].store(0, memory_order_relaxed);
			for (atomic<uint8> &seen : mSeen[step])
				seen.store(0, memory_order_relaxed);
		}
		mErrors.store(0, memory_order_relaxed);
	}

	virtual void			OnManifoldSolved(uint32 inStep, const SubShapeIDPair &inKey, const SolvedContactPoint *inPoints, uint32 inNumPoints) override
	{
		// Contacts that the group doesn't measure
		uint32 slot = uint32(inKey.GetHash()) % cHashSize;
		while (mHash[slot] != 0 && !(mContacts[mHash[slot] - 1].mKey == inKey))
			slot = (slot + 1) % cHashSize;
		if (mHash[slot] == 0)
			return;
		uint32 index = mHash[slot] - 1;
		const TapContact &contact = mContacts[index];

		if (inStep >= cMaxSteps)
			return Fail(TooManySteps);
		if (mSeen[inStep][index].exchange(1, memory_order_relaxed) != 0)
			return Fail(Duplicate);
		if (inNumPoints > contact.mMaxPoints)
			Fail(MoreThanBound);
		uint32 begin = mNumPoints[inStep].fetch_add(inNumPoints, memory_order_relaxed);
		if (begin + inNumPoints > cMaxPoints)
			return Fail(Overflow);
		for (uint32 i = 0; i < inNumPoints; ++i)
		{
			const SolvedContactPoint &p = inPoints[i];
			mRecords[inStep][begin + i] = { p.mPosition1, p.mPosition2, p.mNonPenetrationLambda, contact.mEndpoint1, contact.mEndpoint2 };
			if (!std::isfinite(p.mNonPenetrationLambda) || !std::isfinite(Vec3(p.mPosition1).LengthSq()) || !std::isfinite(Vec3(p.mPosition2).LengthSq()))
				Fail(NonFinite);
		}
	}

	/// Call after the update. Sorts the records so that their order doesn't depend on the threads. Returns null when the draft may not be published.
	const TapRecord *		Finish(uint32 inStep, uint32 &outNumPoints)
	{
		outNumPoints = 0;
		if (mErrors.load(memory_order_relaxed) != 0)
			return nullptr;
		outNumPoints = mNumPoints[inStep].load(memory_order_relaxed);
		std::sort(mRecords[inStep], mRecords[inStep] + outNumPoints, [](const TapRecord &inLHS, const TapRecord &inRHS) {
			auto key = [](const TapRecord &inR) { return std::tie(inR.mEndpoint1, inR.mEndpoint2, inR.mWitness1.x, inR.mWitness1.y, inR.mWitness1.z, inR.mWitness2.x, inR.mWitness2.y, inR.mWitness2.z, inR.mImpulse); };
			return key(inLHS) < key(inRHS);
		});
		return mRecords[inStep];
	}

	uint32					GetErrors() const							{ return mErrors.load(memory_order_relaxed); }

private:
	void					Fail(EError inError)						{ mErrors.fetch_or(inError, memory_order_relaxed); }

	TapRecord				mRecords[cMaxSteps][cMaxPoints];			// 16,384 B
	uint32					mHash[cHashSize];							// 2,048 B, contact index + 1
	atomic<uint8>			mSeen[cMaxSteps][cMaxContacts];				// 1,024 B, one byte per contact and step
	atomic<uint32>			mNumPoints[cMaxSteps];
	atomic<uint32>			mErrors { 0 };
	const TapContact *		mContacts = nullptr;
};

JPH_NAMESPACE_END
