// A world's solids. Every body is made with the world and stays, out of Jolt's trees while its number isn't used, so
// that putting one in or taking it out makes and frees nothing, and its number is always Jolt's own for it.

#include "library.h"

#include "field.h"
#include "ground.h"
#include "solids.h"
#include "solver.h"

#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Body/BodyLock.h>
#include <Jolt/Physics/Collision/CastResult.h>
#include <Jolt/Physics/Collision/ContactListener.h>
#include <Jolt/Physics/Collision/NarrowPhaseQuery.h>
#include <Jolt/Physics/Collision/RayCast.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/ShapeCast.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/PhysicsUpdateContext.h>

#include <algorithm>
#include <cfloat>
#include <cmath>
#include <tuple>
#include <utility>

using namespace JPH;

// src/solids.rs holds its own to the same sizes.
static_assert(sizeof(SjSolid) == 88);
static_assert(sizeof(SjMoved) == 72);
static_assert(sizeof(SjRoom) == 12);

namespace {

// ---- Values

template <class T, size_t N>
bool Within(const T (&values)[N], T limit)
{
    for (T value : values)
        if (!(std::abs(value) <= limit)) // so that NaN fails too
            return false;
    return true;
}

bool IsFrom(float value, float least, float most) { return value >= least && value <= most; }

constexpr float cMaxAway = 1.0e6f;

Vec3 Load(const float (&v)[3]) { return Vec3(v[0], v[1], v[2]); }
Quat Turn(const float (&q)[4]) { return Quat(q[0], q[1], q[2], q[3]).Normalized(); }
bool IsTurn(const float (&q)[4])
{
    return Within(q, 1.1f) && std::abs(Vec4(q[0], q[1], q[2], q[3]).LengthSq() - 1.0f) <= 1.0e-3f;
}

bool IsPose(const SjPose &pose) { return Within(pose.position, double(cMaxAway)) && IsTurn(pose.rotation); }

bool IsValid(const SjEntry &entry) { return Within(entry.place.position, cMaxAway) && IsTurn(entry.place.rotation); }

bool IsValid(const SjSolid &solid)
{
    if ((solid.motion != SJ_DYNAMIC && solid.motion != SJ_KINEMATIC) || !Within(solid.size, SJ_MAX_SOLID_SIZE))
        return false;
    bool mass = solid.motion == SJ_DYNAMIC ? IsFrom(solid.mass, 0.1f, 1.0e6f) : solid.mass == 0.0f;
    // A cylinder has as many sizes as a capsule.
    bool size = IsSize(solid.shape == SJ_CYLINDER ? SJ_CAPSULE : solid.shape, solid.size);
    return mass && size && IsPose(solid.pose) && IsFrom(solid.friction, 0.0f, 100.0f)
        && IsFrom(solid.restitution, 0.0f, 1.0f) && IsFrom(solid.linear_damping, 0.0f, 100.0f)
        && IsFrom(solid.angular_damping, 0.0f, 100.0f);
}

// ---- The solids

constexpr uint32 cEveryGroup = ~uint32(0);
// How near a body is to one that changes when it may lie on it: more than the 2 cm Jolt finds contacts over.
constexpr float cNear = 0.05f;
// How far off a static a body's middle is held.
constexpr float cOff = 1.0e-3f;

// A body that slides over a surface of triangles catches on the seams: the shortest way out of the next triangle may be
// back over its edge. So a triangle that's met on its face goes first, and one met elsewhere counts only if the corners
// it's met at belong to none before it, the deepest first. It's Jolt's InternalEdgeRemovingCollector, but for the room,
// which Jolt takes from the heap for a body wide enough: here it's fixed, and past it a seam may be felt. That's a flat
// box over 40 of the surface's squares wide.
//
// Two bodies' triangles never meet here: LevelGround has the seam between two meshes, or two boxes. A field is a cell of a
// terrain, and its rim is taken for ground that goes on.
struct Seams
{
    static constexpr uint cMaxCorners = 2048;
    static constexpr uint cMaxLater = 512;

    Vec3 corners[cMaxCorners];
    CollideShapeResult later[cMaxLater];
};

// What a collision has of its world, by a body's user data.
struct Around
{
    const PhysicsSystem &system;
    float step; // s, that the world is going on
    Seams seams;
};

// The first thing that a shape meets on its way and doesn't already leave. With `against`, a cosine, only what's too steep
// to go up and that much against the way.
class First final : public CastShapeCollector
{
public:
    explicit First(Vec3Arg way, float against = 0.0f) : mWay(way), mAgainst(against) { }

    void AddHit(const ShapeCastResult &hit) override
    {
        Vec3 into = hit.mPenetrationAxis.NormalizedOr(Vec3::sZero());
        if (into.Dot(mWay) <= mAgainst || (mAgainst > 0.0f && std::abs(into.GetY()) > cSteep))
            return;
        // In an order of its own, since the trees' isn't the same every time.
        auto order = [](const ShapeCastResult &of) { return std::make_tuple(of.GetEarlyOutFraction(), of.mBodyID2, of.mSubShapeID2.GetValue()); };
        if (!mFound || order(hit) < order(mHit))
            mHit = hit;
        mFound = true;
    }

    const ShapeCastResult *Get() const { return mFound ? &mHit : nullptr; }

private:
    static constexpr float cSteep = 0.7f; // about 45 degrees. No steeper, since a crate leans on the kerb it tips over
    Vec3 mWay;
    float mAgainst;
    ShapeCastResult mHit;
    bool mFound = false;
};

// What a driven cylinder touches with its side or comes down on. Where two edges meet Jolt may give one point of them, high
// up or low down. Pushed there a body turns into the ground, which throws it up, so it's pushed level.
//
// Nor is it pushed where it can't go: the cylinder and what holds it would each undo what the other did until the solver
// stops, and what's left throws it. So one under the cylinder goes aside, as does one that's against a wall or a heavy
// body, to the nearer side that has room for it. One with no room on either stays, and the cylinder goes through it.
class Kicked final : public CollideShapeCollector
{
public:
    Kicked(CollideShapeCollector &to, const Around &around, const Body &body, Mat44Arg body_at, const Body &cylinder, Mat44Arg at) :
        CollideShapeCollector(to),
        mTo(to),
        mSystem(around.system),
        mStep(around.step),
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

class Smooth final : public CollideShapeCollector
{
public:
    Smooth(CollideShapeCollector &to, Seams &seams, const Shape &body, Mat44Arg body_at, const Shape &on, Mat44Arg at) :
        CollideShapeCollector(to),
        mTo(to),
        mSeams(seams),
        mBody(static_cast<const ConvexShape &>(body)),
        mBodyAt(body_at),
        mField(on.GetSubType() == EShapeSubType::User1 ? static_cast<const Field *>(&on) : nullptr),
        mToField(at.InversedRotationTranslation())
    {
    }

    void AddHit(const CollideShapeResult &hit) override
    {
        const CollideShapeResult::Face &face = hit.mShape2Face;
        Vec3 normal = face.size() < 3 ? Vec3::sZero() : (face[1] - face[0]).Cross(face[2] - face[0]);
        float product = normal.Length() * hit.mPenetrationAxis.Length();
        // How far it pushes the body toward the front, as a cosine. A sliver has none.
        float front = product < 1.0e-12f ? 1.0f : -normal.Dot(hit.mPenetrationAxis) / product;
        if (front > 0.999848f) // within a degree of its face
        {
            Pass(hit);
            return;
        }
        if (front < cSideways)
        {
            normal = normal.Normalized();
            CollideShapeResult out = OutTheFront(hit, normal);
            if (IsThrough(face, normal, out))
            {
                Pass(out);
                return;
            }
        }
        if (front < -cSideways)
            return;
        if (mLater == Seams::cMaxLater)
            Flush();
        mSeams.later[mLater++] = hit;
    }

    // What was met elsewhere than on its face.
    void Flush()
    {
        uint16 order[Seams::cMaxLater];
        for (uint i = 0; i < mLater; ++i)
            order[i] = uint16(i);
        std::sort(order, order + mLater, [this](uint16 a, uint16 b) {
            const CollideShapeResult &one = mSeams.later[a], &other = mSeams.later[b];
            return one.mPenetrationDepth != other.mPenetrationDepth ? one.mPenetrationDepth > other.mPenetrationDepth : a < b;
        });
        for (uint i = 0; i < mLater; ++i)
        {
            CollideShapeResult &hit = mSeams.later[order[i]];
            const CollideShapeResult::Face &face = hit.mShape2Face;
            auto [from, to] = MetAt(hit);
            if (IsKnown(face[from]) && IsKnown(face[to]))
            {
                Remember(hit);
                continue;
            }
            if (mField != nullptr && mField->IsOnRim(mToField * face[from], mToField * face[to]))
                hit.mPenetrationAxis = (face[2] - face[0]).Cross(face[1] - face[0]); // into its face
            Pass(hit);
        }
        mLater = 0;
    }

    static void sCollide(const Body &a, const Body &b, Mat44Arg at_a, Mat44Arg at_b, CollideShapeSettings &settings, CollideShapeCollector &to, const ShapeFilter &filter)
    {
        // `a` is one that falls, and so convex: Jolt hands over the one that moves more freely first.
        Around &around = *reinterpret_cast<Around *>(uintptr_t(a.GetUserData()));
        if (b.IsKinematic() && b.GetShape()->GetSubType() == EShapeSubType::Cylinder)
        {
            Kicked kicked(to, around, a, at_a, b, at_b);
            Deepest::sCollide(a, b, at_a, at_b, settings, kicked, filter);
            return;
        }
        if (b.GetShape()->GetType() == EShapeType::Convex)
        {
            Deepest::sCollide(a, b, at_a, at_b, settings, to, filter);
            return;
        }
        Deepest deepest(to);
        Smooth smooth(deepest, around.seams, *a.GetShape(), at_a, *b.GetShape(), at_b);
        settings.mActiveEdgeMode = EActiveEdgeMode::CollideWithAll;
        CollisionDispatch::sCollideShapeVsShape(a.GetShape(), b.GetShape(), Vec3::sOne(), Vec3::sOne(), at_a, at_b, SubShapeIDCreator(), SubShapeIDCreator(), settings, smooth, filter);
        smooth.Flush();
    }

private:
    static constexpr float cSame = 1.0e-4f; // m between two corners that are one
    static constexpr float cSideways = 0.1f;

    // A body that's part way through a surface is still in front of it by its middle (Solids::HoldUp). Of one triangle
    // the shortest way out may be past its edge, into the next, or back through it, and two triangles would hold the body
    // between them. The one it went through, which is where the line from its middle to its deepest point crosses the
    // surface, pushes it out the front, and none pushes it back. A body that only leans on a triangle's edge has gone
    // through none.
    bool IsThrough(const CollideShapeResult::Face &face, Vec3Arg normal, const CollideShapeResult &out) const
    {
        Vec3 middle = mBodyAt.GetTranslation();
        float over = normal.Dot(middle - face[0]);
        if (over < 0.0f || out.mPenetrationDepth <= 0.0f)
            return false;
        Vec3 crossing = middle + over / (over + out.mPenetrationDepth) * (out.mContactPointOn1 - middle);
        for (uint i = 0; i < face.size(); ++i)
            if (normal.Cross(face[(i + 1) % face.size()] - face[i]).Dot(crossing - face[i]) < 0.0f)
                return false;
        return true;
    }

    CollideShapeResult OutTheFront(const CollideShapeResult &hit, Vec3Arg normal) const
    {
        ConvexShape::SupportBuffer buffer;
        const ConvexShape::Support *support = mBody.GetSupportFunction(ConvexShape::ESupportMode::IncludeConvexRadius, buffer, Vec3::sOne());
        CollideShapeResult out = hit;
        out.mPenetrationAxis = -normal;
        out.mContactPointOn1 = mBodyAt * support->GetSupport(mBodyAt.Multiply3x3Transposed(-normal));
        out.mPenetrationDepth = normal.Dot(hit.mShape2Face[0] - out.mContactPointOn1);
        out.mContactPointOn2 = out.mContactPointOn1 + out.mPenetrationDepth * normal;
        out.mShape1Face.clear(); // so that its deepest point is where they touch
        return out;
    }

    bool IsKnown(Vec3Arg corner) const
    {
        for (uint i = 0; i < mCorners; ++i)
            if (corner.IsClose(mSeams.corners[i], cSame * cSame))
                return true;
        return false;
    }

    // The corners of the edge a face is met at, or one of them twice.
    static std::pair<uint, uint> MetAt(const CollideShapeResult &hit)
    {
        const CollideShapeResult::Face &face = hit.mShape2Face;
        std::pair<uint, uint> met { 0, 0 };
        float nearest = FLT_MAX;
        for (uint i = 0; i < face.size(); ++i)
        {
            uint next = (i + 1) % face.size();
            Vec3 start = face[i] - hit.mContactPointOn2, edge = face[next] - face[i];
            float length = edge.Length(), along = length > 0.0f ? -start.Dot(edge) / length : 0.0f;
            // By a length, and not by a share of the edge: rounding moves a touch on a body metres wide by more than that.
            bool at_start = along < cSame, at_end = !at_start && along > length - cSame;
            float distance = (start + (at_start ? 0.0f : at_end ? 1.0f : along / length) * edge).LengthSq();
            if (distance < nearest)
            {
                nearest = distance;
                met = { at_end ? next : i, at_start ? i : next };
            }
        }
        return met;
    }

    void Remember(const CollideShapeResult &hit)
    {
        for (const Vec3 &corner : hit.mShape2Face)
            if (mCorners < Seams::cMaxCorners && !IsKnown(corner))
                mSeams.corners[mCorners++] = corner;
    }

    void Pass(const CollideShapeResult &hit)
    {
        mTo.AddHit(hit);
        Remember(hit);
        if (mTo.ShouldEarlyOut())
            ForceEarlyOut();
    }

    CollideShapeCollector &mTo;
    Seams &mSeams;
    const ConvexShape &mBody;
    Mat44 mBodyAt;
    const Field *mField; // what it's met on, if that's one
    Mat44 mToField;
    uint mCorners = 0;
    uint mLater = 0;
};

// The first thing on a ray.
class Nearest final : public CastRayCollector
{
public:
    void AddHit(const RayCastResult &hit) override
    {
        // In an order of its own, as First has.
        auto order = [](const RayCastResult &of) { return std::make_tuple(of.mFraction, of.mBodyID, of.mSubShapeID2.GetValue()); };
        if (mHit.mBodyID.IsInvalid() || order(hit) < order(mHit))
            mHit = hit;
    }

    const RayCastResult *Get() const { return mHit.mBodyID.IsInvalid() ? nullptr : &mHit; }

private:
    RayCastResult mHit;
};

// Smooth sees one static at a time, so where two lie flush a body meets the edge of the next. A touch that leans is let
// go if the ground goes on level under it, from one static to another, and nothing stands on it there. On a wall of them
// it's still felt, and sometimes down a ramp.
//
// A ray meets nothing of a Field, so the seam between one and another kind of static is still felt. Between two fields
// it isn't (Smooth::Flush).
class LevelGround
{
public:
    explicit LevelGround(const PhysicsSystem &system) : mSystem(system) { }

    ValidateResult Validate(const Body &body, const Body &on, RVec3Arg base, const CollideShapeResult &hit) const
    {
        if (!on.IsStatic() || hit.mPenetrationDepth > cDeep)
            return ValidateResult::AcceptContact;
        Vec3 out = -hit.mPenetrationAxis.Normalized();
        Vec3 aside(out.GetX(), 0.0f, out.GetZ());
        if (aside.LengthSq() < cUpright * cUpright || out.GetY() < -0.1f)
            return ValidateResult::AcceptContact;
        // Turned a little, since a ray along an edge between two triangles of a mesh can pass between them.
        aside = cAside * (aside + 0.1f * Vec3(-aside.GetZ(), 0.0f, aside.GetX())).Normalized();
        RVec3 at = base + hit.mContactPointOn2;
        Ground here, there;
        if (!Find(body, at + aside, here) || !Find(body, at - aside, there))
            return ValidateResult::AcceptContact;
        if (max(here.height, there.height) < -cClear)
            return ValidateResult::AcceptContact; // it touches what stands on the ground
        bool level = here.on != there.on && std::abs(here.height - there.height) <= cStep && here.normal.Dot(there.normal) >= cSameFace;
        if (!level || out.Dot(here.normal) >= cOnFace || out.Dot(there.normal) >= cOnFace)
            return ValidateResult::AcceptContact;
        // Just over the ground and the touch, so that a thin wall or a sill on the seam is met.
        float over = max(0.0f, max(here.height, there.height)) + cClear;
        RayCastResult stands;
        return Cast(body, at + aside + Vec3(0.0f, over, 0.0f), -2.0f * aside, stands) ? ValidateResult::AcceptContact : ValidateResult::RejectContact;
    }

private:
    static constexpr float cAside = 0.002f; // m to either side of the touch. A narrower crack isn't seen
    static constexpr float cReach = 0.04f; // m over it and under it
    static constexpr float cStep = 0.02f; // m. A lower lip is slid over: at 6 m/s one of 1 cm would throw a crate 23 cm up
    static constexpr float cClear = 0.005f;
    static constexpr float cDeep = 0.05f; // a body that's further in needs all that holds it
    static constexpr float cUpright = 0.02f; // about a degree
    static constexpr float cSameFace = 0.998135f; // 3.5 degrees, under twice cOnFace's
    static constexpr float cOnFace = 0.9995f; // about two, from the ground that holds it up

    struct Ground
    {
        BodyID on;
        float height; // from the touch
        Vec3 normal;
    };

    // Of the statics that `body` meets.
    bool Cast(const Body &body, RVec3Arg from, Vec3Arg way, RayCastResult &out) const
    {
        Nearest nearest;
        mSystem.GetNarrowPhaseQueryNoLock().CastRay(RRayCast(from, way), RayCastSettings(), nearest,
            SpecifiedBroadPhaseLayerFilter(BroadPhaseLayer(cTreeStatic)), mSystem.GetDefaultLayerFilter(body.GetObjectLayer()));
        if (nearest.Get() == nullptr)
            return false;
        out = *nearest.Get();
        return true;
    }

    // False too if the ray begins inside something.
    bool Find(const Body &body, RVec3Arg at, Ground &out) const
    {
        RVec3 from = at + Vec3(0.0f, cReach, 0.0f);
        Vec3 way(0.0f, -2.0f * cReach, 0.0f);
        RayCastResult hit;
        if (!Cast(body, from, way, hit) || hit.mFraction <= 0.0f)
            return false;
        const Body *on = mSystem.GetBodyLockInterfaceNoLock().TryGetBody(hit.mBodyID);
        out = { hit.mBodyID, cReach - 2.0f * cReach * hit.mFraction, on->GetWorldSpaceSurfaceNormal(hit.mSubShapeID2, from + hit.mFraction * way) };
        return true;
    }

    const PhysicsSystem &mSystem;
};

// Between a driven cylinder and a kerb or a wall the solver makes speed out of nothing: each undoes what the other did until
// it stops, and what's left throws the body between them. So a step leaves a body that a cylinder touches no faster than the
// fastest of all that touch it was, or than it was itself. That's the bound Jolt holds every body to once it has solved a
// step's velocities and before it moves anything by them, so there's no speed to take back after.
//
// Its own spin doesn't count: the solver makes that out of nothing too, and at the next kerb it would come back as speed.
class Bounds
{
public:
    explicit Bounds(uint numbers) : mBounds(numbers) { }

    // Jolt has two bodies touch once gravity has pulled them and before it solves their velocities, or, for one that's swept,
    // before it solves the touch it's swept to. Of all a body's touches the largest counts, whatever their order.
    void Touch(const Body &body, const Body &by, const ContactManifold &where, float restitution)
    {
        if (!body.IsDynamic())
            return;
        Bound &bound = mBounds[body.GetID().GetIndex()];
        float own = body.GetLinearVelocity().Length();
        bound.speed = max(bound.speed, max(own, (1.0f + restitution) * Fastest(by, where) + restitution * own));
        bound.pushed |= by.IsKinematic() && by.GetShape()->GetSubType() == EShapeSubType::Cylinder;
        if (bound.pushed)
            const_cast<Body &>(body).GetMotionProperties()->SetMaxLinearVelocity(min(cMaxLinear, (1.0f + cHair) * bound.speed));
    }

    // Between steps a body goes as fast as it's told to.
    void Lift(Body &body)
    {
        mBounds[body.GetID().GetIndex()] = {};
        body.GetMotionProperties()->SetMaxLinearVelocity(cMaxLinear);
    }

private:
    static constexpr float cHair = 1.0e-5f; // for what the solver rounds

    struct Bound
    {
        JPH_OVERRIDE_NEW_DELETE

        float speed = 0.0f; // m/s, of the fastest that touches it
        bool pushed = false; // by a cylinder
    };

    // How fast it goes where they touch.
    static float Fastest(const Body &by, const ContactManifold &where)
    {
        float most = 0.0f;
        if (!by.IsStatic())
            for (uint i = 0; i < where.mRelativeContactPointsOn1.size(); ++i)
                most = max(most, by.GetPointVelocity(where.GetWorldSpaceContactPointOn1(i)).Length());
        return most;
    }

    Row<Bound> mBounds; // of each solid in this step, by its number. The statics' go unused
};

// What Jolt asks and tells about a world's contacts.
class Contacts final : public ContactListener
{
public:
    Contacts(const PhysicsSystem &system, uint numbers) : mLevel(system), mBounds(numbers) { }

    // Jolt hands over the body with the lower number first, and a static's is over that of every solid that falls.
    ValidateResult OnContactValidate(const Body &body, const Body &on, RVec3Arg base, const CollideShapeResult &hit) override
    {
        return mLevel.Validate(body, on, base, hit);
    }
    void OnContactAdded(const Body &one, const Body &other, const ContactManifold &where, ContactSettings &settings) override
    {
        mBounds.Touch(one, other, where, settings.mCombinedRestitution);
        mBounds.Touch(other, one, where, settings.mCombinedRestitution);
    }
    void OnContactPersisted(const Body &one, const Body &other, const ContactManifold &where, ContactSettings &settings) override
    {
        OnContactAdded(one, other, where, settings);
    }

    void OnStepped(Body &body) { mBounds.Lift(body); }

private:
    LevelGround mLevel;
    Bounds mBounds;
};

const Shape *MakeShape(Placed &in, const SjSolid &from)
{
    Vec3 size = Load(from.size);
    return from.shape == SJ_BOX    ? static_cast<const Shape *>(in.Make<BoxShape>(size, min(cDefaultConvexRadius, 0.5f * size.ReduceMin())))
        : from.shape == SJ_SPHERE  ? in.Make<SphereShape>(size.GetX())
        : from.shape == SJ_CAPSULE ? in.Make<CapsuleShape>(size.GetX(), size.GetY())
                                   : in.Make<CylinderShape>(size.GetX(), size.GetY(), min(cDefaultConvexRadius, 0.5f * min(size.GetX(), size.GetY())));
}

// Its mass, spread through it. False for one too small for Jolt to turn.
bool Weigh(const Shape &shape, float kilograms, MassProperties &out)
{
    out = shape.GetMassProperties();
    out.ScaleToMass(kilograms);
    // As MotionProperties::SetMassProperties asks, which takes the inertia of a sphere of 1 m radius instead.
    Mat44 rotation;
    Vec3 inertia;
    return out.DecomposePrincipalMomentsOfInertia(rotation, inertia) && !inertia.IsNearZero();
}

struct Solid
{
    JPH_OVERRIDE_NEW_DELETE

    Body *body = nullptr;
    Placed shape;
    RVec3 was = RVec3::sZero(); // where the last step left it
    SjSolid from = {}; // for the state's bytes, but for the pose, which is Jolt's
    bool in = false;
    bool taken = false; // out since the last step
    bool untold = false; // it's been awake since sj_solids_moved last told of it asleep
};

class Solids final : public WorldPart
{
public:
    Solids(WorldView &world, const SjRoom &room, const SjEntry *statics, uint32 static_count) :
        WorldPart(EKind::Solids),
        mSystem(world.System()),
        mBodies(world.System().GetBodyInterfaceNoLock()),
        mFalling(room.falling),
        mSolids(room.falling + room.driven),
        mContacts(world.System(), room.first_static + static_count + room.driven)
    {
        mStandIn.SetEmbedded();
        mTable.first_static = room.first_static;
        mTable.past_statics = room.first_static + static_count;
        mTable.groups.resize(size_t(mTable.past_statics) + room.driven);
        world.SetGroups(&mTable);
        world.Reserve(StepMemory());

        PhysicsSettings settings = mSystem.GetPhysicsSettings();
        // It parts a large pile's contacts between threads, by the order they were found in. A step has one thread.
        settings.mUseLargeIslandSplitter = false;
        mSystem.SetPhysicsSettings(settings);
        mSystem.SetSimCollideBodyVsBody(&Smooth::sCollide);
        mSystem.SetContactListener(&mContacts);

        for (uint i = 0; i < mSolids.size(); ++i)
        {
            BodyCreationSettings empty(&mStandIn, RVec3::sZero(), Quat::sIdentity(), EMotionType::Dynamic, ObjectLayer(Number(i)));
            // Jolt sweeps only one that goes further in a step than it's thick, and one that's kinematic not at all.
            empty.mMotionQuality = EMotionQuality::LinearCast;
            empty.mMaxLinearVelocity = cMaxLinear;
            empty.mMaxAngularVelocity = cMaxAngular;
            empty.mUserData = uint64(reinterpret_cast<uintptr_t>(&mAround));
            mSolids[i].body = Make(empty);
        }

        Array<BodyID> ids;
        ids.reserve(static_count);
        mStatics.reserve(static_count);
        for (uint i = 0; i < static_count; ++i)
        {
            const SjEntry &entry = statics[i];
            uint32 number = mTable.first_static + i;
            mTable.groups[number] = { entry.memberships, cEveryGroup };
            BodyCreationSettings still(ShapeOf(entry.shape), RVec3(Load(entry.place.position)), Turn(entry.place.rotation), EMotionType::Static, ObjectLayer(number));
            still.mFriction = SJ_STATIC_FRICTION;
            Body *body = Make(still);
            mStatics.push_back(body);
            ids.push_back(body->GetID());
        }
        if (static_count != 0)
            mBodies.AddBodiesFinalize(ids.data(), int(static_count), mBodies.AddBodiesPrepare(ids.data(), int(static_count)), EActivation::DontActivate);
        mSystem.OptimizeBroadPhase();
    }

    ~Solids() override
    {
        for (Solid &solid : mSolids)
            Drop(solid.body);
        for (Body *body : mStatics)
            Drop(body);
    }

    uint Count() const { return mSolids.size(); }
    uint StaticCount() const { return uint(mStatics.size()); }
    // Where a solid of this number goes. A static's number, and one that's no body's, has no such place.
    Solid *At(uint32 number)
    {
        if (number < mFalling)
            return &mSolids[number];
        return number >= mTable.past_statics && number < mTable.groups.size() ? &mSolids[mFalling + (number - mTable.past_statics)] : nullptr;
    }
    Solid *Find(uint32 number)
    {
        Solid *solid = At(number);
        return solid != nullptr && solid->in ? solid : nullptr;
    }

    void SetStatic(uint32 number, const SjEntry &entry)
    {
        Body &body = *mStatics[number];
        AABox was = body.GetWorldSpaceBounds();
        mBodies.RemoveBody(body.GetID());
        body.SetShapeInternal(ShapeOf(entry.shape), false);
        mTable.groups[mTable.first_static + number].memberships = entry.memberships;
        Add(body, RVec3(Load(entry.place.position)), Turn(entry.place.rotation), EActivation::DontActivate);
        mBodies.InvalidateContactCache(body.GetID());
        WakeNear(was);
        WakeNear(body.GetWorldSpaceBounds());
    }

    SjStatus Put(Solid &solid, const SjSolid &from)
    {
        if (solid.in)
            return SJ_TAKEN;
        // Its number would be over the statics': see Contacts.
        if (from.motion == SJ_DYNAMIC && solid.body->GetObjectLayer() >= mTable.past_statics)
            return SJ_BAD_BODY;
        const Shape *shape = MakeShape(solid.shape, from);
        bool falls = from.motion == SJ_DYNAMIC;
        Body &body = *solid.body;
        MotionProperties &motion = *body.GetMotionProperties();
        if (falls)
        {
            MassProperties mass;
            if (!Weigh(*shape, from.mass, mass))
            {
                solid.shape.Clear();
                return SJ_INVALID_VALUE;
            }
            motion.SetMassProperties(EAllowedDOFs::All, mass);
        }
        body.SetMotionType(falls ? EMotionType::Dynamic : EMotionType::Kinematic);
        body.SetShapeInternal(shape, false);
        body.SetFriction(from.friction);
        body.SetRestitution(from.restitution);
        motion.SetLinearDamping(from.linear_damping);
        motion.SetAngularDamping(from.angular_damping);
        mTable.groups[body.GetObjectLayer()] = { from.memberships, from.filter };
        // Jolt knows a contact by the numbers of its bodies, and would begin the next step with what held the one before.
        if (solid.taken)
            mBodies.InvalidateContactCache(body.GetID());
        solid.from = from;
        solid.from.pose = {};
        solid.was = RVec3(from.pose.position[0], from.pose.position[1], from.pose.position[2]);
        solid.in = true;
        solid.untold = true;
        Add(body, RVec3(from.pose.position[0], from.pose.position[1], from.pose.position[2]), Turn(from.pose.rotation),
            falls ? EActivation::Activate : EActivation::DontActivate);
        WakeNear(body.GetWorldSpaceBounds());
        return SJ_OK;
    }

    void Take(Solid &solid)
    {
        AABox was = solid.body->GetWorldSpaceBounds();
        mBodies.RemoveBody(solid.body->GetID()); // and stops it
        solid.body->SetShapeInternal(&mStandIn, false);
        solid.shape.Clear();
        solid.in = false;
        solid.taken = true;
        WakeNear(was);
    }

    // Jolt asks the table for every pair in every step, so no contact of before outlives the change.
    void SetGroups(Solid &solid, uint32 memberships, uint32 filter)
    {
        mTable.groups[solid.body->GetObjectLayer()] = { memberships, filter };
        solid.from.memberships = memberships;
        solid.from.filter = filter;
        WakeNear(solid.body->GetWorldSpaceBounds());
    }

    void Push(Solid &solid, Vec3Arg impulse, RVec3Arg point) { mBodies.AddImpulse(solid.body->GetID(), impulse, point); }

    void Drive(Solid &solid, const SjPose &pose, const SjVelocity &velocity)
    {
        Body &body = *solid.body;
        RVec3 position(pose.position[0], pose.position[1], pose.position[2]);
        Quat rotation = Turn(pose.rotation);
        Vec3 linear = Load(velocity.linear), angular = Load(velocity.angular);
        bool stays = position == body.GetPosition() && rotation == body.GetRotation();
        if (stays && linear == Vec3::sZero() && angular == Vec3::sZero())
        {
            mBodies.DeactivateBody(body.GetID());
            return;
        }
        // One at rest may leave what sleeps on it in the air. One that moves has kept it awake.
        if (!stays && !body.IsActive())
            WakeNear(body.GetWorldSpaceBounds());
        mBodies.SetPositionAndRotation(body.GetID(), position, rotation, EActivation::Activate);
        body.SetLinearVelocity(linear);
        body.SetAngularVelocity(angular);
    }

    uint Moved(SjMoved *out)
    {
        uint count = 0;
        for (uint i = 0; i < mSolids.size(); ++i)
        {
            Solid &solid = mSolids[i];
            if (!solid.in || !solid.body->IsDynamic())
                continue;
            const Body &body = *solid.body;
            bool awake = body.IsActive();
            if (awake || solid.untold)
            {
                SjMoved &to = out[count++];
                RVec3 position = body.GetPosition();
                to.pose.position[0] = position.GetX();
                to.pose.position[1] = position.GetY();
                to.pose.position[2] = position.GetZ();
                body.GetRotation().GetXYZW().StoreFloat4(reinterpret_cast<Float4 *>(to.pose.rotation));
                body.GetLinearVelocity().StoreFloat3(reinterpret_cast<Float3 *>(to.velocity.linear));
                body.GetAngularVelocity().StoreFloat3(reinterpret_cast<Float3 *>(to.velocity.angular));
                to.number = Number(i);
                to.awake = awake ? 1 : 0;
            }
            solid.untold = awake;
        }
        return count;
    }

    void OnStep(float seconds) override { mAround.step = seconds; }

    void OnStepped() override
    {
        for (Solid &solid : mSolids)
        {
            solid.taken = false;
            if (!solid.in || !solid.body->IsDynamic())
                continue;
            solid.untold |= solid.body->IsActive();
            mContacts.OnStepped(*solid.body);
            HoldUp(solid);
        }
    }

    // Each solid and static, but for a static's own triangles, which its caller has: its bounds stand for them.
    void Write(StreamOut &out) const override
    {
        for (uint i = 0; i < mSolids.size(); ++i)
            if (mSolids[i].in)
            {
                out.Write(Number(i));
                out.Write(mSolids[i].from);
            }
        for (uint i = 0; i < mStatics.size(); ++i)
        {
            AABox bounds = mStatics[i]->GetShape()->GetLocalBounds();
            out.Write(bounds.mMin);
            out.Write(bounds.mMax);
            out.Write(mTable.groups[mTable.first_static + i].memberships);
        }
    }

private:
    // A solid's, by its place in mSolids.
    uint32 Number(uint at) const { return at < mFalling ? at : mTable.past_statics + (at - mFalling); }

    // Makes a body whose number is its layer.
    Body *Make(const BodyCreationSettings &settings)
    {
        // 1 is what Jolt gives the first body it numbers itself.
        Body *body = mBodies.CreateBodyWithID(BodyID(settings.mObjectLayer, 1), settings);
        JPH_ASSERT(body != nullptr);
        return body;
    }

    void Drop(Body *body)
    {
        if (body->IsInBroadPhase())
            mBodies.RemoveBody(body->GetID());
        body->SetShapeInternal(&mStandIn, false); // lets go of a shape that goes before the body does
        mBodies.DestroyBody(body->GetID());
    }

    // Puts a body that's out in.
    void Add(Body &body, RVec3Arg position, QuatArg rotation, EActivation activation)
    {
        // A body goes on top of Jolt's tree, whose room for that isn't free again until a step puts the tree in order.
        if (++mAdded > mSolids.size())
        {
            mAdded = 0;
            mSystem.OptimizeBroadPhase();
        }
        mBodies.SetPositionAndRotation(body.GetID(), position, rotation, EActivation::DontActivate);
        mBodies.AddBody(body.GetID(), activation);
    }

    // Jolt turns a body and then sweeps it as it's turned. So one that lands on an end at speed may turn its other end
    // through a mesh or a thin wall, and its middle follows, past which a triangle no longer pushes it back. So the middle,
    // as a ball half as thick as the body, goes no further than the first static on the way.
    void HoldUp(Solid &solid)
    {
        Body &body = *solid.body;
        RVec3 now = body.GetPosition();
        Vec3 way(now - solid.was);
        if (way == Vec3::sZero())
            return;
        SphereShape ball(0.5f * body.GetShape()->GetInnerRadius());
        ball.SetEmbedded();
        ShapeCastSettings settings;
        settings.mActiveEdgeMovementDirection = way;
        settings.mReturnDeepestPoint = true; // for the way out of what it's in from the start
        First first(way);
        ObjectLayer layer = body.GetObjectLayer();
        mSystem.GetNarrowPhaseQueryNoLock().CastShape(RShapeCast(&ball, Vec3::sOne(), RMat44::sTranslation(solid.was), way), settings, solid.was, first,
            SpecifiedBroadPhaseLayerFilter(BroadPhaseLayer(cTreeStatic)), mSystem.GetDefaultLayerFilter(layer));
        if (const ShapeCastResult *hit = first.Get())
        {
            Vec3 into = hit->mPenetrationAxis.NormalizedOr(Vec3::sZero());
            // A little off it, or rounding could put it past the surface it begins the next step on. Back along its way,
            // which is known to be clear: straight off the surface there may be another.
            now = solid.was + max(0.0f, hit->mFraction - cOff / max(into.Dot(way), 1.0e-12f)) * way;
            mBodies.SetPosition(body.GetID(), now, EActivation::DontActivate);
            body.SetLinearVelocity(body.GetLinearVelocity() - max(0.0f, into.Dot(body.GetLinearVelocity())) * into);
        }
        solid.was = now;
    }

    // Jolt wakes nothing when a body goes or moves by hand, and its own search for what's in a box goes by its tree's
    // boxes, which are wider for having been through more.
    void WakeNear(AABox box)
    {
        box.ExpandBy(Vec3::sReplicate(cNear));
        for (Solid &solid : mSolids)
            if (solid.in && solid.body->IsDynamic() && !solid.body->IsActive() && solid.body->GetWorldSpaceBounds().Overlaps(box))
                mBodies.ActivateBody(solid.body->GetID());
    }

    // What a step takes besides StepMemory() in bridge.cpp: for the solids that are swept.
    size_t StepMemory() const
    {
        size_t count = mSolids.size(), total = 0;
        auto add = [&total](size_t each, size_t size) { total += AlignUp(each * size, size_t(JPH_RVECTOR_ALIGNMENT)); };
        add(count, sizeof(PhysicsUpdateContext::Step::CCDBody));
        add(count, sizeof(void *)); // those in order
        return total;
    }

    PhysicsSystem &mSystem;
    BodyInterface &mBodies;
    SphereShape mStandIn { 1.0f };
    Around mAround { mSystem, 0.0f, {} };
    GroupTable mTable; // by number
    uint mFalling;
    Row<Solid> mSolids; // those that fall, then those that are driven
    Contacts mContacts;
    Array<Body *> mStatics;
    uint mAdded = 0; // bodies, since the trees were last put in order here
};

// Runs `visit` on a world's solids.
template <class Visit>
SjStatus WithSolids(uint64_t world, Visit visit)
{
    return WithWorld(world, [&visit](WorldView &view) -> SjStatus {
        WorldPart *part = view.Part();
        if (part == nullptr || part->GetKind() != WorldPart::EKind::Solids)
            return SJ_NO_SOLIDS;
        return visit(*static_cast<Solids *>(part));
    });
}

// And on one of them.
template <class Visit>
SjStatus WithSolid(uint64_t world, uint32_t number, Visit visit)
{
    return WithSolids(world, [&](Solids &in) -> SjStatus {
        Solid *solid = in.Find(number);
        return solid == nullptr ? SjStatus(SJ_BAD_BODY) : visit(in, *solid);
    });
}

} // namespace

extern "C" {

SjStatus sj_solids_create(uint64_t world, const SjRoom *room, const SjEntry *statics, uint32_t static_count) noexcept
{
    if (room == nullptr || (statics == nullptr && static_count != 0))
        return SJ_NULL_POINTER;
    if (room->falling == 0 || room->first_static < room->falling)
        return SJ_INVALID_VALUE;
    for (uint i = 0; i < static_count; ++i)
    {
        if (statics[i].shape == nullptr)
            return SJ_NULL_POINTER;
        if (!IsValid(statics[i]))
            return SJ_INVALID_VALUE;
    }
    return WithWorld(world, [&](WorldView &view) -> SjStatus {
        const PhysicsSystem &system = view.System();
        if (view.Part() != nullptr || system.GetNumBodies() != 0 || uint64(room->first_static) + static_count + room->driven > system.GetMaxBodies())
            return SJ_WORLD_FULL;
        view.SetPart(new Solids(view, *room, statics, static_count));
        return SJ_OK;
    });
}

SjStatus sj_solids_static(uint64_t world, uint32_t number, const SjEntry *entry) noexcept
{
    if (entry == nullptr || entry->shape == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*entry))
        return SJ_INVALID_VALUE;
    return WithSolids(world, [&](Solids &in) -> SjStatus {
        if (number >= in.StaticCount())
            return SJ_BAD_BODY;
        in.SetStatic(number, *entry);
        return SJ_OK;
    });
}

SjStatus sj_solid_check(const SjSolid *solid) noexcept
{
    if (solid == nullptr)
        return SJ_NULL_POINTER;
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    if (!IsValid(*solid))
        return SJ_INVALID_VALUE;
    Placed shape;
    MassProperties mass;
    bool turns = solid->motion != SJ_DYNAMIC || Weigh(*MakeShape(shape, *solid), solid->mass, mass);
    shape.Clear();
    return turns ? SJ_OK : SJ_INVALID_VALUE;
}

SjStatus sj_solids_put(uint64_t world, uint32_t number, const SjSolid *solid) noexcept
{
    if (solid == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*solid))
        return SJ_INVALID_VALUE;
    return WithSolids(world, [&](Solids &in) -> SjStatus {
        Solid *at = in.At(number);
        return at == nullptr ? SjStatus(SJ_BAD_BODY) : in.Put(*at, *solid);
    });
}

SjStatus sj_solids_take(uint64_t world, uint32_t number) noexcept
{
    return WithSolid(world, number, [](Solids &in, Solid &solid) -> SjStatus {
        in.Take(solid);
        return SJ_OK;
    });
}

SjStatus sj_solids_groups(uint64_t world, uint32_t number, uint32_t memberships, uint32_t filter) noexcept
{
    return WithSolid(world, number, [&](Solids &in, Solid &solid) -> SjStatus {
        in.SetGroups(solid, memberships, filter);
        return SJ_OK;
    });
}

SjStatus sj_solids_push(uint64_t world, uint32_t number, const float *impulse, const double *point) noexcept
{
    if (impulse == nullptr || point == nullptr)
        return SJ_NULL_POINTER;
    const float blow[3] = { impulse[0], impulse[1], impulse[2] };
    const double at[3] = { point[0], point[1], point[2] };
    if (!Within(blow, 1.0e9f) || !Within(at, double(cMaxAway)))
        return SJ_INVALID_VALUE;
    return WithSolid(world, number, [&](Solids &in, Solid &solid) -> SjStatus {
        if (!solid.body->IsDynamic())
            return SJ_BAD_BODY;
        in.Push(solid, Load(blow), RVec3(at[0], at[1], at[2]));
        return SJ_OK;
    });
}

SjStatus sj_solids_drive(uint64_t world, uint32_t number, const SjPose *pose, const SjVelocity *velocity) noexcept
{
    if (pose == nullptr || velocity == nullptr)
        return SJ_NULL_POINTER;
    if (!IsPose(*pose) || !IsValid(*velocity))
        return SJ_INVALID_VALUE;
    return WithSolid(world, number, [&](Solids &in, Solid &solid) -> SjStatus {
        if (!solid.body->IsKinematic())
            return SJ_BAD_BODY;
        in.Drive(solid, *pose, *velocity);
        return SJ_OK;
    });
}

SjStatus sj_solids_moved(uint64_t world, SjMoved *out, uint32_t capacity, uint32_t *out_count) noexcept
{
    if (out == nullptr || out_count == nullptr)
        return SJ_NULL_POINTER;
    return WithSolids(world, [&](Solids &in) -> SjStatus {
        if (capacity < in.Count())
            return SJ_BUFFER_TOO_SMALL;
        *out_count = in.Moved(out);
        return SJ_OK;
    });
}

} // extern "C"
