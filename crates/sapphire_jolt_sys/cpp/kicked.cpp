#include "kicked.h"

#include <Jolt/Physics/Body/BodyFilter.h>
#include <Jolt/Physics/Body/BodyLock.h>
#include <Jolt/Physics/Collision/CastResult.h>
#include <Jolt/Physics/Collision/NarrowPhaseQuery.h>
#include <Jolt/Physics/Collision/Shape/CylinderShape.h>

#include <cfloat>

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
            // By what it's in the cylinder already, and what the cylinder does in this step.
            float far = hit.mPenetrationDepth + max(0.0f, mCylinder.GetLinearVelocity().Dot(way)) * mStep;
            // Once the cylinder is over its middle there's no going past it.
            bool weigh = off.LengthSq() >= Square(mRadius);
            Stand stand;
            Met by;
            if (IsPressed(hit, way))
                by = Stop(stand, way, up, far, weigh);
            Vec3 along = way;
            if (by.body != nullptr && Clear(up, stand, along))
                by = Stop(stand, along, up, far, weigh);
            bool held = by.body != nullptr;
            if (held)
            {
                Vec3 beside = (off - off.Dot(by.off) * by.off).NormalizedOr(up.Cross(by.off));
                if (HasRoom(hit, stand, beside, up))
                    way = beside;
                else if (HasRoom(hit, stand, -beside, up))
                    way = -beside;
                else if (by.light && Stop(stand, along, up, far, false).body == nullptr)
                    held = false; // so it goes on, and shoves them along
                else
                    return;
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
    static constexpr int cWalls = 3; // that a body is taken out of, one after the other. A corner has two
    static constexpr float cHair = 1.0e-4f; // m
    // As a cosine. By less, a cylinder as wide as a character goes past having clipped a corner by under 2 cm, which is what
    // the solver leaves bodies in each other.
    static constexpr float cGlance = 0.3f;
    // Light bodies in a row that are looked through for what holds the last. What outweighs so many together is pushed as if it
    // could go, and what can't is thrown: with 8, one of nine crates at a wall went over 10 m up. Only a long row costs
    // anything.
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
            bool pushed = on.IsDynamic() && mOf.mSystem.GetDefaultLayerFilter(mOf.mCylinder.GetObjectLayer()).ShouldCollide(on.GetObjectLayer());
            return pushed == mPushed;
        }

    private:
        const Kicked &mOf;
        const Body &mBody;
        bool mPushed;
    };

    // The deepest that a shape is in something too steep to go up, and the level way out of it.
    class Inside final : public CollideShapeCollector
    {
    public:
        explicit Inside(Vec3Arg up) : mUp(up) { }

        void AddHit(const CollideShapeResult &hit) override
        {
            Vec3 into = hit.mPenetrationAxis.NormalizedOr(mUp);
            float rise = mUp.Dot(into), level = std::sqrt(max(0.0f, 1.0f - rise * rise));
            if (std::abs(rise) > cSteep)
                return;
            // In an order of its own, as First has.
            auto order = std::make_tuple(-hit.mPenetrationDepth / level, hit.mBodyID2, hit.mSubShapeID2.GetValue());
            if (mFound && mOrder <= order)
                return;
            mFound = true;
            mOrder = order;
            mOff = (rise * mUp - into) / level;
        }

        // As far as it takes to be `clear` of it.
        Vec3 Out(float clear) const { return mFound ? max(0.0f, clear - std::get<0>(mOrder)) * mOff : Vec3::sZero(); }

    private:
        Vec3 mUp, mOff = Vec3::sZero();
        std::tuple<float, BodyID, SubShapeID::Type> mOrder;
        bool mFound = false;
    };

    // How a body is asked about: so far from where it is, and scaled.
    struct Stand
    {
        Vec3 aside = Vec3::sZero();
        float scale = 1.0f;
    };

    // Stands the body a little off all that it's in and the cylinder doesn't push, turns `along` to slide on what it's hardly
    // against, and says whether it was in anything.
    //
    // A wall of boxes laid flush has their ends in it. A kick leaves a body a few centimetres in a wall, and what goes along a
    // wall is a little against it, so the body would meet the end of the next box, and it looks as if something held it along
    // the wall too. Between two walls that leave it no room it's in the one or the other, so there it's as much thinner. In
    // three things at once that takes up to half its size off it, and finds room that isn't there.
    bool Clear(Vec3Arg up, Stand &stand, Vec3 &along) const
    {
        CollideShapeSettings settings;
        settings.mMaxSeparationDistance = cClear;
        for (int i = 0;; ++i)
        {
            Inside inside(up);
            RVec3 at = mBody.GetCenterOfMassPosition() + stand.aside + cLip * up;
            mSystem.GetNarrowPhaseQueryNoLock().CollideShape(mBody.GetShape(), Vec3::sOne(), RMat44::sRotationTranslation(mBody.GetRotation(), at), settings, at, inside,
                {}, mSystem.GetDefaultLayerFilter(mBody.GetObjectLayer()), Others(*this, mBody, false));
            Vec3 out = inside.Out(cClear);
            float far = out.Length();
            if (far < cHair)
                return i > 0;
            float against = -along.Dot(out) / far;
            if (against > 0.0f && against < cAgainst)
                along = (along + against / far * out).Normalized();
            if (i == cWalls)
            {
                stand.scale = max(0.5f, 1.0f - far / mShape.GetInnerRadius());
                return true;
            }
            stand.aside += out;
        }
    }

    // What's in a body's way.
    struct Met
    {
        const Body *body = nullptr;
        float gap = 0.0f; // to it
        Vec3 off = Vec3::sZero(); // the way off it, level
        bool light = false; // the cylinder pushes it too
    };

    // What stops the body if it's pushed `far` along `way` with the light ones it shoves along, gaps and all: what the
    // cylinder doesn't push, in its way or in that of the last of them. The body is asked about as it stands, and the others
    // where they are.
    //
    // With `weigh`, light ones that weigh as much as it does stop it too. The cylinder has no mass that they could slow, so
    // it drives the first of a row at its full speed into the rest, which stand still: one of them trips, the first climbs
    // on it, and the cylinder drives it on up. What's lighter than the body gives way before that.
    Met Stop(Stand stand, Vec3Arg way, Vec3Arg up, float far, bool weigh) const
    {
        const Body *body = &mBody;
        float left = max(cNear, far), ahead = 0.0f;
        for (int i = 0; i < cRow && left > 0.0f; ++i)
        {
            Met met = Next(*body, stand, way, up, false, left);
            if (met.body != nullptr)
                return met;
            met = Next(*body, stand, way, up, true, left);
            if (met.body == nullptr)
                break;
            ahead += Mass(*met.body);
            if (weigh && ahead >= Mass(mBody))
                return met;
            left -= met.gap;
            body = met.body;
            stand = {};
        }
        return {};
    }

    // Whether the body can go all of the way it takes to clear the cylinder. By the next few centimetres alone it would swing
    // in a corner: what it went out of the corner is room to go back.
    bool HasRoom(const CollideShapeResult &hit, const Stand &stand, Vec3Arg way, Vec3Arg up) const
    {
        return Stop(stand, way, up, Aside(hit, way).mPenetrationDepth, false).body == nullptr;
    }

    static float Mass(const Body &body) { return 1.0f / body.GetMotionProperties()->GetInverseMass(); }

    // What's in the body's way within `reach` and too steep to go up, of what the cylinder pushes or doesn't.
    Met Next(const Body &body, const Stand &stand, Vec3Arg way, Vec3Arg up, bool pushed, float reach) const
    {
        ShapeCastSettings settings;
        settings.mReturnDeepestPoint = true; // for the way out of what it's in from the start
        // Of sharp shapes that touch where the sweep starts Jolt can tell no normal, and gives the sweep's own direction: a
        // wall then held a crate whichever way it was asked about, along the wall too, and the character covered it.
        settings.mUseShrunkenShapeAndConvexRadius = true;
        First first(way, cAgainst);
        RVec3 from = body.GetCenterOfMassPosition() + stand.aside + cLip * up;
        mSystem.GetNarrowPhaseQueryNoLock().CastShape(RShapeCast(body.GetShape(), Vec3::sReplicate(stand.scale), RMat44::sRotationTranslation(body.GetRotation(), from), reach * way), settings, from, first,
            {}, mSystem.GetDefaultLayerFilter(body.GetObjectLayer()), Others(*this, body, pushed));
        const ShapeCastResult *hit = first.Get();
        if (hit == nullptr)
            return {};
        Vec3 into = hit->mPenetrationAxis;
        Vec3 off = (up.Dot(into) * up - into).Normalized();
        return { mSystem.GetBodyLockInterfaceNoLock().TryGetBody(hit->mBodyID2), hit->mFraction * reach, off, pushed };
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

constexpr float cRounding = 1.0e-5f; // for what the solver rounds
constexpr float cRise = 1.0f; // m/s, about what a crate needs to tip over the next
constexpr float cWall = 0.1f; // as a cosine: what's steeper is no way up

// How fast it goes where they touch, whichever way and upward.
struct Pace
{
    float any = 0.0f;
    float up = 0.0f;
};
Pace Fastest(const Body &by, const ContactManifold &where)
{
    if (by.IsStatic())
        return {};
    Pace most { 0.0f, -FLT_MAX };
    for (uint i = 0; i < where.mRelativeContactPointsOn1.size(); ++i)
    {
        Vec3 velocity = by.GetPointVelocity(where.GetWorldSpaceContactPointOn1(i));
        most = { max(most.any, velocity.Length()), max(most.up, velocity.GetY()) };
    }
    return most;
}

} // namespace

void Kick(const PhysicsSystem &system, float step, const Body &body, const Body &cylinder, Mat44Arg body_at, Mat44Arg at, CollideShapeSettings &settings, CollideShapeCollector &to, const ShapeFilter &filter)
{
    Kicked kicked(to, system, step, body, body_at, cylinder, at);
    Deepest::sCollide(body, cylinder, body_at, at, settings, kicked, filter);
}

void Bounds::Begin(const Body &body)
{
    uint number = body.GetID().GetIndex();
    float up = body.GetLinearVelocity().GetY();
    mBounds[number] = {};
    mBounds[number].start = mBounds[number].up = up;
    mBounds[number].pile = number;
}

void Bounds::Touch(const Body &body, const Body &by, const ContactManifold &where, float restitution)
{
    if (!body.IsDynamic())
        return;
    uint number = body.GetID().GetIndex();
    Bound &bound = mBounds[number];
    Pace pace = Fastest(by, where);
    float own = body.GetLinearVelocity().Length();
    bound.speed = max(bound.speed, max(own, (1.0f + restitution) * pace.any + restitution * own));
    bool kicker = IsKicker(by);
    bound.kicked |= kicker;
    if (bound.kicked)
        const_cast<Body &>(body).GetMotionProperties()->SetMaxLinearVelocity(min(cMaxLinear, (1.0f + cRounding) * bound.speed));

    if (by.IsDynamic())
    {
        pace.up = mBounds[by.GetID().GetIndex()].start;
        Join(number, by.GetID().GetIndex());
    }
    bound.up = max(bound.up, pace.up + restitution * max(0.0f, pace.up - bound.start));
    Bound &pile = mBounds[Pile(number)];
    pile.pushed |= kicker;
    if (by.IsDynamic() || kicker)
        return;
    pile.carried = max(pile.carried, pace.up);
    float level = std::abs(where.mWorldSpaceNormal.GetY());
    if (level > cWall)
        bound.slope = max(bound.slope, std::sqrt(max(0.0f, 1.0f - level * level)));
}

void Bounds::End(Body &body)
{
    uint number = body.GetID().GetIndex();
    body.GetMotionProperties()->SetMaxLinearVelocity(cMaxLinear);
    const Bound &bound = mBounds[number], &pile = mBounds[Pile(number)];
    if (!pile.pushed)
        return;
    float most = max(max(cRise, bound.up), max(pile.carried, bound.slope * bound.speed));
    Vec3 velocity = body.GetLinearVelocity();
    if (velocity.GetY() > most)
        body.SetLinearVelocity(Vec3(velocity.GetX(), most, velocity.GetZ()));
}

uint Bounds::Pile(uint number)
{
    while (mBounds[number].pile != number)
        number = mBounds[number].pile = mBounds[mBounds[number].pile].pile;
    return number;
}

void Bounds::Join(uint one, uint other)
{
    one = Pile(one);
    other = Pile(other);
    if (one == other)
        return;
    Bound &all = mBounds[min(one, other)], &rest = mBounds[max(one, other)];
    rest.pile = min(one, other);
    all.pushed |= rest.pushed;
    all.carried = max(all.carried, rest.carried);
}
