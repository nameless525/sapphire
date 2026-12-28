// Offline adaptation of Jolt 5.7.0 ConvexShape.cpp / CapsuleShape.cpp / BoxShape.cpp.
// SPDX-FileCopyrightText: 2021 Jorrit Rouwe
// SPDX-License-Identifier: MIT
//  1) Admits pure Y-yaw upright capsules (zero-tilt col1==(0,1,0), -0.0f safe) via upright_canonical().
//     A nonzero yaw is stripped, so its result can differ from stock by float rounding. The control
//     allows 1e-5 there and requires equal bits otherwise.
//  2) analytic.h holds the scalar 4-lane upright-capsule-vs-AABB and upright-capsule-vs-OBB tests.
#pragma once

#include "analytic.h"

#include <Jolt/Jolt.h>
#include <Jolt/Geometry/ConvexSupport.h>
#include <Jolt/Geometry/EPAPenetrationDepth.h>
#include <Jolt/Geometry/OrientedBox.h>
#include <Jolt/Physics/Collision/CollideShape.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/Shape/ScaleHelpers.h>
#include <Jolt/Physics/Collision/TransformedShape.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>

namespace trial {
using namespace JPH;

// Immutable capsule, settings, FP mode and dispatch table for this entire
// batch. Validated rigid transforms in Jolt's float query frame. No recursion.
struct Pair {
    const Shape *target;
    Mat44 from, to;
    SubShapeIDCreator first, second;
    Vec3 sourceScale = Vec3::sOne(), targetScale = Vec3::sOne();
};
struct Segment {
    Vec3 end;
    Vec3 GetSupport(Vec3Arg d) const { return d.GetY() > 0 ? end : -end; }
};
struct Key {
    Float3 delta, half;
    float margin;
    bool operator==(const Key &rhs) const { return std::memcmp(this, &rhs, sizeof(Key)) == 0; }
    unsigned slot() const {
        uint32 words[7];
        std::memcpy(words, this, sizeof(words));
        uint32 hash = 0;
        for (uint32 word : words) hash = (hash ^ word) * 0x9e3779b1u;
        return hash >> 25;
    }
};
static_assert(sizeof(Key) == 28);

struct Local {
    Key key;
    bool hit;
    Vec3 axis, p, q;
    float depth, separation;
};
static_assert(sizeof(Local) == 96);

enum Path { Stock, Typed, Last, Table };

inline Vec3 canonicalize_zero(Vec3Arg v) {
    return Vec3(canonicalize_zero(v.GetX()), canonicalize_zero(v.GetY()), canonicalize_zero(v.GetZ()));
}

// Reject even negative zero in a box rotation column. It can affect support arithmetic.
inline bool canonical(Mat44Arg m) {
    const Mat44 identity = Mat44::sIdentity();
    return std::memcmp(&m, &identity, 3 * sizeof(Vec4)) == 0;
}

// Upright capsule is rotationally invariant around its local +Y axis.
// Accepts +-0.0f in zero entries (e.g., Quat::sRotation(AxisY, pi)) while strictly rejecting
// any tilt, reflection, shear, or non-unit X/Z scale:
// requires col1 == (0, 1, 0, 0), col0.y == col2.y == col0.w == col2.w == 0,
// rigid Y-rotation symmetry (c0.x == c2.z, c0.z == -c2.x), and unit X/Z norm.
inline bool upright_canonical(Mat44Arg m) {
    const Vec4 c0 = m.GetColumn4(0);
    const Vec4 c1 = m.GetColumn4(1);
    const Vec4 c2 = m.GetColumn4(2);
    if ((float_bits(c1.GetX()) & 0x7FFFFFFFu) != 0u || float_bits(c1.GetY()) != 0x3F800000u ||
        (float_bits(c1.GetZ()) & 0x7FFFFFFFu) != 0u || (float_bits(c0.GetY()) & 0x7FFFFFFFu) != 0u ||
        (float_bits(c2.GetY()) & 0x7FFFFFFFu) != 0u || (float_bits(c0.GetW()) & 0x7FFFFFFFu) != 0u ||
        (float_bits(c1.GetW()) & 0x7FFFFFFFu) != 0u || (float_bits(c2.GetW()) & 0x7FFFFFFFu) != 0u)
        return false;
    const float c = c0.GetX();
    const float s = c2.GetX();
    return c == c2.GetZ() && c0.GetZ() == -s &&
           std::fabs((c * c + s * s) - 1.0f) <= 1e-6f;
}

inline bool solve(const CapsuleShape &capsule, const BoxShape &box, Mat44Arg relative,
                  float margin, const CollideShapeSettings &settings, Local &out) {
    out.separation = settings.mMaxSeparationDistance;
    auto bounds = capsule.GetLocalBounds().Scaled(Vec3::sOne());
    bounds.ExpandBy(Vec3::sReplicate(out.separation));
    if (!OrientedBox(relative, box.GetLocalBounds().Scaled(Vec3::sOne())).Overlaps(bounds))
        return false;

    out.axis = relative.GetTranslation();
    if (out.axis.IsNearZero()) out.axis = Vec3::sAxisX();
    Segment segment{Vec3(0, capsule.GetHalfHeightOfCylinder(), 0)};
    Vec3 extent = box.GetHalfExtent() - Vec3::sReplicate(margin);
    AABox reduced(-extent, extent);
    EPAPenetrationDepth solver;
    auto result = solver.GetPenetrationDepthStepGJK(segment, capsule.GetRadius() + out.separation,
        TransformedConvexObject(relative, reduced), margin, settings.mCollisionTolerance,
        out.axis, out.p, out.q);
    if (result == EPAPenetrationDepth::EStatus::NotColliding) return false;
    if (result == EPAPenetrationDepth::EStatus::Indeterminate) {
        // Continue on the same simplex using native full supports, including
        // Jolt's separation clamp and its additional radius on shape one.
        out.separation = std::min(out.separation, 1.0f);
        ConvexShape::SupportBuffer a, b;
        auto mode = ConvexShape::ESupportMode::IncludeConvexRadius;
        auto *fullA = capsule.GetSupportFunction(mode, a, Vec3::sOne());
        auto *fullB = box.GetSupportFunction(mode, b, Vec3::sOne());
        if (!solver.GetPenetrationDepthStepEPA(AddConvexRadius(*fullA, out.separation),
                TransformedConvexObject(relative, *fullB), settings.mPenetrationTolerance,
                out.axis, out.p, out.q)) return false;
    }
    out.depth = (out.q - out.p).Length() - out.separation;
    out.axis = canonicalize_zero(out.axis);
    return true;
}

template<Path path>
class Batch {
    const CapsuleShape &capsule;
    const CollideShapeSettings settings;
    static constexpr size_t count = path == Table ? 128 : 1;
    Local entries[count];
    std::array<bool, count> valid{};
public:
    Batch(const CapsuleShape &c, const CollideShapeSettings &s) : capsule(c), settings(s) {}

    // Return whether the geometry was reused. Never store a collector decision.
    [[gnu::noinline]] bool query(const Pair &pair, const ShapeFilter &filter, CollideShapeCollector &collector) {
        const auto &[target, from, to, first, second, a, b] = pair;
        if (path == Stock || target->GetSubType() != EShapeSubType::Box ||
            settings.mCollectFacesMode != ECollectFacesMode::NoFaces ||
            a != Vec3::sOne() || b != Vec3::sOne() || !upright_canonical(from) || !canonical(to)) {
            CollisionDispatch::sCollideShapeVsShape(&capsule, target, a, b, from, to,
                                                    first, second, settings, collector, filter);
            return false;
        }
        if (!filter.ShouldCollide(&capsule, first.GetID(), target, second.GetID())) return false;
        const auto &box = *static_cast<const BoxShape *>(target);
        // Strip pure Y-yaw from upright capsule: geometry is Y-rotationally invariant.
        // Canonicalize -0.0f in delta to match Jolt's InversedRotationTranslation() * to sign bits.
        const Mat44 upright_from = Mat44::sTranslation(from.GetTranslation());
        const Mat44 relative = Mat44::sTranslation(canonicalize_zero(to.GetTranslation() - from.GetTranslation()));
        float margin = ScaleHelpers::ScaleConvexRadius(box.GetConvexRadius(), b);
        Key key;
        relative.GetTranslation().StoreFloat3(&key.delta);
        box.GetHalfExtent().StoreFloat3(&key.half);
        key.margin = margin;
        unsigned slot = path == Table ? key.slot() : 0;
        Local &local = entries[slot];
        bool reused = path != Typed && valid[slot] && local.key == key;
        if (!reused) {
            local.hit = solve(capsule, box, relative, margin, settings, local);
            if constexpr (path != Typed) {
                local.key = key;
                valid[slot] = true;
            }
        }
        if (!local.hit || -local.depth >= collector.GetEarlyOutFraction()) return reused;
        Vec3 point = local.p;
        float length = local.axis.Length();
        if (length > 0) point -= local.axis * (local.separation / length);
        collector.AddHit(CollideShapeResult(upright_from * point, upright_from * local.q, local.axis,
            local.depth, first.GetID(), second.GetID(), TransformedShape::sGetBodyID(collector.GetContext())));
        return reused;
    }
};
}
