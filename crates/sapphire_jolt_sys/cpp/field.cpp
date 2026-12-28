#include "field.h"
#include "wide.h"

#include <Jolt/Physics/Collision/ActiveEdges.h>
#include <Jolt/Physics/Collision/CastConvexVsTriangles.h>
#include <Jolt/Physics/Collision/CastSphereVsTriangles.h>
#include <Jolt/Physics/Collision/CollideConvexVsTriangles.h>
#include <Jolt/Physics/Collision/CollideSphereVsTriangles.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/PhysicsMaterial.h>
#include <Jolt/Physics/Collision/ShapeCast.h>

#include <algorithm>
#include <cfloat>
#include <cmath>

using namespace JPH;

namespace {

// How far past a box's edges a walk looks: more than rounding moves a box or a square in a field as large as a zone.
constexpr float cMargin = 1.0e-3f;

// Two triangles that turn by less than 5° from each other are one surface, as Jolt's meshes have it.
constexpr float cActiveEdgeCos = 0.996195f;

Vec3 NormalOf(Vec3Arg a, Vec3Arg b, Vec3Arg c) { return (b - a).Cross(c - a).Normalized(); }

} // namespace

Field::Field(const SjField &field, const uint16_t *heights, const uint32_t *holes) :
    Shape(EShapeType::User1, EShapeSubType::User1),
    mSpacing(field.spacing),
    mColumns(field.columns - 1),
    mRows(field.rows - 1),
    mTriangleBits(32 - CountLeadingZeros(2 * mColumns * mRows - 1)),
    mMin(double(field.height_min)),
    mSpan(double(field.height_max) - double(field.height_min)),
    // Heights are the world's, so past 2 km their own rounding is what counts.
    mHeightMargin(max(cMargin, 4.0f * FLT_EPSILON * max(std::abs(field.height_min), std::abs(field.height_max)))),
    mHeights(heights, heights + size_t(field.columns) * field.rows),
    mHoles(holes, holes + (size_t(mColumns) * mRows + 31) / 32)
{
    auto [low, high] = std::minmax_element(mHeights.begin(), mHeights.end());
    uint32 at_low = uint32(low - mHeights.begin()), at_high = uint32(high - mHeights.begin());
    mBounds = AABox(Vec3(0.0f, Height(at_low % field.columns, at_low / field.columns), 0.0f),
        Vec3(float(mColumns) * mSpacing, Height(at_high % field.columns, at_high / field.columns), float(mRows) * mSpacing));
}

const PhysicsMaterial *Field::GetMaterial(const SubShapeID &) const { return PhysicsMaterial::sDefault; }

void Field::GetSubmergedVolume(Mat44Arg, Vec3Arg, const Plane &, float &total, float &submerged, Vec3 &centre) const
{
    total = submerged = 0.0f;
    centre = Vec3::sZero();
}

uint32 Field::TriangleOf(const SubShapeID &id) const
{
    SubShapeID rest;
    return id.PopID(mTriangleBits, rest);
}

Vec3 Field::GetSurfaceNormal(const SubShapeID &id, Vec3Arg) const
{
    uint32 triangle = TriangleOf(id);
    Square square = SquareAt(triangle / 2 % mColumns, triangle / 2 / mColumns);
    const Vec3(&at)[4] = square.corners;
    Vec3 first = at[3] - at[0], second = (triangle & 1) == 0 ? at[2] - at[0] : at[1] - at[0];
    return ((triangle & 1) == 0 ? second.Cross(first) : first.Cross(second)).Normalized();
}

bool Field::CornersOf(uint32 triangle, Vec3 (&out)[3]) const
{
    if (triangle / 2 >= mColumns * mRows)
        return false;
    Square square = SquareAt(triangle / 2 % mColumns, triangle / 2 / mColumns);
    const Vec3(&at)[4] = square.corners;
    bool first = (triangle & 1) == 0;
    out[0] = at[0], out[1] = at[first ? 2 : 3], out[2] = at[first ? 3 : 1];
    return true;
}

void Field::GetSupportingFace(const SubShapeID &id, Vec3Arg, Vec3Arg, Mat44Arg transform, SupportingFace &out) const
{
    Vec3 corners[3];
    CornersOf(TriangleOf(id), corners);
    out.resize(3);
    for (uint i = 0; i < 3; ++i)
        out[i] = transform * corners[i];
}

// The engine's rule to the bit: in double, and rounded once.
float Field::Height(uint32 i, uint32 j) const
{
    return float(mMin + double(mHeights[size_t(j) * (mColumns + 1) + i]) * mSpan / 65535.0);
}

Field::Square Field::SquareAt(uint32 i, uint32 j) const
{
    float h00 = Height(i, j), h10 = Height(i + 1, j), h01 = Height(i, j + 1), h11 = Height(i + 1, j + 1);
    float x0 = float(i) * mSpacing, x1 = float(i + 1) * mSpacing;
    float z0 = float(j) * mSpacing, z1 = float(j + 1) * mSpacing;
    return { { Vec3(x0, h00, z0), Vec3(x1, h10, z0), Vec3(x0, h01, z1), Vec3(x1, h11, z1) },
        min(min(h00, h10), min(h01, h11)), max(max(h00, h10), max(h01, h11)) };
}

bool Field::IsOnRim(Vec3Arg a, Vec3Arg b) const
{
    auto on = [&](int axis, float side) { return std::abs(a[axis] - side) < cMargin && std::abs(b[axis] - side) < cMargin; };
    return on(0, 0.0f) || on(0, float(mColumns) * mSpacing) || on(2, 0.0f) || on(2, float(mRows) * mSpacing);
}

// A triangle's edges, a bit each from its first corner on, that a body sliding over them may catch on: a ridge and the
// edge of a hole, and not the field's rim, where a terrain's next field goes on.
uint8 Field::ActiveEdges(uint32 triangle, Vec3Arg a, Vec3Arg b, Vec3Arg c) const
{
    uint32 square = triangle / 2, i = square % mColumns, j = square / mColumns;
    Vec3 normal = NormalOf(a, b, c);
    auto active = [&](bool inside, uint32 beside, Vec3Arg from, Vec3Arg to) {
        if (!inside)
            return false;
        Vec3 at[3];
        if (IsHole(beside / 2) || !CornersOf(beside, at))
            return true;
        return JPH::ActiveEdges::IsEdgeActive(normal, NormalOf(at[0], at[1], at[2]), to - from, cActiveEdgeCos);
    };
    bool first, second, third;
    if ((triangle & 1) == 0) // (i, j), (i, j + 1), (i + 1, j + 1)
    {
        first = active(i > 0, triangle - 1, a, b);
        second = active(j + 1 < mRows, triangle + 2 * mColumns + 1, b, c);
        third = active(true, triangle + 1, c, a);
    }
    else // (i, j), (i + 1, j + 1), (i + 1, j)
    {
        first = active(true, triangle - 1, a, b);
        second = active(i + 1 < mColumns, triangle + 1, b, c);
        third = active(j > 0, triangle - 2 * mColumns - 1, c, a);
    }
    return uint8((first ? 1 : 0) | (second ? 2 : 0) | (third ? 4 : 0));
}

// The squares along one axis that low to high reaches, as a half-open range.
bool Field::Span(float low, float high, uint32 count, uint32 &first, uint32 &last) const
{
    float from = std::floor(low / mSpacing), to = std::floor(high / mSpacing), end = float(count - 1);
    if (!(from <= to && to >= 0.0f && from <= end)) // so that NaN fails too
        return false;
    first = uint32(max(from, 0.0f));
    last = uint32(min(to, end)) + 1;
    return true;
}

template <class Reach, class Visit>
void Field::Walk(const AABox &box, Vec3Arg direction, Reach reach, Visit visit) const
{
    Vec3 margin(cMargin, mHeightMargin, cMargin);
    Vec3 low = box.mMin - margin, high = box.mMax + margin;
    // The axis it moves on most, X or Z, and the other.
    uint a = std::abs(direction.GetX()) >= std::abs(direction.GetZ()) ? 0 : 2, c = 2 - a;
    uint32 lines = a == 0 ? mColumns : mRows, across = a == 0 ? mRows : mColumns;
    float step = direction[a], travel = step == 0.0f ? 0.0f : step * reach();
    uint32 first, last;
    if (!Span(low[a] + min(travel, 0.0f), high[a] + max(travel, 0.0f), lines, first, last))
        return;
    for (uint32 n = 0; n < last - first; ++n)
    {
        uint32 line = step >= 0.0f ? first + n : last - 1 - n;
        // While the box is over this line: always, for one that doesn't move along it.
        float best = reach(), enter = 0.0f, leave = best;
        if (step != 0.0f)
        {
            float t0 = (float(line) * mSpacing - high[a]) / step, t1 = (float(line + 1) * mSpacing - low[a]) / step;
            enter = min(t0, t1);
            leave = max(t0, t1);
        }
        if (enter > best)
            break; // and so would every line after it
        float from = max(enter, 0.0f), to = min(leave, best);
        if (from > to)
            continue;
        auto moved = [&](uint axis, float &lowest, float &highest) {
            float p = direction[axis] == 0.0f ? 0.0f : from * direction[axis];
            float q = direction[axis] == 0.0f ? 0.0f : to * direction[axis];
            lowest = low[axis] + min(p, q);
            highest = high[axis] + max(p, q);
        };
        float side_low, side_high, below, above;
        moved(c, side_low, side_high);
        moved(1, below, above);
        uint32 near, far;
        if (!Span(side_low, side_high, across, near, far))
            continue;
        for (uint32 m = 0; m < far - near; ++m)
        {
            uint32 k = direction[c] >= 0.0f ? near + m : far - 1 - m;
            uint32 i = a == 0 ? line : k, j = a == 0 ? k : line, index = j * mColumns + i;
            if (IsHole(index))
                continue;
            Square square = SquareAt(i, j);
            if (square.low <= above && square.high >= below && !visit(square, index))
                return;
        }
    }
}

template <class Reach, class Visit>
void Field::Triangles(const AABox &box, Vec3Arg direction, const SubShapeIDCreator &creator, EActiveEdgeMode edges, Reach reach, Visit visit) const
{
    Walk(box, direction, reach, [&](const Square &square, uint32 index) {
        auto hand = [&](uint32 triangle, Vec3Arg a, Vec3Arg b, Vec3Arg c) {
            uint8 active = edges == EActiveEdgeMode::CollideWithAll ? 0b111 : ActiveEdges(triangle, a, b, c);
            return visit(a, b, c, active, creator.PushID(triangle, mTriangleBits).GetID());
        };
        // Cut from (i, j) to (i + 1, j + 1), each half counter-clockwise from above.
        const Vec3(&at)[4] = square.corners;
        return hand(2 * index, at[0], at[2], at[3]) && hand(2 * index + 1, at[0], at[3], at[1]);
    });
}

template <class Against>
void Field::sCast(const ShapeCast &cast, const ShapeCastSettings &settings, const Shape *shape, Vec3Arg scale, const ShapeFilter &, Mat44Arg transform, const SubShapeIDCreator &creator1, const SubShapeIDCreator &creator2, CastShapeCollector &collector)
{
    Against against(cast, settings, scale, transform, creator1, collector);
    AABox box = cast.mShapeWorldBounds;
    box.ExpandBy(Vec3::sReplicate(settings.mExtraConvexRadius));
    auto reach = [&] { return collector.GetPositiveEarlyOutFraction(); };
    static_cast<const Field *>(shape)->Triangles(box, cast.mDirection, creator2, settings.mActiveEdgeMode, reach, [&](Vec3Arg a, Vec3Arg b, Vec3Arg c, uint8 active, const SubShapeID &id) {
        if (IsWide(a, b, c))
            CastAtWide(cast, settings, transform, creator1, a, b, c, id, collector);
        else
            against.Cast(a, b, c, active, id);
        return !collector.ShouldEarlyOut();
    });
}

template <class Moving, class Against>
void Field::sCollide(const Shape *shape1, const Shape *shape2, Vec3Arg scale1, Vec3Arg scale2, Mat44Arg transform1, Mat44Arg transform2, const SubShapeIDCreator &creator1, const SubShapeIDCreator &creator2, const CollideShapeSettings &settings, CollideShapeCollector &collector, const ShapeFilter &)
{
    Against against(static_cast<const Moving *>(shape1), scale1, scale2, transform1, transform2, creator1.GetID(), settings, collector);
    AABox box = shape1->GetLocalBounds().Scaled(scale1).Transformed(transform2.InversedRotationTranslation() * transform1);
    box.ExpandBy(Vec3::sReplicate(settings.mMaxSeparationDistance));
    static_cast<const Field *>(shape2)->Triangles(box, Vec3::sZero(), creator2, settings.mActiveEdgeMode, [] { return 0.0f; }, [&](Vec3Arg a, Vec3Arg b, Vec3Arg c, uint8 active, const SubShapeID &id) {
        if (IsWide(a, b, c))
            CollideWithWide(shape1, transform1, transform2, creator1, settings, a, b, c, id, collector);
        else
            against.Collide(a, b, c, active, id);
        return !collector.ShouldEarlyOut();
    });
}

void Field::Register()
{
    for (EShapeSubType convex : sConvexSubShapeTypes)
    {
        CollisionDispatch::sRegisterCastShape(convex, EShapeSubType::User1, sCast<CastConvexVsTriangles>);
        CollisionDispatch::sRegisterCollideShape(convex, EShapeSubType::User1, sCollide<ConvexShape, CollideConvexVsTriangles>);
    }
    // By formulas, where the others search.
    CollisionDispatch::sRegisterCastShape(EShapeSubType::Sphere, EShapeSubType::User1, sCast<CastSphereVsTriangles>);
    CollisionDispatch::sRegisterCollideShape(EShapeSubType::Sphere, EShapeSubType::User1, sCollide<SphereShape, CollideSphereVsTriangles>);
}
