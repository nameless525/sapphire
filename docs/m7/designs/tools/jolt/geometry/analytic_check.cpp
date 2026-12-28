// Compare analytic.h with an independent double-precision oracle. No Jolt.
#include "analytic.h"
#include <cstdio>
#include <cstdlib>

using namespace trial;
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr, "line %d: %s\n", __LINE__, #x); std::exit(1); } } while (0)

static std::uint64_t state = 0x9e3779b97f4a7c15u;
static float draw(float lo, float hi) {
    state ^= state << 13; state ^= state >> 7; state ^= state << 17;
    return lo + (hi - lo) * float(double(state >> 11) * 0x1p-53);
}

template<class F> static double minimum(F f, double h) {
    double lo = -h, hi = h;
    for (int i = 0; i < 90; ++i) {
        const double a = hi - (hi - lo) * .6180339887, b = lo + (hi - lo) * .6180339887;
        if (f(a) < f(b)) hi = b; else lo = a;
    }
    return f((lo + hi) / 2);
}

int main() {
    // Slab top at 0 under an upright capsule. The feet are below the top by 0.4 and by 0.7.
    const struct { float half, base, depth; } floors[] = {{.5f, -.4f, .4f}, {.45f, -.7f, .7f}};
    for (const auto &f : floors) {
        ObbSoA4 slab{};
        for (int i = 0; i < 4; ++i) {
            slab.cy[i] = -5; slab.axx[i] = slab.ayy[i] = slab.azz[i] = 1;
            slab.hx[i] = slab.hz[i] = i == 3 ? .5f : 40.f; slab.hy[i] = 5;
        }
        AnalyticContact c[4]{};
        CHECK(overlap_upright_capsule_obb_soa4(0, f.base + .3f + f.half, 0, f.half, .3f, 0, slab, c) == 15);
        for (const auto &r : c) {
            CHECK(std::fabs(r.depth - f.depth) < 1e-5f);
            CHECK(r.nx == 0 && r.ny == -1 && r.nz == 0); // capsule to slab, so the push is +Y
            CHECK(std::fabs(r.p1y - f.base) < 1e-5f && std::fabs(r.p2y) < 1e-5f);
        }
    }
    unsigned hits = 0, inside = 0;
    for (int n = 0; n < 200000; ++n) {
        const float h[3] = {draw(.05f, 1), draw(.05f, 1), draw(.05f, 1)};
        float u[3] = {n % 4 ? draw(-1, 1) : 0, draw(-1, 1), n % 8 ? draw(-1, 1) : 0};
        const float len = std::sqrt(u[0] * u[0] + u[1] * u[1] + u[2] * u[2]);
        if (len < .1f) continue;
        for (float &v : u) v /= len;
        const float m[3] = {draw(-1.6f, 1.6f), draw(-1.6f, 1.6f), draw(-1.6f, 1.6f)}, half = draw(.1f, 1), r = .3f;
        float t, b[3], a[3], depth;
        const bool hit = analytic_segment_vs_local_box(m[0], m[1], m[2], u[0], u[1], u[2], half, h[0], h[1], h[2],
                                                       r, 0, t, b[0], b[1], b[2], a[0], a[1], a[2], depth);
        const double distance = std::sqrt(minimum([&](double s) {
            double q = 0;
            for (int k = 0; k < 3; ++k) {
                const double e = std::max(0., std::fabs(m[k] + s * u[k]) - h[k]);
                q += e * e;
            }
            return q;
        }, half));
        CHECK(hit || distance > r - 1e-4);
        CHECK(!hit || distance < r + 1e-4);
        hits += hit;
        if (hit && distance > 1e-3) CHECK(std::fabs(r - distance - depth) < 1e-3);
        if (!hit || distance > 1e-7) continue;
        ++inside;
        // Minimum translation over the six separating axes, then the push must clear the box.
        double best = 1e9;
        for (int k = 0; k < 6; ++k) {
            double x[3] = {}, l = 0, reach = 0, c = 0, along = 0;
            if (k < 3) x[k] = 1; else { x[(k + 1) % 3] = -u[(k + 2) % 3]; x[(k + 2) % 3] = u[(k + 1) % 3]; }
            for (int i = 0; i < 3; ++i) {
                l += x[i] * x[i]; reach += std::fabs(x[i]) * h[i]; c += x[i] * m[i]; along += x[i] * u[i];
            }
            if (l > 1e-10) best = std::min(best, (reach + half * std::fabs(along) - std::fabs(c)) / std::sqrt(l));
        }
        CHECK(std::fabs(best + r - depth) < 1e-3);
        const double left = minimum([&](double s) {
            double q = -1e9;
            for (int k = 0; k < 3; ++k) q = std::max(q, std::fabs(m[k] - a[k] * (depth - r) + s * u[k]) - h[k]);
            return q;
        }, half);
        CHECK(left > -1e-3);
        double surface = -1e9;
        for (int k = 0; k < 3; ++k) surface = std::max(surface, double(std::fabs(b[k]) - h[k]));
        CHECK(std::fabs(surface) < 2e-3);
    }
    // Touching: one endpoint lies on a face, or the segment crosses an edge, and the rest leads away.
    // Such a segment can miss the slab test by one rounding step. The push must still clear the box.
    unsigned touching = 0;
    for (int n = 0; n < 400000; ++n) {
        const float h[3] = {draw(.05f, 1), draw(.05f, 1), draw(.05f, 1)}, half = draw(.1f, 1), r = .3f;
        const int k = n % 3, k1 = (k + 1) % 3, k2 = (k + 2) % 3;
        const float side = n & 1 ? 1.f : -1.f, side1 = n & 2 ? 1.f : -1.f;
        const bool edge = n % 5 == 0;
        float p[3], u[3];
        p[k] = side * h[k]; p[k1] = edge ? side1 * h[k1] : draw(-h[k1], h[k1]); p[k2] = draw(-h[k2], h[k2]);
        u[k] = side * draw(edge ? .1f : 0, 1); u[k1] = edge ? -side1 * draw(.1f, 1) : n % 7 ? draw(-1, 1) : 0; u[k2] = n % 7 ? draw(-1, 1) : 0;
        const float len = std::sqrt(u[0] * u[0] + u[1] * u[1] + u[2] * u[2]);
        if (len < .1f) continue;
        for (float &v : u) v /= len;
        const float at = edge ? draw(-half, half) : -half; // the parameter of the touching point
        const float m[3] = {p[0] - at * u[0], p[1] - at * u[1], p[2] - at * u[2]};
        float t, b[3], a[3], depth;
        CHECK(analytic_segment_vs_local_box(m[0], m[1], m[2], u[0], u[1], u[2], half, h[0], h[1], h[2],
                                            r, 0, t, b[0], b[1], b[2], a[0], a[1], a[2], depth));
        const double left = std::sqrt(minimum([&](double s) {
            double q = 0;
            for (int i = 0; i < 3; ++i) {
                const double e = std::max(0., std::fabs(m[i] - a[i] * double(depth) + s * u[i]) - h[i]);
                q += e * e;
            }
            return q;
        }, half));
        CHECK(left > r - 1e-3);
        if (!edge) CHECK(std::fabs(depth - r) < 1e-3);
        ++touching;
    }
    CHECK(hits > 40000 && inside > 10000 && touching > 390000);
    std::printf("%u hits, %u embedded, %u touching, all depths minimal\n", hits, inside, touching);
}
