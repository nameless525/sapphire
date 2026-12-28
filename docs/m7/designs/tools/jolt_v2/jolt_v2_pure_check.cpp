// Tests every jolt_v2 rule that needs no Jolt type. test_m7_jolt_v2.py builds and runs this file.
//   clang++ -std=c++17 -O2 -ffp-contract=off -Wall -Wextra -Werror jolt_v2_pure_check.cpp -o check
// Each case prints one line. The exit code is 0 only when every case, and every control that must
// fail, behaved as stated.
#include "jolt_v2_points.h"

#include <cstdio>
#include <mutex>
#include <set>
#include <thread>
#include <tuple>

using namespace sapphire::jolt_v2;

namespace {

int g_failures = 0;
const char *g_case = "";
#define CHECK(cond)                                                              \
    do {                                                                         \
        if (!(cond)) {                                                           \
            std::printf("FAIL %s line %d: %s\n", g_case, __LINE__, #cond);       \
            ++g_failures;                                                        \
        }                                                                        \
    } while (0)

struct Rng {
    uint64_t s;
    uint64_t next() {
        uint64_t z = (s += 0x9E3779B97F4A7C15ULL);
        z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ULL;
        z = (z ^ (z >> 27)) * 0x94D049BB133111EBULL;
        return z ^ (z >> 31);
    }
    double unit() { return static_cast<double>(next() >> 11) * 1.1102230246251565e-16; }
    double range(double lo, double hi) { return lo + (hi - lo) * unit(); }
};

void bits64() {
    CHECK(ctz64(1ULL) == 0 && ctz64(1ULL << 31) == 31 && ctz64(1ULL << 32) == 32 && ctz64(1ULL << 63) == 63);
    DirtySet4096 d;
    for (uint32_t i = 32; i < 64; ++i) CHECK(d.set(i));
    std::vector<uint32_t> got;
    d.for_each([&](uint32_t i) { got.push_back(i); });
    CHECK(got.size() == 32 && got.front() == 32 && got.back() == 63);
    // Control: the old loop passed the u64 to a u32 function, which returns 32 for every high bit.
    std::vector<uint32_t> old;
    for (uint64_t w = d.words[0]; w != 0; w &= w - 1) old.push_back(ctz32(static_cast<uint32_t>(w)));
    CHECK(old != got && std::count(old.begin(), old.end(), 32u) == 32);
    CHECK(d.set(4095) && d.test(4095) && d.count() == 33);
    CHECK(!d.set(4096) && !d.set(~0u) && d.count() == 33 && !d.test(4096));
}

void directed_f16() {
    uint16_t lo = 0, hi = 0;
    // Every finite half is exact, and the open gap above it rounds to its two neighbours.
    for (uint32_t h = 0; h < 0x7C00u; ++h) {
        const double v = static_cast<double>(f16_to_f32(static_cast<uint16_t>(h)));
        CHECK(f64_to_f16_directed(v, false, lo) && f64_to_f16_directed(v, true, hi) && lo == h && hi == h);
        const double next = h == 0x7BFFu ? 65536.0 : static_cast<double>(f16_to_f32(static_cast<uint16_t>(h + 1)));
        const double mid = v + (next - v) * 0.3;
        CHECK(f64_to_f16_directed(mid, false, lo) && f64_to_f16_directed(mid, true, hi) && lo == h && hi == h + 1);
        CHECK(f64_to_f16_directed(-mid, true, hi) && f64_to_f16_directed(-mid, false, lo));
        CHECK(hi == (h | 0x8000u) && lo == ((h + 1) | 0x8000u));
    }
    CHECK(f64_to_f16_directed(65504.0, true, hi) && hi == 0x7BFFu);
    CHECK(f64_to_f16_directed(65504.001, true, hi) && hi == 0x7C00u && f64_to_f16_directed(1e30, false, lo) && lo == 0x7BFFu);
    CHECK(f64_to_f16_directed(-65504.001, false, lo) && lo == 0xFC00u && f64_to_f16_directed(-1e30, true, hi) && hi == 0xFBFFu);
    CHECK(f64_to_f16_directed(-0.0, false, lo) && lo == 0 && f64_to_f16_directed(1e-300, true, hi) && hi == 1);
    CHECK(!f64_to_f16_directed(std::numeric_limits<double>::quiet_NaN(), true, hi));
}

void window() {
    const WindowKey key{(7ULL << 32) | 1ULL, 42, 3, 0};
    QbvhWindow128 w;
    QbvhWindowTag24 t;
    std::vector<LeafBounds> leaves;
    const double c[3] = {66000.3, -12.06, -66000.7}; // the 65,000 m limit is relative to the window centre
    for (uint32_t k = 0; k < 8; ++k) {
        const double x = c[0] + k * 1.7;
        leaves.push_back(LeafBounds{{x - 0.8, c[1] - 1.2, c[2] - 0.8}, {x + 0.8, c[1] + 1.2, c[2] + 0.8}, k + 100});
    }
    CHECK(window_fill(c, leaves.data(), 8, key, w, t) && window_hit(t, key) && window_leaf_count(w) == 8);
    for (size_t k = 0; k < 8; ++k) {
        CHECK(w.leaf_ids[k] == k + 100);
        CHECK(static_cast<double>(w.center[0]) + static_cast<double>(f16_to_f32(w.min_x[k])) <= leaves[k].min[0]);
        CHECK(static_cast<double>(w.center[0]) + static_cast<double>(f16_to_f32(w.max_x[k])) >= leaves[k].max[0]);
        CHECK(static_cast<double>(w.center[2]) + static_cast<double>(f16_to_f32(w.min_z[k])) <= leaves[k].min[2]);
    }
    for (float v : w.center) CHECK(v * 8.0f == std::trunc(v * 8.0f));
    // Each field of the key must miss on its own.
    const WindowKey wrong[] = {{key.handle_gen + (1ULL << 32), 42, 3, 0}, {key.handle_gen, 43, 3, 0},
                               {key.handle_gen, 42, 2, 0}, {key.handle_gen, 42, 3, 1}};
    for (const WindowKey &k : wrong) CHECK(!window_hit(t, k));
    // Unused lanes can never be hit.
    CHECK(window_fill(c, leaves.data(), 3, key, w, t) && window_leaf_count(w) == 3);
    CHECK(w.min_x[3] == 0x7BFFu && w.max_x[3] == 0xFBFFu && w.leaf_ids[7] == 0xFFFFu);
    // Refused fills leave an empty slot, never a shortened one.
    leaves.push_back(leaves[0]);
    CHECK(!window_fill(c, leaves.data(), 9, key, w, t) && t.handle_gen == 0 && !window_hit(t, key));
    CHECK(!window_fill(c, leaves.data(), 0, key, w, t));
    LeafBounds far = leaves[0];
    far.max[0] = c[0] + 65001.0;
    CHECK(!window_fill(c, &far, 1, key, w, t) && t.handle_gen == 0);
    far.max[0] = c[0] + 64900.0;
    CHECK(window_fill(c, &far, 1, key, w, t));
    far.min[1] = std::numeric_limits<double>::quiet_NaN();
    CHECK(!window_fill(c, &far, 1, key, w, t));
    far = leaves[0];
    far.leaf_index = 0xFFFFu;
    CHECK(!window_fill(c, &far, 1, key, w, t));
    CHECK(!window_fill(c, leaves.data(), 1, WindowKey{0, 42, 3, 0}, w, t));
    // The centre has its own limit: 2,097,152 m on each axis.
    for (double x : {2097152.0, 2097153.0, 3.0e6, -3.0e6}) {
        const double at[3] = {0.0, 0.0, x};
        const LeafBounds near{{-1.0, -1.0, x - 1.0}, {1.0, 1.0, x + 1.0}, 5};
        CHECK(window_fill(at, &near, 1, key, w, t) == (x == 2097152.0) && (t.handle_gen != 0) == (x == 2097152.0));
    }
}

void errors_in_metres() {
    double e = 0.0;
    fold_error_m(e, 1.0, 1.00005);
    CHECK(e > 4e-5 && e < 6e-5);
    double n = 0.0;
    fold_error_m(n, 1.0, std::numeric_limits<double>::quiet_NaN());
    fold_error_m(n, 1.0, 1.0);
    CHECK(!(n < 1e-4)); // a NaN hit must fail the gate and stay failed
    // Control: the old comparison let it pass.
    double old = 0.0;
    const double err = std::fabs(1.0 - std::numeric_limits<double>::quiet_NaN());
    if (err > old) old = err;
    CHECK(old < 1e-4);
}

void wheels() {
    Rng rng{0x3EE1};
    double worst = 0.0, worst_old = 0.0;
    for (int i = 0; i < 2000; ++i) {
        const double sx = rng.range(-0.57, 0.57), sz = rng.range(-0.57, 0.57); // to about 39 degrees
        const double len = std::sqrt(1.0 + sx * sx + sz * sz);
        const double n[3] = {-sx / len, 1.0 / len, -sz / len};
        double a[3] = {1.0, rng.range(-0.3, 0.3), rng.range(-1.0, 1.0)};
        const double al = std::sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
        for (double &v : a) v /= al;
        const float nf[3] = {static_cast<float>(n[0]), static_cast<float>(n[1]), static_cast<float>(n[2])};
        const float af[3] = {static_cast<float>(a[0]), static_cast<float>(a[1]), static_cast<float>(a[2])};
        const double want = wheel_vertical_offset_f64(n, a, 0.35, 0.12);
        fold_error_m(worst, static_cast<double>(wheel_vertical_offset(nf, af, 0.35f, 0.12f)), want);
        fold_error_m(worst_old, static_cast<double>(wheel_support_distance(nf, af, 0.35f, 0.12f)), want);
        // Direct proof that a hub at that height touches the plane: the lowest rim point is on it.
        if (i % 100 == 0) {
            double low = 1e9;
            double u[3] = {0.0, a[2], -a[1]};
            const double ul = std::sqrt(u[1] * u[1] + u[2] * u[2]);
            if (ul < 1e-3) continue;
            for (double &v : u) v /= ul;
            const double v[3] = {a[1] * u[2] - a[2] * u[1], a[2] * u[0] - a[0] * u[2], a[0] * u[1] - a[1] * u[0]};
            for (int k = 0; k < 20000; ++k) {
                const double q = (k - 10000) / 5000.0; // rational circle, no trigonometry
                const double cs = (1.0 - q * q) / (1.0 + q * q), sn = 2.0 * q / (1.0 + q * q);
                for (double flip : {-1.0, 1.0}) {
                    for (double side : {-0.12, 0.12}) {
                        double d = n[1] * want;
                        for (int c = 0; c < 3; ++c) d += n[c] * (side * a[c] + 0.35 * flip * (cs * u[c] + sn * v[c]));
                        low = std::min(low, d);
                    }
                }
            }
            CHECK(std::fabs(low) < 1e-6);
        }
    }
    CHECK(worst < 1e-6);
    CHECK(worst_old > 0.05); // control: the distance along the normal is not the vertical height
    std::printf("  wheel height error %.2e m; without the n_y division %.1f mm\n", worst, worst_old * 1000.0);
}

void road_tiles() {
    // The J3 road: slope 0.25 and -0.15, 16 m tiles.
    const double len = std::sqrt(1.0 + 0.25 * 0.25 + 0.15 * 0.15);
    const double n[3] = {-0.25 / len, 1.0 / len, 0.15 / len};
    FlatRoadTile16V2 t;
    double worst = 0.0;
    const double at[3] = {0.0, 0.3, 0.0};
    const bool certified = road_tile_cook(n, at, 8.0f, 0, 1, t);
    CHECK(certified == ((t.flags_slope & kRoadTileUseMesh) == 0));
    float d[3];
    road_tile_normal(t, d);
    CHECK(std::fabs(road_tile_height(t, d, 0.0f, 0.0f) - 0.3f) < 1e-6f); // exact at the centre
    for (int i = 0; i < 1000; ++i) {
        const float x = static_cast<float>(i % 41) * 0.4f - 8.0f, z = static_cast<float>(i % 37) * 0.44f - 8.0f;
        fold_error_m(worst, static_cast<double>(road_tile_height(t, d, x, z)),
                     0.3 + 0.25 * static_cast<double>(x) - 0.15 * static_cast<double>(z));
    }
    CHECK(certified && worst <= kRoadTileToleranceM + 1e-6);
    std::printf("  J3 road tile: %s, worst height error %.2e m\n", certified ? "certified" : "not certified", worst);
    int yes = 0, no = 0;
    Rng rng{0x711E};
    for (int i = 0; i < 4000; ++i) {
        const double sx = rng.range(-0.5, 0.5), sz = rng.range(-0.5, 0.5), l = std::sqrt(1.0 + sx * sx + sz * sz);
        const double m[3] = {-sx / l, 1.0 / l, -sz / l};
        const double y = rng.range(-3.0, 3.0);
        // Every other tile stands somewhere in a 64 m quadrant
        const double c[3] = {i & 1 ? 8.0 + 16.0 * (i / 2 % 4) : 0.0, y, i & 1 ? 8.0 + 16.0 * (i / 8 % 4) : 0.0};
        (road_tile_cook(m, c, 8.0f, 0, 1, t) ? yes : no) += 1;
        if ((t.flags_slope & kRoadTileUseMesh) != 0) continue;
        road_tile_normal(t, d);
        for (float x : {-8.0f, -3.0f, 8.0f}) {
            for (float z : {-8.0f, 5.0f, 8.0f}) {
                CHECK(std::fabs(static_cast<double>(road_tile_height(t, d, static_cast<float>(c[0]) + x, static_cast<float>(c[2]) + z)) - (y + sx * static_cast<double>(x) + sz * static_cast<double>(z))) < 1.01e-4);
            }
        }
    }
    CHECK(yes > 3900);
    const double l = std::sqrt(1.0 + 0.3141592 * 0.3141592 + 0.2718281 * 0.2718281);
    const double wide[3] = {-0.3141592 / l, 1.0 / l, 0.2718281 / l};
    CHECK(!road_tile_cook(wide, at, 4000.0f, 0, 1, t) && t.flags_slope == kRoadTileUseMesh); // i16 cannot hold a tile this wide
    std::printf("  16 m planar tiles certified at 1e-4 m: %d of %d\n", yes, yes + no);
    const double down[3] = {0.0, -1.0, 0.0};
    CHECK(!road_tile_cook(down, at, 8.0f, 0, 1, t) && t.flags_slope == kRoadTileUseMesh);

    // One cooked 4 m tile of a quadrant: centre (6, 0.3, 10), slopes 0.1 along x and -0.2 along z. P5 of
    // physics_core_v2.rs reads the same bytes (p5_reads_the_tile_bytes_of_the_jolt_suite).
    const unsigned char bytes[16] = {0x62, 0x55, 0xd4, 0xbf, 0x82, 0xf3, 0xe9, 0x7c, 0xfb, 0x18, 7, 0, 1, 0, 0, 0};
    const double k = std::sqrt(1.0 + 0.1 * 0.1 + 0.2 * 0.2);
    const double slope[3] = {-0.1 / k, 1.0 / k, 0.2 / k};
    const double off[3] = {6.0, 0.3, 10.0};
    CHECK(road_tile_cook(slope, off, 2.0f, 7, 1, t) && std::memcmp(&t, bytes, sizeof(bytes)) == 0);
    road_tile_normal(t, d);
    for (float x : {4.0f, 6.0f, 8.0f}) {
        for (float z : {8.0f, 10.0f, 12.0f}) {
            CHECK(std::fabs(static_cast<double>(road_tile_height(t, d, x, z)) - (0.3 + 0.1 * (static_cast<double>(x) - 6.0) - 0.2 * (static_cast<double>(z) - 10.0))) < 1e-4);
        }
    }
}

void movers() {
    MoverSupportSoa8V2 b;
    std::memset(&b, 0, sizeof(b));
    b.static_bp_epoch = 7;
    b.safe_radius_m[3] = 3.5f;
    const float r = 0.35f, skin = 0.02f;
    CHECK(mover_fast_path(b, 3, 3.12f, 0.0f, r, skin, 7));
    CHECK(!mover_fast_path(b, 3, 3.14f, 0.0f, r, skin, 7));
    // Control: the old test compared the centre only and called this overlap safe.
    CHECK(3.4f * 3.4f <= b.safe_radius_m[3] * b.safe_radius_m[3] && !mover_fast_path(b, 3, 3.4f, 0.0f, r, skin, 7));
    // Both axes count: past the limit on z alone, and past it only as a hypotenuse (3.13 m).
    CHECK(mover_fast_path(b, 3, 0.0f, -3.12f, r, skin, 7) && !mover_fast_path(b, 3, 0.0f, 3.14f, r, skin, 7));
    CHECK(mover_fast_path(b, 3, 2.2f, 2.2f, r, skin, 7) && !mover_fast_path(b, 3, 2.3f, -2.3f, r, skin, 7));
    CHECK(!mover_fast_path(b, 3, 0.0f, 0.0f, r, skin, 8));
    for (uint32_t bit : {1u, 2u}) {
        b.flags[3] = bit;
        CHECK(!mover_fast_path(b, 3, 0.0f, 0.0f, r, skin, 7));
    }
    b.flags[3] = 0;
    b.safe_radius_m[3] = 0.36f; // smaller than radius + skin: never safe, although 0 <= lim * lim
    CHECK(!mover_fast_path(b, 3, 0.0f, 0.0f, r, skin, 7));

}

void lane_scratch() {
    auto lane = std::make_unique<LaneAllocator>();
    CHECK(lane->high_water_bytes() == 0 && !lane->failed());
    uint8_t *spill = lane->spill(1000);
    CHECK(spill != nullptr && reinterpret_cast<uintptr_t>(spill) % 64 == 0 && lane->high_water_bytes() == 1000);
    CHECK(lane->spill(15360) == spill && lane->high_water_bytes() == 15360);
    const FixedContactSpan256::Entry *first = nullptr;
    const float last_legal = 1.0f, proposed = 2.0f;
    {
        LaneSpanGuard guard(*lane);
        FixedContactSpan256 *span = guard.span();
        CHECK(span != nullptr && lane->high_water_bytes() == 56320);
        first = span->entries;
        CHECK(reinterpret_cast<const uint8_t *>(first) == spill + 15360 && reinterpret_cast<uintptr_t>(first) % 64 == 0);
        std::memset(spill, 0xEE, 15360);
        for (uint32_t i = 0; i < 256; ++i) CHECK(span->push(i, 0, 0.01f, false));
        CHECK(span->count == 256 && !span->overflow && span->position_after(last_legal, proposed) == proposed);
        // Neighbours stay whole when the span is full.
        CHECK(spill[15359] == 0xEE && first[0].body_id == 0 && first[255].body_id == 255);
        {
            LaneNestedGuard a(*lane, 100), b(*lane, 64);
            CHECK(a.data() == spill + 56320 && b.data() == a.data() + 128 && lane->high_water_bytes() == 56320 + 192);
            std::memset(a.data(), 0xDD, 192);
            CHECK(first[255].body_id == 255);
        }
        CHECK(!span->push(256, 0, 0.01f, false) && span->overflow && span->count == 256); // contact 257
        CHECK(span->position_after(last_legal, proposed) == last_legal && !lane->failed());
    }
    {
        // The next move starts with an empty span at the same place.
        LaneSpanGuard guard(*lane);
        CHECK(guard.span() != nullptr && guard.span()->entries == first && guard.span()->count == 0 && !guard.span()->overflow);
        LaneNestedGuard rest(*lane, 74752);
        CHECK(rest.data() == spill + 56320 && lane->high_water_bytes() == sizeof(LaneContinuation128K) && !lane->failed());
        LaneNestedGuard over(*lane, 1);
        CHECK(over.data() == nullptr && lane->failed() && lane->high_water_bytes() == 131072);
    }
    lane = std::make_unique<LaneAllocator>();
    {
        LaneSpanGuard guard(*lane);
        {
            LaneSpanGuard second(*lane);
            CHECK(second.span() == nullptr && lane->failed());
        }
        LaneSpanGuard third(*lane); // the refused guard did not give the span back
        CHECK(third.span() == nullptr && guard.span() != nullptr);
    }
    CHECK(LaneSpanGuard(*lane).span() != nullptr && lane->failed()); // free again; the error stays
    lane = std::make_unique<LaneAllocator>();
    CHECK(lane->spill(15361) == nullptr && lane->failed() && lane->high_water_bytes() == 0);

    lane = std::make_unique<LaneAllocator>();
    LaneSpanGuard guard(*lane);
    FixedContactSpan256 *span = guard.span();
    for (uint32_t i = 0; i < 254; ++i) CHECK(span->push(100 + i, 0, 0.05f + 0.001f * static_cast<float>(i), false));
    CHECK(span->push(999, 7, 0.0001f, true) && span->count == 255 && !span->overflow);
    CHECK(span->push(1000, 0, 0.01f, false) && span->count == 256 && !span->overflow);
    CHECK(!span->push(1001, 0, 0.01f, false) && span->count == 256 && span->overflow);
    // 254 and 255 hits are accepted, with a place left for the contact of MoveToContact. 256 hits are refused.
    for (uint32_t hits : {254u, 255u, 256u}) {
        auto other = std::make_unique<LaneAllocator>();
        LaneSpanGuard query(*other);
        FixedContactSpan256 *s = query.span();
        CHECK(s->admit_query(hits) == (hits <= 255));
        for (uint32_t i = 0; i < std::min<uint32_t>(hits, FixedContactSpan256::kMaxQueryHits); ++i) CHECK(s->push(i, 0, 0.01f, false));
        CHECK(s->push(5000, 0, 0.01f, false) && s->count == std::min(hits, 255u) + 1 && s->overflow == (hits > 255));
        CHECK(s->admit_query(0) == (hits <= 255)); // a later empty query does not clear a refusal
        CHECK(s->position_after(last_legal, proposed) == (hits > 255 ? last_legal : proposed));
    }
    std::array<FixedContactSpan256::Entry, 16> kept;
    CHECK(span->retain_top16(kept) == 16 && kept[0].is_ground == 1 && kept[0].body_id == 999);
    CHECK(lane->spill(15360) != nullptr);
    std::printf("  lane continuation: spill and span reach %zu B of %zu B\n", lane->high_water_bytes(), sizeof(LaneContinuation128K));
}

void group_tap() {
    using L = LeafShape;
    const L all[] = {L::Sphere, L::Capsule, L::TaperedCapsule, L::OtherConvex};
    const uint32_t bound[4][4] = {{1, 1, 1, 1}, {1, 2, 2, 2}, {1, 2, 2, 2}, {1, 2, 2, 4}};
    for (int i = 0; i < 4; ++i) {
        for (int j = 0; j < 4; ++j) CHECK(group_tap_point_bound(all[i], all[j]) == bound[i][j]);
    }
    const auto add = [](std::vector<ExplicitContact> &v, int n, L a, L b) {
        for (int i = 0; i < n; ++i) {
            const uint32_t id = static_cast<uint32_t>(v.size());
            v.push_back(ExplicitContact{2 * id, 2 * id + 1, a, b});
        }
    };
    auto group = std::make_unique<GroupArrangement>();
    GroupTapCapacity why{};
    std::vector<ExplicitContact> capsules;
    add(capsules, 96, L::Capsule, L::Capsule);
    CHECK(group->admit(capsules.data(), 96, why) && group->points == 192 && group->count == 96);
    // 96 contacts with 32 four-point pairs fill the tap exactly.
    std::vector<ExplicitContact> full;
    add(full, 64, L::Capsule, L::OtherConvex);
    add(full, 32, L::OtherConvex, L::OtherConvex);
    CHECK(group->admit(full.data(), full.size(), why) && group->points == 256 && group->count == 96 && why.needed == 256);
    // 257 and 258 are refused and every byte of the current arrangement stays.
    std::vector<uint8_t> before(sizeof(GroupArrangement));
    std::memcpy(before.data(), group.get(), before.size());
    for (L extra : {L::Sphere, L::Capsule}) {
        std::vector<ExplicitContact> more = full;
        more[0].leaf_a = 7777; // a changed first pair would show a partial copy
        add(more, 1, extra, L::OtherConvex);
        CHECK(!group->admit(more.data(), more.size(), why) && why.needed == (extra == L::Sphere ? 257u : 258u) && why.limit == 256);
        CHECK(std::memcmp(before.data(), group.get(), before.size()) == 0);
    }
    // One capsule pair replaced by a box pair is over the limit too.
    std::vector<ExplicitContact> swapped = full;
    swapped[0].shape_a = L::OtherConvex;
    CHECK(!group->admit(swapped.data(), swapped.size(), why) && why.needed == 258);
    std::vector<ExplicitContact> spheres;
    add(spheres, 257, L::Sphere, L::Sphere);
    CHECK(group->admit(spheres.data(), 256, why) && group->count == 256 && !group->admit(spheres.data(), 257, why) && why.needed == 257);
    CHECK(group->admit(nullptr, 0, why) && group->count == 0 && group->points == 0);
}

CanonicalContact make_contact(uint32_t b1, uint32_t b2, uint32_t s1, uint32_t s2, float depth) {
    return canonicalize_manifold(RawManifoldInput{1, b1, b2, s1, s2, depth, 0.0f, 1.0f, 0.0f});
}

void contact_order() {
    // Same pair, sub-shape IDs that differ only above bit 9: one radix key, two contacts.
    // The contact with the smaller ID has the depth whose bytes sort last (0.1f is CD CC CC 3D,
    // 0.2f is CD CC 4C 3E), so the byte step alone would give the other order.
    const CanonicalContact a = make_contact(5, 9, 0x00000C01u, 3, 0.2f);
    const CanonicalContact b = make_contact(5, 9, 0x00000801u, 3, 0.1f);
    CHECK(a.key == b.key && std::memcmp(&a.penetration, &b.penetration, 4) < 0 && contact_less(b, a) && !contact_less(a, b));
    const CanonicalContact late = make_contact(5, 9, 3, 0x00000C01u, 0.2f), early = make_contact(5, 9, 3, 0x00000801u, 0.1f);
    CHECK(late.key == early.key && contact_less(early, late) && !contact_less(late, early));
    auto set = std::make_unique<WorkerSlabSet>();
    std::array<CanonicalContact, 2> ab, ba;
    size_t n = 0;
    uint64_t moves = 0;
    CHECK(set->push(16, a) && set->push(1, b) && set->merge(ab.data(), 2, n, moves) && n == 2);
    set = std::make_unique<WorkerSlabSet>();
    CHECK(set->push(16, b) && set->push(1, a) && set->merge(ba.data(), 2, n, moves) && n == 2);
    CHECK(contacts_identical(ab.data(), 2, ba.data(), 2) && ab[0].s1 == 0x00000801u);

    // Any split over workers gives one byte-identical order, equal to a sort on (key, b1, b2, s1, s2).
    // A contact with four IDs that were drawn before is left out, so no tie needs the byte step.
    Rng rng{0xC0};
    std::vector<CanonicalContact> all;
    using Ids = std::tuple<uint64_t, uint32_t, uint32_t, uint32_t, uint32_t>;
    const auto ids = [](const CanonicalContact &c) { return Ids{c.key, c.b1, c.b2, c.s1, c.s2}; };
    std::set<Ids> seen;
    for (int i = 0; i < 6000; ++i) {
        const uint32_t b1 = static_cast<uint32_t>(rng.next() % 40), b2 = static_cast<uint32_t>(rng.next() % 40) + 40;
        const CanonicalContact c = make_contact(b1, b2, static_cast<uint32_t>(rng.next()) & 0xFC03u, static_cast<uint32_t>(rng.next()) & 0xFC01u,
                                                static_cast<float>(i));
        if (seen.insert(ids(c)).second) all.push_back(c);
    }
    std::vector<CanonicalContact> want = all;
    std::sort(want.begin(), want.end(), [&](const CanonicalContact &p, const CanonicalContact &q) { return ids(p) < ids(q); });
    CHECK(all.size() > 5900);
    std::vector<CanonicalContact> out(all.size());
    for (uint64_t workers : {1u, 3u, 8u, 16u}) {
        set = std::make_unique<WorkerSlabSet>();
        for (const CanonicalContact &c : all) CHECK(set->push(1 + rng.next() % workers, c));
        CHECK(set->merge(out.data(), out.size(), n, moves) && moves > 0);
        CHECK(contacts_identical(out.data(), n, want.data(), want.size()));
    }
    // Control: comparing keys alone would call a wrong order equal.
    std::swap(ab[0], ab[1]);
    CHECK(ab[0].key == ba[0].key && !contacts_identical(ab.data(), 2, ba.data(), 2));
}

void slab_overflow() {
    auto set = std::make_unique<WorkerSlabSet>();
    const CanonicalContact c = make_contact(1, 2, 3, 4, 0.0f);
    std::vector<CanonicalContact> out(ContactMergeScratch::kCap);
    size_t n = 0;
    uint64_t moves = 0;
    for (uint32_t i = 0; i < WorkerContactSlab::kCap; ++i) CHECK(set->push(1, c));
    CHECK(!set->overflow.load() && set->merge(out.data(), out.size(), n, moves) && n == WorkerContactSlab::kCap);
    CHECK(!set->push(1, c) && set->overflow.load() && !set->merge(out.data(), out.size(), n, moves));
    set->reset_counts();
    CHECK(!set->merge(out.data(), out.size(), n, moves)); // sticky

    // Real threads: 16 get a slab each, the 17th is refused instead of sharing one.
    set = std::make_unique<WorkerSlabSet>();
    std::atomic<int> refused{0};
    std::vector<std::thread> pool;
    for (uint64_t t = 1; t <= 17; ++t) {
        pool.emplace_back([&, t]() {
            for (int i = 0; i < 50; ++i) {
                if (!set->push(t * 16, c)) { // every hash starts at slot 0
                    refused.fetch_add(1);
                    return;
                }
            }
        });
    }
    for (auto &t : pool) t.join();
    CHECK(refused.load() == 1 && set->overflow.load());
    uint32_t kept = 0;
    for (const auto &s : set->slabs) kept += s.count;
    CHECK(kept == 16 * 50);

    // More contacts than the merge buffers hold.
    set = std::make_unique<WorkerSlabSet>();
    for (uint32_t i = 0; i <= ContactMergeScratch::kCap; ++i) CHECK(set->push(1 + i % 3, c));
    CHECK(!set->merge(out.data(), out.size(), n, moves) && set->overflow.load());
}

double matrix_error(const double a[3][3], const double b[3][3]) {
    double worst = 0.0, scale = 0.0;
    for (int i = 0; i < 3; ++i) {
        for (int j = 0; j < 3; ++j) {
            fold_error_m(worst, a[i][j], b[i][j]);
            scale = std::max(scale, std::fabs(a[i][j]));
        }
    }
    return worst / scale;
}

void inertia() {
    Rng rng{0x1E57};
    double worst = 0.0;
    for (int round = 0; round < 500; ++round) {
        std::vector<PartMass> parts;
        std::vector<std::array<double, 4>> points; // x, y, z, mass
        const int count = 2 + round % 12;
        for (int k = 0; k < count; ++k) {
            PartMass p{0.0, {rng.range(-1, 1), rng.range(-1, 1), rng.range(-1, 1)}, {0, 0, 0, 0, 0, 0}};
            // Each part is six point masses, so the total can be summed directly.
            for (int q = 0; q < 6; ++q) {
                const double m = 0.5;
                const double d[3] = {q == 0 ? 0.3 : (q == 1 ? -0.3 : 0.0), q == 2 ? 0.1 : (q == 3 ? -0.1 : 0.0), q == 4 ? 0.2 : (q == 5 ? -0.2 : 0.0)};
                points.push_back({p.com[0] + d[0], p.com[1] + d[1], p.com[2] + d[2], m});
                p.mass += m;
                p.inertia_sym[0] += m * (d[1] * d[1] + d[2] * d[2]);
                p.inertia_sym[1] += m * (d[0] * d[0] + d[2] * d[2]);
                p.inertia_sym[2] += m * (d[0] * d[0] + d[1] * d[1]);
            }
            parts.push_back(p);
        }
        const double about[3] = {0.1, -0.2, 0.05}; // the shape's centre, not the centroid of the parts
        double direct[3][3] = {}, sum[3][3], back[3][3], keep[3][3];
        for (const auto &p : points) {
            const double x = p[0] - about[0], y = p[1] - about[1], z = p[2] - about[2], m = p[3];
            const double add[3][3] = {{m * (y * y + z * z), -m * x * y, -m * x * z}, {-m * x * y, m * (x * x + z * z), -m * y * z}, {-m * x * z, -m * y * z, m * (x * x + y * y)}};
            for (int i = 0; i < 3; ++i) {
                for (int j = 0; j < 3; ++j) direct[i][j] += add[i][j];
            }
        }
        const double mass = sum_inertia_about(parts.data(), parts.size(), about, sum);
        CHECK(matrix_error(direct, sum) < 1e-12);
        std::memcpy(keep, sum, sizeof(keep));
        const PrincipalInertia p = principal_inertia(mass, sum, 0.0);
        const double ql = p.quat[0] * p.quat[0] + p.quat[1] * p.quat[1] + p.quat[2] * p.quat[2] + p.quat[3] * p.quat[3];
        CHECK(std::fabs(ql - 1.0) < 1e-12 && !p.floored);
        inertia_from_principal(p, back);
        fold_error_m(worst, matrix_error(keep, back), 0.0);
        // Control: writing the eigenvalues without the rotation is a different body.
        if (round == 7) {
            const double diag[3][3] = {{p.diag[0], 0, 0}, {0, p.diag[1], 0}, {0, 0, p.diag[2]}};
            CHECK(matrix_error(keep, diag) > 0.05);
        }
    }
    CHECK(worst < 1e-9);
    // A sliver: the floor is a quarter of the largest moment for props and just over half for ragdolls.
    double s[3][3] = {{10, 0, 0}, {0, 0.02, 0}, {0, 0, 10}}, s2[3][3];
    std::memcpy(s2, s, sizeof(s));
    const PrincipalInertia prop = principal_inertia(1.0, s, kPropInertiaFloor);
    const PrincipalInertia doll = principal_inertia(1.0, s2, kRagdollInertiaFloor);
    CHECK(prop.floored && prop.diag[1] == 2.5 && doll.floored && doll.diag[1] == 0.500001 * 10.0);
    CHECK(doll.diag[1] + doll.diag[1] > doll.diag[0]);
    std::printf("  R*diag*R^T rebuilds the inertia within %.1e relative\n", worst);
}

void octants() {
    // Every octant: the carved box is where its voxels are.
    for (uint32_t o = 0; o < 8; ++o) {
        BrickOctantMask64 m;
        m.fill_solid();
        float c[3], h[3], oc[3];
        octant_center(o, oc);
        CHECK(octant_as_box(m, o, c, h) && c[0] == oc[0] && c[1] == oc[1] && c[2] == oc[2] && h[1] == 2.0f);
        m.clear_layers(6, 7);
        CHECK(octant_as_box(m, o, c, h) && c[0] == oc[0] && c[1] == oc[1] - 0.5f && c[2] == oc[2] && h[0] == 2.0f && h[1] == 1.5f);
        // Control: the old code sent every octant to (2, 1.5, 2).
        CHECK((c[0] == 2.0f && c[1] == 1.5f && c[2] == 2.0f) == (o == 7));
        m.slices[0] &= ~1ULL; // no longer a box: the mesh path is required
        CHECK(!octant_as_box(m, o, c, h));
    }
    BrickOctantMask64 none;
    float c[3], h[3];
    CHECK(!octant_as_box(none, 0, c, h));
    // Faces close the surface and enclose the solid volume.
    PropVoxels p;
    for (auto &m : p.octants) m.fill_solid();
    p.octants[5].clear_layers(6, 7);
    double volume = 0.0;
    int faces = 0;
    using V = std::array<float, 3>;
    const auto det = [](const V &a, const V &b, const V &d) {
        return static_cast<double>(a[0]) * static_cast<double>(b[1] * d[2] - b[2] * d[1]) -
               static_cast<double>(a[1]) * static_cast<double>(b[0] * d[2] - b[2] * d[0]) +
               static_cast<double>(a[2]) * static_cast<double>(b[0] * d[1] - b[1] * d[0]);
    };
    p.for_each_face([&](const V &a, const V &b, const V &d, const V &e) {
        volume += (det(a, b, d) + det(a, d, e)) / 6.0;
        ++faces;
    });
    CHECK(faces > 1500 && std::fabs(volume - (4096 - 128) * 0.125) < 1e-9);
}

void soft_prop() {
    CHECK(verify_d7_soft_prop_xpbd_math());
    // A separating vertex keeps only the compliant part; an approaching one adds its impact.
    const float still = foam_friction_impulse(2.0f, 0.0f, 0.01f, 0.004f, 0.55f);
    CHECK(foam_friction_impulse(2.0f, 1.2f, 0.01f, 0.004f, 0.55f) == still);
    CHECK(foam_friction_impulse(2.0f, -1.2f, 0.01f, 0.004f, 0.55f) > still + 1.0f);
}

void fp_mode() {
#if defined(__aarch64__)
    uint64_t cr0, sr0, cr, sr, cr1, sr1;
    __asm__ volatile("mrs %0, fpcr" : "=r"(cr0));
    __asm__ volatile("msr fpsr, %0" : : "r"(static_cast<uint64_t>(0)));
    const uint64_t odd = cr0 | (1ULL << 24) | (1ULL << 22); // flush to zero, round up
    __asm__ volatile("msr fpcr, %0" : : "r"(odd));
    __asm__ volatile("msr fpsr, %0" : : "r"(static_cast<uint64_t>(2))); // DZC
    __asm__ volatile("mrs %0, fpsr" : "=r"(sr0));
    {
        ScopedDeterministicFpMode guard;
        __asm__ volatile("mrs %0, fpcr" : "=r"(cr));
        CHECK((cr & ((1ULL << 24) | (3ULL << 22))) == 0 && (cr & (1ULL << 25)) != 0);
        CHECK(in_deterministic_fp_mode());
        volatile double x = 1.0, y = 3.0;
        volatile double z = x / y; // sets the inexact flag
        (void)z;
        __asm__ volatile("mrs %0, fpsr" : "=r"(sr));
        CHECK((sr & 2) == 0 && (sr & 16) != 0);
    }
    __asm__ volatile("mrs %0, fpcr" : "=r"(cr1));
    __asm__ volatile("mrs %0, fpsr" : "=r"(sr1));
    __asm__ volatile("msr fpcr, %0" : : "r"(cr0));
    CHECK(cr1 == odd && sr1 == sr0 && (sr1 & 2) != 0 && (sr1 & 16) == 0);
#endif
#if defined(__aarch64__) || defined(__x86_64__)
    ScopedDeterministicFpMode outer; // gives the mode of this thread back
    enter_wrong_fp_mode();
    const bool wrong_seen = !in_deterministic_fp_mode();
    volatile double one = 1.0, three = 3.0;
    volatile double up = one / three; // rounds up in the wrong mode
    enter_deterministic_fp_mode();
    volatile double nearest = one / three;
    CHECK(wrong_seen && in_deterministic_fp_mode() && up > nearest);
#endif
}

void byte_code() {
    Rng rng{0xB17E};
    std::vector<uint8_t> code(20000);
    for (int round = 0; round < 400; ++round) {
        const size_t cn = rng.next() % 1500, on = round % 3 == 0 ? rng.next() % 1500 : cn;
        std::vector<uint8_t> cur(cn), old(on);
        for (auto &b : old) b = static_cast<uint8_t>(rng.next());
        for (size_t i = 0; i < cn; ++i) cur[i] = i < on && rng.next() % 5 != 0 ? old[i] : static_cast<uint8_t>(rng.next());
        size_t n = 0;
        CHECK(encode_xor_words(cur.data(), cn, old.data(), on, code.data(), code.size(), n));
        size_t again = 0;
        std::vector<uint8_t> tight(n); // exactly as long as the code
        CHECK(encode_xor_words(cur.data(), cn, old.data(), on, tight.data(), tight.size(), again) && again == n);
        if (n > 0) CHECK(!encode_xor_words(cur.data(), cn, old.data(), on, tight.data(), n - 1, again));
        const auto decode = [&](const std::vector<uint8_t> &base, size_t len, std::vector<uint8_t> &out) {
            return decode_xor_words(code.data(), len, base.data(), base.size(), out.data(), out.size());
        };
        std::vector<uint8_t> out(on, 0xEE); // exactly as long as the older buffer
        CHECK(decode(cur, n, out) && out == old);
        std::vector<uint8_t> img = cur; // in place, as for the constraint stream
        img.resize(std::max(cn, on), 0xEE);
        CHECK(decode_xor_words(code.data(), n, img.data(), cn, img.data(), on) && std::equal(old.begin(), old.end(), img.begin()));
        if (n > 0) CHECK(!decode(cur, n - 1, out));
        code[n] = 0;
        CHECK(!decode(cur, n + 1, out));
        if (on != 0 && old[on - 1] != 0) { // the buffer that is one byte too short would lose a byte
            std::vector<uint8_t> cut(on - 1);
            CHECK(!decode(cur, n, cut));
        }
    }
    // One changed byte is a 3-byte code and fits in 3 bytes; eight changed bytes need 10.
    uint8_t word[8] = {};
    const uint8_t one[8] = {0, 0, 9, 0, 0, 0, 0, 0}, eight[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    size_t n = 0;
    CHECK(encode_xor_words(one, 8, word, 8, code.data(), 3, n) && n == 3 && !encode_xor_words(one, 8, word, 8, code.data(), 2, n));
    CHECK(encode_xor_words(eight, 8, word, 8, code.data(), 10, n) && n == 10 && !encode_xor_words(eight, 8, word, 8, code.data(), 9, n));
    for (uint32_t tag = 0x81; tag <= 0xFF; ++tag) {
        const uint8_t bad[3] = {static_cast<uint8_t>(tag), 1, 1};
        CHECK(!apply_xor_words(bad, 3, word, 8));
    }
    const uint8_t zero_mask[2] = {0x80, 0};
    CHECK(!apply_xor_words(zero_mask, 2, word, 8));
    // Only one code for each image: no zero byte under a mask bit, no zero run after a run below 128 words.
    std::vector<uint8_t> zeros(8 * 200, 0);
    const uint8_t zero_byte[4] = {0x80, 1, 0, 0}, split_run[2] = {0, 0}, one_run[1] = {1};
    CHECK(!apply_xor_words(zero_byte, 4, zeros.data(), 16) && !apply_xor_words(split_run, 2, zeros.data(), 16) && apply_xor_words(one_run, 1, zeros.data(), 16));
    const uint8_t long_run[2] = {0x7F, 71}, late_split[2] = {71, 0x7F};
    CHECK(apply_xor_words(long_run, 2, zeros.data(), zeros.size()) && !apply_xor_words(late_split, 2, zeros.data(), zeros.size()));
    // Every accepted code of up to 5 bytes from a small alphabet is the code that the encoder writes.
    static constexpr uint8_t kBytes[] = {0, 1, 2, 3, 0x7F, 0x80, 0x81};
    uint32_t accepted = 0;
    for (size_t bytes : {8u, 11u, 16u, 24u}) {
        for (size_t len = 0; len <= 5; ++len) {
            size_t total = 1;
            for (size_t i = 0; i < len; ++i) total *= std::size(kBytes);
            for (size_t pick = 0; pick < total; ++pick) {
                uint8_t text[6] = {}, data[24] = {}, back[8] = {};
                const uint8_t base[24] = {};
                size_t rest = pick, m = 0;
                for (size_t i = 0; i < len; ++i, rest /= std::size(kBytes)) text[i] = kBytes[rest % std::size(kBytes)];
                if (!apply_xor_words(text, len, data, bytes)) continue;
                ++accepted;
                CHECK(encode_xor_words(data, bytes, base, bytes, back, sizeof(back), m) && m == len && std::memcmp(back, text, len) == 0);
            }
        }
    }
    CHECK(accepted > 100);
    // A word record: a set bit whose word does not differ is refused.
    CharVirtualContact88 row{}, other{};
    other.pos_f64[1] = 2.0;
    std::array<uint8_t, 64> text{};
    ByteWriter w{text.data(), text.size()};
    put_word_record(w, row, other);
    CHECK(w.pos == 10 && !w.failed);
    ByteReader good{text.data(), w.pos};
    CHECK(apply_word_record(good, row) && std::memcmp(&row, &other, sizeof(row)) == 0 && good.pos == 10);
    std::memset(text.data() + 2, 0, 8);
    ByteReader zero_word{text.data(), 10};
    CHECK(!apply_word_record(zero_word, row));
    text[1] = 8; // bit 11: the record has 11 words
    ByteReader past{text.data(), 10};
    CHECK(!apply_word_record(past, row));
}

CharImage make_character(Rng &rng, size_t contacts) {
    CharImage c;
    std::memset(&c, 0, sizeof(c));
    for (double &v : c.state.pos_f64) v = rng.range(-50, 50);
    for (double &v : c.state.ground_pos_f64) v = rng.range(-50, 50);
    // A turned character on a slope: the full quaternion and the real ground point are stored.
    c.state.rot_f32[1] = 0.6f, c.state.rot_f32[3] = -0.8f;
    c.state.ground_normal_f32[0] = 0.24f, c.state.ground_normal_f32[1] = 0.97f;
    c.state.last_dt_f32 = 1.0f / 60.0f;
    c.state.contact_count = static_cast<uint8_t>(contacts);
    for (size_t k = 0; k < contacts; ++k) {
        c.contacts[k].pos_f64[0] = rng.range(-1, 1);
        c.contacts[k].distance_f32 = 0.01f;
        c.contacts[k].order = static_cast<uint16_t>(k);
        c.contacts[k].flags = 10;
    }
    return c;
}

// A small world for the restore points: `bodies` body slots with 144 B rows, two streams and characters.
struct FakeWorld {
    std::vector<std::array<uint8_t, kRowBytes>> body; // every slot has a body that can move
    std::vector<uint8_t> contacts, constraints;
    std::vector<CharImage> chars;

    explicit FakeWorld(size_t bodies) : body(bodies) {}
    // The row of a body that sleeps in a pose. The real one also has the sleep test spheres, which follow from the pose.
    static bool sleeping(const uint8_t *pose, bool allow, uint8_t *out) {
        std::memset(out, 0, kRowBytes);
        std::memcpy(out, pose, kPoseBytes);
        std::memcpy(out + 64, pose, 24);
        out[140] = allow ? 1 : 0;
        return true;
    }
    auto full() const {
        return [this](uint16_t s, const uint8_t *pose, bool allow, uint8_t *out) { return s < body.size() && sleeping(pose, allow, out); };
    }
    auto fetch() const {
        return [this](uint32_t s, uint8_t *out) {
            if (s >= body.size()) return false;
            std::memcpy(out, body[s].data(), kRowBytes);
            return true;
        };
    }
    bool awake(size_t s) const { return body[s][141] != 0; }
    size_t sleepers() const {
        size_t n = 0;
        for (size_t s = 0; s < body.size(); ++s) n += awake(s) ? 0 : 1;
        return n;
    }
    void randomize(Rng &rng, size_t s, bool is_awake) {
        for (uint8_t &b : body[s]) b = static_cast<uint8_t>(rng.next());
        const bool allow = rng.next() % 2 == 0;
        if (!is_awake) {
            std::array<uint8_t, kPoseBytes> pose;
            std::memcpy(pose.data(), body[s].data(), kPoseBytes);
            sleeping(pose.data(), allow, body[s].data());
        }
        body[s][140] = allow ? 1 : 0, body[s][141] = is_awake ? 1 : 0, body[s][142] = body[s][143] = 0;
    }
    // Rows of the awake bodies, or of every slot of `d`; then the streams and characters.
    bool read(WorkImage &w, const DirtySet4096 *d = nullptr) const {
        w.clear_rows();
        bool ok = true;
        const auto row = [&](uint32_t s) {
            uint8_t *r = w.add_row(s);
            ok = ok && r != nullptr;
            if (r != nullptr) std::memcpy(r, body[s].data(), kRowBytes);
        };
        if (d != nullptr) d->for_each(row);
        else {
            for (uint32_t s = 0; s < body.size(); ++s) {
                if (awake(s)) row(s);
            }
        }
        if (contacts.size() > w.contact_space().size || constraints.size() > w.constraints.size || chars.size() > w.max_characters()) return false;
        std::copy(contacts.begin(), contacts.end(), w.contact_space().data);
        w.keep_contacts(contacts.size());
        std::copy(constraints.begin(), constraints.end(), w.constraints.data);
        w.constraints_n = constraints.size();
        for (size_t c = 0; c < chars.size(); ++c) w.character(c) = chars[c];
        w.char_count = chars.size();
        return ok;
    }
    // The state in `w` is this world: each body with a row has these bytes, and nothing else is missing.
    bool matches(const WorkImage &w) const {
        for (size_t s = 0; s < body.size(); ++s) {
            const uint16_t r = w.row_of(static_cast<uint32_t>(s));
            if (r == WorkImage::kNone ? awake(s) : std::memcmp(w.row(r), body[s].data(), kRowBytes) != 0) return false;
        }
        if (w.contacts().size != contacts.size() || !std::equal(contacts.begin(), contacts.end(), w.contacts().data)) return false;
        if (w.constraints_n != constraints.size() || !std::equal(constraints.begin(), constraints.end(), w.constraints.data)) return false;
        if (w.char_count != chars.size()) return false;
        for (size_t c = 0; c < chars.size(); ++c) {
            if (std::memcmp(&w.character(c), &chars[c], sizeof(CharImage)) != 0) return false;
        }
        return true;
    }
};

void contact_stream(const std::set<uint32_t> &keys, Rng &rng, bool keep_bytes, std::vector<uint8_t> &out);

struct Memory { // blocks that a session leases
    std::vector<uint64_t> words;
    explicit Memory(size_t n) : words((n + 7) / 8) {}
    Span<uint8_t> bytes(size_t n) { return {reinterpret_cast<uint8_t *>(words.data()), n}; }
};
struct Pool {
    std::vector<uint8_t> ring, beside;
    explicit Pool(size_t n) : ring(std::min(n, kPoolInRing)), beside(n - std::min(n, kPoolInRing)) {}
    DeltaRingV4 view() { return DeltaRingV4({ring.data(), ring.size()}, {beside.data(), beside.size()}); }
};

void body_row() {
    Rng rng{0x3077};
    for (int round = 0; round < 200; ++round) {
        std::array<uint8_t, kSavedBodyBytes> saved, back;
        for (uint8_t &b : saved) b = static_cast<uint8_t>(rng.next());
        std::memset(saved.data() + 65, 0, 24); // force and torque
        std::array<uint8_t, kRowBytes> row, folded;
        CHECK(row_from_saved(saved.data(), row.data()) && row[142] == 0 && row[143] == 0);
        folded = row;
        row_fold(folded.data());
        row_fold(folded.data());
        row_to_saved(folded.data(), back.data());
        CHECK(back == saved);
        for (size_t i = 65; i < 89; ++i) { // any byte of a force or torque, also the sign of -0.0
            saved[i] = i % 4 == 0 ? 0x80 : 1;
            CHECK(!row_from_saved(saved.data(), row.data()));
            saved[i] = 0;
        }
    }
    // A body that did not move since its last reset has a zero sleep offset after the fold.
    std::array<uint8_t, kRowBytes> still{};
    for (size_t i = 0; i < 24; ++i) still[i] = still[64 + i] = static_cast<uint8_t>(i + 1);
    row_fold(still.data());
    CHECK(std::all_of(still.begin() + 64, still.begin() + 88, [](uint8_t b) { return b == 0; }));
}

// Two points of a world of 4,096 bodies, the delta between them and every way to refuse it.
void restore_point() {
    Rng rng{0xD17A};
    constexpr size_t kBodies = 4096;
    FakeWorld a(kBodies);
    const std::set<uint32_t> awake{0, 33, 63, 511, 512, 1023, 1024, 2047}, wakes{34, 4095};
    for (uint32_t s = 0; s < kBodies; ++s) a.randomize(rng, s, awake.count(s) != 0);
    std::set<uint32_t> keys;
    while (keys.size() < 60) keys.insert(static_cast<uint32_t>(rng.next() % 2000));
    contact_stream(keys, rng, false, a.contacts);
    a.constraints.resize(260);
    for (uint8_t &b : a.constraints) b = static_cast<uint8_t>(rng.next());
    for (size_t c = 0; c < 100; ++c) a.chars.push_back(make_character(rng, c % 5));

    Memory overlay(1u << 21), block(1u << 20);
    WorkImage w(overlay.bytes(1u << 21));
    CHECK(!w.plan(kBodies + 1, 10, 100, 260) && !w.plan(kBodies, kBodies, 129, 260) && !w.ready());
    CHECK(w.plan(kBodies, kBodies, 100, 260));
    RestoreImage image(block.bytes(1u << 20), kBodies);
    CHECK(!image.valid && a.read(w) && image.store(w, 10, a.sleepers()) && image.intact() && image.header().row_count == awake.size());

    // The next state: every awake body moves, two sleepers wake, one is moved asleep, one falls asleep.
    FakeWorld b = a;
    const auto keep = [&](uint32_t s) { image.keep_pose(s, a.body[s].data(), a.body[s][140] != 0); };
    for (uint32_t s : awake) b.randomize(rng, s, s != 63);
    for (uint32_t s : wakes) keep(s), b.randomize(rng, s, true);
    keep(70), b.randomize(rng, 70, false);
    keep(70); // a second change of the same body keeps the first pose
    CHECK(image.header().pose_count == 3 && image.intact());
    keys.erase(keys.begin());
    keys.insert(1999), keys.insert(1000);
    contact_stream(keys, rng, false, b.contacts);
    b.constraints.resize(200);
    b.constraints[7] ^= 0x40;
    b.chars[3] = make_character(rng, 4);
    b.chars[4].contacts.fill(CharVirtualContact88{}); // lost all four contacts
    b.chars[4].state.contact_count = 0;
    b.chars[99] = make_character(rng, 16);

    DirtySet4096 dirty;
    CHECK(image.dirty(dirty) && dirty.count() == awake.size() + 3 && dirty.test(4095) && b.read(w, &dirty));
    std::vector<uint8_t> code(1u << 16), second(1u << 16);
    size_t len = 0, len2 = 0;
    DeltaParts parts, unused;
    CHECK(encode_point(image, w, b.full(), code.data(), code.size(), len, parts));
    CHECK(parts.head + parts.bodies + parts.contacts + parts.constraints + parts.characters == len && parts.head == 8 + 8 * 8);
    CHECK(encode_point(image, w, b.full(), second.data(), len, len2, unused) && len2 == len && std::equal(code.begin(), code.begin() + static_cast<ptrdiff_t>(len), second.begin()));
    CHECK(!encode_point(image, w, b.full(), second.data(), len - 1, len2, unused));
    std::printf("  11 bodies, 61 pairs, 3 characters: %zu B\n", len);
    code.resize(len);

    // The newer image and the delta give the older state. Nothing of the encoder is left.
    Memory block2(1u << 20);
    RestoreImage newer(block2.bytes(1u << 20), kBodies);
    CHECK(newer.store(w, 11, b.sleepers()));
    const auto apply = [&](const std::vector<uint8_t> &bytes) {
        if (!newer.load(w, b.full()) || bytes.size() > w.code_room(0)) return false;
        std::copy(bytes.begin(), bytes.end(), w.code(bytes.size()));
        return apply_point(w.code(bytes.size()), bytes.size(), w, b.fetch());
    };
    CHECK(newer.load(w, b.full()) && b.matches(w));
    CHECK(apply(code) && a.matches(w));
    // A chain of deltas: the two contact streams change ends each time, and the code never lies in the way.
    {
        FakeWorld live = b;
        std::vector<FakeWorld> past{a, b};
        std::vector<std::vector<uint8_t>> chain{code};
        RestoreImage &at = newer;
        for (uint32_t t = 12; t < 18; ++t) {
            DirtySet4096 changed;
            CHECK(at.dirty(changed));
            changed.for_each([&](uint32_t s) { live.randomize(rng, s, s % 5 != 0); });
            keys.insert(static_cast<uint32_t>(rng.next() % 2000));
            if (t % 2 == 0) keys.erase(keys.begin()), keys.erase(keys.begin());
            contact_stream(keys, rng, false, live.contacts);
            CHECK(live.read(w, &changed));
            std::vector<uint8_t> one(1u << 16);
            CHECK(encode_point(at, w, live.full(), one.data(), one.size(), len2, unused) && at.store(w, t, live.sleepers()));
            one.resize(len2);
            chain.push_back(one), past.push_back(live);
        }
        CHECK(at.load(w, live.full()) && live.matches(w));
        for (size_t i = chain.size(); i-- != 0;) {
            std::copy(chain[i].begin(), chain[i].end(), w.code(chain[i].size()));
            CHECK(apply_point(w.code(chain[i].size()), chain[i].size(), w, live.fetch()) && past[i].matches(w));
        }
        CHECK(b.read(w, nullptr) && at.store(w, 11, b.sleepers()));
    }
    CHECK(image.load(w, a.full()) && a.matches(w)); // the older image gives the same with its pose records

    for (size_t cut = 0; cut < len; ++cut) CHECK(!apply(std::vector<uint8_t>(code.begin(), code.begin() + static_cast<ptrdiff_t>(cut))));
    std::vector<uint8_t> longer = code;
    longer.push_back(0);
    CHECK(!apply(longer));
    size_t passed = 0;
    for (size_t bit = 0; bit < len * 8; ++bit) { // one flipped bit is refused or gives another state
        std::vector<uint8_t> f = code;
        f[bit / 8] = static_cast<uint8_t>(f[bit / 8] ^ (1u << (bit % 8)));
        const bool ok = apply(f);
        passed += ok ? 1 : 0;
        CHECK(!ok || !a.matches(w));
    }
    CHECK(passed != 0); // so the checksum of the ring entry is needed
    // The slot mask of the characters: one without a difference has no record, and none lies past the last one.
    std::vector<uint8_t> extra = code;
    const size_t mask_at = len - parts.characters;
    extra[mask_at] = static_cast<uint8_t>(extra[mask_at] | 1u);
    extra.insert(extra.begin() + static_cast<ptrdiff_t>(mask_at + 16), 2, static_cast<uint8_t>(0)); // character 0 has no contacts: one empty mask
    CHECK(!apply(extra));
    // One broken rule each. The encoder does not look at the rows, so it also writes the delta to a row with a wrong flag.
    const auto delta_to = [&](const FakeWorld &older) {
        Memory block3(1u << 20);
        RestoreImage from(block3.bytes(1u << 20), kBodies);
        std::vector<uint8_t> out(1u << 16);
        CHECK(older.read(w) && from.store(w, 10, older.sleepers()));
        for (uint32_t s : {34u, 4095u, 70u}) from.keep_pose(s, a.body[s].data(), a.body[s][140] != 0);
        CHECK(b.read(w, &dirty) && encode_point(from, w, b.full(), out.data(), out.size(), len2, unused));
        out.resize(len2);
        return out;
    };
    CHECK(delta_to(a) == code);
    for (const auto &[at, value] : {std::pair<size_t, uint8_t>{140, 2}, {141, 2}, {142, 1}, {143, 1}}) {
        FakeWorld bad = a;
        bad.body[0][at] = value;
        CHECK(!apply(delta_to(bad)));
    }
    {
        std::vector<uint8_t> f = code; // word 1 of the mask holds slots 64 to 127; word 2 has none
        uint64_t summary;
        std::memcpy(&summary, f.data(), 8);
        CHECK((summary & 7) == 3);
        f[0] = static_cast<uint8_t>(f[0] | 4);
        f.insert(f.begin() + 24, 8, uint8_t(0));
        CHECK(!apply(f)); // a named word of the mask is not zero
    }
    const auto with_part = [&](size_t from, size_t bytes, const std::vector<uint8_t> &part) {
        std::vector<uint8_t> f(code.begin(), code.begin() + static_cast<ptrdiff_t>(from));
        f.insert(f.end(), part.begin(), part.end());
        f.insert(f.end(), code.begin() + static_cast<ptrdiff_t>(from + bytes), code.end());
        return f;
    };
    const auto constraint_part = [&](size_t old_n) { // the older stream has old_n bytes
        std::vector<uint8_t> old(old_n, 7), part(8 + 2 * old_n);
        std::copy(a.constraints.begin(), a.constraints.end(), old.begin());
        size_t n = 0;
        CHECK(encode_xor_words(b.constraints.data(), b.constraints.size(), old.data(), old_n, part.data() + 8, part.size() - 8, n));
        const uint32_t head[] = {static_cast<uint32_t>(n), static_cast<uint32_t>(old_n)};
        std::memcpy(part.data(), head, 8);
        part.resize(8 + n);
        return part;
    };
    const size_t constraints_at = parts.head + parts.bodies + parts.contacts;
    CHECK(with_part(constraints_at, parts.constraints, constraint_part(260)) == code);
    CHECK(!apply(with_part(constraints_at, parts.constraints, constraint_part(261)))); // the plan has 260 B
    {
        CharImage wrong = b.chars[0]; // a flag bit without a meaning
        wrong.state.flags = 4;
        std::array<uint8_t, 64> memory{};
        ByteWriter record{memory.data(), memory.size()};
        record.put(uint64_t(1)), record.put(uint64_t(0));
        put_word_record(record, b.chars[0].state, wrong.state);
        CHECK(!record.failed && !apply(with_part(mask_at, parts.characters, {memory.begin(), memory.begin() + static_cast<ptrdiff_t>(record.pos)})));
        wrong.state.flags = 1; // the same record with a legal flag is accepted
        record.pos = 16;
        put_word_record(record, b.chars[0].state, wrong.state);
        CHECK(!record.failed && apply(with_part(mask_at, parts.characters, {memory.begin(), memory.begin() + static_cast<ptrdiff_t>(record.pos)})));
    }
    // A slot without a live body that can move: 63 and 70 sleep at the newer point, so the decoder asks for them.
    CHECK(newer.load(w, b.full()));
    std::copy(code.begin(), code.end(), w.code(len));
    CHECK(!apply_point(w.code(len), len, w, [](uint32_t, uint8_t *) { return false; }));
    CHECK(!image.load(w, [](uint16_t, const uint8_t *, bool, uint8_t *) { return false; }));
    // The smallest overlay that takes this restore gives the right state, and a smaller one refuses it.
    {
        size_t need = 0, high = 0;
        for (size_t size = 1u << 21; size > 1024; size -= 1024) {
            WorkImage tight(overlay.bytes(size));
            if (!tight.plan(kBodies, 64, 100, 260) || !newer.load(tight, b.full()) || tight.code_room(a.contacts.size()) < len) break;
            std::copy(code.begin(), code.end(), tight.code(len));
            CHECK(apply_point(tight.code(len), len, tight, b.fetch()) && a.matches(tight));
            CHECK(tight.high <= size);
            need = size, high = tight.high;
        }
        CHECK(need != 0 && need < 400000 && high > need - 1024); // the mark counts the code and both streams
        WorkImage small(overlay.bytes(need - 1024));
        const bool fits = small.plan(kBodies, 64, 100, 260) && newer.load(small, b.full()) && len <= small.code_room(0);
        if (fits) std::copy(code.begin(), code.end(), small.code(len));
        CHECK(!fits || !apply_point(small.code(len), len, small, b.fetch()));
    }
    // Encoder errors.
    CHECK(w.plan(kBodies, kBodies, 100, 260) && b.read(w, &dirty));
    const auto refused = [&](auto &&change) {
        CHECK(b.read(w, &dirty));
        change();
        return !encode_point(image, w, b.full(), second.data(), second.size(), len2, unused);
    };
    CHECK(refused([&] { w.character(1).state.contact_count = 17; }));
    CHECK(refused([&] { w.character(1).state.pad = 1; }));
    CHECK(refused([&] { w.character(1).state.ground_state = 4; }));
    CHECK(refused([&] { w.character(1).state.ground_source = 3; }));
    CHECK(refused([&] { w.character(1).state.flags = 4; }));
    CHECK(refused([&] { w.character(1).contacts[0].motion_type_b = 3; }));
    CHECK(refused([&] { w.character(1).contacts[0].flags = 32; }));
    CHECK(refused([&] { w.character(1).contacts[0].pad[3] = 1; }));
    CHECK(refused([&] { w.character(1).contacts[1].order = 1; })); // a row past the count
    FakeWorld bad_flag = a; // the same for the older state
    bad_flag.chars[1].state.flags = 4;
    Memory block4(1u << 20);
    RestoreImage bad_old(block4.bytes(1u << 20), kBodies);
    CHECK(bad_flag.read(w) && bad_old.store(w, 10, a.sleepers()));
    for (uint32_t s : {34u, 4095u, 70u}) bad_old.keep_pose(s, a.body[s].data(), a.body[s][140] != 0);
    CHECK(b.read(w, &dirty) && !encode_point(bad_old, w, b.full(), second.data(), second.size(), len2, unused));
    CHECK(refused([&] { w.char_count = 99; }));
    CHECK(refused([&] { w.clear_rows(); })); // a dirty body without a row
    CHECK(!refused([] {}));
}

void restore_image() {
    Rng rng{0x1A6E};
    FakeWorld a(512);
    for (uint32_t s = 0; s < 512; ++s) a.randomize(rng, s, s % 8 == 0);
    std::set<uint32_t> keys{5, 9, 77};
    contact_stream(keys, rng, false, a.contacts);
    a.chars.push_back(make_character(rng, 3));
    Memory overlay(1u << 18), block(1u << 16);
    WorkImage w(overlay.bytes(1u << 18));
    CHECK(w.plan(512, 512, 1, 64) && a.read(w));
    RestoreImage probe(block.bytes(1u << 16), 512);
    const size_t need = probe.cost(w, a.sleepers());
    CHECK(probe.store(w, 1, a.sleepers()));
    // A block of exactly this size takes the state and every wake; one byte less keeps the old state.
    Memory exact_block(need);
    RestoreImage exact(exact_block.bytes(need & ~static_cast<size_t>(1)), 512);
    CHECK((need & 1) == 0 && exact.store(w, 1, a.sleepers()));
    const std::vector<uint8_t> before(exact.memory().data, exact.memory().data + need);
    CHECK(!exact.store(w, 2, a.sleepers() + 1) && exact.valid && exact.tick() == 1 && std::equal(before.begin(), before.end(), exact.memory().data));
    for (uint32_t s = 0; s < 512; ++s) exact.keep_pose(s, a.body[s].data(), a.body[s][140] != 0);
    CHECK(exact.valid && exact.header().pose_count == 448 && exact.intact() && exact.load(w, a.full()) && a.matches(w));
    exact.keep_pose(4095, a.body[0].data(), true); // no such body
    CHECK(exact.valid && exact.header().pose_count == 448);
    // Without the reservation a wake would fail: the image is then no longer valid, never wrong.
    CHECK(a.read(w) && exact.store(w, 1, 0));
    Memory less_block(need);
    RestoreImage less(less_block.bytes(need - 42), 512);
    CHECK(less.store(w, 1, a.sleepers() - 1));
    for (uint32_t s = 0; s < 512; ++s) less.keep_pose(s, a.body[s].data(), true);
    CHECK(!less.valid && !less.intact());
    // Workers wake bodies in any order: the same check either way.
    Memory m1(1u << 16), m2(1u << 16);
    RestoreImage p(m1.bytes(1u << 16), 512), q(m2.bytes(1u << 16), 512);
    CHECK(p.store(w, 1, 448) && q.store(w, 1, 448));
    for (uint32_t s : {1u, 2u, 511u}) p.keep_pose(s, a.body[s].data(), true);
    for (uint32_t s : {511u, 1u, 2u}) q.keep_pose(s, a.body[s].data(), true);
    CHECK(p.header().pose_check == q.header().pose_check && p.intact() && q.intact());
    // Every bit of the header, the mask, the front part and the pose records is covered.
    const Span<uint8_t> all = p.memory();
    for (size_t bit = 0; bit < all.size * 8; ++bit) {
        const size_t at = bit / 8;
        if (at >= p.header().front && at < all.size - 3 * RestoreImage::kPoseRecord) {
            bit = (all.size - 3 * RestoreImage::kPoseRecord) * 8 - 1; // free bytes
            continue;
        }
        all[at] = static_cast<uint8_t>(all[at] ^ (1u << (bit % 8)));
        CHECK(!p.intact());
        all[at] = static_cast<uint8_t>(all[at] ^ (1u << (bit % 8)));
    }
    CHECK(p.intact());
    // One wrong value each, with new checksums.
    const auto rechecked = [&](auto &&damage) {
        const std::vector<uint8_t> keep(all.data, all.data + all.size);
        ImageHeader &h = *reinterpret_cast<ImageHeader *>(all.data);
        damage(h);
        h.pose_check = 0;
        for (size_t i = 1; i <= h.pose_count; ++i) h.pose_check ^= crc32c(0, all.data + all.size - i * RestoreImage::kPoseRecord, RestoreImage::kPoseRecord);
        h.front_check = p.check_front();
        const bool ok = p.intact();
        std::copy(keep.begin(), keep.end(), all.data);
        return ok;
    };
    uint8_t *const mask = all.data + sizeof(ImageHeader), *const newest_pose = all.data + all.size - 3 * RestoreImage::kPoseRecord;
    CHECK(rechecked([](ImageHeader &) {}));
    for (size_t i = 0; i < 3; ++i) CHECK(!rechecked([&](ImageHeader &h) { h.zero[i] = 1; }));
    for (uint32_t bit : {4u, 5u, 6u}) CHECK(!rechecked([&](ImageHeader &) { newest_pose[41] = static_cast<uint8_t>(newest_pose[41] | (1u << bit)); })); // bits 12 to 14 of its u16
    CHECK(!rechecked([&](ImageHeader &) { mask[0] = static_cast<uint8_t>(mask[0] ^ 0x0C); }));  // slot 3 in place of slot 2, the same count
    CHECK(!rechecked([&](ImageHeader &) { std::memcpy(newest_pose, newest_pose + RestoreImage::kPoseRecord, RestoreImage::kPoseRecord); })); // one slot twice
    CHECK(!rechecked([&](ImageHeader &h) { h.front -= 8; }) && !rechecked([&](ImageHeader &h) { h.char_count = 0; }));
    CHECK(!rechecked([&](ImageHeader &h) { // 17 contacts of the one character, with room for all of them
        all[p.chars_at() + offsetof(CharVirtualState120, contact_count)] = 17;
        h.front = static_cast<uint32_t>(p.chars_at() + sizeof(CharVirtualState120) + 17 * sizeof(CharVirtualContact88));
    }));
    CHECK(p.intact());
    // Pose records that would begin before the block.
    Memory m3(4096);
    RestoreImage little(m3.bytes(4096), 512);
    const FakeWorld asleep(512);
    CHECK(asleep.read(w) && little.store(w, 1, 0) && little.shaped());
    reinterpret_cast<ImageHeader *>(little.memory().data)->pose_count = 512;
    CHECK(!little.shaped());
    // A row needs a slot of its own, and there are as many as bodies that can move.
    WorkImage two(overlay.bytes(4096));
    CHECK(two.plan(8, 2, 0, 0) && two.add_row(8) == nullptr && two.add_row(7) != nullptr && two.add_row(7) == nullptr && two.add_row(0) != nullptr && two.add_row(1) == nullptr && two.count == 2);
    // The blocks hold every state within the limits: bodies, C = P, characters. The rest is for constraints.
    CHECK(RestoreImage::bound(512, RestoreImage::contact_bound(1024), 24, 23600) == kTierML.image);
    CHECK(RestoreImage::bound(768, RestoreImage::contact_bound(1024), 64, 6992) == kTierMH.image);
    CHECK(RestoreImage::bound(4096, RestoreImage::contact_bound(4096), 128, 74160) == kTierDesktop.image);
}

void point_pool() {
    std::vector<uint8_t> src(1600000, 0xA5), out(1600000);
    for (size_t size : {size_t(81920), kTierML.pool, kTierDesktop.pool}) {
        Pool memory(size);
        DeltaRingV4 r = memory.view();
        CHECK(r.size() == size && !r.store_delta(0, src.data(), 1)); // no entry
        r.push(1, 2688);
        const std::vector<uint8_t> before = memory.ring, after = memory.beside;
        const size_t room = r.delta_room();
        CHECK(room == size - 2688 - kGameReserve);
        CHECK(!r.store_delta(0, src.data(), room + 1)); // one byte too many: nothing is written
        CHECK(memory.ring == before && memory.beside == after && r.used() == 2688 && r.back().phys_len == 0);
        CHECK(r.store_delta(0, src.data(), room) && !r.store_delta(0, src.data(), 1)); // exact fit; one delta for a tick
        CHECK(r.room() == kGameReserve && r.delta_room() == 0);
        r.push(2, kGameReserve);
        CHECK(r.room() == 0 && r.delta_room() == 0 && !r.store_delta(1, src.data(), 1) && r.delta_limit(1) == 0);
        // 200,000 ticks through the seam and the end: every byte comes back, never above the pool or the window.
        Pool memory2(size);
        DeltaRingV4 q = memory2.view();
        Rng rng{size};
        uint64_t from = 0;
        bool same = true, inside = true;
        std::vector<uint8_t> a(3000), b(30000);
        for (uint64_t t = 1; t <= 200000; ++t) {
            if (q.count() == kPointWindow || q.room() < kGameReserve) q.confirm(t - 1, t - 1);
            const size_t g = rng.next() % 3000;
            std::fill(a.begin(), a.begin() + static_cast<ptrdiff_t>(g), static_cast<uint8_t>(t));
            q.put(q.head, a.data(), g);
            q.push(t, g);
            const size_t d = std::min<size_t>(q.delta_limit(1), 1 + rng.next() % 30000);
            std::fill(b.begin(), b.begin() + static_cast<ptrdiff_t>(d), static_cast<uint8_t>(t * 7));
            if (d != 0) same = q.store_delta(from, b.data(), d) && same, from = t;
            inside = inside && q.used() <= size && q.count() <= kPointWindow;
            const TickEntry &e = q.back();
            q.get(e.begin, out.data(), g);
            same = same && std::memcmp(out.data(), a.data(), g) == 0;
            q.get(e.begin + e.game_len, out.data(), e.phys_len);
            same = same && std::memcmp(out.data(), b.data(), e.phys_len) == 0;
        }
        CHECK(same && inside);
    }
    CHECK(crc32c(0, "123456789", 9) == 0xE3069283u && crc32c(crc32c(0, "12345", 5), "6789", 4) == 0xE3069283u);
    Pool memory(81920 + 16384);
    DeltaRingV4 r = memory.view();
    CHECK(r.admit(RestoreImage(Memory(256).bytes(256), 0)) == PointAdmit::NoImage);
    r.head = r.tail = 98304 * 3 - 25000; // the records cross the seam and the end of the pool
    for (uint64_t t = 1; t <= 4; ++t) {
        r.put(r.head, src.data(), 2688);
        r.push(t, 2688);
        if (t == 2 || t == 4) CHECK(r.store_delta(t - 2, src.data(), 9000));
    }
    CHECK(r.intact(4) && !r.intact(3) && r.oldest_point(4) == 0);
    const auto broken = [&](auto &&f) {
        DeltaRingV4 q = r;
        f(q);
        return !q.intact(4);
    };
    const auto again = [](DeltaRingV4 &q, size_t i) { q.at(i).check = q.check(q.at(i)); }; // the checksum is made again
    CHECK(broken([](DeltaRingV4 &q) { q.at(1).format = 2; }) && broken([&](DeltaRingV4 &q) { q.at(1).format = 2, again(q, 1); }));
    CHECK(broken([&](DeltaRingV4 &q) { q.at(1).from = 1, again(q, 1); }));      // the older point is wrong
    CHECK(broken([&](DeltaRingV4 &q) { q.at(3).from = 0, again(q, 3); }));      // the link skips a point
    CHECK(broken([&](DeltaRingV4 &q) { q.at(2).tick = 7, again(q, 2); }));      // a gap in the ticks
    CHECK(broken([&](DeltaRingV4 &q) { q.at(2).begin += 8, again(q, 2); }));
    CHECK(broken([&](DeltaRingV4 &q) { q.at(3).phys_len += 1, again(q, 3); })); // past the head
    for (size_t i = 0; i < r.used(); ++i) {
        *r.byte(r.tail + i) ^= 1;
        CHECK(!r.intact(4));
        *r.byte(r.tail + i) ^= 1;
    }
    CHECK(r.intact(4));
    CHECK(broken([](DeltaRingV4 &q) { q.head += 8; })); // bytes without an entry
    for (uint64_t c : {uint64_t(1), uint64_t(2)}) { // a point at the confirmed tick itself is kept, and what is older goes
        DeltaRingV4 q = r;
        q.confirm(c, 4);
        CHECK(q.oldest_point(4) == (c == 1 ? 0 : 2) && q.count() == (c == 1 ? 4 : 2) && q.intact(4));
    }
    r.confirm(3, 4); // point 2 is the newest at or before tick 3
    CHECK(r.count() == 2 && r.oldest_point(4) == 2 && r.intact(4));
    r.confirm(4, 4);
    CHECK(r.count() == 0 && r.used() == 0);
    // Two entries that take more bytes than the pool has: the second lies over the first, and both checksums hold.
    DeltaRingV4 over = memory.view();
    over.push(1, over.size()), over.push(2, 100);
    CHECK(over.used() == over.size() + 100 && over.at(0).check == over.check(over.at(0)) && !over.intact(0));
    DeltaRingV4 whole = memory.view();
    whole.push(1, whole.size() - 100), whole.push(2, 100);
    CHECK(whole.intact(0));
    // A delta always goes back. Only an entry of tick 0 could name a later point that is also the one before it.
    DeltaRingV4 zero = memory.view();
    zero.push(0, 12);
    CHECK(zero.store_delta(~0ULL, src.data(), 100) && !zero.intact(0));
    // One delta for a tick, and no empty one, also while there is room.
    DeltaRingV4 single = memory.view();
    single.push(1, 12);
    CHECK(!single.store_delta(0, src.data(), 0) && single.store_delta(0, src.data(), 100) && !single.store_delta(0, src.data(), 100) && single.used() == 112 && single.intact(1));
    // Admission: a valid image, fewer than eight entries, 10,240 B.
    Memory words(4096), small(4096);
    RestoreImage image(words.bytes(4096), 8);
    WorkImage none(small.bytes(4096));
    CHECK(none.plan(8, 8, 0, 0) && image.store(none, 0, 0));
    for (uint64_t t = 1; t <= kPointWindow; ++t) {
        CHECK(single.admit(image) == PointAdmit::Ok);
        if (t != 1) single.push(t, 12);
    }
    CHECK(single.count() == kPointWindow && single.admit(image) == PointAdmit::WindowFull);
    DeltaRingV4 tight = memory.view();
    tight.push(1, tight.size() - kGameReserve);
    CHECK(tight.admit(image) == PointAdmit::Ok);
    tight.push(2, 1);
    CHECK(tight.admit(image) == PointAdmit::PoolFull);
    // The pace: (344,064 - 10,240 - 7 x 3,000) / floor(7 / age), with the largest log and not the newest one.
    Pool mobile(kTierML.pool);
    DeltaRingV4 pace = mobile.view();
    pace.push(1, 100), pace.push(2, 3000), pace.push(3, 200);
    const size_t limits[] = {44689, 44689, 104274, 156412, 312824, 312824};
    for (uint64_t age = 0; age < std::size(limits); ++age) CHECK(pace.delta_limit(age) == limits[age]);
}

// A contact stream in Jolt's own layout: ascending pair keys, manifolds with 0 to 4 extra points.
void contact_stream(const std::set<uint32_t> &keys, Rng &rng, bool keep_bytes, std::vector<uint8_t> &out) {
    const auto put = [&](const void *p, size_t n) { out.insert(out.end(), static_cast<const uint8_t *>(p), static_cast<const uint8_t *>(p) + n); };
    const uint8_t tag = 4;
    const uint32_t count = static_cast<uint32_t>(keys.size());
    out.clear();
    put(&tag, 1);
    put(&count, 4);
    for (uint32_t k : keys) {
        Rng fixed{k * 77ULL};
        Rng &from = keep_bytes || k % 3 == 0 ? fixed : rng; // every third pair rests
        const uint32_t key[2] = {k % 8 + 1000, k / 8}, // body B leads the order
                        manifolds = k % 4 == 1 ? 2 : k % 4 == 3 ? 0 : 1;
        put(key, 8);
        uint8_t noise[28];
        const auto fill = [&](size_t n) {
            for (size_t i = 0; i < n; ++i) noise[i] = static_cast<uint8_t>(from.next());
            put(noise, n);
        };
        fill(24);
        put(&manifolds, 4);
        for (uint32_t m = 0; m < manifolds; ++m) {
            fill(16);
            const uint16_t points = static_cast<uint16_t>(k % 5);
            put(&points, 2);
            fill(24);
            for (uint16_t p = 0; p < points; ++p) fill(28);
        }
    }
    const uint32_t ccd = count % 3; // a tail of continuous-collision keys
    put(&ccd, 4);
    for (uint32_t c = 0; c < ccd; ++c) put(&c, 4);
}

void contacts_by_key() {
    Rng rng{0xC0117AC7};
    std::vector<uint8_t> cur, old, back;
    const auto view = [](const std::vector<uint8_t> &v) { return Span<const uint8_t>{v.data(), v.size()}; };
    const auto apply = [&](const uint8_t *src, size_t len, const std::vector<uint8_t> &from, size_t old_n) {
        back.assign(old_n, 0xEE);
        return apply_contacts_by_key(src, len, view(from), {back.data(), back.size()});
    };
    std::vector<uint8_t> code(1u << 17), plain(1u << 17);
    size_t keyed_total = 0, plain_total = 0;
    for (int round = 0; round < 300; ++round) {
        std::set<uint32_t> keys;
        const size_t want = round < 3 ? static_cast<size_t>(round) : 1 + rng.next() % 200;
        while (keys.size() < want) keys.insert(static_cast<uint32_t>(rng.next() % 2000));
        contact_stream(keys, rng, false, old);
        for (uint32_t k = 0; k < 2000; ++k) { // some pairs go and some appear
            if (keys.count(k) != 0 ? rng.next() % 20 == 0 : rng.next() % 300 == 0) keys.count(k) != 0 ? (void)keys.erase(k) : (void)keys.insert(k);
        }
        contact_stream(keys, rng, false, cur);
        size_t n = 0, m = 0;
        CHECK(encode_contacts_by_key(view(cur), view(old), code.data(), code.size(), n));
        CHECK(apply(code.data(), n, cur, old.size()) && back == old);
        CHECK(!apply(code.data(), n, cur, old.size() + 1) && !apply(code.data(), n, cur, old.size() - 1));
        CHECK(encode_xor_words(cur.data(), cur.size(), old.data(), old.size(), plain.data(), plain.size(), m));
        keyed_total += n;
        plain_total += m;
        std::vector<uint8_t> tight(n);
        size_t again = 0;
        CHECK(encode_contacts_by_key(view(cur), view(old), tight.data(), n, again) && again == n);
        CHECK(!encode_contacts_by_key(view(cur), view(old), tight.data(), n - 1, again));
        // A cut code, an extra byte and a stream of another tick are refused or give another stream.
        for (size_t cut = 0; cut < n; cut += 1 + n / 40) CHECK(!apply(code.data(), cut, cur, old.size()));
        code[n] = 0;
        CHECK(!apply(code.data(), n + 1, cur, old.size()));
        CHECK(!apply(code.data(), n, old, old.size()) || back != old || cur == old);
    }
    CHECK(keyed_total < plain_total);
    // Each kind of step, and the codes that the encoder never writes. Pair 9 is equal in both streams, 17 is added,
    // 8 is gone, 33 differs.
    Rng one{1}, two{2};
    contact_stream({9, 17, 33}, one, true, cur);
    contact_stream({8, 9, 33}, two, true, old);
    old[old.size() - 5 - 28] ^= 1; // the last point of pair 33
    size_t n = 0;
    CHECK(encode_contacts_by_key(view(cur), view(old), code.data(), code.size(), n) && apply(code.data(), n, cur, old.size()) && back == old);
    ContactPairs pair(old.data(), old.size());
    const size_t gone = pair.length(); // 0x82, code_len, old_len, code; then 0x00 for the equal pair and 0x81
    size_t gone_code = 0;
    std::vector<uint8_t> text(1024);
    CHECK(gone != 0 && encode_xor_words(nullptr, 0, old.data() + pair.pos, gone, text.data(), text.size(), gone_code));
    CHECK(code[0] == 0x82 && code[5 + gone_code] == 0x00 && code[6 + gone_code] == 0x81 && code[7 + gone_code] == 0x80);
    const auto changed = [&](size_t at, uint8_t v) {
        std::vector<uint8_t> f(code.begin(), code.begin() + static_cast<ptrdiff_t>(n));
        f[at] = v;
        return apply(f.data(), f.size(), cur, old.size()) && back == old;
    };
    for (uint32_t tag = 0; tag < 256; ++tag) {
        for (size_t at : {size_t(0), 5 + gone_code, 6 + gone_code, 7 + gone_code}) CHECK(tag == code[at] || !changed(at, static_cast<uint8_t>(tag)));
    }
    // Two equal pairs as two runs, and an equal pair as a changed one.
    contact_stream({9, 17}, one, true, cur);
    const uint8_t whole[] = {0x01, 0xFF, 1, 0, 4, 0, 0, 0, 0, 0}, split[] = {0x00, 0x00, 0xFF, 1, 0, 4, 0, 0, 0, 0, 0};
    CHECK(encode_contacts_by_key(view(cur), view(cur), code.data(), code.size(), n));
    CHECK(code[0] == whole[0] && apply(code.data(), n, cur, cur.size()));
    std::vector<uint8_t> two_runs(code.begin(), code.begin() + static_cast<ptrdiff_t>(n));
    two_runs[0] = split[0];
    two_runs.insert(two_runs.begin(), split[1]);
    CHECK(!apply(two_runs.data(), two_runs.size(), cur, cur.size()));
    ContactPairs first(cur.data(), cur.size());
    const uint16_t pair_n = static_cast<uint16_t>(first.length());
    size_t zero_n = 0;
    CHECK(encode_xor_words(cur.data(), pair_n, cur.data(), pair_n, text.data(), text.size(), zero_n));
    std::vector<uint8_t> same_as_changed{0x80, static_cast<uint8_t>(zero_n), 0, static_cast<uint8_t>(pair_n), static_cast<uint8_t>(pair_n >> 8)};
    same_as_changed.insert(same_as_changed.end(), text.begin(), text.begin() + static_cast<ptrdiff_t>(zero_n));
    same_as_changed.push_back(0x00);
    same_as_changed.insert(same_as_changed.end(), code.begin() + 1, code.begin() + static_cast<ptrdiff_t>(n));
    CHECK(!apply(same_as_changed.data(), same_as_changed.size(), cur, cur.size()));
    // Runs of more than 128 equal pairs: full runs first, then the rest.
    for (uint32_t equal : {127u, 128u, 129u, 256u, 300u}) {
        std::set<uint32_t> keys;
        for (uint32_t k = 0; k < equal; ++k) keys.insert(k);
        contact_stream(keys, one, true, cur);
        std::vector<uint8_t> runs(equal / 128, 0x7F);
        if (equal % 128 != 0) runs.push_back(static_cast<uint8_t>(equal % 128 - 1));
        CHECK(encode_contacts_by_key(view(cur), view(cur), code.data(), code.size(), n) && std::equal(runs.begin(), runs.end(), code.begin()) && code[runs.size()] == 0xFF);
        CHECK(apply(code.data(), n, cur, cur.size()) && back == cur);
        std::reverse(code.begin(), code.begin() + static_cast<ptrdiff_t>(runs.size())); // the short run first
        CHECK(apply(code.data(), n, cur, cur.size()) == (runs.front() == runs.back()));
    }
    // Codes that break one rule each. `make` writes the tags with their items; the older stream has the pairs `after`.
    struct Item {
        uint8_t tag;
        std::vector<uint8_t> newer, older;
    };
    const auto stream_of = [&](std::set<uint32_t> keys) {
        std::vector<uint8_t> s;
        contact_stream(keys, one, true, s);
        return s;
    };
    const auto pair_of = [&](uint32_t key) {
        const std::vector<uint8_t> s = stream_of({key});
        ContactPairs q(s.data(), s.size());
        return std::vector<uint8_t>(s.begin() + 5, s.begin() + 5 + static_cast<ptrdiff_t>(q.length()));
    };
    const auto accepts = [&](std::set<uint32_t> newer, const std::vector<Item> &items) {
        std::vector<uint8_t> made;
        size_t size = 5;
        for (const Item &i : items) {
            made.push_back(i.tag);
            size += i.tag < 0x80 ? pair_of(9).size() : i.older.size(); // the only equal pair here is 9
            if (i.tag < 0x80 || i.tag == 0x81) continue;
            size_t len = 0;
            CHECK(encode_xor_words(i.newer.data(), i.newer.size(), i.older.data(), i.older.size(), text.data(), text.size(), len));
            for (size_t v : {len, i.older.size()}) made.push_back(static_cast<uint8_t>(v)), made.push_back(static_cast<uint8_t>(v >> 8));
            made.insert(made.end(), text.begin(), text.begin() + static_cast<ptrdiff_t>(len));
        }
        return apply(made.data(), made.size(), stream_of(newer), size);
    };
    const std::vector<uint8_t> p9 = pair_of(9), p17 = pair_of(17), none, no_keys(4, 0);
    // The tail of a stream with n pairs has n % 3 keys, 4 B each.
    const auto tail_of = [&](std::set<uint32_t> keys) {
        const std::vector<uint8_t> s = stream_of(keys);
        return std::vector<uint8_t>(s.end() - static_cast<ptrdiff_t>(4 + 4 * (keys.size() % 3)), s.end());
    };
    const Item end0{0xFF, tail_of({}), no_keys}, end1{0xFF, tail_of({9}), no_keys}, end2{0xFF, tail_of({9, 17}), no_keys};
    CHECK(accepts({}, {{0x82, none, p9}, {0x82, none, p17}, end0}));
    CHECK(!accepts({}, {{0x82, none, p17}, {0x82, none, p9}, end0})); // the older stream descends
    CHECK(!accepts({}, {{0x82, none, p9}, {0x82, none, p9}, end0}));  // or names a pair twice
    CHECK(accepts({9}, {{0x81, none, none}, {0x82, none, p17}, end1}));
    CHECK(!accepts({9}, {{0x82, none, p17}, {0x81, none, none}, end1})); // the newer pair 9 comes first
    CHECK(!accepts({9}, {{0x82, none, p9}, {0x81, none, none}, end1}));  // a pair of both streams is a changed one
    CHECK(accepts({17}, {{0x82, none, p9}, {0x81, none, none}, end1}));
    CHECK(!accepts({17}, {{0x81, none, none}, {0x82, none, p9}, end1})); // the older pair 9 comes first
    CHECK(!accepts({9}, {{0x80, p9, p17}, end1}));                       // a changed pair keeps its key
    CHECK(accepts({9, 17}, {{0x00, none, none}, {0x81, none, none}, end2}));
    std::vector<uint8_t> rest = p17; // the end tag while pair 17 is left: its item starts at that pair
    rest.insert(rest.end(), end2.newer.begin(), end2.newer.end());
    CHECK(!accepts({9, 17}, {{0x00, none, none}, {0xFF, rest, no_keys}}));
    // A pair of more than 65,535 B, or with a code of more, has no place in the two u16 lengths.
    const auto large = [&](uint32_t manifolds, bool noise) {
        std::vector<uint8_t> s(5 + 36 + manifolds * size_t(154) + 4, 0);
        const uint32_t head[] = {1, 1000, 1};
        const uint16_t four = 4;
        for (size_t i = 41; noise && i < s.size() - 4; ++i) s[i] = static_cast<uint8_t>(1 + rng.next() % 255);
        s[0] = 4;
        std::memcpy(s.data() + 1, head, 12);
        std::memcpy(s.data() + 5 + 32, &manifolds, 4);
        for (uint32_t m = 0; m < manifolds; ++m) std::memcpy(s.data() + 41 + m * size_t(154) + 16, &four, 2);
        return s;
    };
    const std::vector<uint8_t> empty = stream_of({}), fits = large(425, false), long_pair = large(426, false), long_code = large(425, true);
    CHECK(encode_contacts_by_key(view(empty), view(fits), code.data(), code.size(), n) && apply(code.data(), n, empty, fits.size()) && back == fits);
    CHECK(!encode_contacts_by_key(view(empty), view(long_pair), code.data(), code.size(), n));
    CHECK(!encode_contacts_by_key(view(empty), view(long_code), code.data(), code.size(), n));
}

} // namespace

int main() {
    const struct {
        const char *name;
        void (*run)();
    } cases[] = {{"bits64", bits64}, {"directed_f16", directed_f16}, {"window", window}, {"errors_in_metres", errors_in_metres},
                 {"wheels", wheels}, {"road_tiles", road_tiles}, {"movers", movers}, {"lane_scratch", lane_scratch},
                 {"group_tap", group_tap}, {"contact_order", contact_order},
                 {"slab_overflow", slab_overflow}, {"inertia", inertia}, {"octants", octants}, {"soft_prop", soft_prop},
                 {"fp_mode", fp_mode}, {"byte_code", byte_code}, {"contacts_by_key", contacts_by_key},
                 {"body_row", body_row}, {"restore_image", restore_image}, {"restore_point", restore_point}, {"point_pool", point_pool}};
    for (const auto &c : cases) {
        g_case = c.name;
        const int before = g_failures;
        c.run();
        std::printf("%s %s\n", g_failures == before ? "ok  " : "FAIL", c.name);
    }
    return g_failures == 0 ? 0 : 1;
}
