// Reads what Jolt keeps to itself.
#pragma once

#include <Jolt/Jolt.h>

#include <Jolt/Physics/PhysicsSystem.h>

namespace JPH {

// Jolt's headers name it a friend (patches/crush-load.patch).
class SapphireStateVisitor
{
public:
    // Calls `visit(a, b, points)` for each pair of bodies that Jolt had contacts for in the last step, `a` the lower ID, in
    // no order that means anything. `points(each)` then calls `each(normal, on_a, on_b, impulse)` for each point, always in
    // the same order: the way `b` is pushed in its own space, the point on either body in that one's space, and N s.
    //
    // A swept hit isn't among them in the step it was swept in. In a step that overflowed an impulse may be an older one.
    template <class Visit>
    static void sPairs(PhysicsSystem &system, Visit visit)
    {
        using Manager = ContactConstraintManager;
        Manager::ManifoldCache &last = system.mContactManager.mCache[system.mContactManager.mCacheWriteIdx ^ 1];
        for (Manager::BPKeyValue &pair : last.mCachedBodyPairs)
        {
            auto points = [&](auto each) {
                for (uint32 handle = pair.GetValue().mFirstCachedManifold; handle != Manager::ManifoldMap::cInvalidHandle;)
                {
                    const Manager::CachedManifold &manifold = last.FromHandle(handle)->GetValue();
                    Vec3 normal = Vec3::sLoadFloat3Unsafe(manifold.mContactNormal);
                    for (uint i = 0; i < manifold.mNumContactPoints; ++i)
                    {
                        const Manager::CachedContactPoint &point = manifold.mContactPoints[i];
                        each(normal, Vec3(point.mPosition1), Vec3(point.mPosition2), point.mNonPenetrationLambda);
                    }
                    handle = manifold.mNextWithSameBodyPair;
                }
            };
            visit(pair.GetKey().mBodyA, pair.GetKey().mBodyB, points);
        }
    }

    // Adds up the last step's pairs of bodies, also of those that came near and didn't touch, and their pairs of surfaces.
    static void sCount(PhysicsSystem &system, uint32 &pairs, uint32 &surfaces)
    {
        using Manager = ContactConstraintManager;
        Manager::ManifoldCache &last = system.mContactManager.mCache[system.mContactManager.mCacheWriteIdx ^ 1];
        for (Manager::BPKeyValue &pair : last.mCachedBodyPairs)
        {
            ++pairs;
            for (uint32 handle = pair.GetValue().mFirstCachedManifold; handle != Manager::ManifoldMap::cInvalidHandle;
                 handle = last.FromHandle(handle)->GetValue().mNextWithSameBodyPair)
                ++surfaces;
        }
    }

    // Has the next step look at every pair again. Jolt takes a pair that hasn't moved by 1 mm as it was in the last step, and
    // so goes on without a contact that it had no room for, and doesn't say so. No impulse is forgotten.
    static void sLookAgain(PhysicsSystem &system)
    {
        for (auto &pair : system.mContactManager.mCache[system.mContactManager.mCacheWriteIdx ^ 1].mCachedBodyPairs)
            LookAgain(pair);
    }

    // Forgets how hard `body`, the lower of any pair, pushed with each part of its shape that `is_other` says is another now,
    // and has the next step look at all its pairs again.
    template <class IsOther>
    static void sForget(PhysicsSystem &system, BodyID body, IsOther is_other)
    {
        using Manager = ContactConstraintManager;
        Manager::ManifoldCache &last = system.mContactManager.mCache[system.mContactManager.mCacheWriteIdx ^ 1];
        for (Manager::BPKeyValue &pair : last.mCachedBodyPairs)
        {
            if (pair.GetKey().mBodyA != body)
                continue;
            for (uint32 handle = pair.GetValue().mFirstCachedManifold; handle != Manager::ManifoldMap::cInvalidHandle;)
            {
                const Manager::MKeyValue *met = last.FromHandle(handle);
                Manager::CachedManifold &manifold = const_cast<Manager::CachedManifold &>(met->GetValue());
                const SubShapeIDPair &between = met->GetKey();
                if (is_other(between.GetBody1ID() == body ? between.GetSubShapeID1() : between.GetSubShapeID2()))
                {
                    manifold.mNumContactPoints = 0;
                    manifold.mFrictionLambda[0] = manifold.mFrictionLambda[1] = manifold.mAngularFrictionLambda = 0.0f;
                }
                handle = manifold.mNextWithSameBodyPair;
            }
            LookAgain(pair);
        }
    }

private:
    static void LookAgain(ContactConstraintManager::BPKeyValue &pair) { Vec3::sReplicate(cLargeFloat).StoreFloat3(&pair.GetValue().mDeltaPosition); }
};

} // namespace JPH
