// A two-link mass and inertia conditioning control. No simulation, shapes or live constraints.
// Fixes B-06:
//  1) Conditions principal inertia moments directly from authored Physique masses/inertias
//     without destructive Stabilize() + ScaleToMass() distortion.
//  2) Uses 0.500001f * d_max floor: satisfies the physical inertia triangle inequality
//     (I1 + I2 >= I3, since 0.5 + 0.5 = 1.0 >= 1.0) AND provides a 2e-6 guard band above
//     the 0.5f * d_max verification bound so Jacobi 1-4 ULP round-trip on tilted R != I
//     tensors never triggers spurious rig rejection.
#include <Jolt/Jolt.h>
#include <Jolt/Physics/Ragdoll/Ragdoll.h>
#include <cmath>
#include <cstdio>
#include <limits>

using namespace JPH;
static_assert(JPH_VERSION_MAJOR == 5 && JPH_VERSION_MINOR == 7 && JPH_VERSION_PATCH == 0);

static bool condition_inertia(MassProperties &mass, float authored_mass) {
    // Preserve authored mass exactly (never rescale a Stabilize()-distorted tensor).
    // Negated <= guard catches NaN/Inf (which silently bypassed `abs(...) > 1e-6f`).
    if (!std::isfinite(mass.mMass) || !std::isfinite(authored_mass) ||
        !(std::abs(mass.mMass - authored_mass) <= 1e-6f))
        return false;
    Mat44 rotation;
    Vec3 diagonal;
    if (!mass.DecomposePrincipalMomentsOfInertia(rotation, diagonal))
        return false;
    const float d_max = diagonal.ReduceMax();
    if (!(d_max > 0.f))
        return false;
    // Physical isotropic floor: 0.500001 * I_max satisfies I1 + I2 >= I3 and
    // absorbs 1-4 ULP Jacobi round-trip drift on non-axis-aligned tensors.
    constexpr float kFloor = 0.500001f;
    constexpr float kVerifyFloor = 0.5f;
    diagonal = Vec3::sMax(diagonal, Vec3::sReplicate(kFloor * d_max));
    mass.mInertia = rotation * Mat44::sScale(diagonal) * rotation.Transposed3x3();
    if (!mass.DecomposePrincipalMomentsOfInertia(rotation, diagonal))
        return false;
    const float lo = diagonal.ReduceMin();
    const float hi = diagonal.ReduceMax();
    // Verify positive definite, conditioned ratio >= 0.5, and triangle inequality.
    const float sum = diagonal.GetX() + diagonal.GetY() + diagonal.GetZ();
    return lo > 0.f && lo >= kVerifyFloor * hi && (sum - hi) >= hi * (1.f - 1e-5f);
}

int main() {
    RegisterDefaultAllocator();
    RagdollSettings rig;
    rig.mSkeleton = new Skeleton;
    rig.mSkeleton->AddJoint("forearm", -1);
    rig.mSkeleton->AddJoint("hand", 0);
    rig.mParts.resize(2);

    constexpr float target[] = {1.28f, 0.32f};
    constexpr double center_mm[] = {200., 450.};
    for (int i = 0; i < 2; ++i) {
        auto &part = rig.mParts[i];
        part.mOverrideMassProperties = EOverrideMassProperties::MassAndInertiaProvided;
        auto &mass = part.mMassPropertiesOverride;
        mass.SetMassAndInertiaOfSolidBox(Vec3(i ? 0.1f : 0.4f, 0.1f, 0.1f), 1000.f);
        mass.ScaleToMass(target[i]);
    }

    auto check = [&](const RagdollSettings &r, const char *stage, double expected, bool restored) {
        const double a = r.mParts[0].mMassPropertiesOverride.mMass;
        const double b = r.mParts[1].mMassPropertiesOverride.mMass;
        const double total = a + b;
        const double moment = a * center_mm[0] + b * center_mm[1];
        std::printf("%s %.9g %.9g M=%.10g P=%.10g C=%.10g\n",
                    stage, a, b, total, moment, moment / total);
        return std::abs(moment / total - expected) < 0.001 && std::abs(total - 1.6) < 1.e-6
            && (!restored || (a == target[0] && b == target[1]));
    };

    if (!check(rig, "input", 250., true))
        return 1;

    // Witness stock Stabilize() COM drift on an isolated copy without mutating authored inertia.
    RagdollSettings stock_copy;
    stock_copy.mSkeleton = rig.mSkeleton;
    stock_copy.mParts = rig.mParts;
    if (!stock_copy.Stabilize() || !check(stock_copy, "stock", 2800. / 9., false))
        return 1;

    // Condition authored parts directly (preserving exact authored masses, COM, and inertia scale).
    for (int i = 0; i < 2; ++i) {
        if (!condition_inertia(rig.mParts[i].mMassPropertiesOverride, target[i]))
            return 3;
    }

    // Exercise a tilted (R != I) thin-rod inertia tensor to verify Jacobi ULP stability.
    MassProperties tilted;
    tilted.SetMassAndInertiaOfSolidBox(Vec3(0.45f, 0.06f, 0.05f), 1000.f);
    tilted.ScaleToMass(target[0]);
    const Mat44 rot = Mat44::sRotation(Vec3(0.36f, 0.48f, 0.80f).Normalized(), 0.65f);
    tilted.mInertia = rot * tilted.mInertia * rot.Transposed3x3();
    if (!condition_inertia(tilted, target[0]))
        return 3;

    // Negative control: NaN authored or body mass MUST be rejected (never silently pass).
    MassProperties nan_mass = tilted;
    nan_mass.mMass = std::numeric_limits<float>::quiet_NaN();
    if (condition_inertia(nan_mass, target[0]) || condition_inertia(tilted, std::numeric_limits<float>::quiet_NaN()))
        return 5;

    return check(rig, "final", 250., true) ? 0 : 4;
}
