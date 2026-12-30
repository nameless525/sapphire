#include "kicked.h"

#include <Jolt/Physics/Body/BodyFilter.h>
#include <Jolt/Physics/Body/BodyLock.h>
#include <Jolt/Physics/Collision/CastResult.h>
#include <Jolt/Physics/Collision/NarrowPhaseQuery.h>
#include <Jolt/Physics/Collision/Shape/CylinderShape.h>

using namespace JPH;

namespace {

// What a driven cylinder touches with its side or comes down on. Where two edges meet Jolt may give one point of them, high
// up or low down. Pushed there a body turns into the ground, which throws it up, so it's pushed level.
//
// Nor is it pushed where it can't go: the cylinder and what holds it would each undo what the other did until the solver
// stops, and what's left throws it. So one under the cylinder goes aside, as does one that's against a wall or a heavy
// body, to the nearer side that has room for it. One with no room on either stays, and the cylinder goes through it.
class Kicked final : public CollideShapeCollector
{
public:
    Kicked(CollideShapeCollector &to, const PhysicsSystem &system, float step, const Body &body, Mat44Arg body_at, const Body &cylinder, Mat44Arg at) :
        CollideShapeCollector(to),
        mTo(to),
        mSystem(system),
        mStep(step),
        mBody(body),
        mCylinder(cylinder),
        mShape(static_cast<const ConvexShape &>(*body.GetShape())),
        mBodyAt(body_at),
        mRadius(static_cast<const CylinderShape &>(*cylinder.GetShape()).GetRadius()),
        mHalfHeight(static_cast<const CylinderShape &>(*cylinder.GetShape()).GetHalfHeight()),
        mAt(at)
    {
    }

    void AddHit(const CollideShapeResult &hit) override
    {
        Vec3 up = mAt.GetAxisY(), axis = hit.mPenetrationAxis.NormalizedOr(Vec3::sZero());
        float down = up.Dot(axis);
        Vec3 off = mBodyAt.GetTranslation() - mAt.GetTranslation();
        // Touched by its top alone it would be tipped into the ground.
        bool under = down >= cLevel || up.Dot(off) < -mHalfHeight;
        if (!under && down <= -cLevel)
            mTo.AddHit(hit); // it's on the cylinder
        else
        {
            off -= up.Dot(off) * up;
            // What it's hardly to one side of doesn't say which side is the nearest.
            Vec3 way = (down < cUnder ? down * up - axis : off).NormalizedOr(mAt.GetAxisX());
            Met wall;
            bool held = IsPressed(hit, way) && IsHeld(way, up, wall);
            if (held)
            {
                way = (off - off.Dot(wall.off) * wall.off).NormalizedOr(up.Cross(wall.off));
                if (!HasRoom(hit, way, up, wall))
                {
                    way = -way;
                    if (!HasRoom(hit, way, up, wall))
                        return;
                }
            }
            if (under || held)
                mTo.AddHit(Aside(hit, way));
            else
                mTo.AddHit(Level(hit, up, axis));
        }
        if (mTo.ShouldEarlyOut())
            ForceEarlyOut();
    }

private:
    // How far the way out is down, as a cosine.
    static constexpr float cLevel = 0.05f;
    static constexpr float cUnder = 0.7f;
    static constexpr float cNear = 0.05f; // m, that are looked through at least
    static constexpr float cAgainst = 0.4f; // as a cosine: off a wall that's met more askew it slides
    static constexpr float cLip = 0.02f; // m. A lower one is slid over, as LevelGround has it
    static constexpr float cStrip = 0.01f; // m
    static constexpr float cClear = 0.002f; // m, off a wall, or a sweep along it would brush it
    // As a cosine. By less, a cylinder as wide as a character goes past having clipped a corner by under 2 cm, which is what
    // the solver leaves bodies in each other.
    static constexpr float cGlance = 0.3f;
    // Light bodies in a row that are looked through for what holds the last. A longer row is pushed as if it could go, and
    // what can't is thrown: with 8, one of nine crates at a wall went over 10 m up. Only a long row costs anything.
    static constexpr int cRow = 32;

    // Whether the cylinder drives the body along `way` in this step, or is in it already. Jolt also tells of one that's near.
    // One that's only brushed past needs no way out, and would be taken along.
    bool IsPressed(const CollideShapeResult &hit, Vec3Arg way) const
    {
        Vec3 velocity = mCylinder.GetLinearVelocity();
        float into = velocity.Dot(way);
        return hit.mPenetrationDepth > mSystem.GetPhysicsSettings().mPenetrationSlop
            || (into > cGlance * velocity.Length() && hit.mPenetrationDepth + into * mStep > 0.0f);
    }

    // What else is about `body`: what the cylinder pushes itself, or what it doesn't, which is a static, a body whose groups
    // don't meet its own and another cylinder.
    class Others final : public BodyFilter
    {
    public:
        Others(const Kicked &of, const Body &body, bool pushed) : mOf(of), mBody(body), mPushed(pushed) { }

        bool ShouldCollide(const BodyID &id) const override { return id != mBody.GetID() && id != mOf.mBody.GetID() && id != mOf.mCylinder.GetID(); }

        bool ShouldCollideLocked(const Body &on) const override
        {
            bool pushed = !on.IsStatic() && mOf.mSystem.GetDefaultLayerFilter(mOf.mCylinder.GetObjectLayer()).ShouldCollide(on.GetObjectLayer());
            return pushed == mPushed;
        }

    private:
        const Kicked &mOf;
        const Body &mBody;
        bool mPushed;
    };

    // What's in a body's way.
    struct Met
    {
        const Body *body = nullptr;
        float gap = 0.0f; // to it
        float depth = 0.0f; // of the body that's asked about, in it from the start
        Vec3 off = Vec3::sZero(); // the way off it, level
    };

    // Whether what the cylinder doesn't push is in the body's way, or in that of the light ones before it.
    bool IsHeld(Vec3Arg way, Vec3Arg up, Met &wall) const
    {
        const Body *body = &mBody;
        for (int i = 0; i < cRow && body != nullptr; ++i)
        {
            wall = Next(*body, Vec3::sZero(), way, up, false, cNear);
            if (wall.body != nullptr)
            {
                // It's the wall of the last in the row.
                if (i > 0)
                    wall.depth = 0.0f;
                return true;
            }
            body = Next(*body, Vec3::sZero(), way, up, true, cNear).body;
        }
        return false;
    }

    // Whether the body can go all of the way it takes to clear the cylinder, with the light ones it shoves along. By the next
    // few centimetres alone it would swing in a corner: what it went out of the corner is room to go back.
    //
    // It's asked from outside the wall that holds it. A kick leaves a body a few centimetres in a wall, and where that's of
    // boxes laid flush, the end of the next one would be in its way.
    bool HasRoom(const CollideShapeResult &hit, Vec3Arg way, Vec3Arg up, const Met &wall) const
    {
        const Body *body = &mBody;
        Vec3 from = (max(0.0f, wall.depth) + cClear) * wall.off;
        float left = max(cNear, Aside(hit, way).mPenetrationDepth);
        for (int i = 0; i < cRow && body != nullptr && left > 0.0f; ++i)
        {
            if (Next(*body, from, way, up, false, left).body != nullptr)
                return false;
            Met next = Next(*body, from, way, up, true, left);
            body = next.body;
            left -= next.gap;
            from = Vec3::sZero();
        }
        return true;
    }

    // What's in the body's way within `reach` and too steep to go up, of what the cylinder pushes or doesn't, asked from `aside`
    // of where the body is.
    Met Next(const Body &body, Vec3Arg aside, Vec3Arg way, Vec3Arg up, bool pushed, float reach) const
    {
        ShapeCastSettings settings;
        settings.mReturnDeepestPoint = true; // for the way out of what it's in from the start
        // Of sharp shapes that touch where the sweep starts Jolt can tell no normal, and gives the sweep's own direction: a
        // wall then held a crate whichever way it was asked about, along the wall too, and the character covered it.
        settings.mUseShrunkenShapeAndConvexRadius = true;
        First first(way, cAgainst);
        RVec3 from = body.GetCenterOfMassPosition() + aside + cLip * up;
        mSystem.GetNarrowPhaseQueryNoLock().CastShape(RShapeCast(body.GetShape(), Vec3::sOne(), RMat44::sRotationTranslation(body.GetRotation(), from), reach * way), settings, from, first,
            {}, mSystem.GetDefaultLayerFilter(body.GetObjectLayer()), Others(*this, body, pushed));
        const ShapeCastResult *hit = first.Get();
        if (hit == nullptr)
            return {};
        Vec3 into = hit->mPenetrationAxis;
        Vec3 off = (up.Dot(into) * up - into).Normalized();
        float depth = hit->mFraction == 0.0f ? hit->mPenetrationDepth : 0.0f;
        return { mSystem.GetBodyLockInterfaceNoLock().TryGetBody(hit->mBodyID2), hit->mFraction * reach, depth, off };
    }

    // As far over the body's middle as under it, all along its side, so that it isn't tipped. A round one has no side, and
    // is touched at its middle.
    CollideShapeResult Level(const CollideShapeResult &hit, Vec3Arg up, Vec3Arg axis) const
    {
        ConvexShape::SupportBuffer buffer;
        const ConvexShape::Support *support = mShape.GetSupportFunction(ConvexShape::ESupportMode::ExcludeConvexRadius, buffer, Vec3::sOne());
        Vec3 side = up.Dot(mBodyAt.Multiply3x3(support->GetSupport(mBodyAt.Multiply3x3Transposed(up)))) * up;
        Vec3 by = up.Dot(mBodyAt.GetTranslation() - hit.mContactPointOn1) * up;
        CollideShapeResult out = hit;
        out.mContactPointOn1 += by;
        out.mContactPointOn2 += by;
        out.mShape1Face = CollideShapeResult::Face({ out.mContactPointOn1 - side, out.mContactPointOn1 + side });
        // Jolt makes nothing of two edges, so the cylinder's is a strip.
        Vec3 wide = cStrip * axis.Cross(up);
        out.mShape2Face = CollideShapeResult::Face({ out.mContactPointOn2 - wide - side, out.mContactPointOn2 + wide - side, out.mContactPointOn2 + wide + side, out.mContactPointOn2 - wide + side });
        return out;
    }

    // Level with its middle, so that it isn't turned.
    CollideShapeResult Aside(const CollideShapeResult &hit, Vec3Arg way) const
    {
        ConvexShape::SupportBuffer buffer;
        const ConvexShape::Support *support = mShape.GetSupportFunction(ConvexShape::ESupportMode::IncludeConvexRadius, buffer, Vec3::sOne());
        Vec3 nearest = mBodyAt * support->GetSupport(mBodyAt.Multiply3x3Transposed(-way));
        CollideShapeResult out = hit;
        out.mPenetrationAxis = -way;
        out.mPenetrationDepth = mRadius - way.Dot(nearest - mAt.GetTranslation());
        out.mContactPointOn1 = mBodyAt.GetTranslation() - way.Dot(mBodyAt.GetTranslation() - nearest) * way;
        out.mContactPointOn2 = out.mContactPointOn1 + out.mPenetrationDepth * way;
        out.mShape1Face.clear();
        out.mShape2Face.clear();
        return out;
    }

    CollideShapeCollector &mTo;
    const PhysicsSystem &mSystem;
    float mStep;
    const Body &mBody, &mCylinder;
    const ConvexShape &mShape;
    Mat44 mBodyAt;
    float mRadius, mHalfHeight;
    Mat44 mAt;
};

constexpr float cHair = 1.0e-5f; // for what the solver rounds

// How fast it goes where they touch.
float Fastest(const Body &by, const ContactManifold &where)
{
    float most = 0.0f;
    if (!by.IsStatic())
        for (uint i = 0; i < where.mRelativeContactPointsOn1.size(); ++i)
            most = max(most, by.GetPointVelocity(where.GetWorldSpaceContactPointOn1(i)).Length());
    return most;
}

} // namespace

void Kick(const PhysicsSystem &system, float step, const Body &body, const Body &cylinder, Mat44Arg body_at, Mat44Arg at, CollideShapeSettings &settings, CollideShapeCollector &to, const ShapeFilter &filter)
{
    Kicked kicked(to, system, step, body, body_at, cylinder, at);
    Deepest::sCollide(body, cylinder, body_at, at, settings, kicked, filter);
}

void Bounds::Touch(const Body &body, const Body &by, const ContactManifold &where, float restitution)
{
    if (!body.IsDynamic())
        return;
    Bound &bound = mBounds[body.GetID().GetIndex()];
    float own = body.GetLinearVelocity().Length();
    bound.speed = max(bound.speed, max(own, (1.0f + restitution) * Fastest(by, where) + restitution * own));
    bound.pushed |= IsKicker(by);
    if (bound.pushed)
        const_cast<Body &>(body).GetMotionProperties()->SetMaxLinearVelocity(min(cMaxLinear, (1.0f + cHair) * bound.speed));
}

void Bounds::Lift(Body &body)
{
    mBounds[body.GetID().GetIndex()] = {};
    body.GetMotionProperties()->SetMaxLinearVelocity(cMaxLinear);
}
