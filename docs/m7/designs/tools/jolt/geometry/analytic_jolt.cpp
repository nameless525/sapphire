// analytic.h against stock Jolt 5.7.0 on random upright capsules and sharp oriented boxes.
// Where the depths differ, a double-precision distance decides whose push clears the box.
#include "analytic.h"
#include <Jolt/Jolt.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Physics/Collision/CollideShape.h>
#include <Jolt/Physics/Collision/CollisionCollectorImpl.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/RegisterTypes.h>
#include <cstdio>
#include <cstdlib>
#include <random>

using namespace JPH;
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr, "line %d: %s\n", __LINE__, #x); std::abort(); } } while (0)

// Distance from the capsule segment to the box after the box moves by push. Convex in s.
static double clearance(Mat44Arg box, Vec3Arg h, float half, Vec3Arg push) {
    const Mat44 inverse = box.InversedRotationTranslation();
    auto distance = [&](double s) {
        const Vec3 p = inverse * (Vec3(0, float(s), 0) - push);
        double sum = 0;
        for (int i = 0; i < 3; ++i) {
            const double e = std::max(0., std::fabs(double(p[i])) - double(h[i]));
            sum += e * e;
        }
        return std::sqrt(sum);
    };
    double lo = -half, hi = half;
    for (int i = 0; i < 200; ++i) {
        const double x = lo + (hi - lo) / 3, y = hi - (hi - lo) / 3;
        if (distance(x) < distance(y)) hi = y; else lo = x;
    }
    return std::min({distance(lo), distance(-half), distance(half)});
}

int main() {
    RegisterDefaultAllocator();
    Factory::sInstance = new Factory;
    RegisterTypes();
    std::mt19937 rng(7);
    auto draw = [&](float a, float b) { return a + (b - a) * (float(rng() >> 8) / 16777216.f); };
    unsigned shallow = 0, embedded = 0, differ = 0, stock_short = 0, disputed = 0;
    double worst = 0, stock_deeper = 0;
    for (int n = 0; n < 200000; ++n) {
        const float half = draw(.1f, 1), radius = draw(.05f, .5f);
        const float hx = draw(.05f, 1), hy = draw(.05f, 1), hz = draw(.05f, 1);
        const float x = draw(-1.6f, 1.6f), y = draw(-1.8f, 1.8f), z = draw(-1.6f, 1.6f);
        const Vec3 h(hx, hy, hz), center(x, y, z);
        const float qx = draw(-1, 1), qy = draw(-1, 1), qz = draw(-1, 1), angle = draw(-3, 3);
        const Quat q = n % 4 ? Quat::sRotation((Vec3(qx, qy, qz) + Vec3(0, 1e-3f, 0)).Normalized(), angle)
                             : Quat::sRotation(Vec3::sAxisY(), angle);
        const Mat44 m = Mat44::sRotationTranslation(q, center);
        trial::ObbSoA4 lanes{};
        for (int i = 0; i < 4; ++i) {
            lanes.cx[i] = x; lanes.cy[i] = y; lanes.cz[i] = z;
            lanes.axx[i] = m(0, 0); lanes.axy[i] = m(1, 0); lanes.axz[i] = m(2, 0);
            lanes.ayx[i] = m(0, 1); lanes.ayy[i] = m(1, 1); lanes.ayz[i] = m(2, 1);
            lanes.azx[i] = m(0, 2); lanes.azy[i] = m(1, 2); lanes.azz[i] = m(2, 2);
            lanes.hx[i] = hx; lanes.hy[i] = hy; lanes.hz[i] = hz;
        }
        trial::AnalyticContact contacts[4]{};
        const unsigned mask = trial::overlap_upright_capsule_obb_soa4(0, 0, 0, half, radius, 0, lanes, contacts);
        CHECK(mask == 0 || mask == 15);
        CapsuleShape capsule(half, radius);
        BoxShape box(h, 0);
        capsule.SetEmbedded();
        box.SetEmbedded();
        ClosestHitCollisionCollector<CollideShapeCollector> stock;
        CollisionDispatch::sCollideShapeVsShape(&capsule, &box, Vec3::sOne(), Vec3::sOne(), Mat44::sIdentity(), m,
                                                {}, {}, {}, stock);
        const auto &a = contacts[0];
        if ((mask != 0) != stock.HadHit()) {
            // Only a grazing contact may be decided differently.
            CHECK((mask ? a.depth : stock.mHit.mPenetrationDepth) < 1e-5f);
            ++disputed;
            continue;
        }
        if (!mask) continue;
        const double more = double(a.depth) - stock.mHit.mPenetrationDepth;
        stock_deeper = std::max(stock_deeper, -more);
        if (a.depth <= radius) {
            ++shallow;
            CHECK(std::fabs(more) < 2e-5);
            continue;
        }
        ++embedded;
        if (std::fabs(more) <= 2e-4) continue;
        ++differ;
        CHECK(clearance(m, h, half, Vec3(a.nx, a.ny, a.nz) * a.depth) > radius - 1e-3);
        const double left = clearance(m, h, half,
                                      stock.mHit.mPenetrationAxis.Normalized() * stock.mHit.mPenetrationDepth);
        stock_short += left < radius - 1e-3;
        worst = std::max(worst, radius - left);
    }
    CHECK(shallow > 20000 && embedded > 10000 && stock_deeper < 2e-5);
    std::printf("analytic against Jolt: %u shallow contacts agree, %u embedded, %u grazing disputes\n"
                "%u embedded depths differ by more than 0.2 mm. The analytic push clears every one.\n"
                "The stock push leaves more than 1 mm of overlap in %u, at most %.3f m\n",
                shallow, embedded, disputed, differ, stock_short, worst);
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
}
