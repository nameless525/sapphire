// What a world's parts (library.h) share: how they put right what Jolt's solver is given.
#pragma once

#include <Jolt/Jolt.h>

#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/ManifoldBetweenTwoFaces.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/StateRecorder.h>

#include <algorithm>
#include <cstring>

// A fixed number of things that never move.
template <class T>
class Row
{
public:
    explicit Row(JPH::uint count) : mThings(new T[count]), mCount(count) { }
    ~Row() { delete[] mThings; }
    Row(const Row &) = delete;
    Row &operator=(const Row &) = delete;

    JPH::uint size() const { return mCount; }
    T *begin() const { return mThings; }
    T *end() const { return mThings + mCount; }
    T &operator[](JPH::uint i) const { return mThings[i]; }

private:
    T *mThings;
    JPH::uint mCount;
};

// Jolt finds where two bodies touch by clipping their faces against each other. For a body across a box's edge neither
// face is what touches: the points it leaves may be apart, however deep the body is, and nothing pushes it out. Without
// the faces Jolt takes the deepest point alone.
class Deepest final : public JPH::CollideShapeCollector
{
public:
    explicit Deepest(JPH::CollideShapeCollector &to) : JPH::CollideShapeCollector(to), mTo(to) { }
    void AddHit(const JPH::CollideShapeResult &hit) override
    {
        JPH::ContactPoints on1, on2;
        JPH::ManifoldBetweenTwoFaces(hit.mContactPointOn1, hit.mContactPointOn2, hit.mPenetrationAxis, cFar, hit.mShape1Face, hit.mShape2Face, on1, on2);
        JPH::Vec3 axis = hit.mPenetrationAxis.NormalizedOr(JPH::Vec3::sZero());
        float deepest = -cFar;
        for (JPH::uint i = 0; i < on1.size(); ++i)
            deepest = std::max(deepest, axis.Dot(on1[i] - on2[i]));
        if (deepest >= hit.mPenetrationDepth - cMissed)
            mTo.AddHit(hit);
        else
        {
            JPH::CollideShapeResult point = hit;
            point.mShape1Face.clear();
            point.mShape2Face.clear();
            mTo.AddHit(point);
        }
        if (mTo.ShouldEarlyOut())
            ForceEarlyOut();
    }

    static void sCollide(const JPH::Body &a, const JPH::Body &b, JPH::Mat44Arg at_a, JPH::Mat44Arg at_b, JPH::CollideShapeSettings &settings, JPH::CollideShapeCollector &to, const JPH::ShapeFilter &filter)
    {
        Deepest deepest(to);
        JPH::PhysicsSystem::sDefaultSimCollideBodyVsBody(a, b, at_a, at_b, settings, deepest, filter);
    }

private:
    static constexpr float cFar = 1.0f;
    static constexpr float cMissed = 1.0e-3f;
    JPH::CollideShapeCollector &mTo;
};

// A saved state with no contacts and, with `Global`, no step before it, which is how a world begins.
class Nothing final : public JPH::StateRecorder
{
public:
    explicit Nothing(JPH::EStateRecorderState has) : mHas(has) { }
    void WriteBytes(const void *, size_t) override { }
    void ReadBytes(void *data, size_t size) override
    {
        std::memset(data, 0, size);
        if (!mBegan)
        {
            JPH_ASSERT(size == sizeof(JPH::EStateRecorderState));
            std::memcpy(data, &mHas, sizeof(mHas));
        }
        mBegan = true;
    }
    bool IsEOF() const override { return false; }
    bool IsFailed() const override { return false; }

private:
    JPH::EStateRecorderState mHas;
    bool mBegan = false;
};
