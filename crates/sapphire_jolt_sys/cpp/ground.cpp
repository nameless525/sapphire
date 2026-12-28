#include "ground.h"

#include <Jolt/Core/StreamOut.h>
#include <Jolt/Geometry/RayAABox.h>
#include <Jolt/Physics/Collision/ActiveEdges.h>
#include <Jolt/Physics/Collision/CastConvexVsTriangles.h>
#include <Jolt/Physics/Collision/CollideConvexVsTriangles.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/PhysicsMaterial.h>
#include <Jolt/Physics/Collision/ShapeCast.h>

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

void Ground::sCollide(const Shape *convex, const Shape *shape, Vec3Arg scale1, Vec3Arg scale2, Mat44Arg transform1, Mat44Arg transform2, const SubShapeIDCreator &creator1, const SubShapeIDCreator &creator2, const CollideShapeSettings &settings, CollideShapeCollector &collector, const ShapeFilter &filter)
{
    const Ground &ground = *static_cast<const Ground *>(shape);
    CollideConvexVsTriangles triangles(static_cast<const ConvexShape *>(convex), scale1, scale2, transform1, transform2, creator1.GetID(), settings, collector);
    AABox bounds = convex->GetWorldSpaceBounds(transform2.InversedRotationTranslation() * transform1, scale1);
    bounds.ExpandBy(Vec3::sReplicate(settings.mMaxSeparationDistance));
    for (uint i = 0; i < ground.mCount && !collector.ShouldEarlyOut(); ++i)
    {
        const Piece &piece = ground.mPieces[i];
        if (!bounds.Overlaps(piece.bounds))
            continue;
        SubShapeIDCreator creator = creator2.PushID(i, cBits);
        if (const Shape *solid = piece.solid.Get())
            CollisionDispatch::sCollideShapeVsShape(convex, solid, scale1, Vec3::sOne(), transform1,
                transform2 * Mat44::sRotationTranslation(piece.rotation, piece.position), creator1, creator, settings, collector, filter);
        else
            triangles.Collide(piece.corners[0], piece.corners[1], piece.corners[2], piece.active_edges, creator.GetID());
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
