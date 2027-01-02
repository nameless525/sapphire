// A world's solids. Every body is made with the world and stays, out of Jolt's trees while its number isn't used, so
// that putting one in or taking it out makes and frees nothing, and its number is always Jolt's own for it.

#include "library.h"

#include "field.h"
#include "ground.h"
#include "kicked.h"
#include "solids.h"
#include "solver.h"

#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Body/BodyLock.h>
#include <Jolt/Physics/Collision/CastResult.h>
#include <Jolt/Physics/Collision/ContactListener.h>
#include <Jolt/Physics/Collision/NarrowPhaseQuery.h>
#include <Jolt/Physics/Collision/RayCast.h>
#include <Jolt/Physics/Collision/Shape/MutableCompoundShape.h>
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
static_assert(sizeof(SjRoom) == 16);
static_assert(sizeof(SjSolidPart) == 48);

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

// All but its shape, which may be SJ_PARTS too.
bool IsMade(const SjSolid &solid)
{
    if ((solid.motion != SJ_DYNAMIC && solid.motion != SJ_KINEMATIC) || !Within(solid.size, SJ_MAX_SOLID_SIZE))
        return false;
    bool mass = solid.motion == SJ_DYNAMIC ? IsFrom(solid.mass, 0.1f, 1.0e6f) : solid.mass == 0.0f;
    return mass && IsPose(solid.pose) && IsFrom(solid.friction, 0.0f, 100.0f)
        && IsFrom(solid.restitution, 0.0f, 1.0f) && IsFrom(solid.linear_damping, 0.0f, 100.0f)
        && IsFrom(solid.angular_damping, 0.0f, 100.0f);
}

bool IsValid(const SjSolid &solid)
{
    // A cylinder has as many sizes as a capsule.
    return IsMade(solid) && IsSize(solid.shape == SJ_CYLINDER ? SJ_CAPSULE : solid.shape, solid.size);
}

bool IsValid(const SjSolid &solid, const SjSolidPart *parts, uint count)
{
    if (!IsMade(solid) || solid.motion != SJ_DYNAMIC || solid.shape != SJ_PARTS || !Within(solid.size, 0.0f) || count < 2 || count > SJ_MAX_SOLID_PARTS)
        return false;
    for (uint i = 0; i < count; ++i)
        if (!Within(parts[i].position, SJ_MAX_SOLID_SIZE) || !IsTurn(parts[i].rotation) || !Within(parts[i].size, SJ_MAX_SOLID_SIZE)
            || !IsSize(parts[i].shape, parts[i].size) || !IsFrom(parts[i].share, 0.0f, 1.0e6f) || (parts[i].share == 0.0f) != (parts[0].share == 0.0f))
            return false;
    return true;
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

// Jolt puts the touches of two bodies that push the same way together, and keeps four points of them: those furthest out and
// furthest in, where a centimetre off counts for as much as a centimetre in. Of a solid of several parts those can all be
// of one that's a little off, such as a tray's floor between its feet. Then nothing holds up the feet, and friction stops
// the tray by what doesn't touch. So here a touch that's off goes if another that pushes the same way is nearer. It stays
// if it will be well in by the end of the step: of a table that lands on one leg, the other three would sink.
class Hanging final : public CollideShapeCollector
{
public:
    // As many as two solids have pairs of parts. On triangles there can be more, and past it one that's off stays.
    static constexpr uint cMaxOff = SJ_MAX_SOLID_PARTS * SJ_MAX_SOLID_PARTS;

    Hanging(CollideShapeCollector &to, CollideShapeResult (&off)[cMaxOff], const Body &a, const Body &b, float step) :
        CollideShapeCollector(to), mTo(to), mOff(off), mA(a), mB(b), mStep(step)
    {
    }

    void AddHit(const CollideShapeResult &hit) override
    {
        Note(hit);
        if (hit.mPenetrationDepth < -cTouches && mOffs < cMaxOff)
            mOff[mOffs++] = hit;
        else
            Pass(hit);
    }

    // After the last of them.
    void Flush()
    {
        for (uint i = 0; i < mOffs && !mTo.ShouldEarlyOut(); ++i)
            if (!Hangs(mOff[i]))
                Pass(mOff[i]);
    }

private:
    static constexpr float cTouches = 1.0e-3f; // m. To Jolt all that's nearer counts the same (PruneContactPoints)
    static constexpr float cSameWay = 0.996195f; // as Jolt has it, 5 degrees (mContactNormalCosMaxDeltaRotation)
    static constexpr float cIn = 0.0035f; // m. What lies still comes 2.7 mm a step too, by the speed it falls with in one
    static constexpr uint cMaxWays = 32; // as many as Jolt has manifolds for

    void Pass(const CollideShapeResult &hit)
    {
        mTo.AddHit(hit);
        if (mTo.ShouldEarlyOut())
            ForceEarlyOut();
    }

    // Which of the known ways is the same as this one, or mKnown.
    uint Find(Vec3Arg way) const
    {
        uint at = 0;
        while (at < mKnown && way.Dot(mWays[at]) < cSameWay)
            ++at;
        return at;
    }

    void Note(const CollideShapeResult &hit)
    {
        Vec3 way = hit.mPenetrationAxis.NormalizedOr(Vec3::sZero());
        uint at = Find(way);
        if (at == mKnown)
        {
            if (mKnown == cMaxWays)
                return;
            mWays[mKnown] = way;
            mDeepest[mKnown++] = hit.mPenetrationDepth;
        }
        mDeepest[at] = max(mDeepest[at], hit.mPenetrationDepth);
    }

    bool Hangs(const CollideShapeResult &hit) const
    {
        Vec3 way = hit.mPenetrationAxis.NormalizedOr(Vec3::sZero());
        uint at = Find(way);
        return at < mKnown && hit.mPenetrationDepth < mDeepest[at] - cTouches
            && mStep * min(Comes(hit, hit.mShape1Face, way), Comes(hit, hit.mShape2Face, way)) < cIn - hit.mPenetrationDepth;
    }

    // How fast the two come together at most on this face of the touch, in m/s. The touch is on both its faces, and one of
    // them may be a whole floor, whose far corners turn fast. What's round has none, only the point.
    float Comes(const CollideShapeResult &hit, const CollideShapeResult::Face &face, Vec3Arg way) const
    {
        Vec3 b(mB.GetCenterOfMassPosition() - mA.GetCenterOfMassPosition());
        auto comes = [&](Vec3Arg at) { return way.Dot(mA.GetPointVelocityCOM(at) - mB.GetPointVelocityCOM(at - b)); };
        float most = face.empty() ? comes(hit.mContactPointOn1) : -FLT_MAX;
        for (Vec3 at : face)
            most = max(most, comes(at));
        return most;
    }

    CollideShapeCollector &mTo;
    CollideShapeResult (&mOff)[cMaxOff];
    const Body &mA, &mB;
    float mStep;
    uint mOffs = 0, mKnown = 0;
    Vec3 mWays[cMaxWays];
    float mDeepest[cMaxWays];
};

// What a collision has of its world, by a body's user data.
struct Around
{
    const PhysicsSystem &system;
    float step; // s, that the world is going on
    Seams seams;
    CollideShapeResult off[Hanging::cMaxOff];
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
        if (a.GetShape()->GetType() != EShapeType::Compound && b.GetShape()->GetType() != EShapeType::Compound)
        {
            sTouch(a, b, at_a, at_b, settings, to, filter);
            return;
        }
        Around &around = *reinterpret_cast<Around *>(uintptr_t(a.GetUserData()));
        Hanging hanging(to, around.off, a, b, around.step);
        sTouch(a, b, at_a, at_b, settings, hanging, filter);
        hanging.Flush();
    }

private:
    static void sTouch(const Body &a, const Body &b, Mat44Arg at_a, Mat44Arg at_b, CollideShapeSettings &settings, CollideShapeCollector &to, const ShapeFilter &filter)
    {
        // `a` is one that falls, and so convex or of convex parts: Jolt hands over the one that moves more freely first.
        Around &around = *reinterpret_cast<Around *>(uintptr_t(a.GetUserData()));
        bool several = a.GetShape()->GetType() == EShapeType::Compound;
        if (IsKicker(b) && !several)
        {
            Kick(around.system, around.step, a, b, at_a, at_b, settings, to, filter);
            return;
        }
        if (several && b.GetShape()->GetType() == EShapeType::Compound)
        {
            sCollideSharp(*b.GetShape(), at_b, *a.GetShape(), at_a, settings, to, [&](const Shape &on, Mat44Arg on_at, const SubShapeIDCreator &on_id, CollideShapeCollector &all) {
                sCollideSharp(*a.GetShape(), at_a, on, on_at, settings, all, [&](const Shape &part, Mat44Arg at, const SubShapeIDCreator &id, CollideShapeCollector &out) {
                    CollisionDispatch::sCollideShapeVsShape(&part, &on, Vec3::sOne(), Vec3::sOne(), at, on_at, id, on_id, settings, out, filter);
                });
            });
            return;
        }
        if (b.GetShape()->GetType() == EShapeType::Compound)
        {
            sCollideSharp(*b.GetShape(), at_b, *a.GetShape(), at_a, settings, to, [&](const Shape &part, Mat44Arg at, const SubShapeIDCreator &id, CollideShapeCollector &out) {
                CollisionDispatch::sCollideShapeVsShape(a.GetShape(), &part, Vec3::sOne(), Vec3::sOne(), at_a, at, SubShapeIDCreator(), id, settings, out, filter);
            });
            return;
        }
        if (several && !b.IsStatic() && !IsKicker(b))
        {
            sCollideSharp(*a.GetShape(), at_a, *b.GetShape(), at_b, settings, to, [&](const Shape &part, Mat44Arg at, const SubShapeIDCreator &id, CollideShapeCollector &out) {
                CollisionDispatch::sCollideShapeVsShape(&part, b.GetShape(), Vec3::sOne(), Vec3::sOne(), at, at_b, id, SubShapeIDCreator(), settings, out, filter);
            });
            return;
        }
        if (b.GetShape()->GetType() == EShapeType::Convex)
        {
            Deepest::sCollide(a, b, at_a, at_b, settings, to, filter);
            return;
        }
        settings.mActiveEdgeMode = EActiveEdgeMode::CollideWithAll;
        if (!several)
        {
            sSlide(around, *a.GetShape(), at_a, SubShapeIDCreator(), *b.GetShape(), at_b, settings, to, filter);
            return;
        }
        // Each by itself, since a seam that one has slid over may be an edge that another stands on.
        const CompoundShape &whole = static_cast<const CompoundShape &>(*a.GetShape());
        for (uint i = 0; i < whole.GetNumSubShapes() && !to.ShouldEarlyOut(); ++i)
        {
            const CompoundShape::SubShape &part = whole.GetSubShape(i);
            sSlide(around, *part.mShape, at_a * part.GetLocalTransformNoScale(Vec3::sOne()), whole.GetSubShapeIDFromIndex(int(i), SubShapeIDCreator()), *b.GetShape(), at_b, settings, to, filter);
        }
    }

    // A solid's parts, and another solid. Jolt takes the edges of a box that falls for rounded, and where two parts lie flush
    // that leaves a groove: what's small leans on both of them and is held up by neither. So here a box that's a part has
    // sharp edges, as a static has. To anything but another solid its own shape does (Parts::cRounded).
    template <class Collides>
    static void sCollideSharp(const Shape &solid, Mat44Arg at, const Shape &other, Mat44Arg other_at, const CollideShapeSettings &settings, CollideShapeCollector &to, const Collides &collides)
    {
        Deepest deepest(to);
        AABox near = other.GetWorldSpaceBounds(other_at, Vec3::sOne());
        near.ExpandBy(Vec3::sReplicate(settings.mMaxSeparationDistance));
        const CompoundShape &whole = static_cast<const CompoundShape &>(solid);
        for (uint i = 0; i < whole.GetNumSubShapes() && !deepest.ShouldEarlyOut(); ++i)
        {
            const CompoundShape::SubShape &part = whole.GetSubShape(i);
            Mat44 part_at = at * part.GetLocalTransformNoScale(Vec3::sOne());
            if (!near.Overlaps(part.mShape->GetWorldSpaceBounds(part_at, Vec3::sOne())))
                continue;
            SubShapeIDCreator id = whole.GetSubShapeIDFromIndex(int(i), SubShapeIDCreator());
            if (part.mShape->GetSubType() != EShapeSubType::Box)
            {
                collides(*part.mShape, part_at, id, deepest);
                continue;
            }
            BoxShape sharp(static_cast<const BoxShape &>(*part.mShape).GetHalfExtent(), 0.0f);
            sharp.SetEmbedded();
            collides(sharp, part_at, id, deepest);
        }
    }

    // A convex shape on one of triangles.
    static void sSlide(Around &around, const Shape &body, Mat44Arg body_at, const SubShapeIDCreator &part, const Shape &on, Mat44Arg at, const CollideShapeSettings &settings, CollideShapeCollector &to, const ShapeFilter &filter)
    {
        Deepest deepest(to);
        Smooth smooth(deepest, around.seams, body, body_at, on, at);
        CollisionDispatch::sCollideShapeVsShape(&body, &on, Vec3::sOne(), Vec3::sOne(), body_at, at, part, SubShapeIDCreator(), settings, smooth, filter);
        smooth.Flush();
    }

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
// it's still felt, and sometimes down a ramp. The parts of a solid that lie flush are such ground to whatever is on it, and
// only to each other: what stands on one of them is felt, and so is the edge where another solid's begins.
//
// A ray meets nothing of a Field, so the seam between one and another kind of static is still felt. Between two fields
// it isn't (Smooth::Flush).
class LevelGround
{
public:
    explicit LevelGround(const PhysicsSystem &system) : mSystem(system) { }

    ValidateResult Validate(const Body &body, const Body &on, RVec3Arg base, const CollideShapeResult &hit) const
    {
        if (hit.mPenetrationDepth > cDeep)
            return ValidateResult::AcceptContact;
        Vec3 out = -hit.mPenetrationAxis.Normalized();
        bool seam = false;
        if (on.IsStatic())
            seam = IsSeam([&](RVec3Arg from, Vec3Arg way, Met &met) { return Cast(body, from, way, met); }, base + hit.mContactPointOn2, out);
        else if (on.GetShape()->GetType() == EShapeType::Compound)
            seam = IsSeam([&](RVec3Arg from, Vec3Arg way, Met &met) { return CastOn(on, from, way, met); }, base + hit.mContactPointOn2, out, &hit.mSubShapeID2);
        if (!seam && body.GetShape()->GetType() == EShapeType::Compound)
            seam = IsSeam([&](RVec3Arg from, Vec3Arg way, Met &met) { return CastOn(body, from, way, met); }, base + hit.mContactPointOn1, -out, &hit.mSubShapeID1);
        return seam ? ValidateResult::RejectContact : ValidateResult::AcceptContact;
    }

private:
    // Whether what touches the ground at `touch`, where the ground pushes it `out`, only leans on a seam of it. `cast` says
    // what of the ground a ray meets first. Of a solid's parts, `touched` is the one it touches: one that reaches over it is
    // the ground on both sides, and then it's a seam too.
    template <class Casts>
    static bool IsSeam(const Casts &cast, RVec3Arg touch, Vec3Arg out, const SubShapeID *touched = nullptr)
    {
        Vec3 aside(out.GetX(), 0.0f, out.GetZ());
        if (aside.LengthSq() < cUpright * cUpright || out.GetY() < -0.1f)
            return false;
        // Turned a little, since a ray along an edge between two triangles of a mesh can pass between them.
        aside = cAside * (aside + 0.1f * Vec3(-aside.GetZ(), 0.0f, aside.GetX())).Normalized();
        Ground here, there;
        if (!Find(cast, touch + aside, here) || !Find(cast, touch - aside, there))
            return false;
        if (max(here.height, there.height) < -cClear)
            return false; // it touches what stands on the ground
        // A part that reaches well over the touch stands on it, as a table's top does on its leg.
        if (here.on == there.on && max(here.height, there.height) > cOver)
            return false;
        bool seam = here.on != there.on || (touched != nullptr && here.on != touched->GetValue());
        bool level = seam && std::abs(here.height - there.height) <= cStep && here.normal.Dot(there.normal) >= cSameFace;
        if (!level || out.Dot(here.normal) >= cOnFace || out.Dot(there.normal) >= cOnFace)
            return false;
        // Just over the ground and the touch, so that a thin wall or a sill on the seam is met.
        float over = max(0.0f, max(here.height, there.height)) + cClear;
        Met stands;
        return !cast(touch + aside + Vec3(0.0f, over, 0.0f), -2.0f * aside, stands);
    }

    static constexpr float cAside = 0.002f; // m to either side of the touch. A narrower crack isn't seen
    static constexpr float cReach = 0.04f; // m over it and under it
    static constexpr float cStep = 0.02f; // m. A lower lip is slid over: at 6 m/s one of 1 cm would throw a crate 23 cm up
    static constexpr float cClear = 0.005f;
    static constexpr float cOver = 0.01f;
    static constexpr float cDeep = 0.05f; // a body that's further in needs all that holds it
    static constexpr float cUpright = 0.02f; // about a degree
    static constexpr float cSameFace = 0.998135f; // 3.5 degrees, under twice cOnFace's
    static constexpr float cOnFace = 0.9995f; // about two, from the ground that holds it up

    struct Ground
    {
        uint32 on;
        float height; // from the touch
        Vec3 normal;
    };

    // What a ray meets first: which static or which part, how far along, and its face there.
    struct Met
    {
        uint32 on;
        float fraction;
        Vec3 normal;
    };

    // Of one solid's parts.
    static bool CastOn(const Body &solid, RVec3Arg from, Vec3Arg way, Met &out)
    {
        RMat44 to = solid.GetInverseCenterOfMassTransform();
        RayCast ray { Vec3(to * from), to.Multiply3x3(way) };
        RayCastResult hit;
        if (!solid.GetShape()->CastRay(ray, SubShapeIDCreator(), hit))
            return false;
        out = { hit.mSubShapeID2.GetValue(), hit.mFraction, solid.GetWorldSpaceSurfaceNormal(hit.mSubShapeID2, from + hit.mFraction * way) };
        return true;
    }

    // Of the statics that `body` meets.
    bool Cast(const Body &body, RVec3Arg from, Vec3Arg way, Met &out) const
    {
        Nearest nearest;
        mSystem.GetNarrowPhaseQueryNoLock().CastRay(RRayCast(from, way), RayCastSettings(), nearest,
            SpecifiedBroadPhaseLayerFilter(BroadPhaseLayer(cTreeStatic)), mSystem.GetDefaultLayerFilter(body.GetObjectLayer()));
        const RayCastResult *hit = nearest.Get();
        if (hit == nullptr)
            return false;
        const Body *on = mSystem.GetBodyLockInterfaceNoLock().TryGetBody(hit->mBodyID);
        out = { hit->mBodyID.GetIndexAndSequenceNumber(), hit->mFraction, on->GetWorldSpaceSurfaceNormal(hit->mSubShapeID2, from + hit->mFraction * way) };
        return true;
    }

    // False too if the ray begins inside something.
    template <class Casts>
    static bool Find(const Casts &cast, RVec3Arg at, Ground &out)
    {
        Met met;
        if (!cast(at + Vec3(0.0f, cReach, 0.0f), Vec3(0.0f, -2.0f * cReach, 0.0f), met) || met.fraction <= 0.0f)
            return false;
        out = { met.on, cReach - 2.0f * cReach * met.fraction, met.normal };
        return true;
    }

    const PhysicsSystem &mSystem;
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

    void OnStep(const Body &body) { mBounds.Begin(body); }
    void OnStepped(Body &body) { mBounds.End(body); }

private:
    LevelGround mLevel;
    Bounds mBounds;
};

// Of an SjSolid, or of an SjSolidPart. Jolt is told to take a box's edges for `rounded` by this much at most, in m.
template <class From>
const Shape *MakeShape(Placed &in, const From &from, float rounded = cDefaultConvexRadius)
{
    Vec3 size = Load(from.size);
    return from.shape == SJ_BOX    ? static_cast<const Shape *>(in.Make<BoxShape>(size, min(rounded, 0.5f * size.ReduceMin())))
        : from.shape == SJ_SPHERE  ? in.Make<SphereShape>(size.GetX())
        : from.shape == SJ_CAPSULE ? in.Make<CapsuleShape>(size.GetX(), size.GetY())
                                   : in.Make<CylinderShape>(size.GetX(), size.GetY(), min(cDefaultConvexRadius, 0.5f * min(size.GetX(), size.GetY())));
}

// As MotionProperties::SetMassProperties asks, which takes the inertia of a sphere of 1 m radius instead.
bool Turns(const MassProperties &mass)
{
    Mat44 rotation;
    Vec3 inertia;
    return mass.DecomposePrincipalMomentsOfInertia(rotation, inertia) && !inertia.IsNearZero();
}

// Its mass, spread through it. False for one too small for Jolt to turn.
bool Weigh(const Shape &shape, float kilograms, MassProperties &out)
{
    out = shape.GetMassProperties();
    out.ScaleToMass(kilograms);
    return Turns(out);
}

// The shapes of a solid's parts, and the middle of its mass.
struct Parts
{
    void Make(const SjSolidPart *from, uint count)
    {
        for (uint i = 0; i < count; ++i)
            MakeShape(shapes[i], from[i], cRounded);
    }

    // m. What falls fast is cast along its way, and meets a part's own shape there. Rounded by 5 cm, as a lone box is, two
    // that lie flush take in a small cube that's thrown between them. Sharp, or nearly, a part that slides along a slab at
    // 5 m/s is stopped by it.
    static constexpr float cRounded = 0.01f;

    // As above, about the middle, which it finds. False too if one reaches too far.
    bool Weigh(const SjSolidPart *from, uint count, float kilograms, MassProperties &out)
    {
        double shares[SJ_MAX_SOLID_PARTS], all = 0.0;
        DVec3 sum = DVec3::sZero();
        for (uint i = 0; i < count; ++i)
        {
            shares[i] = from[i].share > 0.0f ? from[i].share : shapes[i].Get()->GetVolume();
            all += shares[i];
            sum += shares[i] * DVec3(Load(from[i].position));
        }
        middle = Vec3(sum / all);
        out.mMass = kilograms;
        out.mInertia = Mat44::sZero();
        for (uint i = 0; i < count; ++i)
        {
            Quat rotation = Turn(from[i].rotation);
            AABox bounds = shapes[i].Get()->GetWorldSpaceBounds(Mat44::sRotationTranslation(rotation, Load(from[i].position)), Vec3::sOne());
            if (Vec3::sMax(bounds.mMin.Abs(), bounds.mMax.Abs()).ReduceMax() > SJ_MAX_SOLID_SIZE)
                return false;
            MassProperties part = shapes[i].Get()->GetMassProperties();
            part.ScaleToMass(float(kilograms * (shares[i] / all)));
            part.Rotate(Mat44::sRotation(rotation));
            part.Translate(Load(from[i].position) - middle);
            out.mInertia += part.mInertia;
        }
        out.mInertia.SetColumn4(3, Vec4(0, 0, 0, 1));
        return Turns(out);
    }

    void Clear()
    {
        for (Placed &shape : shapes)
            shape.Clear();
    }

    Placed shapes[SJ_MAX_SOLID_PARTS];
    Vec3 middle = Vec3::sZero(); // in the solid's own space
};

// A solid of several parts as one shape of Jolt's, about the middle of its mass. Jolt would move a shape's parts about that
// middle itself, by what it has added up since the shape was made, so what comes after would depend on what was there before.
struct Whole
{
    JPH_OVERRIDE_NEW_DELETE

    // Takes all the room that Jolt's shape will ever want.
    Whole()
    {
        shape.SetEmbedded();
        for (Placed &part : parts.shapes)
            shape.AddShape(Vec3::sZero(), Quat::sIdentity(), part.Make<SphereShape>(1.0f));
        Clear();
    }

    bool IsFree() const { return count == 0; }

    // False, and still free, for what can't be weighed.
    bool Make(const SjSolidPart *of, uint number, float kilograms, MassProperties &out)
    {
        parts.Make(of, number);
        if (!parts.Weigh(of, number, kilograms, out))
        {
            parts.Clear();
            return false;
        }
        count = number;
        for (uint i = 0; i < count; ++i)
        {
            from[i] = of[i];
            shape.AddShape(Load(of[i].position) - parts.middle, Turn(of[i].rotation), parts.shapes[i].Get());
        }
        return true;
    }

    void Clear()
    {
        while (shape.GetNumSubShapes() != 0)
            shape.RemoveShape(shape.GetNumSubShapes() - 1);
        parts.Clear();
        count = 0;
    }

    Parts parts;
    MutableCompoundShape shape; // goes before its parts do
    SjSolidPart from[SJ_MAX_SOLID_PARTS]; // for the state's bytes
    uint count = 0;
};

struct Solid
{
    JPH_OVERRIDE_NEW_DELETE

    Body *body = nullptr;
    Placed shape; // empty for one of several parts
    Whole *whole = nullptr; // where there are several
    RVec3 was = RVec3::sZero(); // where the last step left its middle
    Quat was_turned = Quat::sIdentity(); // and how, for one of several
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
        mWholes(room.wholes),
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

    // With `parts` of it, as many as `count` says, or none for one of a single shape.
    SjStatus Put(Solid &solid, const SjSolid &from, const SjSolidPart *parts, uint count)
    {
        if (solid.in)
            return SJ_TAKEN;
        // Its number would be over the statics': see Contacts.
        if (from.motion == SJ_DYNAMIC && solid.body->GetObjectLayer() >= mTable.past_statics)
            return SJ_BAD_BODY;
        Whole *whole = nullptr;
        if (parts != nullptr)
        {
            for (Whole *at = mWholes.begin(); at != mWholes.end() && whole == nullptr; ++at)
                whole = at->IsFree() ? at : nullptr;
            if (whole == nullptr)
                return SJ_WORLD_FULL;
        }
        const Shape *shape = whole != nullptr ? &whole->shape : MakeShape(solid.shape, from);
        bool falls = from.motion == SJ_DYNAMIC;
        Body &body = *solid.body;
        MotionProperties &motion = *body.GetMotionProperties();
        if (falls)
        {
            MassProperties mass;
            if (whole != nullptr ? !whole->Make(parts, count, from.mass, mass) : !Weigh(*shape, from.mass, mass))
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
        Quat turned = Turn(from.pose.rotation);
        solid.was = RVec3(from.pose.position[0], from.pose.position[1], from.pose.position[2]);
        solid.whole = whole;
        if (whole != nullptr)
            solid.was += turned * whole->parts.middle;
        solid.was_turned = turned;
        solid.in = true;
        solid.untold = true;
        Add(body, solid.was, turned,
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
        if (solid.whole != nullptr)
            solid.whole->Clear();
        solid.whole = nullptr;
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
                if (solid.whole != nullptr)
                    position -= body.GetRotation() * solid.whole->parts.middle;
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

    void OnStep(float seconds) override
    {
        mAround.step = seconds;
        for (const Solid &solid : mSolids)
            if (solid.in && solid.body->IsDynamic())
                mContacts.OnStep(*solid.body);
    }

    void OnStepped() override
    {
        for (Solid &solid : mSolids)
        {
            solid.taken = false;
            if (!solid.in || !solid.body->IsDynamic())
                continue;
            solid.untold |= solid.body->IsActive();
            mContacts.OnStepped(*solid.body);
            if (solid.whole != nullptr)
                HoldUpParts(solid);
            else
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
                if (const Whole *whole = mSolids[i].whole)
                    for (uint part = 0; part < whole->count; ++part)
                        out.Write(whole->from[part]);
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
        if (HoldUp(body, body.GetShape()->GetInnerRadius(), solid.was, now))
            mBodies.SetPosition(body.GetID(), now, EActivation::DontActivate);
        solid.was = now;
    }

    // The middle of its mass may be where none of it is, as it is between a table's legs, so each part is held by its own.
    void HoldUpParts(Solid &solid)
    {
        Body &body = *solid.body;
        Quat turned = body.GetRotation();
        if (body.GetPosition() == solid.was && turned == solid.was_turned)
            return;
        for (const CompoundShape::SubShape &part : solid.whole->shape.GetSubShapes())
        {
            RVec3 there = body.GetPosition() + turned * part.GetPositionCOM(), now = there;
            if (HoldUp(body, part.mShape->GetInnerRadius(), solid.was + solid.was_turned * part.GetPositionCOM(), now))
                mBodies.SetPosition(body.GetID(), body.GetPosition() + (now - there), EActivation::DontActivate);
        }
        solid.was = body.GetPosition();
        solid.was_turned = turned;
    }

    // Holds a convex piece of a body, half as thick as `radius`, by its middle, which was at one place and is now at another.
    // Says whether it's to go back, and to where.
    bool HoldUp(Body &body, float radius, RVec3Arg was, RVec3 &now)
    {
        Vec3 way(now - was);
        if (way == Vec3::sZero())
            return false;
        SphereShape ball(0.5f * radius);
        ball.SetEmbedded();
        ShapeCastSettings settings;
        settings.mActiveEdgeMovementDirection = way;
        settings.mReturnDeepestPoint = true; // for the way out of what it's in from the start
        First first(way);
        ObjectLayer layer = body.GetObjectLayer();
        mSystem.GetNarrowPhaseQueryNoLock().CastShape(RShapeCast(&ball, Vec3::sOne(), RMat44::sTranslation(was), way), settings, was, first,
            SpecifiedBroadPhaseLayerFilter(BroadPhaseLayer(cTreeStatic)), mSystem.GetDefaultLayerFilter(layer));
        const ShapeCastResult *hit = first.Get();
        if (hit == nullptr)
            return false;
        Vec3 into = hit->mPenetrationAxis.NormalizedOr(Vec3::sZero());
        // A little off it, or rounding could put it past the surface it begins the next step on. Back along its way,
        // which is known to be clear: straight off the surface there may be another.
        now = was + max(0.0f, hit->mFraction - cOff / max(into.Dot(way), 1.0e-12f)) * way;
        body.SetLinearVelocity(body.GetLinearVelocity() - max(0.0f, into.Dot(body.GetLinearVelocity())) * into);
        return true;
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
    Around mAround { mSystem, 0.0f, {}, {} };
    GroupTable mTable; // by number
    uint mFalling;
    Row<Solid> mSolids; // those that fall, then those that are driven
    Row<Whole> mWholes;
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
    if (room->falling == 0 || room->first_static < room->falling || room->wholes > room->falling)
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

SjStatus sj_solid_check_parts(const SjSolid *solid, const SjSolidPart *parts, uint32_t count, float *middle) noexcept
{
    if (solid == nullptr || parts == nullptr || middle == nullptr)
        return SJ_NULL_POINTER;
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    if (!IsValid(*solid, parts, count))
        return SJ_INVALID_VALUE;
    Parts made;
    MassProperties mass;
    made.Make(parts, count);
    if (!made.Weigh(parts, count, solid->mass, mass))
        return SJ_INVALID_VALUE;
    for (uint i = 0; i < 3; ++i)
        middle[i] = made.middle[i];
    return SJ_OK;
}

SjStatus sj_solids_put(uint64_t world, uint32_t number, const SjSolid *solid) noexcept
{
    if (solid == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*solid))
        return SJ_INVALID_VALUE;
    return WithSolids(world, [&](Solids &in) -> SjStatus {
        Solid *at = in.At(number);
        return at == nullptr ? SjStatus(SJ_BAD_BODY) : in.Put(*at, *solid, nullptr, 0);
    });
}

SjStatus sj_solids_put_parts(uint64_t world, uint32_t number, const SjSolid *solid, const SjSolidPart *parts, uint32_t count) noexcept
{
    if (solid == nullptr || parts == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*solid, parts, count))
        return SJ_INVALID_VALUE;
    return WithSolids(world, [&](Solids &in) -> SjStatus {
        Solid *at = in.At(number);
        return at == nullptr ? SjStatus(SJ_BAD_BODY) : in.Put(*at, *solid, parts, count);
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
