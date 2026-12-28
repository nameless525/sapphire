// A height field as the engine defines it (sapphire_physics, src/field.rs), as a shape Jolt can cast against.
//
// Jolt's own HeightFieldShape isn't used: it stores heights in steps of its own, cuts holes by sample and not by square,
// and needs as many rows as columns.
#pragma once

#include <Jolt/Jolt.h>

#include <Jolt/Physics/Collision/CollideShape.h>
#include <Jolt/Physics/Collision/Shape/Shape.h>

#include "bridge.h"

class Field final : public JPH::Shape
{
public:
    JPH_OVERRIDE_NEW_DELETE

    Field(const SjField &field, const uint16_t *heights, const uint32_t *holes);

    // Tells Jolt how a convex shape meets one. Once, after its own types.
    static void Register();

    bool MustBeStatic() const override { return true; }
    JPH::AABox GetLocalBounds() const override { return mBounds; }
    JPH::uint GetSubShapeIDBitsRecursive() const override { return mTriangleBits; }
    float GetInnerRadius() const override { return 0.0f; }
    JPH::MassProperties GetMassProperties() const override { return {}; }
    const JPH::PhysicsMaterial *GetMaterial(const JPH::SubShapeID &) const override;
    JPH::Vec3 GetSurfaceNormal(const JPH::SubShapeID &id, JPH::Vec3Arg) const override;
    void GetSupportingFace(const JPH::SubShapeID &id, JPH::Vec3Arg, JPH::Vec3Arg, JPH::Mat44Arg transform, SupportingFace &out) const override;
    bool IsValidScale(JPH::Vec3Arg scale) const override { return scale == JPH::Vec3::sOne(); }
    Stats GetStats() const override { return Stats(sizeof(*this) + mHeights.size() * 2 + mHoles.size() * 4, 0); }
    float GetVolume() const override { return 0.0f; }

    // A set asks nothing more of a field. The rest of Jolt's interface meets nothing.
    bool CastRay(const JPH::RayCast &, const JPH::SubShapeIDCreator &, JPH::RayCastResult &) const override { return false; }
    void CastRay(const JPH::RayCast &, const JPH::RayCastSettings &, const JPH::SubShapeIDCreator &, JPH::CastRayCollector &, const JPH::ShapeFilter &) const override { }
    void CollidePoint(JPH::Vec3Arg, const JPH::SubShapeIDCreator &, JPH::CollidePointCollector &, const JPH::ShapeFilter &) const override { }
    void CollideSoftBodyVertices(JPH::Mat44Arg, JPH::Vec3Arg, const JPH::CollideSoftBodyVertexIterator &, JPH::uint, int) const override { }
    void GetSubmergedVolume(JPH::Mat44Arg, JPH::Vec3Arg, const JPH::Plane &, float &total, float &submerged, JPH::Vec3 &centre) const override;
    void GetTrianglesStart(GetTrianglesContext &, const JPH::AABox &, JPH::Vec3Arg, JPH::QuatArg, JPH::Vec3Arg) const override { }
    int GetTrianglesNext(GetTrianglesContext &, int, JPH::Float3 *, const JPH::PhysicsMaterial **) const override { return 0; }

    // Two a square, in the squares' order along +X and then +Z: the one toward +Z first.
    JPH::uint32 TriangleOf(const JPH::SubShapeID &id) const;
    // False if there's none of that number.
    bool CornersOf(JPH::uint32 triangle, JPH::Vec3 (&out)[3]) const;
    // Whether two points, or one given twice, lie over one of its four sides.
    bool IsOnRim(JPH::Vec3Arg a, JPH::Vec3Arg b) const;

private:
    struct Square
    {
        JPH::Vec3 corners[4]; // (i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)
        float low, high;
    };

    float Height(JPH::uint32 i, JPH::uint32 j) const;
    bool IsHole(JPH::uint32 square) const { return (mHoles[square / 32] >> (square % 32) & 1) != 0; }
    Square SquareAt(JPH::uint32 i, JPH::uint32 j) const;
    JPH::uint8 ActiveEdges(JPH::uint32 triangle, JPH::Vec3Arg a, JPH::Vec3Arg b, JPH::Vec3Arg c) const;
    bool Span(float low, float high, JPH::uint32 count, JPH::uint32 &first, JPH::uint32 &last) const;

    // Hands `visit` the squares a box reaches as it moves, nearest line of them first, as far as `reach()`, which the
    // visits may shorten, until one returns false.
    template <class Reach, class Visit>
    void Walk(const JPH::AABox &box, JPH::Vec3Arg direction, Reach reach, Visit visit) const;

    // Its triangles that a box reaches, with their active edges and IDs, until `visit` returns false.
    template <class Reach, class Visit>
    void Triangles(const JPH::AABox &box, JPH::Vec3Arg direction, const JPH::SubShapeIDCreator &creator, JPH::EActiveEdgeMode edges, Reach reach, Visit visit) const;

    template <class Against>
    static void sCast(const JPH::ShapeCast &cast, const JPH::ShapeCastSettings &settings, const JPH::Shape *shape, JPH::Vec3Arg scale, const JPH::ShapeFilter &filter, JPH::Mat44Arg transform, const JPH::SubShapeIDCreator &creator1, const JPH::SubShapeIDCreator &creator2, JPH::CastShapeCollector &collector);
    template <class Moving, class Against>
    static void sCollide(const JPH::Shape *shape1, const JPH::Shape *shape2, JPH::Vec3Arg scale1, JPH::Vec3Arg scale2, JPH::Mat44Arg transform1, JPH::Mat44Arg transform2, const JPH::SubShapeIDCreator &creator1, const JPH::SubShapeIDCreator &creator2, const JPH::CollideShapeSettings &settings, JPH::CollideShapeCollector &collector, const JPH::ShapeFilter &filter);

    float mSpacing;
    JPH::uint32 mColumns; // squares, not samples
    JPH::uint32 mRows;
    JPH::uint mTriangleBits;
    double mMin;
    double mSpan;
    float mHeightMargin;
    JPH::AABox mBounds;
    JPH::Array<JPH::uint16> mHeights;
    JPH::Array<JPH::uint32> mHoles;
};
