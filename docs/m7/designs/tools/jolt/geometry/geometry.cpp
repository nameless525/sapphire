// Synthetic direct leaf pairs. No body updates, casts, engine patches or broadphase.
#include "overlap.h"
#include <Jolt/Core/Factory.h>
#include <Jolt/RegisterTypes.h>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>

using namespace trial;
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr, "line %d: %s\n", __LINE__, #x); std::abort(); } } while (0)

struct Gate final : ShapeFilter {
    bool admit = true;
    mutable int calls = 0;
    bool ShouldCollide(const Shape *, const SubShapeID &, const Shape *, const SubShapeID &) const override {
        ++calls;
        return admit;
    }
};

struct Observation final : CollideShapeCollector {
    int hits = 0;
    struct Record {
        Float3 first, second, axis;
        float depth;
        uint32 a, b, id, facesA, facesB;
    } record{};
    static_assert(sizeof(Record) == 60);
    void AddHit(const CollideShapeResult &r) override {
        ++hits;
        r.mContactPointOn1.StoreFloat3(&record.first);
        r.mContactPointOn2.StoreFloat3(&record.second);
        r.mPenetrationAxis.StoreFloat3(&record.axis);
        record.depth = r.mPenetrationDepth;
        record.a = r.mSubShapeID1.GetValue();
        record.b = r.mSubShapeID2.GetValue();
        record.id = r.mBodyID2.GetIndexAndSequenceNumber();
        record.facesA = r.mShape1Face.size();
        record.facesB = r.mShape2Face.size();
        ForceEarlyOut();
    }
};

static unsigned visits, hits;
struct Compare {
    Batch<Stock> reference;
    Batch<Typed> typed;
    Batch<Last> last;
    Batch<Table> table;
    Compare(const CapsuleShape &c, const CollideShapeSettings &s)
        : reference(c,s), typed(c,s), last(c,s), table(c,s) {}

    Observation check(const Pair &pair, int reuse = -1, float cutoff = FLT_MAX, bool admit = true) {
        TransformedShape context;
        context.mBodyID = BodyID(++visits, 3);
        Gate filter;
        filter.admit = admit;
        filter.mBodyID2 = context.mBodyID;
        Observation values[4];
        for (auto &v : values) {
            v.SetContext(&context);
            v.UpdateEarlyOutFraction(cutoff);
        }
        reference.query(pair, filter, values[0]);
        typed.query(pair, filter, values[1]);
        last.query(pair, filter, values[2]);
        bool reused = table.query(pair, filter, values[3]);
        CHECK(reuse == -1 || int(reused) == reuse);
        CHECK(filter.calls == 4 && values[0].hits <= int(admit));
        const bool pure_yaw = upright_canonical(pair.from) && !canonical(pair.from);
        auto near3 = [](const Float3 &x, const Float3 &y) {
            return std::fabs(x.x - y.x) <= 1e-5f && std::fabs(x.y - y.y) <= 1e-5f &&
                   std::fabs(x.z - y.z) <= 1e-5f;
        };
        for (auto &v : values) {
            CHECK(v.hits == values[0].hits && v.ShouldEarlyOut() == (v.hits == 1));
            if (pure_yaw) {
                const auto &a = v.record, &b = values[0].record;
                CHECK(a.a == b.a && a.b == b.b && a.id == b.id &&
                      a.facesA == b.facesA && a.facesB == b.facesB);
                CHECK(near3(a.first, b.first) && near3(a.second, b.second) &&
                      near3(a.axis, b.axis) && std::fabs(a.depth - b.depth) <= 1e-5f);
            } else {
                CHECK(std::memcmp(&v.record, &values[0].record, sizeof(v.record)) == 0);
            }
            v.SetContext(nullptr);
        }
        hits += values[0].hits;
        return values[0];
    }
};

static Pair make(const Shape &box, Vec3Arg delta, uint32 id = 0, Vec3Arg offset = Vec3::sZero()) {
    return {&box, Mat44::sTranslation(offset), Mat44::sTranslation(offset + delta),
            SubShapeIDCreator().PushID(id, 12), SubShapeIDCreator().PushID(id + 1, 12)};
}

static void verify(const CapsuleShape &c, const BoxShape &box) {
    CollideShapeSettings settings;
    Compare test(c, settings);
    auto pair = make(box, Vec3(.75f, 0, 0));
    CHECK(!test.check(pair, 0, -10).hits);
    CHECK(!test.check(pair, 0, FLT_MAX, false).hits);
    auto shifted = make(box, Vec3(.75f, 0, 0), 7, Vec3(1024, -2, 9));
    auto result = test.check(shifted, 1);
    CHECK(result.hits == 1);
    float threshold = -result.record.depth;
    CHECK(!test.check(pair, 1, threshold).hits);
    CHECK(test.check(pair, 1, std::nextafter(threshold, FLT_MAX)).hits);
    BoxShape sharper(Vec3::sReplicate(.5f), 0);
    auto changed = pair;
    changed.target = &sharper;
    test.check(changed, 0);
    BoxShape flat(Vec3(1, .02f, .4f), .1f);
    test.check(make(flat, Vec3(0, .81f, 0)), 0);
    test.check(make(flat, Vec3(0, .81f, 0)), 1);
    auto bypass = [&](const Pair &p) {
        test.check(p, 0);
        test.check(p, 0);
    };
    changed.target = &c;
    bypass(changed);
    changed = pair;
    changed.from = Mat44::sRotationX(.00001f);
    CHECK(!upright_canonical(changed.from));
    bypass(changed);
    changed = pair;
    changed.from = Mat44::sScale(Vec3(2.f, 1.f, 2.f));
    CHECK(!upright_canonical(changed.from));
    bypass(changed);
    changed = pair;
    changed.from = Mat44::sRotationY(.1f);
    CHECK(upright_canonical(changed.from));
    CHECK(test.check(changed, 1).hits == 1);
    // Verify upright_canonical accepts -0.0f in off-diagonal zero entries (e.g. pi Y-rotation).
    {
        Mat44 neg_zero_yaw = Mat44::sRotationY(3.14159265f);
        neg_zero_yaw.SetColumn4(0, Vec4(neg_zero_yaw(0, 0), -0.f, neg_zero_yaw(2, 0), -0.f));
        neg_zero_yaw.SetColumn4(1, Vec4(-0.f, 1.f, -0.f, 0.f));
        CHECK(upright_canonical(neg_zero_yaw));
    }
    // Exercise SoA-4 analytic upright capsule-vs-AABB and upright capsule-vs-rotated-OBB against exact Jolt results.
    {
        BoxSoA4 b4{};
        const float xs[4] = {.75f, 2.0f, -.75f, 3.0f};
        for (int i = 0; i < 4; ++i) {
            b4.cx[i] = xs[i]; b4.cy[i] = 0.f; b4.cz[i] = 0.f;
            b4.hx[i] = .5f;   b4.hy[i] = .5f; b4.hz[i] = .5f;
        }
        float d2[4] = {};
        unsigned mask = overlap_upright_capsule_aabb_soa4(0.f, 0.f, 0.f, c.GetHalfHeightOfCylinder(), c.GetRadius(), b4, d2);
        CHECK(mask == 0b0101u && d2[0] <= .09f && d2[1] > .09f && d2[2] <= .09f && d2[3] > .09f);

        ObbSoA4 o4{};
        const Vec3 centers[4] = {Vec3(.82f, .1f, .15f), Vec3(2.5f, 0.f, 0.f), Vec3(.1f, .05f, -.1f), Vec3(-.65f, -.2f, .35f)};
        const Quat rots[4] = {
            Quat::sRotation(Vec3(0.f, 1.f, 0.f), 0.55f),
            Quat::sRotation(Vec3(1.f, 0.f, 0.f), 0.40f),
            Quat::sRotation(Vec3(0.36f, 0.48f, 0.80f).Normalized(), 0.70f),
            Quat::sRotation(Vec3(0.f, 0.f, 1.f), 0.35f)
        };
        for (int i = 0; i < 4; ++i) {
            Mat44 m = Mat44::sRotationTranslation(rots[i], centers[i]);
            o4.cx[i] = centers[i].GetX(); o4.cy[i] = centers[i].GetY(); o4.cz[i] = centers[i].GetZ();
            o4.axx[i] = m(0, 0); o4.axy[i] = m(1, 0); o4.axz[i] = m(2, 0);
            o4.ayx[i] = m(0, 1); o4.ayy[i] = m(1, 1); o4.ayz[i] = m(2, 1);
            o4.azx[i] = m(0, 2); o4.azy[i] = m(1, 2); o4.azz[i] = m(2, 2);
            o4.hx[i] = .5f; o4.hy[i] = .5f; o4.hz[i] = .5f;
        }
        AnalyticContact contacts[4]{};
        unsigned omask = overlap_upright_capsule_obb_soa4(0.f, 0.f, 0.f, c.GetHalfHeightOfCylinder(), c.GetRadius(), 0.f, o4, contacts);
        BoxShape sharp_box(Vec3::sReplicate(.5f), 0.f);
        CollideShapeSettings st;
        Gate g;
        for (int i = 0; i < 4; ++i) {
            Observation obs;
            Mat44 bm = Mat44::sRotationTranslation(rots[i], centers[i]);
            CollisionDispatch::sCollideShapeVsShape(&c, &sharp_box, Vec3::sOne(), Vec3::sOne(),
                Mat44::sIdentity(), bm, {}, {}, st, obs, g);
            CHECK(bool(omask & (1u << i)) == (obs.hits > 0));
            if (obs.hits > 0) { // depth parity, embedded case included
                CHECK(std::fabs(contacts[i].depth - obs.record.depth) <= 2e-4f);
            }
        }
    }
    changed = pair;
    changed.to.SetColumn4(0, Vec4(1, -0.f, 0, 0));
    CHECK(!canonical(changed.to));
    bypass(changed);
    changed = pair;
    changed.sourceScale = Vec3::sReplicate(2);
    bypass(changed);
    changed = pair;
    changed.targetScale = Vec3::sReplicate(2);
    bypass(changed);
    settings.mCollectFacesMode = ECollectFacesMode::CollectFaces;
    Compare faces(c, settings);
    CHECK(faces.check(pair, 0).record.facesB == 4);
    faces.check(pair, 0);
    settings.mCollectFacesMode = ECollectFacesMode::NoFaces;

    Key key{{0, 0, 0}, {.5f, .5f, .5f}, .05f}, minus = key;
    minus.delta.x = -0.f;
    CHECK(!(key == minus));
    Segment segment{Vec3(0, .5f, 0)};
    ConvexShape::SupportBuffer buffer;
    auto *native = c.GetSupportFunction(ConvexShape::ESupportMode::ExcludeConvexRadius, buffer, Vec3::sOne());
    for (float y : {0.f, -0.f, .00001f, -.00001f}) {
        Vec3 d(1, y, 0), a = segment.GetSupport(d), b = native->GetSupport(d);
        CHECK(std::memcmp(&a, &b, 12) == 0);
    }

    // Direct-map conflict. A slot-only lookup would turn a native miss into a hit.
    Key far = key;
    key.delta.x = .75f;
    for (int i = 2; i < 4096; ++i) {
        far.delta.x = float(i);
        if (far.slot() == key.slot()) break;
    }
    CHECK(far.slot() == key.slot());
    Compare conflict(c, settings);
    CHECK(conflict.check(pair, 0).hits);
    auto miss = make(box, Vec3(far.delta.x, 0, 0));
    CHECK(!conflict.check(miss, 0).hits && !conflict.check(miss, 1).hits);
    CHECK(conflict.check(pair, 0).hits);

    // Separate M6 migration probes. Native parity alone cannot establish the
    // inherited choice of normal, witness or even contact existence.
    for (float margin : {0.f, .05f}) {
        BoxShape cube(Vec3::sOne(), margin);
        for (float d : {1.205f, 0.f}) {
            auto observation = test.check(make(cube, Vec3(-d, 0, -d), 0, Vec3(d, 0, d)));
            auto &r = observation.record;
            std::fprintf(stderr, "x=z=%g margin=%g hits=%d depth=%.9g target_y=%.9g axis=(%g %g %g)\n",
                d, margin, observation.hits, r.depth, r.second.y, r.axis.x, r.axis.y, r.axis.z);
        }
    }

    // Recreate the batch for every tolerance/profile change, including the
    // EPA branch (concentric shapes) and adjacent representable face offsets.
    const CapsuleShape shortCapsule(.25f, .15f);
    for (auto *shape : {&c, &shortCapsule})
    for (float separation : {0.f, .11f, 1.25f}) {
        settings.mMaxSeparationDistance = separation;
        settings.mCollisionTolerance = separation > 1 ? .00001f : cDefaultCollisionTolerance;
        Compare sweep(*shape, settings);
        sweep.check(pair, 0);
        for (float margin : {0.f, .01f, .05f, .2f}) {
            BoxShape target(Vec3::sReplicate(.5f), margin);
            float r = shape->GetRadius() + separation;
            for (Vec3 axis : {Vec3::sAxisX(), -Vec3::sAxisY(), Vec3::sAxisZ()}) {
                float edge = .5f + r + std::abs(axis.GetY()) * shape->GetHalfHeightOfCylinder();
                for (float d : {0.f, 1e-9f, std::nextafter(edge, 0.f), edge, std::nextafter(edge, FLT_MAX)}) {
                    auto p = make(target, axis * d);
                    sweep.check(p);
                    sweep.check(p, 1);
                }
            }
            for (int i = 0; i < 512; ++i) {
                float phi = i * 2.399963f;
                sweep.check(make(target, Vec3(.5f + .3f * std::cos(phi), .25f + .002f * i,
                                              .5f + .3f * std::sin(phi))));
            }
        }
    }
    std::fprintf(stderr, "%u visits, %u contacts, %zu B table batch, %zu B last batch\n",
                 visits, hits, sizeof(Batch<Table>), sizeof(Batch<Last>));
}

using Work = std::array<Pair, 64>;
struct Sample { long long ns; int contacts, reuse; };

template<Path path>
Sample measure(const CapsuleShape &c, const Work &pairs) {
    using namespace std::chrono;
    Gate gate;
    int reuse = 0;
    Observation collector;
    auto begin = steady_clock::now();
    for (int k = 0; k < 32; ++k) {
        Batch<path> batch(c, {});
        for (const auto &pair : pairs) {
            collector.Reset();
            reuse += batch.query(pair, gate, collector);
        }
    }
    auto ns = duration_cast<nanoseconds>(steady_clock::now() - begin).count();
    CHECK(gate.calls == 2048 && ns > 0);
    return {ns, collector.hits, reuse};
}

static void benchmark(const CapsuleShape &c, const BoxShape &box) {
    std::puts("case,round,contacts,last_reuse,table_reuse,stock_ns,typed_ns,last_ns,table_ns");
    constexpr auto paths = std::array{measure<Stock>, measure<Typed>, measure<Last>, measure<Table>};
    constexpr int order[] = {0,1,3,2}; // cyclic shifts balance positions and adjacent pairs
    const char *names[] = {"unique", "adjacent", "cycle", "yaw", "reject"};
    for (int profile = 0; profile < 5; ++profile) {
        Work pairs;
        Compare parity(c, {});
        int expected = 0;
        for (unsigned i = 0; i < pairs.size(); ++i) {
            unsigned key = profile == 1 ? i / 4 * 4 : profile == 2 ? (i % 16) * 4 : i;
            float x = (profile == 4 ? 512 + key : 362 + key) / 512.f;
            pairs[i] = make(box, Vec3(x, 0, 0), i, Vec3(0, 2, float(i)));
            if (profile == 3) pairs[i].from = pairs[i].from * Mat44::sRotationY(.1f);
            expected += parity.check(pairs[i]).hits;
        }
        for (int round = -4; round < 64; ++round) {
            Sample samples[4];
            for (int offset : order) {
                int path = (round + 4 + offset) % 4;
                samples[path] = paths[path](c, pairs);
                CHECK(samples[path].contacts == 32 * expected);
            }
            if (round >= 0)
                std::printf("%s,%d,%d,%d,%d,%lld,%lld,%lld,%lld\n", names[profile], round, expected,
                    samples[Last].reuse / 32, samples[Table].reuse / 32, samples[Stock].ns,
                    samples[Typed].ns, samples[Last].ns, samples[Table].ns);
        }
    }
}

int main() {
    RegisterDefaultAllocator();
    Factory::sInstance = new Factory;
    RegisterTypes();
    {
        CapsuleShape c(.5f, .3f);
        BoxShape box(Vec3::sReplicate(.5f));
        verify(c, box);
        benchmark(c, box);
    }
    UnregisterTypes();
    delete Factory::sInstance;
    Factory::sInstance = nullptr;
}
