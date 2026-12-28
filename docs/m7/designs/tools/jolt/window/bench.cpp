// Synthetic immutable compounds. The caller binds the root and capsule for the lifetime of a trial.
//  1) Packs Trial into exact 128 B (2 cache lines) preserving FULL 64-bit generation handle.
//  2) Encodes window anchor in 3x20-bit signed 0.125 m grid units (+-65.5 km > +-50 km) + 4-bit count:
//     uses root-local coordinates near origin (bit-exact QBVH f16 match) and center-relative f16
//     coordinates in far-world (+-50 km) with ZERO hot-path std::nextafter() calls in select().
//  3) RAII-clears out.SetContext(nullptr) on every exit from candidate() (no dangling &ts).
#include <Jolt/Jolt.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Physics/Collision/Shape/StaticCompoundShape.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/CollideShape.h>
#include <Jolt/Physics/Collision/CollisionDispatch.h>
#include <Jolt/Physics/Collision/TransformedShape.h>
#include <Jolt/Geometry/AABox4.h>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cmath>
#include <algorithm>
using namespace JPH;
using namespace HalfFloatConversion;
#define CHECK(x)                                                                                               \
    do {                                                                                                       \
        if (!(x)) {                                                                                            \
            fprintf(stderr, "failed line %d\n", __LINE__);                                                     \
            std::abort();                                                                                      \
        }                                                                                                      \
    } while (0)

// Parallel 24-byte validation tag (Blueprint Truth 6 / QbvhWindowTag24): carries full 64-bit
// handle, 64-bit topology epoch, 32-bit query_mask, and 32-bit exclusion_hash alongside the
// 128 B QBVH geometry cachelines (152 B/slot total) and is actively checked on every reuse.
struct alignas(8) QbvhWindowTag24 {
    uint64 handle = 0;
    uint64 epoch = 0;
    uint32 query_mask = 0;
    uint32 exclusion_hash = 0;

    bool matches(uint64 h, uint64 ep, uint32 qm, uint32 eh) const {
        return h != 0 && handle == h && epoch == ep && query_mask == qm && exclusion_hash == eh;
    }
    void set(uint64 h, uint64 ep, uint32 qm, uint32 eh) {
        handle = h;
        epoch = ep;
        query_mask = qm;
        exclusion_hash = eh;
    }
    void invalidate() { handle = 0; }
};
static_assert(sizeof(QbvhWindowTag24) == 24 && alignof(QbvhWindowTag24) == 8);

// Exact 128-byte (2 cache lines) QBVH leaf window.
// Layout: handle (8 B, full 64-bit generation; 0 = invalid)
//       + packed_anchor (8 B: 3x20-bit signed 0.125 m grid coords [+-65.5 km] | 4-bit count)
//       + idx[8] (16 B) + h[2][6][4] (96 B) = 128 B exact.
struct alignas(64) Trial {
    uint64 handle;
    uint64 packed_anchor;
    uint16 idx[8];
    uint16 h[2][6][4];

    static constexpr int32 kMinGrid = -(1 << 19);      // -524288 -> -65536.0 m
    static constexpr int32 kMaxGrid = (1 << 19) - 1;   // +524287 -> +65535.875 m
    static constexpr uint64 kCoordMask = 0xFFFFFULL;   // 20 bits per axis

    static int32 unpack_axis(uint64 packed, int axis) {
        uint32 raw = uint32((packed >> (axis * 20)) & kCoordMask);
        if (raw & (1u << 19)) raw |= 0xFFF0'0000u; // sign-extend 20 -> 32 bits
        return int32(raw);
    }
    static uint64 pack_anchor(int32 gx, int32 gy, int32 gz, uint32 n) {
        return (uint64(uint32(gx) & kCoordMask)) |
               (uint64(uint32(gy) & kCoordMask) << 20) |
               (uint64(uint32(gz) & kCoordMask) << 40) |
               (uint64(n & 0xFu) << 60);
    }

    uint32 count() const { return uint32((packed_anchor >> 60) & 0xFu); }
    Vec3 lo_corner() const {
        return Vec3(float(unpack_axis(packed_anchor, 0)) * 0.125f,
                    float(unpack_axis(packed_anchor, 1)) * 0.125f,
                    float(unpack_axis(packed_anchor, 2)) * 0.125f);
    }
    AABox region() const {
        Vec3 lo = lo_corner();
        return AABox(lo, lo + Vec3(2.f, 4.f, 2.f));
    }
    // Near origin (all grid coords within [-60, +60] m), encode root-local f16 bounds
    // (bit-exact match with stock Jolt QBVH f16). In far-world (+-50 km), encode relative
    // to exact 0.125 m window center (Sterbenz-exact subtraction, full f16 precision).
    Vec3 f16_origin() const {
        int32 gx = unpack_axis(packed_anchor, 0);
        int32 gy = unpack_axis(packed_anchor, 1);
        int32 gz = unpack_axis(packed_anchor, 2);
        if (std::abs(gx) <= 480 && std::abs(gy) <= 480 && std::abs(gz) <= 480)
            return Vec3::sZero();
        return lo_corner() + Vec3(1.f, 2.f, 1.f);
    }
    bool valid(AABox b, uint64 gen) const {
        return gen != 0 && handle == gen && region().Contains(b);
    }
    bool fill(const StaticCompoundShape &root, AABox b, uint64 gen) {
        handle = 0;
        if (gen == 0)
            return false;
        int32 g[3];
        for (int i = 0; i < 3; i++) {
            double q = std::floor(double(b.mMin[i] - .5f) * 8.0);
            if (q < double(kMinGrid) || q > double(kMaxGrid))
                return false;
            g[i] = int32(q);
        }
        packed_anchor = pack_anchor(g[0], g[1], g[2], 0);
        AABox win = region();
        b.ExpandBy(Vec3::sReplicate(.5f));
        if (!win.Contains(b))
            return false;
        uint found[9];
        // Leave room for one overflow witness before invoking the live filter.
        int n = root.GetIntersectingSubShapes(win, found, 9);
        if (n >= 9)
            return false;
        const Vec3 origin = f16_origin();
        std::memset(h, 0, sizeof(h));
        constexpr float kMaxF16SafeRel = 65000.0f; // Guard against IEEE f16 +/-65,504 overflow (P0-11)
        for (int i = 0; i < n; i++) {
            if (found[i] >= root.GetNumSubShapes() || found[i] > 65535U)
                return false;
            const auto &sub = root.GetSubShape(found[i]);
            auto bounds = sub.mShape->GetWorldSpaceBounds(
                Mat44::sRotationTranslation(sub.GetRotation(), sub.GetPositionCOM()), Vec3::sOne());
            const Vec3 rel_min = bounds.mMin - origin;
            const Vec3 rel_max = bounds.mMax - origin;
            auto &slot = h[i / 4];
            for (int k = 0; k < 3; k++) {
                // Reject spanning/far subshapes exceeding finite f16 range so cache bypasses cleanly.
                if (!std::isfinite(rel_min[k]) || !std::isfinite(rel_max[k]) ||
                    std::abs(rel_min[k]) > kMaxF16SafeRel || std::abs(rel_max[k]) > kMaxF16SafeRel)
                    return false;
                // Compute relative bounds in f64; only nudge by 1 f32 ULP if f64->f32 subtraction
                // rounded inward. Near origin (origin == 0), double(lo_f) == exact_lo so no extra
                // ULP is added and f16 bounds match stock Jolt QBVH bit-for-bit!
                const double exact_lo = double(bounds.mMin[k]) - double(origin[k]);
                const double exact_hi = double(bounds.mMax[k]) - double(origin[k]);
                float lo_v = float(exact_lo);
                if (double(lo_v) > exact_lo) lo_v = std::nextafter(lo_v, -INFINITY);
                float hi_v = float(exact_hi);
                if (double(hi_v) < exact_hi) hi_v = std::nextafter(hi_v, INFINITY);
                slot[k][i % 4] = FromFloat<ROUND_TO_NEG_INF>(lo_v);
                slot[k + 3][i % 4] = FromFloat<ROUND_TO_POS_INF>(hi_v);
            }
            idx[i] = uint16(found[i]);
        }
        packed_anchor = pack_anchor(g[0], g[1], g[2], uint32(n));
        handle = gen;
        return true;
    }
    // Zero hot-path std::nextafter() calls: pure SIMD AABox4VsBox (or scalar per-lane when CoarseCheck=true).
    template <bool ScalarCheck>
    unsigned select(const AABox &b) const {
        const unsigned n = count();
        const Vec3 origin = f16_origin();
        const AABox rel_b(b.mMin - origin, b.mMax - origin);
        unsigned hit = 0;
        if constexpr (ScalarCheck) {
            for (unsigned i = 0; i < n; ++i) {
                const auto &slot = h[i / 4];
                const unsigned lane = i % 4;
                float lo[3], hi[3];
                for (int k = 0; k < 3; ++k) {
                    lo[k] = ToFloat(UVec4::sReplicate(slot[k][lane])).GetX();
                    hi[k] = ToFloat(UVec4::sReplicate(slot[k + 3][lane])).GetX();
                }
                if (rel_b.mMin.GetX() <= hi[0] && rel_b.mMax.GetX() >= lo[0] &&
                    rel_b.mMin.GetY() <= hi[1] && rel_b.mMax.GetY() >= lo[1] &&
                    rel_b.mMin.GetZ() <= hi[2] && rel_b.mMax.GetZ() >= lo[2])
                    hit |= (1u << i);
            }
            return hit;
        }
        for (unsigned j = 0; j < n; j += 4) {
            auto load = [&](int k) {
                uint32 v[4] = {};
                std::memcpy(v, h[j / 4][k], 8);
                return ToFloat(UVec4::sLoadInt4(v));
            };
            hit |= AABox4VsBox(rel_b, load(0), load(1), load(2), load(3), load(4), load(5)).GetTrues() << j;
        }
        return hit & ((1u << n) - 1u);
    }
};
static_assert(sizeof(Trial) == 128 && alignof(Trial) == 64);

struct ContextGuard {
    CollideShapeCollector &out;
    ContextGuard(CollideShapeCollector &o, const TransformedShape *ts) : out(o) { out.SetContext(ts); }
    ~ContextGuard() { out.SetContext(nullptr); }
};

struct WindowTrace : ShapeFilter, CollideShapeCollector {
    mutable unsigned n = 0;
    mutable uint32 events[1024];
    unsigned hits = 0, mode = 0, reject = 0;
    unsigned hit_n = 0;
    uint32 hit_events[1024];
    void record(uint32 value) const {
        CHECK(n < 1024);
        events[n++] = value;
    }
    void record_hit(uint32 value) {
        record(value);
        CHECK(hit_n < 1024);
        hit_events[hit_n++] = value;
    }
    bool ShouldCollide(const Shape *, const SubShapeID &a, const Shape *s, const SubShapeID &b) const override {
        record((uint32)s->GetSubType());
        record(mBodyID2.GetIndexAndSequenceNumber());
        record(a.GetValue());
        record(b.GetValue());
        return s->GetSubType() == EShapeSubType::StaticCompound
                   ? reject != 4
                   : !reject || ((b.GetValue() >> 2) & 3) != reject;
    }
    void AddHit(const CollideShapeResult &r) override {
        hits++;
        record_hit(r.mSubShapeID1.GetValue());
        record_hit(r.mSubShapeID2.GetValue());
        record_hit(r.mBodyID2.GetIndexAndSequenceNumber());
        record_hit(GetContext()->mBodyID.GetIndexAndSequenceNumber());
        for (auto vec : {r.mContactPointOn1, r.mContactPointOn2, r.mPenetrationAxis})
            for (int k = 0; k < 3; k++)
                record_hit(BitCast<uint32>(vec[k]));
        record_hit(BitCast<uint32>(r.mPenetrationDepth));
        if (mode == 1)
            ForceEarlyOut();
        if (mode == 2)
            UpdateEarlyOutFraction(std::min(GetEarlyOutFraction(), -r.mPenetrationDepth));
    }
};

struct Fast : ShapeFilter, CollideShapeCollector {
    unsigned hits = 0;
    void AddHit(const CollideShapeResult &r) override {
        hits = (hits ^ r.mSubShapeID2.GetValue()) * 16777619U + BitCast<uint32>(r.mPenetrationDepth);
    }
};
template <bool CoarseCheck>
[[gnu::noinline]] int candidate(const TransformedShape &ts, const Shape *cap, RMat44Arg t,
                                const CollideShapeSettings &st, RVec3Arg base, CollideShapeCollector &out,
                                ShapeFilter &filter, Trial &w, uint64 generation,
                                QbvhWindowTag24 *tag = nullptr, uint64 epoch = 1,
                                uint32 query_mask = 0xFFFFFFFFu, uint32 exclusion_hash = 0) {
    // This fixture binds an immutable unit-scale root and direct capsule query.
    const auto &root = *static_cast<const StaticCompoundShape *>(ts.mShape.GetPtr());
    Mat44 t1 = t.PostTranslated(-base).ToMat44(),
          t2 = ts.GetCenterOfMassTransform().PostTranslated(-base).ToMat44();
    AABox q = cap->GetLocalBounds().Scaled(Vec3::sOne()).Transformed(t2.InversedRotationTranslation() * t1);
    q.ExpandBy(Vec3::sReplicate(st.mMaxSeparationDistance));
    // RAII guard ensures out never retains a dangling pointer to caller's TransformedShape
    // on ANY exit path (both fast-path and stock CollideShape fallback).
    ContextGuard context_guard(out, &ts);
    bool tag_ok = !tag || tag->matches(generation, epoch, query_mask, exclusion_hash);
    bool reused = tag_ok && w.valid(q, generation);
    if (!reused) {
        if (!w.fill(root, q, generation)) {
            if (tag) tag->invalidate();
            ts.CollideShape(cap, Vec3::sOne(), t, st, base, out, filter);
            return 0;
        }
        if (tag) tag->set(generation, epoch, query_mask, exclusion_hash);
    }
    filter.mBodyID2 = ts.mBodyID;
    SubShapeIDCreator src;
    if (filter.ShouldCollide(cap, src.GetID(), &root, ts.mSubShapeIDCreator.GetID()) && !out.ShouldEarlyOut()) {
        unsigned mask = w.select<CoarseCheck>(q);
        while (mask) {
            auto j = CountTrailingZeros(mask);
            mask &= mask - 1u;
            unsigned i = w.idx[j];
            const auto &sub = root.GetSubShape(i);
            auto id = root.GetSubShapeIDFromIndex(i, ts.mSubShapeIDCreator);
            Mat44 child = t2 * sub.GetLocalTransformNoScale(Vec3::sOne());
            CollisionDispatch::sCollideShapeVsShape(cap, sub.mShape, Vec3::sOne(),
                                                    sub.TransformScale(Vec3::sOne()), t1, child, src, id, st,
                                                    out, filter);
            if (out.ShouldEarlyOut())
                break;
        }
    }
    return reused ? 2 : 1;
}

TransformedShape scene(int N, bool coincident, bool rotated, Vec3 local_offset = Vec3::sZero()) {
    Ref<BoxShape> tile = new BoxShape(Vec3(.8741f, .25f, .8723f));
    StaticCompoundShapeSettings sc;
    int n = coincident ? N : N * N;
    for (int i = 0; i < n; i++) {
        Vec3 loc = (coincident ? Vec3::sZero() : Vec3(2.f * (i % N) - N + 1, 0.f, 2.f * (i / N) - N + 1)) + local_offset;
        sc.AddShape(loc, rotated ? Quat::sRotation(Vec3::sAxisY(), .23f * (i % 7)) : Quat::sIdentity(), tile,
                    i);
    }
    auto shape = sc.Create();
    CHECK(shape.IsValid());
    return TransformedShape(RVec3(49999.0019, 1000., -49999.0019), Quat::sIdentity(), shape.Get(), BodyID(55),
                            SubShapeIDCreator().PushID(2, 2));
}

#ifdef WINDOW_VERIFY_ONLY
// Separate successful trials from stock fallbacks across both differential loops.
unsigned totals[3]{};
#endif

void verify(const Shape *cap, int N, bool coincident, bool rot) {
    auto ts = scene(N, coincident, rot);
    Trial w{}, w2{};
    int counts[3] = {}, calls = 0, results = 0;
    for (int i = 0; i < 10000; i++) {
        float x = coincident ? 0.f : 13.f * sinf(.0125f * i), z = coincident ? 0.f : 10.f * cosf(.0067f * i);
        auto t = RMat44::sTranslation(ts.mShapePositionCOM + RVec3(x, .97f + .115f * sinf(i * .018f), z));
        auto base = i % 3 ? t.GetTranslation() : ts.mShapePositionCOM;
        CollideShapeSettings st;
        st.mMaxSeparationDistance = i % 2 ? .04f : 0.f;
        WindowTrace a, b, c;
        a.mode = b.mode = c.mode = i % 3;
        a.reject = b.reject = c.reject = (i / 17) % 5;
        if (i % 53 == 0) {
            a.ForceEarlyOut();
            b.ForceEarlyOut();
            c.ForceEarlyOut();
        }
        ts.CollideShape(cap, Vec3::sOne(), t, st, base, a, a);
        int status = candidate<true>(ts, cap, t, st, base, b, b, w, i / 731 + 1);
        CHECK(b.GetContext() == nullptr);
        counts[status]++;
#ifdef WINDOW_VERIFY_ONLY
        ++totals[status];
#endif
        CHECK(candidate<false>(ts, cap, t, st, base, c, c, w2, i / 731 + 1) == status);
        CHECK(c.GetContext() == nullptr);
        for (auto p : {&b, &c}) {
            CHECK(a.n == p->n && a.hits == p->hits && a.GetEarlyOutFraction() == p->GetEarlyOutFraction());
            CHECK(std::memcmp(a.events, p->events, a.n * 4) == 0);
        }
        calls += (a.n - 14 * a.hits) / 4;
        results += a.hits;
    }
    printf("N=%d coincident=%d rotated=%d bypass=%d fill=%d hit=%d filters=%d hits=%d\n", N, coincident, rot,
           counts[0], counts[1], counts[2], calls, results);
}

// Verify center-relative window succeeds cleanly at +-50 km local coordinates (fixing +-64 m limit)
// AND verify full 64-bit generation handle (including multiples of 1<<24 and high 64-bit values).
void verify_far_world(const Shape *cap) {
    for (float offset : {-50000.f, 128.f, 50000.f}) {
        auto ts = scene(4, false, false, Vec3(offset, 0.f, -offset));
        Trial w{};
        QbvhWindowTag24 tag{};
        CollideShapeSettings st;
        st.mMaxSeparationDistance = .04f;
        const uint64 gen = (uint64(1) << 24) | (uint64(0xCAFE) << 40);
        for (int i = 0; i < 64; ++i) {
            float dx = 2.f * sinf(.1f * i), dz = 2.f * cosf(.1f * i);
            auto t = RMat44::sTranslation(ts.mShapePositionCOM + RVec3(offset + dx, .97f, -offset + dz));
            WindowTrace a, b;
            a.mode = b.mode = i % 3;
            ts.CollideShape(cap, Vec3::sOne(), t, st, t.GetTranslation(), a, a);
            int status = candidate<false>(ts, cap, t, st, t.GetTranslation(), b, b, w, gen, &tag, 7, 0xFFu, 0x1234u);
            CHECK(status >= 1 && b.GetContext() == nullptr);
            CHECK(a.hits == b.hits && a.hit_n == b.hit_n && a.GetEarlyOutFraction() == b.GetEarlyOutFraction());
            CHECK(std::memcmp(a.hit_events, b.hit_events, a.hit_n * 4) == 0);
        }
        // Negative controls: bumping epoch, query_mask, or exclusion_hash MUST invalidate tag & force refill (status == 1).
        auto t0 = RMat44::sTranslation(ts.mShapePositionCOM + RVec3(offset, .97f, -offset));
        WindowTrace probe_t;
        CHECK(candidate<false>(ts, cap, t0, st, t0.GetTranslation(), probe_t, probe_t, w, gen, &tag, 8, 0xFFu, 0x1234u) == 1);
        CHECK(candidate<false>(ts, cap, t0, st, t0.GetTranslation(), probe_t, probe_t, w, gen, &tag, 8, 0xFFu, 0x1234u) == 2);
        CHECK(candidate<false>(ts, cap, t0, st, t0.GetTranslation(), probe_t, probe_t, w, gen, &tag, 8, 0xFEu, 0x1234u) == 1);
        CHECK(candidate<false>(ts, cap, t0, st, t0.GetTranslation(), probe_t, probe_t, w, gen, &tag, 8, 0xFEu, 0x9999u) == 1);
    }
}

void prove(const Shape *cap) {
    auto ts = scene(16, false, false);
    const auto &root = *static_cast<const StaticCompoundShape *>(ts.mShape.GetPtr());
    const auto &s = root.GetSubShape(255);
    auto box = s.mShape->GetWorldSpaceBounds(Mat44::sRotationTranslation(s.GetRotation(), s.GetPositionCOM()),
                                             Vec3::sOne());
    float x = box.mMax[0], hq = ToFloat(UVec4::sReplicate(FromFloat<ROUND_TO_POS_INF>(x))).GetX();
    CHECK(hq > x);
    auto t = RMat44::sTranslation(ts.mShapePositionCOM + RVec3((x + hq) * .5f + .3f, .99f, 15.f));
    auto base = ts.mShapePositionCOM;
    CollideShapeSettings st;
    WindowTrace a;
    ts.CollideShape(cap, Vec3::sOne(), t, st, base, a, a);
    auto q = cap->GetLocalBounds().Transformed(t.PostTranslated(-base).ToMat44());
    CHECK(q.mMin[0] > x && q.mMin[0] < hq);
    CHECK(!box.Overlaps(q));
    printf("native leaf candidate true maxX %.9f half maxX %.9f query minX %.9f filter_calls=%d hits=%d\n", x,
           hq, q.mMin[0], (a.n - 14 * a.hits) / 4, a.hits);
    CHECK(a.n == 8 && a.hits == 0);
}
constexpr int steps = 4096, reps = 4, rounds = 12;
struct Sample {
    double ns;
    unsigned sum, native, fills, reuse;
};
RMat44 inputs[steps];
template <int Mode>
Sample measure(const Shape *cap, const TransformedShape &ts, const CollideShapeSettings &st) {
    Sample sample{};
    Fast collector;
    auto start = std::chrono::steady_clock::now();
    for (int rep = 0; rep < reps; rep++) {
        Trial w{};
        QbvhWindowTag24 tag{};
        unsigned misses = 0;
        for (auto &t : inputs) {
            if (Mode == 0 || misses >= 3) {
                ts.CollideShape(cap, Vec3::sOne(), t, st, t.GetTranslation(), collector, collector);
                ++sample.native;
            } else {
                int r = candidate<(Mode == 1)>(ts, cap, t, st, t.GetTranslation(), collector, collector, w, 1, &tag);
                sample.native += r == 0;
                sample.fills += r == 1;
                sample.reuse += r == 2;
                misses = r == 2 ? 0 : misses + 1;
            }
        }
    }
    auto stop = std::chrono::steady_clock::now();
    sample.ns = std::chrono::duration<double, std::nano>(stop - start).count() / (reps * steps);
    sample.sum = collector.hits;
    return sample;
}

void run(const Shape *cap, int N, int stride, bool coincident) {
    auto ts = scene(N, coincident, false);
    auto wave = [](int i, int r) { return float(abs(i % (4 * r) - 2 * r) - r) / 256; };
    CollideShapeSettings st;
    st.mMaxSeparationDistance = .04f;
    for (int i = 0; i < steps; i++)
        inputs[i] = RMat44::sTranslation(
            ts.mShapePositionCOM + RVec3(coincident ? 0.f : wave(i * stride, 3072), 1.02f + wave(3 * i, 18),
                                         coincident ? 0.f : wave(i * stride * 3 / 4, 2560)));
    // Repeat each timed trace with full callback comparison outside the clock.
    Trial w1{}, w2{};
    for (auto &t : inputs) {
        WindowTrace a, b, c;
        ts.CollideShape(cap, Vec3::sOne(), t, st, t.GetTranslation(), a, a);
        int status = candidate<true>(ts, cap, t, st, t.GetTranslation(), b, b, w1, 1);
#ifdef WINDOW_VERIFY_ONLY
        ++totals[status];
#endif
        CHECK(candidate<false>(ts, cap, t, st, t.GetTranslation(), c, c, w2, 1) == status);
        for (auto p : {&b, &c}) {
            CHECK(a.n == p->n && a.hits == p->hits && a.GetEarlyOutFraction() == p->GetEarlyOutFraction());
            CHECK(std::memcmp(a.events, p->events, a.n * 4) == 0);
        }
    }
    printf("run tiles=%d stride=%d coincident=%d reps=%d steps=%d\n", N, stride, coincident, reps, steps);
#ifdef WINDOW_VERIFY_ONLY
    return;
#endif
    using Func = decltype(&measure<0>);
    Func modes[] = {measure<0>, measure<1>, measure<2>};
    const int perm[6][3] = {{0, 1, 2}, {2, 1, 0}, {1, 2, 0}, {0, 2, 1}, {2, 0, 1}, {1, 0, 2}};
    Sample results[3];
    for (int i = -1; i < rounds; i++) {
        for (int k : perm[std::max(0, i) % 6])
            results[k] = modes[k](cap, ts, st);
        CHECK(results[0].sum == results[1].sum && results[1].sum == results[2].sum);
        if (i < 0) {
            printf("native=%u fills=%u reuse=%u checksum=%u\n", results[1].native, results[1].fills,
                   results[1].reuse, results[1].sum);
        } else {
            printf("%d %.5f %.5f %.5f\n", i, results[0].ns, results[1].ns, results[2].ns);
        }
    }
}

int main() {
    RegisterDefaultAllocator();
    Factory::sInstance = new Factory();
    RegisterTypes();
    {
        Ref<CapsuleShape> cap = new CapsuleShape(.5f, .3f);
        prove(cap);
        verify_far_world(cap);
        verify(cap, 16, false, false);
        verify(cap, 31, false, true);
        verify(cap, 8, true, false);
        verify(cap, 9, true, false);
        run(cap, 16, 4, false);
        run(cap, 32, 4, false);
        run(cap, 32, 32, false);
        run(cap, 32, 352, false);
        run(cap, 8, 0, true);
        run(cap, 9, 0, true);
#ifdef WINDOW_VERIFY_ONLY
        printf("differential bypass=%u fill=%u reuse=%u\n", totals[0], totals[1], totals[2]);
#endif
    }
    UnregisterTypes();
    delete Factory::sInstance;
}
