#include "ground.h"

#include <Jolt/Core/StreamOut.h>
#include <Jolt/Geometry/ClosestPoint.h>
#include <Jolt/Geometry/RayAABox.h>
#include <Jolt/Physics/Collision/ActiveEdges.h>
#include <Jolt/Physics/Collision/CastConvexVsTriangles.h>
#include <Jolt/Physics/Collision/CollideConvexVsTriangles.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/PhysicsMaterial.h>
#include <Jolt/Physics/Collision/ShapeCast.h>
#include <Jolt/Physics/Collision/TransformedShape.h>

#include <cfloat>
#include <cmath>

using namespace JPH;

namespace {

Vec3 Load(const float *v) { return Vec3(v[0], v[1], v[2]); }

bool NearUnit(float length_squared) { return std::abs(length_squared - 1.0f) <= 1.0e-3f; }

// Two corners this near are one: a mesh's own vertices, moved by the same offset, and a seam between two.
constexpr float cSameCorner = 1.0e-4f;
// An edge whose triangles meet at less than this isn't one a limb can catch on: Jolt's own, for its meshes.
constexpr float cActiveEdgeCos = 0.996195f; // 5°

} // namespace

const PhysicsMaterial *Ground::GetMaterial(const SubShapeID &) const { return PhysicsMaterial::sDefault; }

void Ground::GetSubmergedVolume(Mat44Arg, Vec3Arg, const Plane &, float &total, float &submerged, Vec3 &centre) const
{
    total = submerged = 0.0f;
    centre = Vec3::sZero();
}

bool Ground::IsValid(const SjPiece &piece)
{
    const float *v = piece.values;
    static constexpr uint cValues[] = { 10, 4, 7, 4, 9 };
    if (piece.shape > SJ_TRIANGLE)
        return false;
    for (uint i = 0; i < cValues[piece.shape]; ++i)
        if (!(std::abs(v[i]) <= 1.0e5f)) // so that NaN fails too
            return false;
    switch (piece.shape)
    {
    case SJ_BOX: return NearUnit(Vec4(v[3], v[4], v[5], v[6]).LengthSq()) && min(min(v[7], v[8]), v[9]) > 0.0f;
    case SJ_SPHERE: return v[3] > 0.0f;
    case SJ_CAPSULE: return v[6] > 0.0f;
    case SJ_PLANE: return NearUnit(Load(v).LengthSq());
    default: return (Load(v + 3) - Load(v)).Cross(Load(v + 6) - Load(v)).LengthSq() > 0.0f;
    }
}

void Ground::Set(const SjPiece *pieces, uint count)
{
    for (uint i = 0; i < count; ++i)
    {
        const float *v = pieces[i].values;
        Piece &piece = mPieces[i];
        mGiven[i] = pieces[i];
        piece.solid.Clear();
        piece.position = Vec3::sZero();
        piece.rotation = Quat::sIdentity();
        for (Vec3 &corner : piece.corners)
            corner = Vec3::sZero();
        piece.normal = Vec3::sZero();
        piece.active_edges = 0b111;
        switch (pieces[i].shape)
        {
        case SJ_BOX:
            piece.position = Load(v);
            piece.rotation = Quat(v[3], v[4], v[5], v[6]).Normalized();
            piece.solid.Make<BoxShape>(Load(v + 7), Rounding(Load(v + 7)));
            break;
        case SJ_SPHERE:
            piece.position = Load(v);
            piece.solid.Make<SphereShape>(v[3]);
            break;
        case SJ_CAPSULE: {
            Vec3 along = Load(v + 3) - Load(v);
            float length = along.Length();
            piece.position = 0.5f * (Load(v) + Load(v + 3));
            if (length > 1.0e-4f)
            {
                piece.rotation = Quat::sFromTo(Vec3::sAxisY(), along / length);
                piece.solid.Make<CapsuleShape>(0.5f * length, v[6]);
            }
            else
                piece.solid.Make<SphereShape>(v[6]);
            break;
        }
        case SJ_PLANE:
            piece.solid.Make<PlaneShape>(Plane(Load(v).Normalized(), -v[3]));
            break;
        default:
            piece.bounds = AABox();
            for (uint corner = 0; corner < 3; ++corner)
                piece.bounds.Encapsulate(piece.corners[corner] = Load(v + 3 * corner));
            piece.normal = (piece.corners[1] - piece.corners[0]).Cross(piece.corners[2] - piece.corners[0]).NormalizedOr(Vec3::sAxisY());
            continue;
        }
        // Every limb is near a plane.
        piece.bounds = pieces[i].shape == SJ_PLANE ? AABox::sBiggest()
            : piece.solid.Get()->GetWorldSpaceBounds(Mat44::sRotationTranslation(piece.rotation, piece.position), Vec3::sOne());
    }
    for (uint i = count; i < mCount; ++i)
        mPieces[i].solid.Clear();
    mCount = count;
    FindActiveEdges();
}

// An edge two triangles share, and that isn't a ridge, is part of a surface: a limb sliding over it must not trip.
void Ground::FindActiveEdges()
{
    auto same = [](Vec3Arg a, Vec3Arg b) { return (a - b).LengthSq() <= cSameCorner * cSameCorner; };
    for (uint i = 0; i < mCount; ++i)
    {
        Piece &a = mPieces[i];
        if (a.solid.Get() != nullptr)
            continue;
        for (uint j = 0; j < i; ++j)
        {
            Piece &b = mPieces[j];
            AABox near = b.bounds;
            near.ExpandBy(Vec3::sReplicate(cSameCorner));
            if (b.solid.Get() != nullptr || !near.Overlaps(a.bounds))
                continue;
            for (uint e = 0; e < 3; ++e)
                for (uint f = 0; f < 3; ++f)
                {
                    // Two that face the same way walk their shared edge in opposite directions.
                    Vec3 from = a.corners[e], to = a.corners[(e + 1) % 3];
                    if (same(from, b.corners[(f + 1) % 3]) && same(to, b.corners[f])
                        && !ActiveEdges::IsEdgeActive(a.normal, b.normal, to - from, cActiveEdgeCos))
                    {
                        a.active_edges &= uint8(~(1u << e));
                        b.active_edges &= uint8(~(1u << f));
                    }
                }
        }
    }
}

// Jolt meets a surface a triangle at a time, and the shortest way out of one may be over a seam, into the next. Whether
// that's turned to the triangle's normal it decides by how the limb moves, and it's wrong for two: a limb driven down
// across a seam, where the two ways cancel and it goes through, and one on top of a wall, which is thrown off its face.
// So here it's decided by how far that way is.
class Ground::OverSeams final : public CollideShapeCollector
{
public:
    OverSeams(CollideShapeCollector &to, const ConvexShape *convex, Vec3Arg scale, Mat44Arg transform, Mat44Arg ground) :
        CollideShapeCollector(to), mTo(to), mConvex(convex), mScale(scale), mTransform(transform), mGround(ground), mToGround(ground.InversedRotationTranslation()), mMiddle(mToGround * transform.GetTranslation()) { }

    const Piece *mPiece = nullptr; // the triangle that's met

    // How far the limb's middle is in front of the triangle.
    float InFront() const { return mPiece->normal.Dot(mMiddle - mPiece->corners[0]); }

    float Distance() const
    {
        uint32 set;
        return ClosestPoint::GetClosestPointOnTriangle(mPiece->corners[0] - mMiddle, mPiece->corners[1] - mMiddle, mPiece->corners[2] - mMiddle, set).Length();
    }

    // Whether the limb's middle is behind the triangle, and by so little that the triangle still holds it. Jolt lets go
    // of a limb whose middle is behind, and it would fall on through the ground. One that's deeper is let by, so that a
    // wall of one side can be passed from behind.
    bool IsBehind() const
    {
        float behind = -InFront();
        if (!(behind > 0.0f && behind <= mConvex->GetInnerRadius() + cBehind))
            return false;
        for (uint e = 0; e < 3; ++e)
        {
            Vec3 from = mPiece->corners[e], along = (mPiece->corners[(e + 1) % 3] - from).Normalized();
            float past = along.Cross(mPiece->normal).Dot(mMiddle - from);
            // Under a valley neither side is over the middle: there it may be as far past the seam as it's deep. That's
            // enough for sides up to 45° steep. A limb may fall through the bottom of a narrower notch.
            if (past > (IsSeam(e) ? max(behind, cSameCorner) : cSameCorner))
                return false;
        }
        return true;
    }

    // Lifts the limb out of a triangle its middle is behind.
    void LiftOut(const SubShapeID &part, const SubShapeID &piece, bool with_faces)
    {
        CollideShapeResult hit(Vec3::sZero(), Vec3::sZero(), Vec3::sZero(), 0.0f, part, piece, TransformedShape::sGetBodyID(mTo.GetContext()));
        if (with_faces)
            for (Vec3Arg corner : mPiece->corners)
                hit.mShape2Face.push_back(mGround * corner);
        Lift(hit);
        Pass(hit);
    }

    void AddHit(const CollideShapeResult &hit) override
    {
        // A limb about to land on a ridge too low to be an edge is nearest to that, and both triangles must see it come.
        bool is_up = Along(hit) >= cActiveEdgeCos;
        if (!IsOverSeam(hit) || (is_up && hit.mPenetrationDepth <= 0.0f))
            Pass(hit);
        else if (hit.mPenetrationDepth > 0.0f)
        {
            // Of the triangles round the limb's middle one is this deep, however they lie.
            bool is_deep = hit.mPenetrationDepth > cDeep * mConvex->GetInnerRadius();
            CollideShapeResult up = hit;
            float depth = Lift(up);
            if (is_deep && IsOver(up.mContactPointOn2))
                Pass(up);
            else if (is_deep || is_up || hit.mPenetrationDepth > cShort * depth)
            {
                // Only what's over the triangle counts: the surface may bend down beyond it.
                CollideShapeResult turned = hit;
                turned.mPenetrationAxis = up.mPenetrationAxis;
                if (!is_up)
                    turned.mShape1Face = up.mShape1Face; // the one that faces the triangle, not the seam
                Pass(turned);
            }
            // Or else a limb a little over a wall's top, say, and deep behind its face: the top holds it. One over half
            // its width into the top may still be thrown off the face.
        }
        if (mTo.ShouldEarlyOut())
            ForceEarlyOut();
    }

private:
    static constexpr float cAlong = 0.9998f; // cos(1 degree)
    static constexpr float cAtEdge = 1.0e-3f; // metres
    static constexpr float cDeep = 0.9f;
    static constexpr float cShort = 0.25f;
    static constexpr float cBehind = 0.05f; // metres

    void Pass(const CollideShapeResult &hit) { mTo.AddHit(hit); }

    // The cosine of the angle from the triangle's normal to the way out.
    float Along(const CollideShapeResult &hit) const { return -hit.mPenetrationAxis.Normalized().Dot(mGround.Multiply3x3(mPiece->normal)); }

    bool IsSeam(uint edge) const { return (mPiece->active_edges & (1u << edge)) == 0; }

    bool IsOverSeam(const CollideShapeResult &hit) const
    {
        if (mPiece->active_edges == 0b111 || Along(hit) >= cAlong)
            return false;
        Vec3 met = mToGround * hit.mContactPointOn2;
        for (uint e = 0; e < 3; ++e)
        {
            Vec3 from = mPiece->corners[e], along = mPiece->corners[(e + 1) % 3] - from, at = met - from;
            float share = Clamp(at.Dot(along) / along.LengthSq(), 0.0f, 1.0f);
            if (!IsSeam(e) && (at - share * along).LengthSq() <= cAtEdge * cAtEdge)
                return false;
        }
        return true;
    }

    // Makes a hit one straight up from the triangle, as deep as the limb is under its plane, and returns that.
    float Lift(CollideShapeResult &hit) const
    {
        ConvexShape::SupportBuffer buffer;
        const ConvexShape::Support *support = mConvex->GetSupportFunction(ConvexShape::ESupportMode::IncludeConvexRadius, buffer, mScale);
        Vec3 normal = mGround.Multiply3x3(mPiece->normal);
        Vec3 down = mTransform.Multiply3x3Transposed(-normal);
        Vec3 lowest = mTransform * support->GetSupport(down);
        float depth = mPiece->normal.Dot(mPiece->corners[0] - mToGround * lowest);
        hit.mContactPointOn1 = lowest;
        hit.mContactPointOn2 = lowest + depth * normal;
        hit.mPenetrationAxis = -normal;
        hit.mPenetrationDepth = depth;
        if (!hit.mShape2Face.empty())
        {
            hit.mShape1Face.clear();
            mConvex->GetSupportingFace(SubShapeID(), -down, mScale, mTransform, hit.mShape1Face);
        }
        return depth;
    }

    // Whether a point is over the triangle, or past it only by a seam.
    bool IsOver(Vec3Arg point) const
    {
        Vec3 at = mToGround * point;
        float share[3];
        ClosestPoint::GetBaryCentricCoordinates(mPiece->corners[0] - at, mPiece->corners[1] - at, mPiece->corners[2] - at, share[0], share[1], share[2]);
        for (uint e = 0; e < 3; ++e)
            if (!IsSeam(e) && share[(e + 2) % 3] < 0.0f)
                return false;
        return true;
    }

    CollideShapeCollector &mTo;
    const ConvexShape *mConvex;
    Vec3 mScale;
    Mat44 mTransform; // the limb's
    Mat44 mGround;
    Mat44 mToGround;
    Vec3 mMiddle; // the limb's, in the ground's space
};

void Ground::sCollide(const Shape *convex, const Shape *shape, Vec3Arg scale1, Vec3Arg scale2, Mat44Arg transform1, Mat44Arg transform2, const SubShapeIDCreator &creator1, const SubShapeIDCreator &creator2, const CollideShapeSettings &settings, CollideShapeCollector &collector, const ShapeFilter &filter)
{
    const Ground &ground = *static_cast<const Ground *>(shape);
    CollideShapeSettings every_edge = settings;
    every_edge.mActiveEdgeMode = EActiveEdgeMode::CollideWithAll;
    OverSeams over_seams(collector, static_cast<const ConvexShape *>(convex), scale1, transform1, transform2);
    CollideConvexVsTriangles triangles(static_cast<const ConvexShape *>(convex), scale1, scale2, transform1, transform2, creator1.GetID(), every_edge, over_seams);
    AABox bounds = convex->GetWorldSpaceBounds(transform2.InversedRotationTranslation() * transform1, scale1);
    bounds.ExpandBy(Vec3::sReplicate(settings.mMaxSeparationDistance));
    bool is_behind = false;
    for (uint i = 0; i < ground.mCount && !collector.ShouldEarlyOut(); ++i)
    {
        const Piece &piece = ground.mPieces[i];
        const Shape *solid = piece.solid.Get();
        if (solid == nullptr)
        {
            // It may be wholly behind.
            over_seams.mPiece = &piece;
            is_behind |= over_seams.IsBehind();
        }
        if (!bounds.Overlaps(piece.bounds))
            continue;
        SubShapeIDCreator creator = creator2.PushID(i, cBits);
        if (solid != nullptr)
            CollisionDispatch::sCollideShapeVsShape(convex, solid, scale1, Vec3::sOne(), transform1,
                transform2 * Mat44::sRotationTranslation(piece.rotation, piece.position), creator1, creator, settings, collector, filter);
        else
            triangles.Collide(piece.corners[0], piece.corners[1], piece.corners[2], piece.active_edges, creator.GetID());
    }
    if (!is_behind || collector.ShouldEarlyOut())
        return;
    // A limb beside a thin wall is behind the wall's other side, and one by a ridge behind the far slope. The triangle
    // nearest its middle says whether it's in the ground. Of those that are as near, that's the one it's further from the
    // plane of, and of a sheet's two sides the one it's in front of, though the sheet be as thick as a tie allows.
    // Where a wall's foot goes down through a floor, a limb pushed under the floor beside it falls on once its middle is
    // further under the floor than it is from the wall: the foot is nearest then, and it's in front of that. One that's in
    // the wall as well is pushed out of it first, and falls from a little deeper.
    float away[SJ_MAX_PIECES], distance = FLT_MAX;
    for (uint i = 0; i < ground.mCount; ++i)
    {
        over_seams.mPiece = &ground.mPieces[i];
        away[i] = over_seams.mPiece->solid.Get() == nullptr ? over_seams.Distance() : FLT_MAX;
        distance = min(distance, away[i]);
    }
    // And of those one the middle is over lifts it: tiles side by side may share no corner, and then they have no seam.
    const Piece *lifts = nullptr;
    float from_plane = 0.0f, lifts_from = 0.0f;
    bool is_in = false;
    for (uint i = 0; i < ground.mCount; ++i)
    {
        if (away[i] > distance + cSameCorner)
            continue;
        over_seams.mPiece = &ground.mPieces[i];
        float in_front = over_seams.InFront(), from = std::abs(in_front) + (in_front > 0.0f ? 2.0f * cSameCorner : 0.0f);
        if (from > from_plane)
        {
            from_plane = from;
            is_in = in_front < 0.0f;
        }
        if (from > lifts_from && over_seams.IsBehind())
        {
            lifts_from = from;
            lifts = over_seams.mPiece;
        }
    }
    if (is_in && lifts != nullptr)
    {
        over_seams.mPiece = lifts;
        over_seams.LiftOut(creator1.GetID(), creator2.PushID(uint(lifts - ground.mPieces), cBits).GetID(), settings.mCollectFacesMode == ECollectFacesMode::CollectFaces);
    }
}

void Ground::sCast(const ShapeCast &cast, const ShapeCastSettings &settings, const Shape *shape, Vec3Arg scale, const ShapeFilter &filter, Mat44Arg transform, const SubShapeIDCreator &creator1, const SubShapeIDCreator &creator2, CastShapeCollector &collector)
{
    const Ground &ground = *static_cast<const Ground *>(shape);
    CastConvexVsTriangles triangles(cast, settings, scale, transform, creator1, collector);
    Vec3 middle = cast.mShapeWorldBounds.GetCenter();
    Vec3 extent = cast.mShapeWorldBounds.GetExtent() + Vec3::sReplicate(settings.mExtraConvexRadius);
    RayInvDirection direction(cast.mDirection);
    for (uint i = 0; i < ground.mCount && !collector.ShouldEarlyOut(); ++i)
    {
        const Piece &piece = ground.mPieces[i];
        const Shape *solid = piece.solid.Get();
        bool everywhere = solid != nullptr && solid->GetSubType() == EShapeSubType::Plane;
        if (!everywhere && RayAABox(middle, direction, piece.bounds.mMin - extent, piece.bounds.mMax + extent) > collector.GetPositiveEarlyOutFraction())
            continue;
        SubShapeIDCreator creator = creator2.PushID(i, cBits);
        if (solid != nullptr)
        {
            Mat44 place = Mat44::sRotationTranslation(piece.rotation, piece.position);
            CollisionDispatch::sCastShapeVsShapeLocalSpace(cast.PostTransformed(place.InversedRotationTranslation()), settings,
                solid, Vec3::sOne(), filter, transform * place, creator1, creator, collector);
        }
        else
            triangles.Cast(piece.corners[0], piece.corners[1], piece.corners[2], piece.active_edges, creator.GetID());
    }
}

void Ground::Register()
{
    for (EShapeSubType convex : sConvexSubShapeTypes)
    {
        CollisionDispatch::sRegisterCollideShape(convex, EShapeSubType::User2, sCollide);
        CollisionDispatch::sRegisterCastShape(convex, EShapeSubType::User2, sCast);
    }
}

void Ground::Write(StreamOut &out) const
{
    out.Write(mCount);
    for (uint i = 0; i < mCount; ++i)
    {
        const Piece &piece = mPieces[i];
        out.Write(piece.position);
        out.Write(piece.rotation);
        for (const Vec3 &corner : piece.corners)
            out.Write(corner);
        out.Write(piece.active_edges);
        if (const Shape *solid = piece.solid.Get())
            solid->SaveBinaryState(out);
    }
}
