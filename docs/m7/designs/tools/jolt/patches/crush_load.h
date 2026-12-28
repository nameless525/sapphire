// Prototype of the D7 CrushLoad16 read. It needs crush-load.patch, which adds three friend declarations and no code to Jolt.
#pragma once

#include <Jolt/Physics/PhysicsSystem.h>
#include <algorithm>
#include <cmath>

struct CrushLoad16
{
	JPH::uint32	mBodySlot;
	JPH::uint32	mBodyGen;
	float		mNormalImpulse;	// N s
	JPH::uint16	mContactPoints;	// Stays at 65,535 when there are more
	JPH::uint16	mFlags;			// Bit 0: more than 65,535 points
};
static_assert(sizeof(CrushLoad16) == 16 && offsetof(CrushLoad16, mNormalImpulse) == 8 && offsetof(CrushLoad16, mContactPoints) == 12 && offsetof(CrushLoad16, mFlags) == 14);

JPH_NAMESPACE_BEGIN

/// Reads the contact cache of the last update. Call it after PhysicsSystem::Update has returned. Never changes the system.
class SapphireStateVisitor
{
public:
	/// One manifold of one destructible body
	struct Entry
	{
		uint32			mSlot;
		uint32			mGen;
		uint32			mBody1;
		uint32			mBody2;
		uint32			mSubShape1;
		uint32			mSubShape2;
		uint32			mManifold;
	};

	enum class EResult { Success, ScratchTooSmall };

	/// Turn a sum into a record, false when the sum is not finite
	static bool			sMakeRecord(uint32 inSlot, uint32 inGen, double inSum, uint64 inNumPoints, CrushLoad16 &outRecord)
	{
		outRecord = { inSlot, inGen, float(inSum), uint16(min<uint64>(inNumPoints, 0xffff)), uint16(inNumPoints > 0xffff? 1 : 0) };
		return std::isfinite(outRecord.mNormalImpulse);
	}

	/// @param inGetBody bool (const Body &inBody, uint32 &outSlot, uint32 &outGen), returns true for a destructible body
	/// @param ioScratch Needs one entry for every manifold of every destructible body, two when both bodies are destructible
	/// @param ioCursor Only changes on success
	template <class GetBody>
	static EResult		sReadCrushLoads(const PhysicsSystem &inSystem, const GetBody &inGetBody, uint32 inCap, uint32 &ioCursor, Entry *ioScratch, uint32 inScratchSize, CrushLoad16 *outRecords, uint32 &outNumRecords, uint32 &ioNumErrors)
	{
		using Manager = ContactConstraintManager;
		const Manager &manager = inSystem.mContactManager;
		const Manager::ManifoldCache &cache = manager.mCache[manager.mCacheWriteIdx ^ 1];
		const BodyLockInterfaceNoLock &bodies = inSystem.GetBodyLockInterfaceNoLock();
		outNumRecords = 0;

		// Find the manifolds. LockFreeHashMap has no const iterator, the map is not changed.
		uint32 num_entries = 0;
		for (const Manager::BPKeyValue &pair : const_cast<Manager::BodyPairMap &>(cache.mCachedBodyPairs))
		{
			if (pair.GetValue().mFirstCachedManifold == Manager::ManifoldMap::cInvalidHandle)
				continue;
			const Body *body[] = { bodies.TryGetBody(pair.GetKey().mBodyA), bodies.TryGetBody(pair.GetKey().mBodyB) };
			if (body[0] == nullptr || body[1] == nullptr || body[0]->IsSensor() || body[1]->IsSensor())
				continue;
			for (const Body *b : body)
			{
				uint32 slot, gen;
				if (!inGetBody(*b, slot, gen))
					continue;
				for (uint32 handle = pair.GetValue().mFirstCachedManifold; handle != Manager::ManifoldMap::cInvalidHandle; )
				{
					const Manager::MKeyValue *kv = cache.FromHandle(handle);
					if (num_entries == inScratchSize)
						return EResult::ScratchTooSmall;
					const SubShapeIDPair &key = kv->GetKey();
					ioScratch[num_entries++] = { slot, gen, key.GetBody1ID().GetIndexAndSequenceNumber(), key.GetBody2ID().GetIndexAndSequenceNumber(), key.GetSubShapeID1().GetValue(), key.GetSubShapeID2().GetValue(), handle };
					handle = kv->GetValue().mNextWithSameBodyPair;
				}
			}
		}

		// The order of the cache depends on the threads, the order of the IDs doesn't
		std::sort(ioScratch, ioScratch + num_entries, [](const Entry &inLHS, const Entry &inRHS) {
			return std::tie(inLHS.mSlot, inLHS.mBody1, inLHS.mBody2, inLHS.mSubShape1, inLHS.mSubShape2) < std::tie(inRHS.mSlot, inRHS.mBody1, inRHS.mBody2, inRHS.mSubShape1, inRHS.mSubShape2);
		});
		uint32 num_candidates = 0, start = num_entries;
		for (uint32 i = 0; i < num_entries; ++i)
			if (i == 0 || ioScratch[i].mSlot != ioScratch[i - 1].mSlot)
			{
				++num_candidates;
				if (start == num_entries && ioScratch[i].mSlot >= ioCursor)
					start = i;
			}
		bool all = num_candidates <= inCap;
		if (all || start == num_entries)
			start = 0;

		uint32 last_slot = 0;
		for (uint32 n = 0, i = start; n < min(num_candidates, inCap); ++n)
		{
			double sum = 0.0;
			uint64 num_points = 0;
			uint32 first = i;
			for (; i < num_entries && ioScratch[i].mSlot == ioScratch[first].mSlot; ++i)
			{
				const Manager::CachedManifold &manifold = cache.FromHandle(ioScratch[i].mManifold)->GetValue();
				for (uint32 p = 0; p < manifold.mNumContactPoints; ++p)
					sum += double(manifold.mContactPoints[p].mNonPenetrationLambda);
				num_points += manifold.mNumContactPoints;
			}
			last_slot = ioScratch[first].mSlot;
			if (sMakeRecord(last_slot, ioScratch[first].mGen, sum, num_points, outRecords[outNumRecords]))
				++outNumRecords;
			else
				++ioNumErrors;
			if (i == num_entries)
				i = 0;
		}
		if (!all)
			ioCursor = last_slot + 1;
		return EResult::Success;
	}
};

JPH_NAMESPACE_END
