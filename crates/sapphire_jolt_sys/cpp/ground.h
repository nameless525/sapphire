// The ground under a figure, as one static shape over storage of its own: changing it touches no heap and no tree.
#pragma once

#include <Jolt/Jolt.h>

#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/CylinderShape.h>
#include <Jolt/Physics/Collision/Shape/PlaneShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/Shape/TaperedCapsuleShape.h>

#include "figure.h"

#include <algorithm>
#include <cstring>
#include <new>
#include <utility>

// Room for one of Jolt's shapes, made in place.
class Placed
{
public:
    Placed() = default;
    Placed(const Placed &) = delete;
    Placed &operator=(const Placed &) = delete;
    ~Placed() { Clear(); }

    template <class T, class... Args>
    const JPH::Shape *Make(Args &&...args)
    {
        static_assert(sizeof(T) <= cSize && alignof(T) <= 16);
        Clear();
        T *made = ::new (static_cast<void *>(mStorage)) T(std::forward<Args>(args)...);
        made->SetEmbedded();
        return mShape = made;
    }
    void Clear()
    {
        if (mShape != nullptr)
            mShape->~Shape();
        mShape = nullptr;
    }
    const JPH::Shape *Get() const { return mShape; }

private:
    static constexpr size_t cSize = std::max({ sizeof(JPH::BoxShape), sizeof(JPH::SphereShape), sizeof(JPH::CapsuleShape), sizeof(JPH::CylinderShape), sizeof(JPH::PlaneShape), sizeof(JPH::TaperedCapsuleShape) });
    alignas(16) JPH::uint8 mStorage[cSize];
    const JPH::Shape *mShape = nullptr;
};

// How round a box's edges are, in metres. Its faces stay where they are. Where shapes are no deeper in each other than
// this, Jolt finds the way out surely; deeper, and with none at all, it now and then finds the wrong one.
inline float Rounding(JPH::Vec3Arg half) { return std::min(0.01f, 0.5f * half.ReduceMin()); }

class Ground final : public JPH::Shape
{
public:
    JPH_OVERRIDE_NEW_DELETE

    Ground() : Shape(JPH::EShapeType::User2, JPH::EShapeSubType::User2) { }

    static bool IsValid(const SjPiece &piece);
    // Tells Jolt how a convex shape meets one. Once, after its own types.
    static void Register();

    // Whether these are the pieces it has.
    bool IsMadeOf(const SjPiece *pieces, JPH::uint count) const { return count == mCount && (count == 0 || std::memcmp(pieces, mGiven, count * sizeof(SjPiece)) == 0); }
    // Whether it has this piece in this place.
    bool Has(JPH::uint place, const SjPiece &piece) const { return place < mCount && std::memcmp(&piece, &mGiven[place], sizeof(SjPiece)) == 0; }
    void Set(const SjPiece *pieces, JPH::uint count);
    // Which place a contact's part of it is.
    static JPH::uint sPlace(const JPH::SubShapeID &part)
    {
        JPH::SubShapeID rest;
        return part.PopID(cBits, rest);
    }

    bool MustBeStatic() const override { return true; }
    // As large as it could ever be, so that no tree has to hear of a change.
    JPH::AABox GetLocalBounds() const override { return JPH::AABox(JPH::Vec3::sReplicate(-1.0e5f), JPH::Vec3::sReplicate(1.0e5f)); }
    JPH::uint GetSubShapeIDBitsRecursive() const override { return cBits; }
    float GetInnerRadius() const override { return 0.0f; }
    JPH::MassProperties GetMassProperties() const override { return {}; }
    const JPH::PhysicsMaterial *GetMaterial(const JPH::SubShapeID &) const override;
    JPH::Vec3 GetSurfaceNormal(const JPH::SubShapeID &, JPH::Vec3Arg) const override { return JPH::Vec3::sAxisY(); }
    bool IsValidScale(JPH::Vec3Arg scale) const override { return scale == JPH::Vec3::sOne(); }
    Stats GetStats() const override { return Stats(sizeof(*this), 0); }
    float GetVolume() const override { return 0.0f; }

    // A figure's parts are all that ever meets it. The rest of Jolt's interface meets nothing.
    bool CastRay(const JPH::RayCast &, const JPH::SubShapeIDCreator &, JPH::RayCastResult &) const override { return false; }
    void CastRay(const JPH::RayCast &, const JPH::RayCastSettings &, const JPH::SubShapeIDCreator &, JPH::CastRayCollector &, const JPH::ShapeFilter &) const override { }
    void CollidePoint(JPH::Vec3Arg, const JPH::SubShapeIDCreator &, JPH::CollidePointCollector &, const JPH::ShapeFilter &) const override { }
    void CollideSoftBodyVertices(JPH::Mat44Arg, JPH::Vec3Arg, const JPH::CollideSoftBodyVertexIterator &, JPH::uint, int) const override { }
    void GetSubmergedVolume(JPH::Mat44Arg, JPH::Vec3Arg, const JPH::Plane &, float &total, float &submerged, JPH::Vec3 &centre) const override;
    void GetTrianglesStart(GetTrianglesContext &, const JPH::AABox &, JPH::Vec3Arg, JPH::QuatArg, JPH::Vec3Arg) const override { }
    int GetTrianglesNext(GetTrianglesContext &, int, JPH::Float3 *, const JPH::PhysicsMaterial **) const override { return 0; }

    // Changes when the ground does, for the state's bytes.
    void Write(JPH::StreamOut &out) const;

private:
    static constexpr JPH::uint cBits = 7;
    static_assert(SJ_MAX_PIECES == 1u << cBits);

    struct Piece
    {
        JPH::AABox bounds;
        // A solid's place, or a triangle's corners.
        JPH::Vec3 position;
        JPH::Quat rotation;
        JPH::Vec3 corners[3];
        JPH::Vec3 normal; // a triangle's front
        JPH::uint8 active_edges;
        Placed solid; // empty for a triangle
    };

    class OverSeams;

    void FindActiveEdges();

    static void sCollide(const Shape *convex, const Shape *ground, JPH::Vec3Arg scale1, JPH::Vec3Arg scale2, JPH::Mat44Arg transform1, JPH::Mat44Arg transform2, const JPH::SubShapeIDCreator &creator1, const JPH::SubShapeIDCreator &creator2, const JPH::CollideShapeSettings &settings, JPH::CollideShapeCollector &collector, const JPH::ShapeFilter &filter);
    static void sCast(const JPH::ShapeCast &cast, const JPH::ShapeCastSettings &settings, const Shape *ground, JPH::Vec3Arg scale, const JPH::ShapeFilter &filter, JPH::Mat44Arg transform, const JPH::SubShapeIDCreator &creator1, const JPH::SubShapeIDCreator &creator2, JPH::CastShapeCollector &collector);

    Piece mPieces[SJ_MAX_PIECES];
    SjPiece mGiven[SJ_MAX_PIECES];
    JPH::uint mCount = 0;
};
