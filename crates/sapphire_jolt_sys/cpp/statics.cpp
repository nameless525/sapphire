// Static sets: what stands still in the engine's collision world, and shapes cast against it.
//
// Distances, normals and depths are Jolt's own, from its broad phase and its narrow one. Where one of them would
// break a rule the game rests on, it's put right here, from Jolt's answer on:
//
// - A round shape's stop goes on to where the two touch, by Jolt's closest points (Met::Touches).
// - A sharp box's normal and distance come from the directions that can part it from what it met (BoxMeets).
// - Cores that all but touch, and any core and a box, get their nearest points by formula (closest.h).
// - Shapes that touch along a line or over a face touch at the middle of it (middle.h, WherePairTouches). That's worked out
//   for the hits a caller keeps (sj_set_point), from what each hit carries.
// - A core that goes through the ground leaves by the side its centre is on, and one in a box by the nearest face
//   (Inside).
// - Whether a round shape overlaps something where it stands is settled by how far apart the two are (RoundOverlapped).
// - A triangle or a box much wider than what moves gives Jolt only its piece near the body (wide.h, CutBox). An overlap
//   with such a box asks for the piece only where the whole finds nothing (Overlaps).
//
// A ray is the caller's to settle on a triangle: Jolt's own slips between two that share an edge. It gets every triangle
// the ray may meet, found with the ray made a hair thick.
//
// The caller says how far it's still looking as the parts come.

#include "library.h"

#include "closest.h"
#include "field.h"
#include "middle.h"
#include "wide.h"

#include <Jolt/Core/ByteBuffer.h>
// After ByteBuffer, which it uses and doesn't include.
#include <Jolt/AABBTree/NodeCodec/NodeCodecQuadTreeHalfFloat.h>
#include <Jolt/AABBTree/TriangleCodec/TriangleCodecIndexed8BitPackSOA4Flags.h>
#include <Jolt/Core/StreamOut.h>
#include <Jolt/Geometry/ConvexSupport.h>
#include <Jolt/Geometry/EPAPenetrationDepth.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/AABoxCast.h>
#include <Jolt/Physics/Collision/BroadPhase/BroadPhaseQuery.h>
#include <Jolt/Physics/Collision/CastResult.h>
#include <Jolt/Physics/Collision/CollisionCollector.h>
#include <Jolt/Physics/Collision/CollideShape.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/RayCast.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/MeshShape.h>
#include <Jolt/Physics/Collision/Shape/RotatedTranslatedShape.h>
#include <Jolt/Physics/Collision/Shape/ScaledShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/Collision/Shape/StaticCompoundShape.h>
#include <Jolt/Physics/Collision/Shape/TriangleShape.h>
#include <Jolt/Physics/Collision/ShapeCast.h>
#include <Jolt/Physics/PhysicsSystem.h>

#include <algorithm>
#include <cfloat>
#include <cmath>
#include <cstddef>
#include <cstring>
#include <new>
#include <optional>

using namespace JPH;

// ---- Shapes

struct SjShape : public RefTarget<SjShape>
{
    JPH_OVERRIDE_NEW_DELETE

    explicit SjShape(const Shape *in_shape) : shape(in_shape)
    {
        AABox bounds = in_shape->GetLocalBounds();
        size = Vec3::sMax(bounds.mMin.Abs(), bounds.mMax.Abs()).ReduceMax();
        gHeld.fetch_add(1);
    }
    ~SjShape() { gHeld.fetch_sub(1); }

    bool HasTriangles() const { return shape->GetType() != EShapeType::Convex || shape->GetSubType() == EShapeSubType::Triangle; }

    uint32 TriangleOf(SubShapeID id) const;
    // A triangle's, from its centre. False if it has none of that number.
    bool CornersOf(uint32 triangle, DVec3 (&out)[3]) const;

    // A mesh as the caller gave it: Jolt's own rounds a corner to a two-millionth of the width it's stored over.
    VertexList corners;
    Array<StaticArray<uint32, 3>> triangles;

    RefConst<Shape> shape;
    float size; // no point of it is further from its centre along an axis
};

namespace {

// Past this a shape's own size loses to rounding, and squares of it to overflow.
constexpr float cMaxSize = 1.0e6f;

Vec3 Load(const float (&v)[3]) { return Vec3(v[0], v[1], v[2]); }

template <class T, size_t N>
bool Finite(const T (&values)[N])
{
    for (T value : values)
        if (!std::isfinite(value))
            return false;
    return true;
}

bool NearUnit(float length_squared) { return std::abs(length_squared - 1.0f) <= 1.0e-3f; }

bool IsValid(const SjPlace &place)
{
    return Finite(place.position) && Finite(place.rotation)
        && NearUnit(Vec4(place.rotation[0], place.rotation[1], place.rotation[2], place.rotation[3]).LengthSq());
}

bool IsValid(const SjConvex &convex)
{
    for (float size : convex.size)
        if (!(size >= 0.0f)) // so that NaN fails too
            return false;
    switch (convex.shape)
    {
    case SJ_BOX: return true;
    // One with no radius would pass for a box.
    case SJ_SPHERE: return convex.size[0] > 0.0f;
    case SJ_CAPSULE: return convex.size[1] > 0.0f;
    default: return false;
    }
}

bool IsRay(const SjCast &cast) { return cast.shape.shape == SJ_SPHERE && cast.shape.size[0] == 0.0f; }

bool IsValid(const SjCast &cast)
{
    if (!(IsRay(cast) || IsValid(cast.shape)) || !IsValid(cast.place) || !Finite(cast.direction) || !(cast.reach >= 0.0f))
        return false;
    // A box has no thin core to say how deep it is from.
    if (cast.depth != 0 && cast.shape.shape == SJ_BOX)
        return false;
    float length_squared = Load(cast.direction).LengthSq();
    // A ray that goes nowhere asks nothing.
    return length_squared == 0.0f ? !IsRay(cast) : NearUnit(length_squared);
}

Quat Rotation(const SjPlace &place)
{
    return Quat(place.rotation[0], place.rotation[1], place.rotation[2], place.rotation[3]).Normalized();
}

DVec3 Position(const SjPlace &place) { return DVec3(place.position[0], place.position[1], place.position[2]); }

// ---- Meshes

// A mesh's triangles as the caller gave them, each with its place there as its user data.
struct Triangles
{
    VertexList vertices;
    IndexedTriangleList triangles;
};

using Codec = TriangleCodecIndexed8BitPackSOA4Flags;

// Jolt's mesh stores a corner in steps of a two-millionth of its width. A part no wider than this has steps of a quarter
// of a millimetre, and its corners near enough to its middle for single precision to add nothing to that.
constexpr float cWidestPart = 512.0f;

// One of the shapes a mesh is made of, and where its own origin lies in the mesh.
struct Part
{
    Ref<Shape> shape;
    Vec3 at;
};

AABox BoundsOf(const Triangles &mesh, const IndexedTriangleList &triangles)
{
    AABox bounds;
    for (const IndexedTriangle &t : triangles)
        bounds.Encapsulate(mesh.vertices, t);
    return bounds;
}

// Whole metres, so that taking it off a corner rounds nothing that counts, and none at all for what's near the origin
// already.
Vec3 Middle(const AABox &bounds)
{
    if (Vec3::sMax(bounds.mMin.Abs(), bounds.mMax.Abs()).ReduceMax() <= cWidestPart)
        return Vec3::sZero();
    Vec3 middle = bounds.GetCenter();
    return Vec3(std::round(middle.GetX()), std::round(middle.GetY()), std::round(middle.GetZ()));
}

// MeshShape refuses a triangle whose sides' cross product is under a micrometre squared, though the engine takes one of
// a hundredth of that. So a mesh with one is stored larger: by a power of two, which rounds nothing.
float StoredScale(const VertexList &vertices, const IndexedTriangleList &triangles)
{
    float least = FLT_MAX;
    for (const IndexedTriangle &triangle : triangles)
    {
        Vec3 a(vertices[triangle.mIdx[0]]), b(vertices[triangle.mIdx[1]]), c(vertices[triangle.mIdx[2]]);
        least = min(least, (b - a).Cross(c - a).Length());
    }
    float scale = 1.0f;
    while (least * scale * scale < 4.0e-6f && scale < 65536.0f)
        scale *= 2.0f;
    return scale;
}

// Jolt keeps its place in a tree of fours in a list of 128, and writes past the end of it without a word. A node leaves
// three of its four children there while it goes down the last, and writes all four at once: that's room for this many
// nodes one under another.
constexpr uint cMostLevels = 42;

// A tree of this many can't have more than half as many levels, however they lie: each node parts what it holds twice.
constexpr size_t cMostTogether = 64;

// Whether a mesh's tree fits that list. Nothing in Jolt bounds it: triangles each a little larger than the last make a tree
// as deep as there are of them. A mesh shows nobody its tree, but it does save it.
bool FitsTheStack(const Shape *mesh)
{
    using Nodes = NodeCodecQuadTreeHalfFloat;
    struct Saved final : public StreamOut
    {
        void WriteBytes(const void *data, size_t size) override
        {
            // The tree is what it writes last, all at once.
            bytes.resize(size);
            memcpy(bytes.data(), data, size);
        }
        bool IsFailed() const override { return false; }
        Array<uint8> bytes;
    } saved;
    mesh->SaveBinaryState(saved);

    Nodes::Header header;
    memcpy(&header, saved.bytes.data(), sizeof(header));
    struct Entry
    {
        uint32 node;
        uint level;
    };
    Array<Entry> left { { header.mRootProperties, 1 } };
    while (!left.empty())
    {
        Entry at = left.back();
        left.pop_back();
        if (at.node >> Nodes::TRIANGLE_COUNT_SHIFT != 0)
            continue;
        if (at.level > cMostLevels)
            return false;
        Nodes::Node node;
        memcpy(&node, saved.bytes.data() + (size_t(at.node) << Nodes::OFFSET_NON_SIGNIFICANT_BITS), sizeof(node));
        for (uint32 child : node.mNodeProperties)
            left.push_back({ child, at.level + 1 });
    }
    return true;
}

// Null if Jolt won't have it.
Ref<Shape> MeshPart(const Triangles &mesh, const IndexedTriangleList &triangles, Vec3Arg at)
{
    MeshShapeSettings settings;
    settings.mPerTriangleUserData = true;
    // Each triangle in a leaf a cast reaches is a search of its own, so a deeper tree pays.
    settings.mMaxTrianglesPerLeaf = 2;
    settings.mActiveEdgeCosThresholdAngle = -1.0f; // every edge is met as what it is

    // The corners it uses, in their order in the mesh.
    Array<uint32> used;
    used.reserve(triangles.size() * 3);
    for (const IndexedTriangle &t : triangles)
        used.insert(used.end(), t.mIdx, t.mIdx + 3);
    std::sort(used.begin(), used.end());
    used.erase(std::unique(used.begin(), used.end()), used.end());
    settings.mTriangleVertices.resize(used.size());
    for (size_t v = 0; v < used.size(); ++v)
        (Vec3(mesh.vertices[used[v]]) - at).StoreFloat3(&settings.mTriangleVertices[v]);
    settings.mIndexedTriangles = triangles;
    for (IndexedTriangle &t : settings.mIndexedTriangles)
        for (uint32 &index : t.mIdx)
            index = uint32(std::lower_bound(used.begin(), used.end(), index) - used.begin());

    float scale = StoredScale(settings.mTriangleVertices, settings.mIndexedTriangles);
    if (scale != 1.0f)
        for (Float3 &vertex : settings.mTriangleVertices)
            vertex = Float3(vertex.x * scale, vertex.y * scale, vertex.z * scale);
    ShapeSettings::ShapeResult result = settings.Create();
    if (!result.IsValid())
        return nullptr;
    return scale == 1.0f ? result.Get() : Ref<Shape>(new ScaledShape(result.Get(), Vec3::sReplicate(1.0f / scale)));
}

// The triangles with no mesh round them.
void CastAtTriangle(const ShapeCast &cast, const ShapeCastSettings &settings, const Shape *shape, Vec3Arg, const ShapeFilter &, Mat44Arg transform, const SubShapeIDCreator &creator1, const SubShapeIDCreator &creator2, CastShapeCollector &collector)
{
    auto triangle = static_cast<const TriangleShape *>(shape);
    CastAtWide(cast, settings, transform, creator1, triangle->GetVertex1(), triangle->GetVertex2(), triangle->GetVertex3(), creator2.GetID(), collector);
}

void CollideWithTriangle(const Shape *shape1, const Shape *shape2, Vec3Arg, Vec3Arg, Mat44Arg transform1, Mat44Arg transform2, const SubShapeIDCreator &creator1, const SubShapeIDCreator &creator2, const CollideShapeSettings &settings, CollideShapeCollector &collector, const ShapeFilter &)
{
    auto triangle = static_cast<const TriangleShape *>(shape2);
    CollideWithWide(shape1, transform1, transform2, creator1, settings, triangle->GetVertex1(), triangle->GetVertex2(), triangle->GetVertex3(), creator2.GetID(), collector);
}

// Cuts the triangles up until each part is narrow enough, its tree is shallow enough, and it's small enough to tell every triangle's corners apart: Jolt
// refuses one with two of them on one step.
bool AddParts(const Triangles &mesh, IndexedTriangleList triangles, Array<Part> &parts)
{
    auto wide = [&](const IndexedTriangle &t) {
        return IsWide(Vec3(mesh.vertices[t.mIdx[0]]), Vec3(mesh.vertices[t.mIdx[1]]), Vec3(mesh.vertices[t.mIdx[2]]));
    };
    AABox bounds = BoundsOf(mesh, triangles);
    Vec3 middle = Middle(bounds);
    auto cut = triangles.begin();
    if (bounds.GetSize().ReduceMax() <= cWidestPart)
    {
        Codec::ValidationContext codec(triangles, mesh.vertices);
        cut = std::stable_partition(triangles.begin(), triangles.end(), [&](const IndexedTriangle &t) { return !wide(t) && !codec.IsDegenerate(t); });
        if (cut == triangles.end())
        {
            Ref<Shape> part = MeshPart(mesh, triangles, middle);
            if (part == nullptr)
                return false;
            const Shape *tree = part->GetSubType() == EShapeSubType::Scaled ? static_cast<const ScaledShape *>(part.GetPtr())->GetInnerShape() : part.GetPtr();
            if (triangles.size() <= cMostTogether || FitsTheStack(tree))
            {
                parts.push_back({ part, middle });
                return true;
            }
            cut = triangles.begin();
        }
    }
    if (triangles.size() == 1)
    {
        // A wide one, or a sliver so thin that its own bounds don't hold it. `CastAtTriangle` takes these.
        const IndexedTriangle &only = triangles[0];
        auto corner = [&](uint i) { return Vec3(mesh.vertices[only.mIdx[i]]) - middle; };
        Ref<Shape> part = new TriangleShape(corner(0), corner(1), corner(2));
        part->SetUserData(only.mUserData);
        parts.push_back({ part, middle });
        return true;
    }
    if (cut == triangles.begin())
    {
        // By halves along the longest side of the triangles' centres.
        AABox centres;
        auto centre = [&](const IndexedTriangle &t) { return t.GetCentroid(mesh.vertices); };
        for (const IndexedTriangle &t : triangles)
            centres.Encapsulate(centre(t));
        int axis = centres.GetSize().GetHighestComponentIndex();
        std::sort(triangles.begin(), triangles.end(), [&](const IndexedTriangle &a, const IndexedTriangle &b) {
            float at_a = centre(a)[axis], at_b = centre(b)[axis];
            return at_a != at_b ? at_a < at_b : a.mUserData < b.mUserData;
        });
        cut = triangles.begin() + triangles.size() / 2;
    }
    return AddParts(mesh, IndexedTriangleList(triangles.begin(), cut), parts)
        && AddParts(mesh, IndexedTriangleList(cut, triangles.end()), parts);
}

Ref<Shape> MakeMesh(const Triangles &mesh)
{
    Array<Part> parts;
    if (!AddParts(mesh, mesh.triangles, parts))
        return nullptr;
    while (parts.size() > 1)
    {
        // Neighbours follow each other, so a run of them is a group.
        Array<Part> groups;
        for (size_t from = 0; from < parts.size(); from += cMostTogether)
        {
            size_t to = min(from + cMostTogether, parts.size());
            if (to - from == 1)
            {
                groups.push_back(parts[from]);
                continue;
            }
            StaticCompoundShapeSettings settings;
            for (size_t part = from; part < to; ++part)
                settings.AddShape(parts[part].at, Quat::sIdentity(), parts[part].shape);
            ShapeSettings::ShapeResult result = settings.Create();
            if (!result.IsValid())
                return nullptr;
            groups.push_back({ result.Get(), Vec3::sZero() });
        }
        parts = std::move(groups);
    }
    // An ID that doesn't fit would name another triangle.
    if (parts[0].shape->GetSubShapeIDBitsRecursive() > SubShapeID::MaxBits)
        return nullptr;
    return parts[0].at == Vec3::sZero() ? parts[0].shape : Ref<Shape>(new RotatedTranslatedShape(parts[0].at, Quat::sIdentity(), parts[0].shape));
}

// ---- Casts

// How far past what a cast touches Jolt is asked to look, among coordinates of `size` metres: more than single precision, a
// mesh's stored steps (a quarter of a millionth of its width) and Jolt's own tolerance of 0.1 mm can hide.
float Slack(float size) { return 2.0e-4f + 3.0e-6f * size; }

// The same for a cast that only finds what's near. Jolt's search is off by a millimetre itself now and then, for a ray that
// all but passes a corner by.
float NearSlack(Vec3Arg start, float size) { return 4.0f * Slack(max(start.Abs().ReduceMax(), size)) + 1.0e-3f; }

// Far off, a cast starts a metre before it can touch, so that single precision has only the last of the way to hold. Nearer
// than this it starts where the shape does, which rounds nothing.
constexpr float cNear = 16.0f;

constexpr float cNoFurther = -FLT_MAX;

// Jolt's sphere cast tells edges from its path by products that a short path makes too small, so none is shorter.
constexpr float cLeastCast = 64.0f;

// How far the moving shape reaches from its centre along each axis, once turned.
Vec3 Extent(const SjConvex &convex, QuatArg rotation)
{
    Vec3 size = Vec3::sMin(Load(convex.size), Vec3::sReplicate(cMaxSize));
    Mat44 turn = Mat44::sRotation(rotation);
    switch (convex.shape)
    {
    case SJ_BOX: return turn.GetAxisX().Abs() * size.GetX() + turn.GetAxisY().Abs() * size.GetY() + turn.GetAxisZ().Abs() * size.GetZ();
    case SJ_SPHERE: return Vec3::sReplicate(size.GetX());
    default: return turn.GetAxisY().Abs() * size.GetX() + Vec3::sReplicate(size.GetY());
    }
}

// What a set tests against: an entry, as a cast needs it.
struct Target
{
    DVec3 centre;
    Quat inverse;
    const SjShape *shape;
};

struct Caller
{
    SjVisit visit;
    SjMeet meet;
    void *context;
    float reach; // still wanted, in metres from the start
};

// Hands each triangle a ray comes near to the caller.
class Parts final : public CastShapeCollector
{
public:
    Parts(Caller &caller, const SjShape &shape, uint32 entry, float skipped, float slack) :
        mCaller(caller),
        mShape(shape),
        mEntry(entry),
        mSkipped(skipped),
        mSlack(slack)
    {
        ResetEarlyOutFraction(Wanted());
    }

    void AddHit(const ShapeCastResult &hit) override
    {
        mCaller.reach = min(mCaller.reach, mCaller.visit(mCaller.context, mEntry, mShape.TriangleOf(hit.mSubShapeID2)));
        ResetEarlyOutFraction(Wanted());
    }

private:
    // Along Jolt's cast, whose direction is a unit vector and whose fractions are metres. Always past what's wanted, so
    // a part exactly as near as the best is still handed over.
    float Wanted() const { return mCaller.reach < 0.0f ? cNoFurther : mCaller.reach - mSkipped + mSlack; }

    Caller &mCaller;
    const SjShape &mShape;
    uint32 mEntry;
    float mSkipped;
    float mSlack;
};

struct Path
{
    DVec3 start;
    Quat rotation;
    Vec3 direction;
    const SjConvex *shape;
    float size; // as SjShape::size

    // A ball with no radius is a point.
    bool IsRay() const { return shape->shape == SJ_SPHERE && shape->size[0] == 0.0f; }
};

// Jolt's cast, in the target's space, of a shape `extra` larger all round.
void CastAt(const ShapeCast &cast, float extra, const Shape *target, CastShapeCollector &collector)
{
    ShapeCastSettings settings;
    settings.mActiveEdgeMode = EActiveEdgeMode::CollideWithAll;
    settings.mBackFaceModeTriangles = EBackFaceMode::CollideWithBackFaces;
    settings.mBackFaceModeConvex = EBackFaceMode::CollideWithBackFaces;
    settings.mUseShrunkenShapeAndConvexRadius = true;
    settings.mReturnDeepestPoint = false; // it takes a search that can fail
    settings.mExtraConvexRadius = extra;
    CollisionDispatch::sCastShapeVsShapeLocalSpace(cast, settings, target, Vec3::sOne(), ShapeFilter(), Mat44::sIdentity(), SubShapeIDCreator(), SubShapeIDCreator(), collector);
}

// Finds the triangles of an entry that a ray may meet, by Jolt's general search with a small ball. Its own ray lets one by
// between two triangles that share an edge, and its sphere cast's formulas miss one now and then. `enters` is where the ray
// enters the entry's box.
void Near(const Target &target, uint32 entry, const Path &path, float enters, Caller &caller)
{
    double skipped = enters > cNear ? double(enters) * (1.0 - 1.0e-6) - 1.0 : 0.0;
    if (!(skipped < double(caller.reach) + 1.0))
        return;
    Vec3 start = target.inverse * Vec3(path.start + skipped * DVec3(path.direction) - target.centre);
    Vec3 direction = target.inverse * path.direction;
    float slack = NearSlack(start, target.shape->size);

    CapsuleShape ball(0.0f, slack);
    ball.SetEmbedded();
    Parts parts(caller, *target.shape, entry, float(skipped), slack);
    CastAt({ &ball, Vec3::sOne(), Mat44::sTranslation(start), direction }, 0.0f, target.shape->shape, parts);
}

// ---- What a cast meets

// In double precision: over kilometres, single would lose millimetres.
DVec3 Turned(QuatArg by, DVec3Arg v)
{
    DVec3 axis(by.GetXYZ());
    double w = by.GetW();
    DVec3 twice = 2.0 / (axis.LengthSq() + w * w) * axis.Cross(v);
    return v + w * twice + axis.Cross(twice);
}

// The moving shape as Jolt takes it, on the stack.
class Moving
{
public:
    Moving(const SjConvex &convex, bool cast)
    {
        Vec3 size = Vec3::sMin(Load(convex.size), Vec3::sReplicate(cMaxSize));
        Shape *shape;
        switch (convex.shape)
        {
        case SJ_BOX: shape = ::new (mSpace) BoxShape(size, 0.0f); break;
        case SJ_SPHERE:
            // Jolt casts a sphere at a triangle by formulas in single precision that go wrong by most of a metre where a
            // side is kilometres long. It casts a capsule by its general search, so this is one with no length.
            if (cast)
                shape = ::new (mSpace) CapsuleShape(0.0f, size.GetX());
            else
                shape = ::new (mSpace) SphereShape(size.GetX());
            break;
        default: shape = ::new (mSpace) CapsuleShape(size.GetX(), size.GetY()); break;
        }
        shape->SetEmbedded();
        mShape = shape;
    }
    ~Moving() { mShape->~Shape(); }
    Moving(const Moving &) = delete;
    Moving &operator=(const Moving &) = delete;

    const Shape *Get() const { return mShape; }

private:
    alignas(max(alignof(BoxShape), max(alignof(SphereShape), alignof(CapsuleShape)))) std::byte
        mSpace[max(sizeof(BoxShape), max(sizeof(SphereShape), sizeof(CapsuleShape)))];
    Shape *mShape;
};

// The triangle of a target last asked for: finding one goes down through the parts of its mesh, and what's asked of one is
// asked several times over.
struct Found
{
    SubShapeID part;
    uint32 triangle = SJ_NO_TRIANGLE;
    DVec3 corners[3];
    bool known = false, has_corners = false;
};

// Two shapes about to meet, in the target's space.
struct Pair
{
    const Shape *moving;
    const Shape *target;
    const SjShape *held; // the target's, if it's one of a set's
    uint32 entry;
    DVec3 centre; // the target's
    Quat turn;
    DVec3 from; // the moving shape's centre
    Mat44 start; // and its place, in single precision
    float size;  // as SjShape::size
    Quat turned = Quat::sIdentity(); // the moving shape's, as in `start`

    mutable Found found = {};

    bool IsConvex() const { return held == nullptr || !held->HasTriangles(); }

    const Found &Find(const SubShapeID &part) const;
};

const Found &Pair::Find(const SubShapeID &part) const
{
    if (found.known && found.part == part)
        return found;
    found.known = true;
    found.part = part;
    found.triangle = held == nullptr ? SJ_NO_TRIANGLE : held->TriangleOf(part);
    found.has_corners = !IsConvex() && held->CornersOf(found.triangle, found.corners);
    return found;
}

float Radius(const Shape *shape)
{
    switch (shape->GetSubType())
    {
    case EShapeSubType::Sphere: return static_cast<const SphereShape *>(shape)->GetRadius();
    case EShapeSubType::Capsule: return static_cast<const CapsuleShape *>(shape)->GetRadius();
    default: return 0.0f;
    }
}

// Half the segment a round shape's radius goes round.
Vec3 Core(const Shape *shape)
{
    return shape->GetSubType() == EShapeSubType::Capsule ? Vec3(0.0f, static_cast<const CapsuleShape *>(shape)->GetHalfHeightOfCylinder(), 0.0f) : Vec3::sZero();
}

bool IsRound(const Shape *shape) { return Radius(shape) > 0.0f; }

// A convex shape as Jolt's searches see it.
class Supported
{
public:
    explicit Supported(const Shape *shape) :
        without(static_cast<const ConvexShape *>(shape)->GetSupportFunction(ConvexShape::ESupportMode::ExcludeConvexRadius, mWithout, Vec3::sOne())),
        whole(static_cast<const ConvexShape *>(shape)->GetSupportFunction(ConvexShape::ESupportMode::IncludeConvexRadius, mWhole, Vec3::sOne()))
    {
    }

private:
    ConvexShape::SupportBuffer mWithout, mWhole;

public:
    const ConvexShape::Support *without, *whole;
};

// An overlap: how deep, the way into the target, and where on it.
struct Overlap
{
    float depth;
    Vec3 into;
    DVec3 point; // or what `WherePairTouches` works that out from
    // How fast it closes the slowest of the ways it was already touching where it started.
    float pressed = FLT_MAX;
    // The nearest point of the core that `Apart` measured, a round moving shape's or else its target's, from the moving
    // shape's centre.
    DVec3 core = DVec3::sZero();
    // Where the moving shape's centre is as they touch, and the way into the target, if the point isn't worked out.
    DVec3 at = DVec3::sZero(), across = DVec3::sZero();
};

// Whether a box and a convex shape overlap where they stand. This is Jolt's own search and in its own order, kept apart here
// for what its last step does with a core that overlaps the box: it lays flat faces inside round sides, and so falls short by
// up to a few thousandths. Where the core only touches the box it can find nothing, so where one of the two is round, whether
// they overlap at all is OverlapsRound's.
bool OverlapsWhole(const Pair &pair)
{
    Supported moving(pair.moving), target(pair.target);
    TransformedConvexObject moving_core(pair.start, *moving.without), moving_whole(pair.start, *moving.whole);
    Vec3 axis = -pair.start.GetTranslation(), on_moving, on_target;
    if (axis.IsNearZero())
        axis = Vec3::sAxisX();
    EPAPenetrationDepth search;
    auto status = search.GetPenetrationDepthStepGJK(moving_core, moving.without->GetConvexRadius(), *target.without, target.without->GetConvexRadius(),
        cDefaultCollisionTolerance, axis, on_moving, on_target);
    // How deep isn't asked, so the search for that may stop at once.
    return status == EPAPenetrationDepth::EStatus::Colliding
        || (status == EPAPenetrationDepth::EStatus::Indeterminate && search.GetPenetrationDepthStepEPA(moving_whole, *target.whole, 1.0e6f, axis, on_moving, on_target));
}

// The corners of one of a target's triangles, from `origin`.
bool Corners(const Pair &pair, const SubShapeID &part, DVec3Arg origin, DVec3 (&corners)[3])
{
    const Found &found = pair.Find(part);
    for (uint i = 0; i < 3 && found.has_corners; ++i)
        corners[i] = found.corners[i] - origin;
    return found.has_corners;
}

// Cores this near are in one place.
constexpr float cSame = 1.0e-6f;

// Nearer than this, what Jolt's search is off by along two cores turns the way from one to the other by a degree and more.
constexpr float cNearCores = 1.0e-2f;

// Whether a box is too wide for Jolt's cast, as a triangle is.
bool IsWideBox(const Shape *shape)
{
    return shape->GetSubType() == EShapeSubType::Box && 2.0f * static_cast<const BoxShape *>(shape)->GetHalfExtent().ReduceMax() > cWidestTriangle;
}

// The piece of a box round its own centre that's within `room` of `at` along each axis, from `at`, and whether that's all
// of it. False in `out.IsValid()` if none is.
bool CutBox(const Shape *shape, DVec3Arg at, double room, AABox &out)
{
    DVec3 half(static_cast<const BoxShape *>(shape)->GetHalfExtent()), reach = DVec3::sReplicate(room);
    DVec3 low = -half - at, high = half - at;
    out = AABox(Vec3(DVec3::sMax(low, -reach)), Vec3(DVec3::sMin(high, reach)));
    return low.GetX() >= -room && low.GetY() >= -room && low.GetZ() >= -room && high.GetX() <= room && high.GetY() <= room && high.GetZ() <= room;
}

// The same, for a target of any width. Across a very wide box Jolt's search can miss a shape that's 20 cm in, so where it finds
// nothing in one, it's asked of the piece nearby too.
bool Overlaps(const Pair &pair)
{
    if (OverlapsWhole(pair))
        return true;
    if (!IsWideBox(pair.target))
        return false;
    AABox around = pair.moving->GetWorldSpaceBounds(pair.start.GetRotation(), Vec3::sOne()), near;
    // Past the moving shape by more than its own size, so that the piece's own sides aren't a way out of it.
    if (CutBox(pair.target, pair.from, 4.0 * double(around.GetExtent().ReduceMax()) + 1.0, near) || !near.IsValid() || !near.Overlaps(around))
        return false;
    Vec3 centre = near.GetCenter();
    BoxShape piece(near.GetExtent(), 0.0f);
    piece.SetEmbedded();
    Pair close = pair;
    close.target = &piece;
    close.start.SetTranslation(-centre);
    return OverlapsWhole(close);
}

// How far two shapes are apart where the moving one's centre is at `at`, and the way into the target: by Jolt's search for
// the nearest points of their cores, or by formula where that goes wrong. Its origin is that centre, where single precision
// is finest, and a triangle's corners are as the caller gave them. False if the cores meet.
bool Apart(const Pair &pair, const SubShapeID &part, DVec3Arg at, Vec3Arg guess, float &gap, Overlap &out)
{
    Supported moving(pair.moving);
    TransformedConvexObject core(pair.start.GetRotation(), *moving.without);
    Vec3 into = guess, on_moving, on_target;
    float radius = 0.0f, apart = 0.0f; // until it's measured: the formula measures what the search doesn't
    GJKClosestPoint search;
    Vec3 end = pair.start.Multiply3x3(Core(pair.moving));
    double reach = double(end.Length() + moving.without->GetConvexRadius());
    std::optional<Closest> nearest; // in place of Jolt's
    if (pair.target->GetSubType() == EShapeSubType::Box)
    {
        // Always: where a core touches a box, Jolt's search can say they're centimetres apart.
        nearest = ToBox(DVec3(end), -DVec3(end), -at, DVec3(static_cast<const BoxShape *>(pair.target)->GetHalfExtent()));
    }
    else if (pair.IsConvex())
    {
        radius = Radius(pair.target);
        DVec3 along(Core(pair.target));
        if (IsRound(pair.moving))
        {
            nearest = { DVec3(end), along - at };
            nearest->TakeSegments(DVec3(end), -DVec3(end), along - at, -along - at);
        }
        else
        {
            // The box asks, so it's the target's core that's measured to it, by the box's own axes.
            Quat back = pair.turned.Conjugated();
            Closest found = ToBox(Turned(back, along - at), Turned(back, -along - at), DVec3::sZero(), DVec3(static_cast<const BoxShape *>(pair.moving)->GetHalfExtent()));
            nearest = { Turned(pair.turned, found.other), Turned(pair.turned, found.on) };
        }
    }
    else
    {
        DVec3 corners[3];
        if (!Corners(pair, part, at, corners))
            return false;
        for (double room = 2.0 * reach + 1.0;; room *= 8.0)
        {
            Piece piece { corners[0], corners[1], corners[2] };
            bool whole = !IsWide(Vec3(corners[0]), Vec3(corners[1]), Vec3(corners[2])) || CutTo(corners, DVec3::sReplicate(-room), DVec3::sReplicate(room), piece);
            StaticArray<Vec3, 9> seen;
            for (const DVec3 &corner : piece)
                seen.push_back(Vec3(corner));
            if (!seen.empty())
            {
                into = guess;
                apart = std::sqrt(search.GetClosestPoints(core, PolygonConvexSupport(seen), cSame, FLT_MAX, into, on_moving, on_target));
            }
            // Nothing further off than `room` is nearer than what's in it.
            if (whole || (!seen.empty() && double(end.Length() + apart) <= room))
                break;
        }
        if (apart < cNearCores)
            nearest = ToTriangle(DVec3(end), -DVec3(end), corners);
    }
    if (nearest)
    {
        into = Vec3(nearest->Way());
        apart = into.Length();
        on_target = Vec3(nearest->other);
    }
    if (!(apart > cSame))
        return false;
    gap = float(double(apart) - double(radius) - double(moving.without->GetConvexRadius()));
    out = { max(-gap, 0.0f), into / apart, at + DVec3(on_target - into * (radius / apart)) };
    out.core = !nearest ? DVec3(on_moving) : IsRound(pair.moving) ? nearest->on : nearest->other;
    return true;
}

// Whether where `Apart` says two shapes touch may be one point of many, or not the nearest. A ball has one point nearest to
// anything, but Jolt's search can put it a metre along a needle of a triangle, since that's as near by its own precision.
bool HasMiddle(const Pair &pair)
{
    if (!IsRound(pair.moving))
        return Core(pair.target) != Vec3::sZero();
    return !pair.IsConvex() || Core(pair.moving) != Vec3::sZero();
}

// Leaves the middle of what's as near as the point `Apart` found to `WherePairTouches`, with the moving shape's centre at `at`.
void LeaveMiddle(const Pair &pair, DVec3Arg at, Overlap &out)
{
    if (HasMiddle(pair))
        out.point = out.core, out.at = at, out.across = DVec3(out.into);
}

// The middle of where a round shape and another touch, with the moving one's centre at `at`, from the nearest point of the core
// that `Apart` measured.
DVec3 MiddleOfRound(const Pair &pair, const DVec3 (&corners)[3], DVec3Arg at, DVec3Arg core, Vec3Arg into)
{
    DVec3 along(Core(pair.target)), end(pair.start.Multiply3x3(Core(pair.moving)));
    if (!IsRound(pair.moving))
    {
        // By the box's own axes, as in `Apart`.
        Quat back = pair.turned.Conjugated();
        BoxTarget box { DVec3::sZero(), DVec3(static_cast<const BoxShape *>(pair.moving)->GetHalfExtent()) };
        DVec3 middle = Turned(pair.turned, MiddleOfNearest(Turned(back, along - at), Turned(back, -along - at), Turned(back, core), box).of);
        return at + middle - DVec3(into * Radius(pair.target));
    }
    auto on = [&](const auto &target) { return MiddleOfNearest(end, -end, core, target).on; };
    if (pair.target->GetSubType() == EShapeSubType::Box)
        return at + on(BoxTarget { -at, DVec3(static_cast<const BoxShape *>(pair.target)->GetHalfExtent()) });
    if (pair.IsConvex())
        return at + on(SegmentTarget { along - at, -along - at }) - DVec3(into * Radius(pair.target));
    return at + on(TriangleTarget({ corners[0] - at, corners[1] - at, corners[2] - at }));
}

// Jolt's way out of an overlap is the shortest. Where a round shape's core goes through a triangle, that can lie past the
// triangle's edge or down through the ground. It leaves by the side its centre is on.
void LeaveBySide(const Pair &pair, const SubShapeID &part, Overlap &overlap)
{
    DVec3 corners[3];
    if (!Corners(pair, part, pair.from, corners))
        return;
    auto [a, b, c] = corners;
    // In double precision to the end: a corner can be kilometres off, and a normal rounded before it's measured along would be
    // off by most of a millimetre there.
    DVec3 normal = (b - a).Cross(c - a);
    double length = normal.Length();
    normal = length > 0.0 ? normal / length : DVec3::sAxisY();
    double level = a.Dot(normal); // the triangle's plane, from the centre
    if (level > 0.0)
        normal = -normal, level = -level;
    double behind = level + std::abs(DVec3(pair.start.Multiply3x3(Core(pair.moving))).Dot(normal));
    overlap = { float(max(behind + double(Radius(pair.moving)), 0.0)), Vec3(-normal), pair.from + level * normal };
}

// A round shape's core in a box: out through the face that's the least way for all of it. Jolt's own way out can be over an
// edge, which is shorter but turns with every step.
void LeaveBox(const Pair &pair, Overlap &overlap)
{
    Vec3 half = static_cast<const BoxShape *>(pair.target)->GetHalfExtent(), end = pair.start.Multiply3x3(Core(pair.moving)).Abs();
    double least = DBL_MAX;
    for (uint axis = 0; axis < 3; ++axis)
        for (double side : { 1.0, -1.0 })
            if (double way = double(half[axis]) - side * pair.from[axis] + double(end[axis]); way < least)
            {
                least = way;
                overlap.into = Vec3::sZero();
                overlap.into.SetComponent(axis, float(-side));
                overlap.point = pair.from;
                overlap.point.SetComponent(axis, side * double(half[axis]));
            }
    overlap.depth = float(least + double(Radius(pair.moving)));
}

// A unit vector across two round shapes' cores, which cross or lie along one line. Any way off a line does, so it's one
// that a line's rounding can't flip from step to step, by the world's axes: which way a target faces moves nothing round.
Vec3 Across(const Pair &pair)
{
    Vec3 longer = Core(pair.target), shorter = pair.start.Multiply3x3(Core(pair.moving));
    if (longer.LengthSq() < shorter.LengthSq())
        std::swap(longer, shorter);
    Vec3 cross = longer.Cross(shorter);
    constexpr float cParallel = 1.0e-3f; // the sine below which their cross product is too small to point anywhere
    if (cross.LengthSq() > Square(cParallel) * longer.LengthSq() * shorter.LengthSq())
        return cross.Normalized();
    Quat back = pair.turn.Conjugated();
    if (longer.IsNearZero()) // two points: only the line between them tells them apart
        return pair.start.GetTranslation().NormalizedOr(back.RotateAxisY());
    Vec3 along = longer.Normalized(), x = back.RotateAxisX();
    Vec3 side = std::abs(along.Dot(x)) < 0.9f ? x : back.RotateAxisZ();
    return (side - along * side.Dot(along)).Normalized();
}

// Two round shapes whose cores meet: out across both, by the side with less to clear. Equal from either, it's along `Across`.
void LeaveAcross(const Pair &pair, Overlap &overlap)
{
    Vec3 way = Across(pair);
    float reach = Radius(pair.moving) + Radius(pair.target) + std::abs(Core(pair.target).Dot(way)) + std::abs(pair.start.Multiply3x3(Core(pair.moving)).Dot(way));
    float past = float(pair.from.Dot(DVec3(way)));
    overlap = { reach - std::abs(past), past < 0.0f ? way : -way, DVec3::sZero() };
}

// A round shape's way out of a part its core is in.
void Inside(const Pair &pair, const SubShapeID &part, Overlap &overlap)
{
    if (!pair.IsConvex())
        LeaveBySide(pair, part, overlap);
    else if (pair.target->GetSubType() == EShapeSubType::Box)
        LeaveBox(pair, overlap);
    else
        LeaveAcross(pair, overlap);
}

// Whether a box overlaps a round shape: by how far apart they are, as when the round one asks.
bool OverlapsRound(const Pair &pair)
{
    float gap;
    Overlap nearest;
    return !Apart(pair, SubShapeID(), pair.from, Vec3::sAxisX(), gap, nearest) || gap <= 0.0f;
}

// How far a box or a triangle reaches along `way`, from its least to its most.
struct Flat
{
    explicit Flat(const DVec3 (&corners)[3]) : at { corners[0], corners[1], corners[2] }, count(3) { }
    // A box round `centre`, by its half sides.
    Flat(DVec3Arg centre, Mat44Arg turn, Vec3Arg half) :
        at { centre, DVec3(turn.GetAxisX() * half.GetX()), DVec3(turn.GetAxisY() * half.GetY()), DVec3(turn.GetAxisZ() * half.GetZ()) },
        count(4)
    {
    }

    // A pair's box, or one of its triangles, from `origin`.
    static Flat Of(const Pair &pair, const SubShapeID &part, DVec3Arg origin)
    {
        DVec3 corners[3];
        if (!pair.IsConvex() && Corners(pair, part, origin, corners))
            return Flat(corners);
        return Flat(-origin, Mat44::sIdentity(), static_cast<const BoxShape *>(pair.target)->GetHalfExtent());
    }

    void Reach(DVec3Arg way, double &least, double &most) const
    {
        if (count == 3)
        {
            double a = at[0].Dot(way), b = at[1].Dot(way), c = at[2].Dot(way);
            least = min(a, min(b, c)), most = max(a, max(b, c));
            return;
        }
        double centre = at[0].Dot(way), half = std::abs(at[1].Dot(way)) + std::abs(at[2].Dot(way)) + std::abs(at[3].Dot(way));
        least = centre - half, most = centre + half;
    }

    // Along its edges, and across its faces: a triangle's from each two of its edges, since a sliver's shows best between
    // the two least alike.
    void Ways(DVec3 (&edges)[3], DVec3 (&faces)[3]) const
    {
        for (uint i = 0; i < 3; ++i)
        {
            edges[i] = count == 3 ? at[(i + 1) % 3] - at[i] : at[i + 1];
            if (double length = edges[i].Length(); length > 0.0)
                edges[i] /= length;
        }
        for (uint i = 0; i < 3; ++i)
            faces[i] = edges[i].Cross(edges[(i + 1) % 3]);
    }

    DVec3 at[4];
    uint count;
};

// Hands `visit` the directions that can part a box from a box or a triangle, faces first, as unit vectors, until it
// returns false.
template <class Visit>
bool EachParting(const Flat &target, const Flat &moving, Visit visit)
{
    DVec3 edges1[3], faces1[3], edges2[3], faces2[3];
    target.Ways(edges1, faces1);
    moving.Ways(edges2, faces2);
    auto take = [&](DVec3Arg way) {
        // Two edges along one line part nothing.
        double length_squared = way.LengthSq();
        return length_squared < 1.0e-12 || visit(way / std::sqrt(length_squared));
    };
    for (DVec3Arg face : faces1)
        if (!take(face))
            return false;
    for (DVec3Arg face : faces2)
        if (!take(face))
            return false;
    for (DVec3Arg a : edges1)
        for (DVec3Arg b : edges2)
            if (!take(a.Cross(b)))
                return false;
    return true;
}

// Where a box touches its target along `into`, from `at`: the target's as `target` has it, and the box's centre at `to`.
DVec3 WhereFacesMeet(const Pair &pair, const Flat &target, DVec3Arg to, DVec3Arg into)
{
    auto sides = [](DVec3Arg centre, Mat44Arg turn, const Shape *box) {
        return Sides { centre, { DVec3(turn.GetAxisX()), DVec3(turn.GetAxisY()), DVec3(turn.GetAxisZ()) }, DVec3(static_cast<const BoxShape *>(box)->GetHalfExtent()) };
    };
    Piece face = pair.IsConvex() ? sides(target.at[0], Mat44::sIdentity(), pair.target).Face(-into) : Piece { target.at[0], target.at[1], target.at[2] };
    return MiddleOfFaces(face, sides(to, pair.start, pair.moving), into);
}

// Where a pair touches, on its target, from what a hit of one left: `near` itself, or with the moving shape's centre at `at` and
// `across` the way into the target, the middle of what's as near.
DVec3 WherePairTouches(const Pair &pair, DVec3Arg at, DVec3Arg near, DVec3Arg across)
{
    if (across == DVec3::sZero())
        return near;
    if (IsRound(pair.moving) || (pair.IsConvex() && IsRound(pair.target)))
        return MiddleOfRound(pair, pair.found.corners, at, near, Vec3(across));
    return at + WhereFacesMeet(pair, Flat::Of(pair, SubShapeID(), at), near, across);
}

// A box's cast at a box or a triangle, from where Jolt says they meet, `distance` on its way. A sharp box has no radius to
// hide where Jolt's search gets too thin to tell the normal, but there are only so many directions one can have: it's the
// one that closes last, and what's left to close that way puts the distance right. False if they pass each other within
// Jolt's tolerance.
bool BoxMeets(const Pair &pair, const SubShapeID &part, DVec3Arg direction, double &distance, Overlap &overlap)
{
    DVec3 at = pair.from + distance * direction;
    Flat target = Flat::Of(pair, part, at), moving(DVec3::sZero(), pair.start, static_cast<const BoxShape *>(pair.moving)->GetHalfExtent());
    double further = -DBL_MAX, leave = DBL_MAX, apart = -DBL_MAX, pressed = DBL_MAX;
    DVec3 last = direction, side = direction;
    if (!EachParting(target, moving, [&](DVec3 into) {
            double closing = into.Dot(direction);
            if (closing < 0.0)
                into = -into, closing = -closing;
            double near, far, behind, ahead;
            target.Reach(into, near, far);
            moving.Reach(into, behind, ahead);
            // Until they touch this way, and until it's past, from here and from where it starts.
            double space = near - ahead, rest = far - behind, travelled = distance * closing;
            if (space + travelled > apart)
                apart = space + travelled, side = into;
            if (-rest - travelled > apart)
                apart = -rest - travelled, side = -into;
            if (space + travelled == 0.0)
                pressed = min(pressed, closing);
            if (rest + travelled == 0.0)
                pressed = min(pressed, -closing);
            if (closing == 0.0)
                return space <= 0.0 && rest >= 0.0;
            if (space > further * closing)
                further = space / closing, last = into;
            leave = min(leave, rest / closing);
            return rest + travelled >= 0.0;
        }))
        return false;
    if (apart < 0.0)
    {
        // It starts inside, and which way is out isn't asked of a box.
        distance = 0.0;
        overlap = { float(-apart), Vec3(direction), pair.from };
        return true;
    }
    overlap.depth = 0.0f;
    overlap.pressed = float(pressed);
    overlap.at = at;
    if (apart == 0.0)
    {
        // It starts touching, whichever way it's headed.
        overlap.into = Vec3(side), overlap.across = side;
        overlap.point = -distance * direction;
        distance = 0.0;
        return true;
    }
    if (further > leave)
        return false;
    overlap.into = Vec3(last), overlap.across = last;
    overlap.point = further * direction;
    distance = max(distance + further, 0.0);
    return true;
}

// Hands over what Jolt found of a pair, in the world.
struct Teller
{
    float Tell(const Pair &pair, const SubShapeID &part, float distance, const Overlap &overlap) const
    {
        SjHit hit;
        hit.entry = pair.entry;
        hit.triangle = pair.Find(part).triangle;
        hit.distance = distance;
        hit.depth = overlap.depth;
        hit.pressed = overlap.pressed;
        (pair.turn * -overlap.into.NormalizedOr(Vec3::sAxisY())).StoreFloat3(reinterpret_cast<Float3 *>(hit.normal));
        for (uint i = 0; i < 3; ++i)
            hit.at[i] = overlap.at[i], hit.near[i] = overlap.point[i], hit.across[i] = overlap.across[i];
        return caller.reach = min(caller.reach, caller.meet(caller.context, &hit));
    }

    Caller &caller;
};

// A cast of a round shape stops with the two within this of touching, to either side.
constexpr float cTouching = cDefaultCollisionTolerance;

// What's left of that gap says how far along they touch: the gap over how fast it closes. Closing slower than this, about
// three degrees, the stop is left as it is. It's still within `cTouching` of the target, but that can be millimetres along
// the way.
constexpr double cLeastApproach = 0.05;

// More than any cast takes but one that all but grazes a round shape.
constexpr uint cMostSteps = 32;

class Met final : public CastShapeCollector
{
public:
    // Jolt's fractions run over `length` metres, from `skipped` metres on the way.
    Met(const Pair &pair, Caller &caller, DVec3Arg direction, double skipped, float length) :
        mPair(pair),
        mTeller { caller },
        mDirection(direction),
        mSkipped(skipped),
        mLength(length)
    {
        ResetEarlyOutFraction(Wanted());
    }

    void AddHit(const ShapeCastResult &hit) override
    {
        Overlap overlap { 0.0f, hit.mPenetrationAxis, DVec3(hit.mContactPointOn2) };
        double distance = mSkipped + double(hit.mFraction) * double(mLength);
        if (!IsRound(mPair.moving) && !(mPair.IsConvex() && IsRound(mPair.target)))
        {
            // From where it's cast, which can be past where it starts.
            double along = distance - mSkipped;
            if (!BoxMeets(mPair, hit.mSubShapeID2, mDirection, along, overlap))
                return;
            distance = mSkipped + along;
        }
        else
        {
            bool apart = true;
            if (!Touches(hit.mSubShapeID2, distance, overlap, apart))
                return;
            if (apart)
                LeaveMiddle(mPair, mPair.from + (distance - mSkipped) * mDirection, overlap);
        }
        mTeller.Tell(mPair, hit.mSubShapeID2, float(distance), overlap);
        ResetEarlyOutFraction(Wanted());
    }

private:
    // Goes on from where Jolt's cast stopped to where the shapes touch, by the gap that's left and how fast it closes: a gap
    // between convex shapes never closes faster later, so no step goes past. The cast stops once it's within its tolerance,
    // before it knows the normal to a hundredth, and now and then it stops well short, or past where they touch: then
    // this starts over from where the shape does. False if they pass each other. `apart` is whether their cores are, there.
    bool Touches(const SubShapeID &part, double &distance, Overlap &overlap, bool &apart) const
    {
        bool over = false, crept = false;
        double before = 0.0; // the furthest known to be short of it
        auto start_over = [&] {
            if (over || distance == 0.0)
                return false;
            over = true;
            distance = 0.0;
            return true;
        };
        for (uint step = 0;; ++step)
        {
            float gap = -FLT_MAX;
            apart = Apart(mPair, part, mPair.from + (distance - mSkipped) * mDirection, overlap.into, gap, overlap);
            double closing = DVec3(overlap.into).Dot(mDirection);
            if (gap < -cTouching && distance > 0.0)
            {
                if (start_over())
                    continue;
                // A step over it by the way's own rounding. One back from inside ends outside.
                if (apart && step < cMostSteps)
                {
                    distance = closing > 0.0 ? max(distance + double(gap) / closing, before) : 0.5 * (before + distance);
                    continue;
                }
            }
            if (!apart)
            {
                if (distance == 0.0)
                {
                    if (IsRound(mPair.moving))
                        Inside(mPair, part, overlap);
                    else
                        overlap = { Radius(mPair.target), Vec3(mDirection), mPair.from };
                }
                return true;
            }
            if (distance > 0.0)
                overlap.depth = 0.0f;
            before = distance;
            if (gap <= cTouching || step >= cMostSteps)
            {
                // One that starts this near without touching goes on to where it does, however slowly it closes: ending it
                // here would leave the order of triangles to say which it slides along.
                if (!crept && gap > 0.0f && closing > 0.0 && closing <= cLeastApproach && double(gap) + distance * closing <= double(cTouching))
                {
                    crept = true;
                    distance += double(gap) / closing;
                    continue;
                }
                if (closing > cLeastApproach && !(distance == 0.0 && gap < 0.0f))
                    distance = max(distance + double(gap) / closing, 0.0);
                return true;
            }
            if (closing <= 0.0)
            {
                if (!crept && start_over())
                    continue;
                return false;
            }
            distance += double(gap) / closing;
        }
    }

    // A little past what's wanted, so that one exactly as near as the best is still handed over.
    float Wanted() const
    {
        float reach = mTeller.caller.reach;
        return reach < 0.0f ? cNoFurther : float((double(reach) * (1.0 + 1.0e-6) + 1.0e-5 - mSkipped) / double(mLength));
    }

    const Pair &mPair;
    Teller mTeller;
    DVec3 mDirection;
    double mSkipped;
    float mLength;
};

// What a box overlaps where it stands.
class BoxOverlapped final : public CollideShapeCollector
{
public:
    BoxOverlapped(const Pair &pair, Caller &caller) : mPair(pair), mTeller { caller } { }

    void AddHit(const CollideShapeResult &hit) override
    {
        if (mTeller.Tell(mPair, hit.mSubShapeID2, 0.0f, { hit.mPenetrationDepth, hit.mPenetrationAxis, DVec3(hit.mContactPointOn2) }) < 0.0f)
            ForceEarlyOut();
    }

private:
    const Pair &mPair;
    Teller mTeller;
};

// And a round shape, of the triangles Jolt finds near it: how far apart they are settles whether they overlap. Jolt's own
// search for an overlap can find none where a core touches the triangle.
class RoundOverlapped final : public CastShapeCollector
{
public:
    RoundOverlapped(const Pair &pair, bool depth, Caller &caller) : mPair(pair), mDepth(depth), mTeller { caller } { }

    void AddHit(const ShapeCastResult &hit) override { Judge(hit.mSubShapeID2, hit.mPenetrationAxis); }

    void Judge(const SubShapeID &part, Vec3Arg guess)
    {
        Overlap overlap;
        if (float gap; Apart(mPair, part, mPair.from, guess, gap, overlap))
        {
            if (gap > 0.0f)
                return;
            if (mDepth)
                LeaveMiddle(mPair, mPair.from, overlap);
        }
        else if (mDepth)
            Inside(mPair, part, overlap);
        else
            overlap = { 0.0f, guess, mPair.from };
        if (mTeller.Tell(mPair, part, 0.0f, overlap) < 0.0f)
            ForceEarlyOut();
    }

private:
    const Pair &mPair;
    bool mDepth;
    Teller mTeller;
};

// Where a ray meets a convex shape.
class RayMet final : public CastRayCollector
{
public:
    RayMet(const Pair &pair, Caller &caller, DVec3Arg direction, double skipped) :
        mPair(pair),
        mTeller { caller },
        mDirection(direction),
        mSkipped(skipped)
    {
        ResetEarlyOutFraction(Wanted());
    }

    void AddHit(const RayCastResult &hit) override
    {
        double along = double(hit.mFraction);
        // One that starts inside meets it at once, head on.
        Vec3 into(mDirection);
        if (mSkipped + along > 0.0)
            into = -mPair.target->GetSurfaceNormal(hit.mSubShapeID2, Vec3(mPair.from + along * mDirection));
        mTeller.Tell(mPair, hit.mSubShapeID2, float(mSkipped + along), { 0.0f, into, DVec3::sZero() });
        ResetEarlyOutFraction(Wanted());
    }

private:
    float Wanted() const
    {
        double reach = mTeller.caller.reach;
        return reach < 0.0 ? cNoFurther : float(reach * (1.0 + 1.0e-6) + 1.0e-5 - mSkipped);
    }

    const Pair &mPair;
    Teller mTeller;
    DVec3 mDirection;
    double mSkipped;
};

// A cast against one target, whose box the path enters after `enters` metres.
void MeetOne(Pair &pair, const Path &path, float enters, bool depth, Caller &caller)
{
    double skipped = enters > cNear ? double(enters) * (1.0 - 1.0e-6) - 1.0 : 0.0;
    Quat inverse = pair.turn.Conjugated();
    pair.from = Turned(inverse, path.start + skipped * DVec3(path.direction) - pair.centre);
    pair.turned = inverse * path.rotation;
    pair.start = Mat44::sRotationTranslation(pair.turned, Vec3(pair.from));

    if (path.direction == Vec3::sZero() && IsRound(pair.moving))
    {
        RoundOverlapped found(pair, depth, caller);
        if (pair.IsConvex())
            found.Judge(SubShapeID(), Vec3::sAxisX());
        else
            CastAt({ pair.moving, Vec3::sOne(), pair.start, Vec3::sZero() }, NearSlack(pair.start.GetTranslation(), pair.size), pair.target, found);
        return;
    }
    if (path.direction == Vec3::sZero() && pair.IsConvex())
    {
        if (IsRound(pair.target) ? OverlapsRound(pair) : Overlaps(pair))
            Teller { caller }.Tell(pair, SubShapeID(), 0.0f, { 0.0f, Vec3::sAxisY(), pair.from });
        return;
    }
    if (path.direction == Vec3::sZero())
    {
        CollideShapeSettings settings;
        settings.mActiveEdgeMode = EActiveEdgeMode::CollideWithAll;
        settings.mBackFaceMode = EBackFaceMode::CollideWithBackFaces;
        // That two shapes overlap is known before how deep, and nobody asks that of a box, so the search for it may stop at once.
        settings.mPenetrationTolerance = 1.0e6f;
        BoxOverlapped found(pair, caller);
        CollisionDispatch::sCollideShapeVsShape(pair.moving, pair.target, Vec3::sOne(), Vec3::sOne(), pair.start, Mat44::sIdentity(),
            SubShapeIDCreator(), SubShapeIDCreator(), settings, found);
        return;
    }
    float left = float(double(caller.reach) - skipped);
    if (!(left > -1.0f))
        return;
    DVec3 direction = Turned(inverse, DVec3(path.direction));
    if (path.IsRay())
    {
        RayMet found(pair, caller, direction, skipped);
        pair.target->CastRay({ Vec3(pair.from), Vec3(direction) }, RayCastSettings(), SubShapeIDCreator(), found);
        return;
    }
    // From where it starts, the way through the target. It doesn't depend on the reach, so neither does what's found, and
    // a power of two rounds nothing.
    float through = 4.0f * (path.size + pair.size) + 2.0f, length = cLeastCast;
    while (length < through)
        length *= 2.0f;
    Met found(pair, caller, direction, skipped, length);
    if (IsWideBox(pair.target))
    {
        // Jolt's cast would take all of it at once. What puts its answer right finds the way there by itself.
        // From where it starts, in every field: Jolt's own constructor sets none.
        ShapeCastResult first(0.0f, Vec3(pair.from), Vec3(pair.from), Vec3(direction), false, SubShapeID(), SubShapeID(), BodyID());
        found.AddHit(first);
        return;
    }
    CastAt({ pair.moving, Vec3::sOne(), pair.start, Vec3(direction) * length }, 0.0f, pair.target, found);
}

// ---- Sets

struct OneLayer final : public BroadPhaseLayerInterface, public ObjectVsBroadPhaseLayerFilter, public ObjectLayerPairFilter
{
    uint GetNumBroadPhaseLayers() const override { return 1; }
    BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer) const override { return BroadPhaseLayer(0); }
    bool ShouldCollide(ObjectLayer, BroadPhaseLayer) const override { return true; }
    bool ShouldCollide(ObjectLayer, ObjectLayer) const override { return true; }
};

} // namespace

// An entry's body has its place among the entries as its index, and its memberships as its layer.
struct SjSet
{
    JPH_OVERRIDE_NEW_DELETE

    SjSet(const SjEntry *entries, uint32 count)
    {
        gHeld.fetch_add(1);
        // Nothing here moves or touches, so it needs none of a world's room for pairs.
        system.Init(max(count, 1u), 1, 4, 4, layers, layers, layers);
        BodyInterface &bodies = system.GetBodyInterfaceNoLock();
        Array<BodyID> ids;
        ids.reserve(count);
        targets.reserve(count);
        shapes.reserve(count);
        for (const SjEntry &entry : Span { entries, count })
        {
            BodyCreationSettings settings(entry.shape->shape, Position(entry.place), Rotation(entry.place), EMotionType::Static, ObjectLayer(entry.memberships));
            const Body *body = bodies.CreateBody(settings);
            JPH_ASSERT(body->GetID().GetIndex() == targets.size());
            ids.push_back(body->GetID());
            // A mesh in parts has its centre of mass at its own origin.
            JPH_ASSERT(entry.shape->shape->GetCenterOfMass().IsNearZero() || entry.shape->shape->GetSubType() == EShapeSubType::RotatedTranslated);
            targets.push_back({ Position(entry.place) + Turned(body->GetRotation(), DVec3(entry.shape->shape->GetCenterOfMass())), body->GetRotation().Conjugated(), entry.shape });
            shapes.push_back(entry.shape);
            AABox bounds = body->GetWorldSpaceBounds();
            farthest = max(farthest, Vec3::sMax(bounds.mMin.Abs(), bounds.mMax.Abs()).ReduceMax());
        }
        if (count != 0)
        {
            bodies.AddBodiesFinalize(ids.data(), int(count), bodies.AddBodiesPrepare(ids.data(), int(count)), EActivation::DontActivate);
            system.OptimizeBroadPhase();
        }
    }
    ~SjSet() { gHeld.fetch_sub(1); }

    struct Span
    {
        const SjEntry *first;
        uint32 count;
        const SjEntry *begin() const { return first; }
        const SjEntry *end() const { return first + count; }
    };

    OneLayer layers;
    Array<Target> targets;
    Array<RefConst<SjShape>> shapes; // what `targets` points to
    float farthest = 0.0f;           // no point of it is further from the world's origin along an axis
    PhysicsSystem system;
};

bool SjShape::CornersOf(uint32 triangle, DVec3 (&out)[3]) const
{
    if (shape->GetSubType() == EShapeSubType::User1)
    {
        Vec3 at[3];
        if (!static_cast<const Field *>(shape.GetPtr())->CornersOf(triangle, at))
            return false;
        for (uint i = 0; i < 3; ++i)
            out[i] = DVec3(at[i]);
        return true;
    }
    if (triangle >= triangles.size())
        return false;
    // The caller's are round the mesh's own origin, and its centre is elsewhere for one far from it.
    DVec3 middle(shape->GetCenterOfMass());
    for (uint i = 0; i < 3; ++i)
        out[i] = DVec3(Vec3(corners[triangles[triangle][i]])) - middle;
    return true;
}

uint32 SjShape::TriangleOf(SubShapeID id) const
{
    const Shape *at = shape;
    for (;;)
        switch (at->GetSubType())
        {
        case EShapeSubType::StaticCompound:
        {
            const CompoundShape *compound = static_cast<const CompoundShape *>(at);
            SubShapeID rest;
            at = compound->GetSubShape(compound->GetSubShapeIndexFromID(id, rest)).mShape;
            id = rest;
            break;
        }
        case EShapeSubType::RotatedTranslated: at = static_cast<const RotatedTranslatedShape *>(at)->GetInnerShape(); break;
        case EShapeSubType::Scaled: at = static_cast<const ScaledShape *>(at)->GetInnerShape(); break;
        case EShapeSubType::Mesh: return static_cast<const MeshShape *>(at)->GetTriangleUserData(id);
        case EShapeSubType::Triangle: return uint32(at->GetUserData());
        case EShapeSubType::User1: return static_cast<const Field *>(at)->TriangleOf(id);
        default: return SJ_NO_TRIANGLE;
        }
}

namespace {

// The entries a cast's box reaches.
struct Search
{
    // One of them, after `enters` metres.
    void Meet(const BodyID &body, float enters)
    {
        ++tested;
        uint32 entry = body.GetIndex();
        const Target &target = set.targets[entry];
        if (all)
            caller.reach = reach;
        if (caller.meet != nullptr)
        {
            Pair pair { moving, target.shape->shape, target.shape, entry, target.centre, target.inverse.Conjugated(), DVec3(), Mat44(), target.shape->size };
            MeetOne(pair, path, enters, depth, caller);
        }
        else if (target.shape->HasTriangles())
            Near(target, entry, path, enters, caller);
        else
            caller.reach = min(caller.reach, caller.visit(caller.context, entry, SJ_NO_TRIANGLE));
    }

    const SjSet &set;
    const Path &path;
    Caller &caller;
    float reach;
    bool all;
    bool depth;
    const Shape *moving;
    uint32 tested = 0;
};

// Those a moving one does, nearest first.
class OnTheWay final : public CastShapeBodyCollector
{
public:
    OnTheWay(Search &search, float slack) : mSearch(search), mSlack(slack) { ResetEarlyOutFraction(search.reach + slack); }

    void AddHit(const BroadPhaseCastResult &hit) override
    {
        mSearch.Meet(hit.mBodyID, hit.mFraction);
        if (!mSearch.all)
            ResetEarlyOutFraction(mSearch.caller.reach < 0.0f ? cNoFurther : mSearch.caller.reach + mSlack);
    }

private:
    Search &mSearch;
    float mSlack;
};

// Those one that stays in place does.
class InPlace final : public CollideShapeBodyCollector
{
public:
    explicit InPlace(Search &search) : mSearch(search) { }

    void AddHit(const BodyID &body) override
    {
        mSearch.Meet(body, 0.0f);
        if (!mSearch.all && mSearch.caller.reach < 0.0f)
            ForceEarlyOut();
    }

private:
    Search &mSearch;
};

struct Memberships final : public ObjectLayerFilter
{
    explicit Memberships(const SjCast &cast) : take(cast.take), leave(cast.leave) { }
    bool ShouldCollide(ObjectLayer layer) const override { return (layer & take) != 0 && (layer & leave) == 0; }
    ObjectLayer take, leave;
};

// Where a shape that's `from` a place touches a pair's target, from a hit of the two.
SjStatus PointOf(Pair &pair, const SjPlace &from, const SjHit &hit, float *out)
{
    if (!Finite(hit.at) || !Finite(hit.near) || !Finite(hit.across))
        return SJ_INVALID_VALUE;
    auto load = [](const double (&at)[3]) { return DVec3(at[0], at[1], at[2]); };
    pair.turned = pair.turn.Conjugated() * Rotation(from);
    pair.start = Mat44::sRotation(pair.turned);
    pair.found.known = true;
    if (!pair.IsConvex() && !(pair.found.has_corners = pair.held->CornersOf(hit.triangle, pair.found.corners)))
        return SJ_INVALID_VALUE;
    DVec3 point = WherePairTouches(pair, load(hit.at), load(hit.near), load(hit.across));
    // Numbers no cast gave can still go past what a float holds.
    float found[3];
    Vec3(pair.centre + Turned(pair.turn, point)).StoreFloat3(reinterpret_cast<Float3 *>(found));
    if (!Finite(found))
        return SJ_INVALID_VALUE;
    std::copy(found, found + 3, out);
    return SJ_OK;
}

// Hands out a shape that's counted, or nothing if the library stopped meanwhile.
SjStatus Hand(const Shape *shape, const SjShape **out, Triangles *mesh = nullptr)
{
    Ref<SjShape> held = new SjShape(shape);
    if (mesh != nullptr)
    {
        held->corners = std::move(mesh->vertices);
        held->triangles.reserve(mesh->triangles.size());
        for (const IndexedTriangle &t : mesh->triangles)
            held->triangles.push_back(StaticArray<uint32, 3> { t.mIdx[0], t.mIdx[1], t.mIdx[2] });
    }
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    held->AddRef();
    *out = held;
    return SJ_OK;
}

} // namespace

const Shape *ShapeOf(const SjShape *shape) { return shape->shape; }

void RegisterTriangles()
{
    for (EShapeSubType convex : { EShapeSubType::Box, EShapeSubType::Sphere, EShapeSubType::Capsule })
    {
        CollisionDispatch::sRegisterCastShape(convex, EShapeSubType::Triangle, CastAtTriangle);
        CollisionDispatch::sRegisterCollideShape(convex, EShapeSubType::Triangle, CollideWithTriangle);
    }
}

extern "C" {

SjStatus sj_shape_convex(const SjConvex *convex, const SjShape **out) noexcept
{
    if (convex == nullptr || out == nullptr)
        return SJ_NULL_POINTER;
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    if (!IsValid(*convex))
        return SJ_INVALID_VALUE;
    Vec3 size = Vec3::sMin(Load(convex->size), Vec3::sReplicate(cMaxSize));
    Ref<Shape> shape;
    switch (convex->shape)
    {
    case SJ_BOX: shape = new BoxShape(size, 0.0f); break; // no rounding of its edges
    case SJ_SPHERE: shape = new SphereShape(size.GetX()); break;
    default: shape = new CapsuleShape(size.GetX(), size.GetY()); break;
    }
    return Hand(shape, out);
}

SjStatus sj_shape_mesh(const float *vertices, uint32_t vertex_count, const uint32_t *triangles, uint32_t triangle_count,
    const SjShape **out) noexcept
{
    if (vertices == nullptr || triangles == nullptr || out == nullptr)
        return SJ_NULL_POINTER;
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    if (triangle_count == 0)
        return SJ_INVALID_VALUE;
    Triangles mesh;
    mesh.vertices.reserve(vertex_count);
    for (uint32 v = 0; v < vertex_count; ++v)
    {
        const float *at = vertices + size_t(v) * 3;
        if (!(std::abs(at[0]) <= cMaxSize && std::abs(at[1]) <= cMaxSize && std::abs(at[2]) <= cMaxSize))
            return SJ_INVALID_VALUE;
        mesh.vertices.push_back(Float3(at[0], at[1], at[2]));
    }
    mesh.triangles.reserve(triangle_count);
    for (uint32 t = 0; t < triangle_count; ++t)
    {
        const uint32_t *at = triangles + size_t(t) * 3;
        if (at[0] >= vertex_count || at[1] >= vertex_count || at[2] >= vertex_count)
            return SJ_INVALID_VALUE;
        mesh.triangles.push_back(IndexedTriangle(at[0], at[1], at[2], 0, t));
    }
    Ref<Shape> shape = MakeMesh(mesh);
    return shape == nullptr ? SJ_BAD_SHAPE : Hand(shape, out, &mesh);
}

SjStatus sj_shape_field(const SjField *field, const uint16_t *heights, const uint32_t *holes, const SjShape **out) noexcept
{
    if (field == nullptr || heights == nullptr || holes == nullptr || out == nullptr)
        return SJ_NULL_POINTER;
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    bool squares = field->columns >= 2 && field->rows >= 2
        && uint64(field->columns - 1) * (field->rows - 1) <= uint64(1) << 30;
    if (!squares || !(field->spacing > 0.0f && field->height_min < field->height_max)
        || !(std::abs(field->height_min) <= cMaxSize && std::abs(field->height_max) <= cMaxSize)
        || !(float(field->columns) * field->spacing <= cMaxSize && float(field->rows) * field->spacing <= cMaxSize))
        return SJ_INVALID_VALUE;
    Ref<Shape> shape = new Field(*field, heights, holes);
    return Hand(shape, out);
}

SjStatus sj_shape_release(const SjShape *shape) noexcept
{
    if (shape == nullptr)
        return SJ_NULL_POINTER;
    shape->Release();
    return SJ_OK;
}

SjStatus sj_set_create(const SjEntry *entries, uint32_t count, const SjSet **out) noexcept
{
    if ((entries == nullptr && count != 0) || out == nullptr)
        return SJ_NULL_POINTER;
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    if (count > 1u << 20)
        return SJ_INVALID_VALUE;
    for (uint32 i = 0; i < count; ++i)
    {
        if (entries[i].shape == nullptr)
            return SJ_NULL_POINTER;
        if (!IsValid(entries[i].place) || !(Load(entries[i].place.position).Abs().ReduceMax() <= cMaxSize))
            return SJ_INVALID_VALUE;
    }
    SjSet *set = new SjSet(entries, count);
    if (SjStatus status = Running(); status != SJ_OK)
    {
        delete set;
        return status;
    }
    *out = set;
    return SJ_OK;
}

SjStatus sj_set_release(const SjSet *set) noexcept
{
    if (set == nullptr)
        return SJ_NULL_POINTER;
    delete set;
    return SJ_OK;
}

static SjStatus Ask(const SjSet *set, const SjCast *cast, SjVisit visit, SjMeet meet, void *context, uint32_t *out_tested) noexcept
{
    if (set == nullptr || cast == nullptr || (visit == nullptr && meet == nullptr) || out_tested == nullptr)
        return SJ_NULL_POINTER;
    // A set is asked in one way about a ray and in another about a shape.
    if (!IsValid(*cast) || IsRay(*cast) != (visit != nullptr))
        return SJ_INVALID_VALUE;
    *out_tested = 0;
    if (set->targets.empty())
        return SJ_OK;

    Path path { Position(cast->place), Rotation(cast->place), Load(cast->direction), &cast->shape, Extent(cast->shape, Quat::sIdentity()).ReduceMax() };
    // Among the world's own coordinates here, not the entry's.
    Vec3 centre = Load(cast->place.position);
    float slack = Slack(max(centre.Abs().ReduceMax(), set->farthest) + path.size);
    Vec3 extent = Extent(cast->shape, path.rotation) + Vec3::sReplicate(slack);
    AABox bounds(centre - extent, centre + extent);

    Moving moving(cast->shape, true);
    Caller caller { visit, meet, context, cast->reach };
    Search search { *set, path, caller, cast->reach, cast->all != 0, cast->depth != 0, moving.Get() };
    const BroadPhaseQuery &broad = set->system.GetBroadPhaseQuery();
    if (path.direction == Vec3::sZero())
    {
        InPlace entries(search);
        broad.CollideAABox(bounds, entries, {}, Memberships(*cast));
    }
    else
    {
        OnTheWay entries(search, slack);
        broad.CastAABox({ bounds, path.direction }, entries, {}, Memberships(*cast));
    }
    *out_tested = search.tested;
    return SJ_OK;
}

SjStatus sj_set_cast(const SjSet *set, const SjCast *cast, SjVisit visit, void *context, uint32_t *out_tested) noexcept
{
    return Ask(set, cast, visit, nullptr, context, out_tested);
}

SjStatus sj_set_meet(const SjSet *set, const SjCast *cast, SjMeet meet, void *context, uint32_t *out_tested) noexcept
{
    return Ask(set, cast, nullptr, meet, context, out_tested);
}

SjStatus sj_convex_meet(const SjConvex *convex, const SjPlace *place, const SjCast *cast, SjHit *out, uint32_t *out_met) noexcept
{
    if (convex == nullptr || place == nullptr || cast == nullptr || out == nullptr || out_met == nullptr)
        return SJ_NULL_POINTER;
    // Every other question is asked of a set, which nothing but a started library makes.
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    if (!IsValid(*convex) || !IsValid(*place) || !IsValid(*cast))
        return SJ_INVALID_VALUE;
    *out_met = 0;
    Moving moving(cast->shape, true), target(*convex, false);
    Path path { Position(cast->place), Rotation(cast->place), Load(cast->direction), &cast->shape, Extent(cast->shape, Quat::sIdentity()).ReduceMax() };
    struct Kept
    {
        SjHit *out;
        uint32_t *met;
        static float Keep(void *context, const SjHit *hit)
        {
            Kept &kept = *static_cast<Kept *>(context);
            *kept.out = *hit;
            *kept.met = 1;
            return -1.0f;
        }
    } kept { out, out_met };
    Caller caller { nullptr, Kept::Keep, &kept, cast->reach };
    Pair pair { moving.Get(), target.Get(), nullptr, 0, Position(*place), Rotation(*place), DVec3(), Mat44(), Extent(*convex, Quat::sIdentity()).ReduceMax() };
    // No point of either is further from its centre.
    float around = Extent(cast->shape, Quat::sIdentity()).Length() + Extent(*convex, Quat::sIdentity()).Length();
    float enters = float((pair.centre - path.start).Dot(DVec3(path.direction))) - around;
    MeetOne(pair, path, enters, cast->depth != 0, caller);
    return SJ_OK;
}

SjStatus sj_set_point(const SjSet *set, const SjConvex *shape, const SjPlace *from, const SjHit *hit, float *out) noexcept
{
    if (set == nullptr || shape == nullptr || from == nullptr || hit == nullptr || out == nullptr)
        return SJ_NULL_POINTER;
    if (!IsValid(*shape) || !IsValid(*from) || hit->entry >= set->targets.size())
        return SJ_INVALID_VALUE;
    Moving moving(*shape, true);
    const Target &target = set->targets[hit->entry];
    Pair pair { moving.Get(), target.shape->shape, target.shape, hit->entry, target.centre, target.inverse.Conjugated(), DVec3(), Mat44(), target.shape->size };
    return PointOf(pair, *from, *hit, out);
}

SjStatus sj_convex_point(const SjConvex *convex, const SjPlace *place, const SjConvex *shape, const SjPlace *from, const SjHit *hit,
    float *out) noexcept
{
    if (convex == nullptr || place == nullptr || shape == nullptr || from == nullptr || hit == nullptr || out == nullptr)
        return SJ_NULL_POINTER;
    if (SjStatus status = Running(); status != SJ_OK)
        return status;
    if (!IsValid(*convex) || !IsValid(*place) || !IsValid(*shape) || !IsValid(*from))
        return SJ_INVALID_VALUE;
    Moving moving(*shape, true), target(*convex, false);
    Pair pair { moving.Get(), target.Get(), nullptr, 0, Position(*place), Rotation(*place), DVec3(), Mat44(), Extent(*convex, Quat::sIdentity()).ReduceMax() };
    return PointOf(pair, *from, *hit, out);
}

} // extern "C"
