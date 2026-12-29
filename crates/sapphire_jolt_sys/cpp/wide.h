// Triangles much wider than what moves over them.
//
// Jolt's searches work in single precision over a triangle's whole size, and what they say of one kilometres wide can be
// a metre off: a body would stop in the air over it. So they get the piece of such a triangle near the body, cut in
// double precision.
#pragma once

#include <Jolt/Jolt.h>

#include <Jolt/Core/StaticArray.h>
#include <Jolt/Math/DVec3.h>
#include <Jolt/Physics/Collision/CastConvexVsTriangles.h>
#include <Jolt/Physics/Collision/CollideConvexVsTriangles.h>
#include <Jolt/Physics/Collision/ShapeCast.h>

#include <algorithm>
#include <cfloat>
#include <cmath>

// Wider than this along an axis, a triangle is cut. Up to it, Jolt's answers are off by millimetres at most, which its
// closest-point search then takes off them.
constexpr float cWidestTriangle = 32.0f;

inline bool IsWide(JPH::Vec3Arg a, JPH::Vec3Arg b, JPH::Vec3Arg c)
{
    return (JPH::Vec3::sMax(JPH::Vec3::sMax(a, b), c) - JPH::Vec3::sMin(JPH::Vec3::sMin(a, b), c)).ReduceMax() > cWidestTriangle;
}

// A triangle cut to a box has at most a corner more for each of its sides.
using Piece = JPH::StaticArray<JPH::DVec3, 9>;

// The part of a triangle that's in a box, in the same order round, and whether that's all of it.
inline bool CutTo(const JPH::DVec3 (&triangle)[3], JPH::DVec3Arg low, JPH::DVec3Arg high, Piece &out)
{
    out.clear();
    for (const JPH::DVec3 &corner : triangle)
        out.push_back(corner);
    bool whole = true;
    for (int axis = 0; axis < 3; ++axis)
        for (double side : { -1.0, 1.0 })
        {
            double limit = side < 0.0 ? low[axis] : high[axis];
            auto past = [&](const JPH::DVec3 &p) { return side * (p[axis] - limit) > 0.0; };
            if (std::none_of(out.begin(), out.end(), past))
                continue;
            whole = false;
            Piece from = out;
            out.clear();
            for (JPH::uint i = 0; i < from.size(); ++i)
            {
                JPH::DVec3 p = from[i], q = from[(i + 1) % from.size()];
                if (!past(p))
                    out.push_back(p);
                if (past(p) != past(q))
                {
                    JPH::DVec3 cut = p + (limit - p[axis]) / (q[axis] - p[axis]) * (q - p);
                    cut.SetComponent(axis, limit);
                    out.push_back(cut);
                }
            }
            if (out.empty())
                return false;
        }
    return whole;
}

// Hands `visit` a piece as triangles.
template <class Visit>
void EachTriangle(const Piece &piece, Visit visit)
{
    for (JPH::uint i = 2; i < piece.size(); ++i)
        visit(JPH::Vec3(piece[0]), JPH::Vec3(piece[i - 1]), JPH::Vec3(piece[i]));
}

// A convex shape's cast against a wide triangle, both in one space, which `transform` takes to the world.
inline void CastAtWide(const JPH::ShapeCast &cast, const JPH::ShapeCastSettings &settings, JPH::Mat44Arg transform, const JPH::SubShapeIDCreator &creator1, JPH::Vec3Arg a, JPH::Vec3Arg b, JPH::Vec3Arg c, const JPH::SubShapeID &id, JPH::CastShapeCollector &collector)
{
    using namespace JPH;
    // From where the shape starts, so that single precision has only the way there to hold.
    Vec3 origin = cast.mCenterOfMassStart.GetTranslation();
    const DVec3 corners[3] = { DVec3(a) - DVec3(origin), DVec3(b) - DVec3(origin), DVec3(c) - DVec3(origin) };
    ShapeCast near(cast.mShape, cast.mScale, cast.mCenterOfMassStart.GetRotation(), cast.mDirection);
    CastConvexVsTriangles against(near, settings, Vec3::sOne(), transform * Mat44::sTranslation(origin), creator1, collector);
    AABox box = near.mShapeWorldBounds;
    box.ExpandBy(Vec3::sReplicate(settings.mExtraConvexRadius + 0.01f));
    DVec3 centre(box.GetCenter()), half(box.GetExtent()), way(cast.mDirection);

    // The stretch of its way on which the box is among the triangle's bounds and across its plane.
    double enter = 0.0, leave = double(collector.GetPositiveEarlyOutFraction());
    auto within = [&](DVec3Arg axis, double least, double most) {
        double at = axis.Dot(centre), speed = axis.Dot(way), reach = axis.Abs().Dot(half);
        least -= at + reach;
        most += reach - at;
        if (speed == 0.0)
        {
            if (!(least <= 0.0 && most >= 0.0))
                leave = -1.0;
            return;
        }
        enter = max(enter, min(least / speed, most / speed));
        leave = min(leave, max(least / speed, most / speed));
    };
    for (int axis = 0; axis < 3; ++axis)
    {
        DVec3 unit = DVec3::sZero();
        unit.SetComponent(axis, 1.0);
        within(unit, min(corners[0][axis], min(corners[1][axis], corners[2][axis])), max(corners[0][axis], max(corners[1][axis], corners[2][axis])));
    }
    DVec3 normal = (corners[1] - corners[0]).Cross(corners[2] - corners[0]);
    if (double length = normal.Length(); length > 0.0)
    {
        normal /= length;
        within(normal, normal.Dot(corners[0]), normal.Dot(corners[0]));
    }

    // A stretch at a time, so that no piece is wide either.
    double length = way.Length(), step = length > 0.0 ? 0.5 * double(cWidestTriangle) / length : DBL_MAX;
    for (double from = enter; from <= leave && from <= double(collector.GetPositiveEarlyOutFraction()) && !collector.ShouldEarlyOut(); from += step)
    {
        DVec3 first = centre + from * way, last = centre + min(from + step, leave) * way;
        Piece piece;
        CutTo(corners, DVec3::sMin(first, last) - half, DVec3::sMax(first, last) + half, piece);
        EachTriangle(piece, [&](Vec3Arg p, Vec3Arg q, Vec3Arg r) { against.Cast(p, q, r, 0b111, id); });
    }
}

// The same where they stand: `transform1` and `transform2` take each to one space.
inline void CollideWithWide(const JPH::Shape *shape, JPH::Mat44Arg transform1, JPH::Mat44Arg transform2, const JPH::SubShapeIDCreator &creator1, const JPH::CollideShapeSettings &settings, JPH::Vec3Arg a, JPH::Vec3Arg b, JPH::Vec3Arg c, const JPH::SubShapeID &id, JPH::CollideShapeCollector &collector)
{
    using namespace JPH;
    Mat44 place = transform2.InversedRotationTranslation() * transform1;
    Vec3 origin = place.GetTranslation();
    const DVec3 corners[3] = { DVec3(a) - DVec3(origin), DVec3(b) - DVec3(origin), DVec3(c) - DVec3(origin) };
    AABox box = shape->GetLocalBounds().Transformed(place.GetRotation());
    box.ExpandBy(Vec3::sReplicate(settings.mMaxSeparationDistance + 0.01f));
    // Past the box, so that the piece's own sides aren't a way out of it.
    DVec3 past(Vec3::sReplicate(0.5f * cWidestTriangle));
    Piece piece;
    CutTo(corners, DVec3(box.mMin) - past, DVec3(box.mMax) + past, piece);
    CollideConvexVsTriangles against(static_cast<const ConvexShape *>(shape), Vec3::sOne(), Vec3::sOne(), transform1, transform2 * Mat44::sTranslation(origin), creator1.GetID(), settings, collector);
    EachTriangle(piece, [&](Vec3Arg p, Vec3Arg q, Vec3Arg r) {
        if (!collector.ShouldEarlyOut())
            against.Collide(p, q, r, 0b111, id);
    });
}
