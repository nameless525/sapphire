// D44 orchard bloom. Trusted, pinned inputs only. See README.md for the profile.
#include <algorithm>
#include <array>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <random>
#include <vector>

using i32 = int32_t;
using u32 = uint32_t;
using i64 = int64_t;
using V = i32 __attribute__((ext_vector_type(4)));
using UV = u32 __attribute__((ext_vector_type(4)));
using Wide = i64 __attribute__((ext_vector_type(4)));
constexpr i32 Q = 65536, cap = Q * 8;
constexpr int first = 128, count = 10;
#define JOB __attribute__((noinline))

// Portable arithmetic right shift (no reliance on implementation-defined signed >>).
static inline constexpr i64 ashr64(i64 x, unsigned shift) {
    return x >= 0 ? i64(uint64_t(x) >> shift) : ~i64(uint64_t(~x) >> shift);
}

// Who gets the odd unit of an equal remainder (D44: order (-remainder, (lane - step) mod n)). A loss splits the
// four lanes, of which only the adults (0 and 2) have weight here. Growth splits two. `step` = committed season.
static inline bool featured_first(bool loss, uint32_t step) {
    return loss ? ((step + 1u) & 2u) != 0u : (step & 1u) != 0u;
}

// Exact Hamilton largest-remainder apportionment (2-way adult-only bloom: index 0=ordinary, 1=featured).
static inline void apportion_hamilton_2(i32 amount, i32 w0, i32 w1, bool tie1, i32& out0, i32& out1) {
    const i64 total = i64(w0) + i64(w1);
    if (amount <= 0 || total <= 0) {
        out0 = 0;
        out1 = 0;
        return;
    }
    if (w1 == total) {
        out0 = 0;
        out1 = amount;
        return;
    }
    if (w0 == total) {
        out0 = amount;
        out1 = 0;
        return;
    }
    const i64 n0 = i64(amount) * w0;
    const i64 n1 = i64(amount) * w1;
    i32 q0 = i32(n0 / total);
    i32 q1 = i32(n1 / total);
    const i64 r0 = n0 % total;
    const i64 r1 = n1 % total;
    if (q0 + q1 < amount) {
        // Larger remainder wins; an exact tie rotates with the season.
        if (r1 > r0 || (r1 == r0 && tie1)) ++q1;
        else ++q0;
    }
    out0 = q0;
    out1 = q1;
}

// Exact Hamilton largest-remainder apportionment across 4 cohorts. Equal remainders rotate with `step`.
static inline void apportion_hamilton_4(i32 amount, const i32 w[4], uint32_t step, i32 out[4]) {
    i64 total = 0;
    for (int i = 0; i < 4; ++i) total += i64(w[i]);
    if (amount <= 0 || total <= 0) {
        for (int i = 0; i < 4; ++i) out[i] = 0;
        return;
    }
    i64 rem[4];
    i32 sum = 0;
    for (int i = 0; i < 4; ++i) {
        const i64 num = i64(amount) * w[i];
        out[i] = i32(num / total);
        rem[i] = num % total;
        sum += out[i];
    }
    i32 left = amount - sum;
    int idx[4];
    for (int k = 0; k < 4; ++k) idx[k] = int((step + uint32_t(k)) & 3u);
    std::stable_sort(idx, idx + 4, [&](int a, int b) { return rem[a] > rem[b]; });
    for (int t = 0; t < left && t < 4; ++t) ++out[idx[t]];
}

struct Cohort { i32 oy, fy, fa; };
struct Detail {
    Cohort lane[4];
    uint16_t realm;
    uint8_t key, flags;
    uint32_t season;
    uint64_t due;
};
static_assert(sizeof(Detail) == 64);
struct Bank {
    i32 total[4][256];
    Detail detail[count];
    uint8_t crates[count];
};
struct Rules {
    i32 capacity[4], inverse[4], interaction[4][4];
};

// Generic one-habitat bloom job. Ordinary adults derive from the BS1 totals.
// Both arms know bloom is due and no orders, disturbance or route effects enter growth.
JOB void prepare(const Bank& in, Bank& out, int k) {
    const int h = first + k;
    auto& a = in.detail[k];
    auto& b = out.detail[k];
    for (int i = 0; i < 4; ++i) {
        out.total[i][h] = in.total[i][h];
        b.lane[i] = {0, 0, a.lane[i].fa + a.lane[i].fy};
    }
    const i32 p = b.lane[0].fa, m = b.lane[1].fa;
    const bool ok = p >= 4 * Q && m >= 3 * Q;
    int direction = in.total[0][h] >= 4 * Q ? 1 : -1;
    const int cover = a.flags & 3;
    if (cover >= 3 || a.season == UINT32_MAX || a.due > UINT64_MAX - 100) {
        std::fputs("invalid cohort precondition\n", stderr);
        std::abort();
    }
    b.realm = a.realm;
    b.key = a.key;
    b.flags = std::clamp(cover + direction, 0, 2) | (ok << 7);
    b.season = a.season + 1;
    b.due = a.due + 100;
    out.crates[k] = ok ? uint8_t(std::clamp<i32>(p / (2 * Q), 0, 255)) : uint8_t(0);
}

static inline i32 mul(i32 x, i32 y) {
    return i32(ashr64(i64(x) * y, 16));
}

JOB void fold(const Bank& in, Bank& out, const Rules& r, int k) {
    const int h = first + k;
    const auto& a = in.detail[k];
    auto& b = out.detail[k];
    const i32 rate[] = {a.flags & 128 ? Q : 0,
                        a.lane[0].fa < 4 * Q ? -Q : a.lane[1].fa < 3 * Q ? Q : 0, 0, 0};
    b = a;
    out.crates[k] = in.crates[k];
    for (int i = 0; i < 4; ++i) {
        const i32 x = in.total[i][h], fa = a.lane[i].fa;
        i32 u = rate[i] - mul(rate[i], mul(x, r.inverse[i]));
        for (int j = 0; j < 4; ++j)
            u += mul(r.interaction[i][j], in.total[j][h]);
        i32 y = std::clamp<i64>(i64(x) + mul(x, u), 0, r.capacity[i]);
        out.total[i][h] = y;
        // Exact Hamilton largest-remainder apportionment (index 0 = ordinary, index 1 = featured).
        const i32 d = std::abs(y - x);
        const i32 oa = x - fa;
        i32 ord_share = 0, feat_share = 0;
        // `prepare` has already counted this crossing. Ties use the season that was committed before it.
        apportion_hamilton_2(d, oa, fa, featured_first(x > y, a.season - 1), ord_share, feat_share);
        if (x > y) b.lane[i].fa -= feat_share;
        else {
            b.lane[i].fy = feat_share;
            b.lane[i].oy = ord_share;
        }
    }
}

// Retained preparation. Each word stores cover, verdict and crate ceiling.
// Slots have the same due time and ordinal. All four opening totals remain pinned.
struct Pending {
    V bits;
    uint32_t season;
    uint64_t due;
};
static_assert(sizeof(Pending) == 32);

template<int N> V load(const i32* src) {
    V v{};
    std::memcpy(&v, src, N * sizeof(i32));
    return v;
}
template<int N> void store(i32* dst, V v) {
    std::memcpy(dst, &v, N * sizeof(i32));
}
template<int N> UV loadU(const u32* src) {
    UV v{};
    std::memcpy(&v, src, N * sizeof(u32));
    return v;
}
template<int N> void storeU(u32* dst, UV v) {
    std::memcpy(dst, &v, N * sizeof(u32));
}
static Pending vote(V covers, V p, V m, uint32_t season, uint64_t due) {
    if (season == UINT32_MAX || due > UINT64_MAX - 100) {
        std::fputs("season/due overflow\n", stderr);
        std::abort();
    }
    for (int j = 0; j < 4; ++j) {
        if (covers[j] < 0 || covers[j] >= 3) {
            std::fputs("invalid cover >= 3\n", stderr);
            std::abort();
        }
    }
    V enough = p >= 4 * Q;
    V ok = enough & (m >= 3 * Q);
    V next = covers + (enough ? 1 : -1);
    V bounded = __builtin_elementwise_min(__builtin_elementwise_max(next, V{}), V(2));
    V crates = __builtin_elementwise_min(__builtin_elementwise_max(p >> 17, V{}), V(255));
    return {bounded | (ok & (128 | (crates << 8))), season + 1, due + 100};
}
template<int N> static Pending verdict(const Bank& in, int k, V p, V m) {
    V covers{};
    for (int j = 0; j < N; ++j) covers[j] = in.detail[k+j].flags & 3;
    return vote(covers, p, m, in.detail[k].season, in.detail[k].due);
}
template<int N> JOB void retain(const Bank& in, Pending& pending, int k) {
    pending = verdict<N>(in, k, load<N>(&in.total[0][first+k]), load<N>(&in.total[1][first+k]));
}

static V grow(V x, V polarity) {
    // floor(x * inv / Q) = x >> 3. Rates are 0, +Q or -Q.
    V u = (Q - (x >> 3)) * polarity;
    Wide prod = __builtin_convertvector(x, Wide) * __builtin_convertvector(u, Wide);
    V delta{};
    for (int j = 0; j < 4; ++j) delta[j] = i32(ashr64(prod[j], 16));
    V y = x + delta;
    return __builtin_elementwise_min(__builtin_elementwise_max(y, V{}), V(cap));
}

template<int N, bool growth>
static void materialize(const Bank& in, Bank& out, int k, Pending pending, V p, V m) {
    const int h = first+k;
    V t = load<N>(&in.total[2][h]), a = load<N>(&in.total[3][h]);
    V newp = p, newm = m;
    if constexpr (growth) {
        newp = grow(p, (pending.bits >> 7) & 1);
        newm = grow(m, (p < 4 * Q) ? -1 : ((m < 3 * Q) ? 1 : 0));
    }
    store<N>(&out.total[0][h], newp);
    store<N>(&out.total[1][h], newm);
    store<N>(&out.total[2][h], t);
    store<N>(&out.total[3][h], a);
    V adults = __builtin_elementwise_min(m, newm);
    for (int j = 0; j < N; ++j) {
        auto& row = out.detail[k+j];
        row.lane[0] = {0, newp[j] - p[j], p[j]};
        row.lane[1] = {0, newm[j] - adults[j], adults[j]};
        row.lane[2] = {0, 0, t[j]};
        row.lane[3] = {0, 0, a[j]};
        row.realm = in.detail[k+j].realm;
        row.key = h+j;
        row.flags = pending.bits[j] & 255;
        row.season = pending.season;
        row.due = pending.due;
        out.crates[k+j] = pending.bits[j] >> 8;
    }
}

template<int N> JOB void canonical(const Bank& in, Bank& out, int k) {
    V p = load<N>(&in.total[0][first+k]), m = load<N>(&in.total[1][first+k]);
    materialize<N, false>(in, out, k, verdict<N>(in, k, p, m), p, m);
}
template<int N> JOB void finish(const Bank& pinned, const Pending& pending, Bank& out, int k) {
    materialize<N, true>(pinned, out, k, pending,
                         load<N>(&pinned.total[0][first+k]), load<N>(&pinned.total[1][first+k]));
}

// Same cohort footprint, transposed in memory. The archive still uses Detail.
struct Columns {
    i32 oy[4][count], fy[4][count], fa[4][count];
    uint32_t identity[count];
    uint32_t season[count];
    uint64_t due[count];
};
static_assert(sizeof(Columns) == count * sizeof(Detail));

JOB void transpose(const Bank& in, Columns& out) {
    for (int k = 0; k < count; ++k) {
        const auto& r = in.detail[k];
        for (int i = 0; i < 4; ++i) {
            out.oy[i][k] = r.lane[i].oy;
            out.fy[i][k] = r.lane[i].fy;
            out.fa[i][k] = r.lane[i].fa;
        }
        out.identity[k] = (uint32_t(r.realm) << 16) | (uint32_t(r.key) << 8) | uint32_t(r.flags);
        out.season[k] = r.season;
        out.due[k] = r.due;
    }
}
JOB void archive(const Columns& in, Bank& out) {
    for (int k = 0; k < count; ++k) {
        auto& r = out.detail[k];
        for (int i = 0; i < 4; ++i)
            r.lane[i] = {in.oy[i][k], in.fy[i][k], in.fa[i][k]};
        const uint32_t id = in.identity[k];
        r.realm = uint16_t(id >> 16);
        r.key = uint8_t(id >> 8);
        r.flags = uint8_t(id);
        r.season = in.season[k];
        r.due = in.due[k];
    }
}
// Canonical save/hash view of a ready interval before growth. No stale
// private mass bytes participate. The plot ceilings are already staged.
JOB void stageArchive(const Bank& pinned, const Columns& in, Bank& out, int k, int end) {
    for (; k < end; ++k) {
        auto& r = out.detail[k];
        for (int i = 0; i < 4; ++i) {
            i32 n = pinned.total[i][first+k];
            out.total[i][first+k] = n;
            r.lane[i] = {0, 0, n};
        }
        const uint32_t id = in.identity[k];
        r.realm = uint16_t(id >> 16);
        r.key = uint8_t(id >> 8);
        r.flags = uint8_t(id);
        r.season = in.season[k];
        r.due = in.due[k];
    }
}
// The independent wide.cpp trial reuses these exact bodies twice per entry.
template<int N> static inline __attribute__((always_inline))
void prepRows(const Bank& in, const Columns& detail, Bank& out, Columns& next, int k) {
    static_assert(N >= 1 && N <= 4);
    const int h = first+k;
    V p = load<N>(&in.total[0][h]), m = load<N>(&in.total[1][h]);
    UV identity = loadU<N>(detail.identity+k);
    V covers = __builtin_convertvector(identity & u32(3), V);
    auto pending = vote(covers, p, m, detail.season[k], detail.due[k]);
    UV flags = __builtin_convertvector(pending.bits & 255, UV);
    storeU<N>(next.identity+k, (identity & ~u32(255)) | flags);
    auto crates = __builtin_convertvector(pending.bits >> 8, uint8_t __attribute__((ext_vector_type(4))));
    std::memcpy(out.crates+k, &crates, N);
    for (int j = 0; j < N; ++j) {
        next.season[k+j] = pending.season;
        next.due[k+j] = pending.due;
    }
    // No change in the top two lanes after maturation. Finish their FY now.
    store<N>(next.fy[2]+k, V{});
    store<N>(next.fy[3]+k, V{});
}
template<int N> static inline __attribute__((always_inline))
void foldRows(const Bank& in, Bank& out, Columns& detail, int k) {
    static_assert(N >= 1 && N <= 4);
    const int h = first + k;
    V p = load<N>(&in.total[0][h]), m = load<N>(&in.total[1][h]);
    V t = load<N>(&in.total[2][h]), a = load<N>(&in.total[3][h]);
    V pollinated = __builtin_convertvector((loadU<N>(detail.identity+k) >> u32(7)) & u32(1), V);
    V newp = grow(p, pollinated);
    V newm = grow(m, (p < 4 * Q) ? -1 : ((m < 3 * Q) ? 1 : 0));
    V adults = __builtin_elementwise_min(m, newm);
    store<N>(&out.total[0][h], newp);
    store<N>(&out.total[1][h], newm);
    store<N>(&out.total[2][h], t);
    store<N>(&out.total[3][h], a);
    for (auto& lane : detail.oy) store<N>(lane+k, V{});
    store<N>(detail.fa[0]+k, p);
    store<N>(detail.fa[1]+k, adults);
    store<N>(detail.fa[2]+k, t);
    store<N>(detail.fa[3]+k, a);
    store<N>(detail.fy[0]+k, newp-p);
    store<N>(detail.fy[1]+k, newm-adults);
}

template<int N> JOB void colPrep(const Bank& in, const Columns& detail, Bank& out, Columns& next, int k) {
    prepRows<N>(in, detail, out, next, k);
}
template<int N> JOB void colFold(const Bank& in, Bank& out, Columns& detail, int k) {
    foldRows<N>(in, out, detail, k);
}

struct Trial;
// One exclusive writer between read leases. The owner supplies a nonreused
// generation and immutable rules revision and marks every changed row.
struct Certificate {
    const Trial* source;
    uint64_t generation, rules, due;
    uint32_t season;
    uint16_t dirty;
};
enum Predicate : uint16_t {
    bloom = 1, noOrders = 2, noDisturbance = 4, noRouteGrowth = 8, noTransferGrowth = 16,
    required = bloom | noOrders | noDisturbance | noRouteGrowth | noTransferGrowth
};
struct Lease {
    const Trial* source;
    uint64_t generation, rules, due;
    uint32_t season;
    uint16_t predicates;
};
static_assert(sizeof(Certificate) == 40 && sizeof(Lease) == 40);
struct Trial {
    Certificate certificate{};
    Lease lease{};
    Columns opening{}, closing{};
    Bank start{}, staged{}, result{};
    Pending packet[count]{};
    Rules rules{};
};

static void check(bool valid) {
    if (!valid) {
        std::fputs("failed census check\n", stderr);
        std::abort();
    }
}

static bool validRow(const Trial& x, int k, uint32_t season, uint64_t due) {
    const auto& r = x.opening;
    const u32 id = r.identity[k];
    if ((id >> 8) != ((7u << 8) | u32(first+k)) || (id & 127u) > 2u ||
        r.season[k] != season || r.due[k] != due) return false;
    for (int i = 0; i < 4; ++i) {
        const int total = x.start.total[i][first+k];
        if (r.oy[i][k] || r.fa[i][k] < 0 || r.fy[i][k] < 0 ||
            i64(r.fa[i][k]) + r.fy[i][k] != total || total > cap)
            return false;
    }
    return true;
}
JOB bool certify(Trial& x, uint64_t generation, uint64_t rules) {
    x.certificate = {};
    const auto season = x.opening.season[0];
    const auto due = x.opening.due[0];
    if ((season & 1u) || season == UINT32_MAX || !due || due > UINT64_MAX - 100) return false;
    for (int i = 0; i < 4; ++i) {
        if (x.rules.capacity[i] != cap || x.rules.inverse[i] != Q/8) return false;
        for (int c : x.rules.interaction[i]) if (c) return false;
    }
    for (int k = 0; k < count; ++k)
        if (!validRow(x, k, season, due)) return false;
    x.certificate = {&x, generation, rules, due, season, 0};
    return true;
}
JOB bool refresh(Trial& x, int k) {
    auto& c = x.certificate;
    if (c.source != &x || k < 0 || k >= count || !(c.dirty & (1 << k)) ||
        !validRow(x, k, c.season, c.due)) return false;
    c.dirty &= ~(1 << k);
    return true;
}
JOB bool hot(const Trial& x) {
    auto& c = x.certificate;
    auto& l = x.lease;
    return c.source == &x && c.source == l.source && c.generation == l.generation &&
           c.rules == l.rules && c.season == l.season && c.due == l.due &&
           !c.dirty && l.predicates == required;
}

static void seed(Trial& x, std::mt19937& rng, int run) {
    constexpr int p[] = {8*Q, 2*Q, 4*Q, 4*Q, 4*Q-1, 4*Q+1, 6*Q, Q+7, 7*Q-3, 5*Q};
    constexpr int m[] = {4*Q, 4*Q, 2*Q, 7*Q/2, 3*Q, 3*Q-1, 3*Q+1, 2, 8*Q, 5*Q+1};
    for (int i = 0; i < 4; ++i) {
        x.rules.capacity[i] = cap;
        x.rules.inverse[i] = Q / 8;
    }
    for (int i = 0; i < 4; ++i) for (int h = 0; h < 256; ++h)
        x.start.total[i][h] = 1000+i*256+h;
    for (int k = 0; k < count; ++k) {
        auto& r = x.start.detail[k];
        r.realm = 7;
        r.key = first+k;
        r.season = 2 * run;
        r.due = 100 + 200 * run;
        r.flags = (run+2*k)%3 | ((run+k)%2 << 7);
        for (int i = 0; i < 4; ++i) {
            int n = 2 + rng() % (cap - 1);
            if (!run && i < 2) n = i ? m[k] : p[k];
            if (run && !(run%4)) {
                constexpr int edge[] = {0, 1, 7, 8, Q-1, 3*Q, 4*Q, cap-1, cap};
                n = edge[rng() % std::size(edge)];
            }
            int young = run ? rng() % (n+1) : 1 + rng() % (n-1);
            r.lane[i] = {0, young, n-young};
            x.start.total[i][first+k] = n;
        }
    }
}

// A missing write must fail even when the correct result equals the opening.
// Preserve distinct sentinels outside the ten selected BS1 cells per lane.
static Bank poisoned(const Bank& start) {
    Bank b = start;
    for (auto& lane : b.total) std::fill_n(lane + first, count, -1);
    std::memset(b.detail, 0xff, sizeof(b.detail));
    std::memset(b.crates, 0xff, sizeof(b.crates));
    return b;
}

static Bank withCeilings(Bank b, const Bank& from, int k = 0, int end = count) {
    std::copy(from.crates + k, from.crates + end, b.crates + k);
    return b;
}

static Bank withRows(Bank b, const Bank& from, int k, int end) {
    for (int i = 0; i < 4; ++i)
        std::copy(from.total[i] + first+k, from.total[i] + first+end, b.total[i] + first+k);
    std::copy(from.detail + k, from.detail + end, b.detail + k);
    return withCeilings(b, from, k, end);
}

static void checkBank(const Bank& actual, const Bank& expected) {
    // Compare each array separately to exclude the bank's trailing padding.
    check(!std::memcmp(actual.total, expected.total, sizeof(actual.total)));
    check(!std::memcmp(actual.detail, expected.detail, sizeof(actual.detail)));
    check(!std::memcmp(actual.crates, expected.crates, sizeof(actual.crates)));
}

template<int N, int k = 0>
static void validate(Trial& x, const Bank& empty, Bank& temp, Bank& out, Bank& wire) {
    constexpr int rows = std::min(N, count-k), end = k + rows;
    Pending pending;
    retain<rows>(x.start, pending, k);
    Bank prepared = empty;
    colPrep<rows>(x.start, x.opening, prepared, x.closing, k);
    checkBank(prepared, withCeilings(empty, x.staged, k, end));
    Bank decoded = prepared;
    stageArchive(x.start, x.closing, decoded, k, end);
    checkBank(decoded, withRows(empty, x.staged, k, end));

    std::copy_n(prepared.crates + k, rows, wire.crates + k);
    colFold<rows>(x.start, wire, x.closing, k);
    std::memset(wire.detail, 0xff, sizeof(wire.detail));
    archive(x.closing, wire);
    canonical<rows>(x.start, temp, k);
    finish<rows>(x.start, pending, out, k);
    // Check whole prefixes and untouched suffixes, including unselected cells.
    checkBank(temp, withRows(empty, x.staged, 0, end));
    const Bank expected = withRows(empty, x.result, 0, end);
    checkBank(out, expected);
    checkBank(wire, expected);

    Bank expanded = empty;
    materialize<rows, false>(x.start, expanded, k, pending,
                             load<rows>(&x.start.total[0][first+k]),
                             load<rows>(&x.start.total[1][first+k]));
    checkBank(expanded, withRows(empty, x.staged, k, end));
    if constexpr (end < count) validate<N, end>(x, empty, temp, out, wire);
}

static void verify(Trial& x, uint32_t bloomIndex) {
    std::memset(&x.opening, 0xff, sizeof(x.opening));
    transpose(x.start, x.opening);
    check(certify(x, 1, 2));
    // The calendar supplies its own occurrence independently of the rows.
    x.lease = {&x, 1, 2, 100 + uint64_t(bloomIndex)*200, 2*bloomIndex, required};
    check(hot(x));
    const Bank empty = poisoned(x.start);
    x.staged = x.result = empty;
    for (int k = 0; k < count; ++k) {
        prepare(x.start, x.staged, k);
        fold(x.staged, x.result, x.rules, k);
    }
    Bank restored = empty;
    archive(x.opening, restored);
    check(!std::memcmp(restored.detail, x.start.detail, sizeof(restored.detail)));
    for (int width : {2, 3, 4}) {
        std::memset(&x.closing, 0xff, sizeof(x.closing));
        Bank wire = empty, temp = empty, out = empty;
        if (width == 2) validate<2>(x, empty, temp, out, wire);
        if (width == 3) validate<3>(x, empty, temp, out, wire);
        if (width == 4) validate<4>(x, empty, temp, out, wire);
    }
}

static void checkLeases(Trial& x) {
    auto& c = x.certificate;
    auto& l = x.lease;
    for (int bit = 1; bit <= noTransferGrowth; bit <<= 1) {
        l.predicates ^= bit;
        check(!hot(x));
        l.predicates ^= bit;
    }
    ++l.generation; check(!hot(x)); --l.generation;
    ++l.rules; check(!hot(x)); --l.rules;
    ++l.due; check(!hot(x)); --l.due;
    ++l.season; check(!hot(x)); --l.season;
    l.source = nullptr; check(!hot(x)); l.source = &x;
    Trial copied = x;
    check(!hot(copied));
    check(!refresh(x, -1) && !refresh(x, count) && !refresh(x, 4));
    c.dirty |= 1 << 4;
    check(!hot(x));
    --x.opening.fa[2][4];
    check(!refresh(x, 4) && !hot(x));
    ++x.opening.fa[2][4];
    check(refresh(x, 4) && hot(x));
    for (auto& due : copied.opening.due) ++due;
    copied.lease.source = &copied;
    check(certify(copied, 1, 2) && !hot(copied));
    // Verify high uint16_t realm (>= 32768, bit 15 set) round-trips without signed-shift UB
    // across transpose, colPrep, stageArchive, colFold, and archive, while certify rejects it.
    Trial hi = x;
    for (int k = 0; k < count; ++k) hi.start.detail[k].realm = 40000;
    std::memset(&hi.opening, 0xff, sizeof(hi.opening));
    transpose(hi.start, hi.opening);
    check(!certify(hi, 1, 2));
    const Bank empty = poisoned(hi.start);
    Bank restored = empty;
    archive(hi.opening, restored);
    check(!std::memcmp(restored.detail, hi.start.detail, sizeof(restored.detail)));
    for (int k = 0; k < count; ++k) check(restored.detail[k].realm == 40000);
    hi.staged = hi.result = empty;
    for (int k = 0; k < count; ++k) {
        prepare(hi.start, hi.staged, k);
        fold(hi.staged, hi.result, hi.rules, k);
    }
    std::memset(&hi.closing, 0xff, sizeof(hi.closing));
    Bank col = empty;
    colPrep<4>(hi.start, hi.opening, col, hi.closing, 0);
    colPrep<4>(hi.start, hi.opening, col, hi.closing, 4);
    colPrep<2>(hi.start, hi.opening, col, hi.closing, 8);
    Bank decoded = col;
    stageArchive(hi.start, hi.closing, decoded, 0, count);
    checkBank(decoded, hi.staged);
    colFold<4>(hi.start, col, hi.closing, 0);
    colFold<4>(hi.start, col, hi.closing, 4);
    colFold<2>(hi.start, col, hi.closing, 8);
    std::memset(col.detail, 0xff, sizeof(col.detail));
    archive(hi.closing, col);
    checkBank(col, hi.result);
    for (int k = 0; k < count; ++k) check(col.detail[k].realm == 40000);
    // Reject season overflow boundary and cover == 3.
    Trial maxSeason = x;
    for (auto& s : maxSeason.opening.season) s = UINT32_MAX;
    check(!certify(maxSeason, 1, 2));
    Trial badCover = x;
    badCover.opening.identity[0] = (badCover.opening.identity[0] & ~3u) | 3u;
    check(!certify(badCover, 1, 2));
    // Verify Hamilton largest-remainder apportionment (fixes legacy index-0 remainder bias).
    i32 o0 = -1, f0 = -1;
    apportion_hamilton_2(1, 1, 2, false, o0, f0);
    check(o0 == 0 && f0 == 1); // fa=2, oa=1, d=1 -> featured gets remainder!
    for (uint32_t s = 0; s < 4; ++s) { // ties: growth alternates, a loss follows the four-lane order
        apportion_hamilton_2(1, 1, 1, featured_first(false, s), o0, f0);
        check(f0 == i32(s & 1u) && o0 + f0 == 1);
        const i32 adults[4] = {1, 0, 1, 0};
        i32 lanes[4] = {};
        apportion_hamilton_4(1, adults, s, lanes);
        apportion_hamilton_2(1, 1, 1, featured_first(true, s), o0, f0);
        check(o0 == lanes[0] && f0 == lanes[2] && o0 + f0 == 1);
    }
    const i32 w4[4] = {1, 2, 3, 4};
    i32 out4[4] = {};
    apportion_hamilton_4(3, w4, 0, out4);
    check(out4[0] == 0 && out4[1] == 1 && out4[2] == 1 && out4[3] == 1 &&
          out4[0] + out4[1] + out4[2] + out4[3] == 3);
    // Ordinary adults never reach the fold in the bloom profile, so give it equal halves by hand.
    int odd[2] = {};
    for (uint32_t s = 0; s < 4; ++s) for (int n = 0; n < 64; ++n) {
        Trial t = x;
        auto& a = t.staged.detail[0];
        const i32 half = Q + n; // producers grow and moths shrink
        for (int i = 0; i < 4; ++i) {
            t.staged.total[i][first] = 2 * half;
            a.lane[i] = {0, 0, half};
        }
        a.flags |= 128;
        a.season = s + 1;
        fold(t.staged, t.result, t.rules, 0);
        const auto& grown = t.result.detail[0].lane[0];
        const i32 gain = t.result.total[0][first] - 2 * half;
        check(gain > 0 && grown.fy == gain / 2 + (gain & i32(s & 1u)) && grown.oy == gain - grown.fy);
        const i32 loss = 2 * half - t.result.total[1][first];
        const i32 adults[4] = {half, 0, half, 0};
        i32 lanes[4] = {};
        apportion_hamilton_4(loss, adults, s, lanes);
        check(loss > 0 && t.result.detail[0].lane[1].fa == half - lanes[2]);
        odd[0] += gain & 1;
        odd[1] += loss & 1;
    }
    check(odd[0] >= 16 && odd[1] >= 16);
}

// Every legal partition of ten rows into contiguous packets of 1–4.
// Retained row-array controls require identical boundaries. Columns do not.
struct Partition { int n = 0, width[count]{}; };
static void partitions(std::vector<Partition>& list, Partition p, int remain) {
    if (!remain) list.push_back(p);
    else for (int n = 1; n <= std::min(4, remain); ++n) {
        auto q = p;
        q.width[q.n++] = n;
        partitions(list, q, remain-n);
    }
}

static void independent(Trial& x) {
    std::vector<Partition> list;
    partitions(list, {}, count);
    check(list.size() == 401);
    std::array prep = {colPrep<1>, colPrep<2>, colPrep<3>, colPrep<4>};
    std::array finishers = {colFold<1>, colFold<2>, colFold<3>, colFold<4>};
    const Bank empty = poisoned(x.start);
    // Isolate every legal offset and width before a later packet can repair
    // a write past either boundary. Unwritten column fields decode as 0xff.
    for (int n = 1; n <= 4; ++n) for (int k = 0; k+n <= count; ++k) {
        Columns columns;
        std::memset(&columns, 0xff, sizeof(columns));
        Bank dest = empty;
        prep[n-1](x.start, x.opening, dest, columns, k);
        checkBank(dest, withCeilings(empty, x.staged, k, k+n));
        Bank decoded = dest;
        stageArchive(x.start, columns, decoded, k, k+n);
        checkBank(decoded, withRows(empty, x.staged, k, k+n));
        finishers[n-1](x.start, dest, columns, k);
        archive(columns, dest);
        checkBank(dest, withRows(empty, x.result, k, k+n));
    }
    for (auto a : list) {
        Bank prepared = empty;
        Columns columns;
        std::memset(&columns, 0xa5, sizeof(columns));
        int k = 0;
        for (int i = 0; i < a.n; ++i) {
            prep[a.width[i]-1](x.start, x.opening, prepared, columns, k);
            k += a.width[i];
        }
        checkBank(prepared, withCeilings(empty, x.staged));
        Bank decoded = prepared;
        stageArchive(x.start, columns, decoded, 0, count);
        checkBank(decoded, x.staged);
        for (auto b : list) {
            auto dest = prepared;
            auto result = columns;
            k = 0;
            for (int i = 0; i < b.n; ++i) {
                finishers[b.width[i]-1](x.start, dest, result, k);
                k += b.width[i];
            }
            archive(result, dest);
            checkBank(dest, x.result);
        }
    }
    std::printf("independent column partitions %zu x %zu passed\n", list.size(), list.size());
}

enum Op { oldPrep, oldFold, fullPrep, shortPrep, shortFold, columnPrep, columnFold, importRows, exportRows, exportStage, guard, fastGuard, refreshRow };

template<Op op, int N> static void job(Trial& x, int k) {
    if constexpr (op == importRows) transpose(x.start, x.opening);
    if constexpr (op == exportRows) archive(x.closing, x.result);
    if constexpr (op == exportStage) stageArchive(x.start, x.closing, x.staged, 0, count);
    if constexpr (op == guard) check(certify(x, 1, 2));
    if constexpr (op == fastGuard) check(hot(x));
    if constexpr (op == refreshRow) {
        x.certificate.dirty |= 1 << k;
        check(refresh(x, k));
    }
    if constexpr (op == oldPrep) prepare(x.start, x.staged, k);
    if constexpr (op == oldFold) fold(x.staged, x.result, x.rules, k);
    if constexpr (op == fullPrep) canonical<N>(x.start, x.staged, k);
    if constexpr (op == shortPrep) retain<N>(x.start, x.packet[k], k);
    if constexpr (op == columnPrep) colPrep<N>(x.start, x.opening, x.result, x.closing, k);
    if constexpr (op == columnFold) colFold<N>(x.start, x.result, x.closing, k);
    if constexpr (op == shortFold) finish<N>(x.start, x.packet[k], x.result, k);
}
template<Op op, int N, int k = 0> static inline void pass(Trial& x) {
    job<op, std::min(N, count-k)>(x, k);
    if constexpr (k + N < count) pass<op, N, k+N>(x);
}

constexpr int iterations = 50000, repeats = 31;
template<Op op, int N, bool all> static double measure(Trial& x, int offset) {
    for (int i = 0; i < 256; ++i) {
        if constexpr (all) pass<op, N>(x);
        else job<op, N>(x, offset);
        asm volatile("" ::: "memory");
    }
    auto start = std::chrono::steady_clock::now();
    for (int i = 0; i < iterations; ++i) {
        if constexpr (all) pass<op, N>(x);
        else job<op, N>(x, offset);
        asm volatile("" ::: "memory");
    }
    auto end = std::chrono::steady_clock::now();
    return std::chrono::duration<double, std::nano>(end - start).count() / iterations;
}

#ifndef M7_WIDE_TRIAL
static void auxiliary(Trial& x) {
    const char* names[] = {"column-import", "column-export", "staged-export", "full-certify", "hot-guard", "one-row-refresh"};
    std::array jobs = {measure<importRows, 1, false>, measure<exportRows, 1, false>,
                       measure<exportStage, 1, false>, measure<guard, 1, false>,
                       measure<fastGuard, 1, false>, measure<refreshRow, 1, false>};
    for (int j = 0; j < 6; ++j) {
        double t[repeats];
        for (auto& v : t) v = jobs[j](x, 0);
        std::sort(std::begin(t), std::end(t));
        std::printf("ten    - %-18s  1 %7.3f %7.3f %8.3f\n", names[j],
                    t[repeats/2], t[(95*repeats-1)/100], t[repeats-1]);
    }
}

template<int N, bool all> static void report(Trial& x, std::mt19937& rng) {
    pass<shortPrep, N>(x);
    pass<columnPrep, N>(x);
    std::array jobs = {measure<oldPrep, 1, all>, measure<oldFold, 1, all>,
                       measure<fullPrep, N, all>, measure<shortPrep, N, all>,
                       measure<shortFold, N, all>, measure<columnPrep, N, all>,
                       measure<columnFold, N, all>};
    const char* labels[] = {"old-prepare", "old-fold", "canonical-prepare", "retained-prepare", "retained-fold", "column-prepare", "column-fold"};
    int order[] = {0,1,2,3,4,5,6};
    double samples[7][repeats];
    for (int i = 0; i < repeats; ++i) {
        std::shuffle(std::begin(order), std::end(order), rng);
        for (int j : order) samples[j][i] = jobs[j](x, 0);
    }
    for (int j = 0; j < 7; ++j) {
        auto& t = samples[j];
        std::sort(std::begin(t), std::end(t));
        std::printf("%-6s %d %-18s %2d %7.3f %7.3f %8.3f\n", all ? "ten" : "single",
                    N, labels[j], all ? (j<2 ? 10 : (count+N-1)/N) : 1,
                    t[repeats/2], t[(95*repeats-1)/100], t[repeats-1]);
    }
}

// Include every legal start, with a scalar one-habitat control at every ID.
template<int N> static void offsets(Trial& x, std::mt19937& rng) {
    std::array jobs = {measure<oldPrep, 1, false>, measure<oldFold, 1, false>,
                       measure<columnPrep, N, false>, measure<columnFold, N, false>};
    const char* names[] = {"old-prepare", "old-fold", "column-prepare", "column-fold"};
    int order[] = {0,1,2,3};
    double samples[4][repeats * (count-N+1)];
    for (int i = 0; i < repeats; ++i) for (int k = 0; k+N <= count; ++k) {
        std::shuffle(std::begin(order), std::end(order), rng);
        for (int j : order) samples[j][i * (count-N+1)+k] = jobs[j](x, k);
    }
    for (int j = N == 1 ? 0 : 2; j < 4; ++j) {
        auto& t = samples[j];
        std::sort(std::begin(t), std::end(t));
        int n = std::size(t);
        std::printf("pooled %d %-18s  1 %7.3f %7.3f %8.3f\n", N, names[j],
                    t[(n-1)/2], t[(95*n-1)/100], t[n-1]);
    }
}

int main(int argc, char** argv) {
    std::mt19937 rng(4405);
    Trial x;
    seed(x, rng, 0);
    verify(x, 0);
    if (argc == 2 && !std::strcmp(argv[1], "--dump")) {
        const Bank expected = x.result;
        const Bank empty = poisoned(x.start);
        std::memset(&x.closing, 0xff, sizeof(x.closing));
        x.result = empty;
        pass<columnPrep, 4>(x);
        checkBank(x.result, withCeilings(empty, x.staged));
        Bank staged = withCeilings(empty, x.result);
        stageArchive(x.start, x.closing, staged, 0, count);
        checkBank(staged, x.staged);
        pass<columnFold, 4>(x);
        archive(x.closing, x.result);
        checkBank(x.result, expected);
        for (const Bank* b : {&x.start, &staged, &x.result}) {
            for (int k = 0; k < count; ++k) {
                for (int i = 0; i < 4; ++i) std::fwrite(&b->total[i][first+k], 4, 1, stdout);
                std::fwrite(&b->detail[k], sizeof(Detail), 1, stdout);
                std::fwrite(&b->crates[k], 1, 1, stdout);
            }
        }
        return 0;
    }
    check(argc == 1);
    Trial varied;
    for (int run = 1; run <= 10000; ++run) {
        seed(varied, rng, run);
        verify(varied, run);
    }
    independent(x);
    checkLeases(x);
    ++varied.opening.oy[1][9];
    check(!certify(varied, 1, 2));
    varied = x;
    --varied.opening.fa[3][2];
    check(!certify(varied, 1, 2));
    varied = x;
    ++varied.rules.interaction[3][2];
    check(!certify(varied, 1, 2));
    varied = x;
    ++varied.opening.due[4];
    check(!certify(varied, 1, 2));
    std::puts("parity 10001 x 10 rows, widths 2/3/4, 4 profile rejects");
    std::printf("%d shuffled rounds x %d iterations, ns/iteration (one job or all ten habitats)\n",
                repeats, iterations);
    std::puts("scope  N arm                jobs  median     p95      max");
    report<1, false>(x, rng);
    report<2, false>(x, rng);
    report<3, false>(x, rng);
    report<4, false>(x, rng);
    report<1, true>(x, rng);
    report<2, true>(x, rng);
    report<3, true>(x, rng);
    report<4, true>(x, rng);
    offsets<1>(x, rng);
    offsets<2>(x, rng);
    offsets<3>(x, rng);
    offsets<4>(x, rng);
    auxiliary(x);
}
#endif
