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

    // Has the next step look at every pair again. Jolt takes a pair that hasn't moved by 1 mm as it was in the last step, and
    // so goes on without a contact that it had no room for, and doesn't say so. No impulse is forgotten.
    static void sLookAgain(PhysicsSystem &system)
    {
        for (auto &pair : system.mContactManager.mCache[system.mContactManager.mCacheWriteIdx ^ 1].mCachedBodyPairs)
            Vec3::sReplicate(cLargeFloat).StoreFloat3(&pair.GetValue().mDeltaPosition);
    }
};

} // namespace JPH
