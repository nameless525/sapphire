#if defined(__aarch64__) && !defined(M7_PORTABLE_GROWTH)
#include <arm_neon.h>
#endif
// Host-only mixed D28/D44 replay. Trusted, immutable Python fixture input.
// Keep the original scalar and 4/4/2 canonical preparation entries.
#define M7_WIDE_TRIAL
#include "bloom.cpp"
#include <cstddef>

namespace mixed {
constexpr size_t openingBytes = offsetof(Bank, crates);
constexpr size_t outputBytes = openingBytes + count;
static_assert(openingBytes == 4096 + 640);

struct Identity { uint8_t root[32]; uint64_t world, realm, generation, epoch; };
struct Entry { uint32_t owner, ordinal, start, size; };
struct Source { Identity id; Entry directory[20]; uint8_t data[332]; };
struct Ordinal { char tag[4]; uint8_t words[20], reserved[8], slot[20][32]; };
static_assert(sizeof(Identity) == 64 && sizeof(Entry) == 16 && sizeof(Ordinal) == 672);
struct Input { Source source; Ordinal cooked; Bank opening; };
struct Binding { const Source* source; Identity id; Ordinal payload; };
constexpr unsigned owners[] = {1,1,1,2,2,2,2,3,3,4,4,4,6,6,6,11,12,13,13,16};

// Original owner/name tuples in physical order, not the ordinal projection.
// Names are fixed ASCII fields in this host transport. The consumer contract
// has no cached offsets or values. Recheck every descriptor on every read.
struct Named { uint32_t owner; char name[16]; uint32_t start, size; };
static_assert(sizeof(Named) == 28);
struct Original { Identity id; Named directory[20]; uint8_t data[332]; };
struct Pin { const Original* source; Identity id; };
constexpr char names[][16] = {"host","guest","repair","clinic","ordinary","inputs","treatment",
    "seam","footing","maren","kit","subscriptions","candidate_keys","outcome_keys","account_form",
    "loan_form","topic_rules","materials","method","footprint"};
constexpr uint8_t words[] = {1,2,3,5,5,6,7,8,1,2,3,4,5,6,7,8,1,2,3,4};

JOB bool activate(const Input& in, Binding& out) {
    const auto& src = in.source;
    if (src.id.realm != 7 || !src.id.generation || !src.id.epoch) return false;
    Ordinal candidate{{'O','R','D','1'}, {}, {}, {}};
    uint32_t cursor = 0;
    // This fixture serializes the authenticated entries in physical order.
    for (const auto& e : src.directory) {
        const unsigned j = e.ordinal;
        if (j >= 20 || e.owner != owners[j] || candidate.words[j] || e.start != cursor ||
            !e.size || e.size > 32 || e.size%4 || e.size > sizeof(src.data)-cursor ||
            ((j == 3 || j == 4) && e.size != 20)) return false;
        candidate.words[j] = e.size/4;
        std::memcpy(candidate.slot[j], src.data+cursor, e.size);
        cursor += e.size;
    }
    if (cursor != sizeof(src.data) || std::memcmp(&candidate, &in.cooked, sizeof(candidate))) return false;
    out = {&src, src.id, candidate};
    return true;
}

struct Output {
    uint8_t groups[332];
    alignas(64) Bank result;
    i32 moved;
};
struct Work {
    alignas(64) Bank frozen{}, draft{};
    uint64_t nonEmpty[4]{};
    uint16_t selected = 0, ready = 0;
    i32 request = 0;
    Output out{};
};
struct Case {
    Input input{};
    Binding bound{};
    Original original{};
    Pin pin{};
    Work work{};
    bool permit = true;
};

JOB bool readOriginal(const Original& src, const Pin& pin, Output& out) {
    if (pin.source != &src || std::memcmp(&pin.id, &src.id, sizeof(pin.id)) ||
        src.id.realm != 7 || !src.id.generation || !src.id.epoch) return false;
    constexpr uint32_t starts[20] = {0,4,12,24,44,64,88,116,148,152,160,172,188,208,232,260,292,296,304,316};
    auto checkChunk = [&](int base) -> bool {
        uint64_t diff = 0;
        for (int j = base; j < base + 4; ++j) {
            const auto& e = src.directory[j];
            uint64_t n0, n1, e0, e1;
            std::memcpy(&n0, e.name, 8);
            std::memcpy(&n1, e.name + 8, 8);
            std::memcpy(&e0, names[j], 8);
            std::memcpy(&e1, names[j] + 8, 8);
            diff |= uint64_t(e.owner ^ owners[j]) | (n0 ^ e0) | (n1 ^ e1) |
                    uint64_t(e.start ^ starts[j]) | uint64_t(e.size ^ (4u * words[j]));
        }
        return diff == 0;
    };
    if (!checkChunk(0)) return false;
    std::memcpy(out.groups + 0, src.data + 0, 44);
    if (!checkChunk(4)) return false;
    std::memcpy(out.groups + 44, src.data + 44, 104);
    if (!checkChunk(8)) return false;
    std::memcpy(out.groups + 148, src.data + 148, 40);
    if (!checkChunk(12)) return false;
    std::memcpy(out.groups + 188, src.data + 188, 104);
    if (!checkChunk(16)) return false;
    std::memcpy(out.groups + 292, src.data + 292, 40);
    return true;
}

static inline void buildNonEmptyMask(const Bank& in, uint64_t out[4]) {
#if defined(__aarch64__) && !defined(M7_PORTABLE_GROWTH)
    const uint8x16_t bitWeights = {1,2,4,8,16,32,64,128, 1,2,4,8,16,32,64,128};
    for (int word = 0; word < 4; ++word) {
        uint8x16_t b[4];
        for (int g = 0; g < 4; ++g) {
            const int base = word * 64 + g * 16;
            uint32x4_t nz[4];
            for (int q = 0; q < 4; ++q) {
                const int off = base + q * 4;
                int32x4_t a1 = vld1q_s32(in.total[1] + off);
                int32x4_t a2 = vld1q_s32(in.total[2] + off);
                int32x4_t a3 = vld1q_s32(in.total[3] + off);
                uint32x4_t u = vreinterpretq_u32_s32(vorrq_s32(vorrq_s32(a1, a2), a3));
                nz[q] = vtstq_u32(u, u);
            }
            uint16x8_t p0 = vuzp1q_u16(vreinterpretq_u16_u32(nz[0]), vreinterpretq_u16_u32(nz[1]));
            uint16x8_t p1 = vuzp1q_u16(vreinterpretq_u16_u32(nz[2]), vreinterpretq_u16_u32(nz[3]));
            b[g] = vandq_u8(vuzp1q_u8(vreinterpretq_u8_u16(p0), vreinterpretq_u8_u16(p1)), bitWeights);
        }
        uint8x16_t p01 = vpaddq_u8(b[0], b[1]);
        uint8x16_t p23 = vpaddq_u8(b[2], b[3]);
        uint8x16_t q0123 = vpaddq_u8(p01, p23);
        uint8x8_t packed = vpadd_u8(vget_low_u8(q0123), vget_high_u8(q0123));
        vst1_u64(out + word, vreinterpret_u64_u8(packed));
    }
#else
    for (int word = 0; word < 4; ++word) {
        uint64_t bits = 0;
        const int base = word * 64;
        for (int j = 0; j < 64; ++j) {
            const int h = base + j;
            const uint32_t nz = uint32_t(in.total[1][h] | in.total[2][h] | in.total[3][h]);
            bits |= uint64_t(nz != 0) << j;
        }
        out[word] = bits;
    }
#endif
}

template<bool trackSparse = false>
JOB void freeze(const Input& in, Work& w) {
    if constexpr (trackSparse) {
#if defined(__aarch64__) && !defined(M7_PORTABLE_GROWTH)
        const uint8x16_t bitWeights = {1,2,4,8,16,32,64,128, 1,2,4,8,16,32,64,128};
        for (int word = 0; word < 4; ++word) {
            uint8x16_t b[4];
            for (int g = 0; g < 4; ++g) {
                const int base = word * 64 + g * 16;
                int32x4x4_t x0 = vld1q_s32_x4(in.opening.total[0] + base);
                int32x4x4_t x1 = vld1q_s32_x4(in.opening.total[1] + base);
                int32x4x4_t x2 = vld1q_s32_x4(in.opening.total[2] + base);
                int32x4x4_t x3 = vld1q_s32_x4(in.opening.total[3] + base);
                vst1q_s32_x4(w.frozen.total[0] + base, x0);
                vst1q_s32_x4(w.frozen.total[1] + base, x1);
                vst1q_s32_x4(w.frozen.total[2] + base, x2);
                vst1q_s32_x4(w.frozen.total[3] + base, x3);
                uint32x4_t nz[4];
                for (int q = 0; q < 4; ++q) {
                    uint32x4_t u = vreinterpretq_u32_s32(vorrq_s32(vorrq_s32(x1.val[q], x2.val[q]), x3.val[q]));
                    nz[q] = vtstq_u32(u, u);
                }
                uint16x8_t p0 = vuzp1q_u16(vreinterpretq_u16_u32(nz[0]), vreinterpretq_u16_u32(nz[1]));
                uint16x8_t p1 = vuzp1q_u16(vreinterpretq_u16_u32(nz[2]), vreinterpretq_u16_u32(nz[3]));
                b[g] = vandq_u8(vuzp1q_u8(vreinterpretq_u8_u16(p0), vreinterpretq_u8_u16(p1)), bitWeights);
            }
            uint8x16_t p01 = vpaddq_u8(b[0], b[1]);
            uint8x16_t p23 = vpaddq_u8(b[2], b[3]);
            uint8x16_t q0123 = vpaddq_u8(p01, p23);
            uint8x8_t packed = vpadd_u8(vget_low_u8(q0123), vget_high_u8(q0123));
            vst1_u64(w.nonEmpty + word, vreinterpret_u64_u8(packed));
        }
        const auto* srcD = reinterpret_cast<const uint8_t*>(in.opening.detail);
        auto* dstD = reinterpret_cast<uint8_t*>(w.frozen.detail);
        for (int k = 0; k < count; ++k) {
            vst1q_u8_x4(dstD + k * 64, vld1q_u8_x4(srcD + k * 64));
        }
#else
        std::memcpy(&w.frozen, &in.opening, openingBytes);
        buildNonEmptyMask(w.frozen, w.nonEmpty);
#endif
    } else {
        std::memcpy(&w.frozen, &in.opening, openingBytes);
    }
    w.selected = w.ready = 0;
    w.request = std::min(5*Q, w.frozen.total[0][first]);
}

JOB bool eligible(const Bank& b) {
    // Season 0 bloom, no orders, overrides, disturbance or route growth.
    // These rules and the no-ordinary-cohort predicate are fixed in both arms.
    uint64_t bad = 0;
    for (int k = 0; k < count; ++k) {
        const auto& d = b.detail[k];
        bad |= uint64_t(d.key != first + k) | uint64_t(d.realm != 7) |
               uint64_t(d.season != 0) | uint64_t(d.due != 100) | uint64_t((d.flags & 127) > 2);
        for (int i = 0; i < 4; ++i) {
            const auto& lane = d.lane[i];
            const i32 x = b.total[i][first + k];
            bad |= uint64_t(lane.oy != 0) | uint64_t(lane.fa < 0) | uint64_t(lane.fy < 0) |
                   uint64_t(i64(lane.fa) + lane.fy != x) | uint64_t(x > cap);
        }
    }
    return bad == 0;
}

template<bool direct> JOB bool readGroups(const Source& source, const Binding& b, Output& out) {
    if (b.source != &source || std::memcmp(&source.id, &b.id, sizeof(b.id))) return false;
    auto* cursor = out.groups;
    for (unsigned j = 0; j < 20; ++j) {
        if constexpr (direct) {
            unsigned size = 4*b.payload.words[j];
            std::memcpy(cursor, b.payload.slot[j], size);
            cursor += size;
        } else {
            for (const auto& e : source.directory) if (e.owner == owners[j] && e.ordinal == j) {
                std::memcpy(cursor, source.data+e.start, e.size);
                cursor += e.size;
                break;
            }
        }
    }
    return cursor == out.groups + sizeof(out.groups);
}

// Only fixed, bounded capacities, rates and interaction matrices enter this probe.
// Each native chunk consumes 32 habitats. Read every x before overwriting any y.
template<bool audit = false>
JOB void nativeChunk(const Bank& opening, const Bank& prepared, Bank& dst, int start, int* visits = nullptr) {
    constexpr i32 terms[4][4] = {{0,-971,0,0}, {243,0,-333,0}, {0,147,0,-129}, {0,0,151,0}};
    constexpr i32 rates[] = {Q/2,-Q/4,Q/8,-Q/16};
    for (int h = start; h < start+32; ++h) {
        if constexpr (audit) check(h == (*visits)++);
        const bool detail = first <= h && h < first+count;
        const Bank& from = detail ? prepared : opening;
        i32 x[4];
        for (int i = 0; i < 4; ++i) x[i] = from.total[i][h];
        const i32 limits[] = {6*Q,4*Q,3*Q,h%11 ? 2*Q : 0};
        const i32 orchard[] = {detail && (prepared.detail[h-first].flags & 128) ? Q : 0,
                               x[0]<4*Q ? -Q : x[1]<3*Q ? Q : 0, 0, 0};
        for (int i = 0; i < 4; ++i) {
            const i32 capacity = detail ? cap : limits[i];
            const i32 rate = detail ? orchard[i] : rates[i];
            i32 y = 0;
            if (capacity) {
                const i32 inv = i64(Q)*Q/capacity;
                i32 u = rate - mul(rate, mul(x[i], inv));
                if (!detail) for (int j = 0; j < 4; ++j) u += mul(terms[i][j], x[j]);
                y = std::clamp<i64>(i64(x[i])+mul(x[i], u), 0, capacity);
            }
            dst.total[i][h] = y;
        }
    }
}

// Fixed mixed trial only. Every pre-growth total is bounded by 8Q at input.
// All four lanes use the same pre-growth vector. Do not reorder the two
// fixed-point floors, especially the inner floor for negative rates.
static inline V shifted(V x, V scaled) {
#if defined(__aarch64__) && !defined(M7_PORTABLE_GROWTH)
    // SQRDMULH would round. SQDMULH is exact floor here, and never saturates.
    return vqdmulhq_s32(x, scaled);
#else
    return __builtin_convertvector((__builtin_convertvector(x, Wide) *
                                    __builtin_convertvector(scaled, Wide)) >> 31, V);
#endif
}

// Safe widening 64-bit growth step: no i32 overflow UB on u * 32768 or x + delta
// for any bounded x in [0, 8Q] and any i32 u; bit-exact with scalar clamp<i64>.
static inline V step(V x, V u, V limit) {
#if defined(__aarch64__) && !defined(M7_PORTABLE_GROWTH)
    int64x2_t p0 = vmull_s32(vget_low_s32(x), vget_low_s32(u));
    int64x2_t p1 = vmull_high_s32(x, u);
    int32x4_t delta = vqshrn_high_n_s64(vqshrn_n_s64(p0, 16), p1, 16);
    int32x4_t y = vqaddq_s32(x, delta);
    return vminq_s32(vmaxq_s32(y, vdupq_n_s32(0)), limit);
#else
    const Wide wx = __builtin_convertvector(x, Wide);
    const Wide prod = wx * __builtin_convertvector(u, Wide);
    const Wide y = wx + (prod >> 16);
    const Wide lo = __builtin_elementwise_max(y, Wide{});
    const Wide hi = __builtin_elementwise_min(lo, __builtin_convertvector(limit, Wide));
    return __builtin_convertvector(hi, V);
#endif
}

// Capacity 2Q except at multiples of 11, which remain zero.
constexpr i32 k3[14] = {0, 2*Q, 2*Q, 2*Q, 2*Q, 2*Q, 2*Q, 2*Q, 2*Q, 2*Q, 2*Q, 0, 2*Q, 2*Q};
template<int N, bool audit>
static inline void aggregate(const Bank& in, Bank& out, int h, int mod11, int* visits) {
    if constexpr (audit) {
        check(*visits == h);
        *visits += N;
    }
    const V p = load<N>(in.total[0]+h), m = load<N>(in.total[1]+h);
    const V t = load<N>(in.total[2]+h), a = load<N>(in.total[3]+h);
    const V up = Q/2  - shifted(p, V(10922 * 16384)) + shifted(m, V(-971 * 32768));
    const V um = -Q/4 + ((m + 12) >> 4) + shifted(p, V(243 * 32768)) + shifted(t, V(-333 * 32768));
    const V ut = Q/8  - shifted(t, V(21845 * 4096)) + shifted(m, V(147 * 32768)) + shifted(a, V(-129 * 32768));
    const V ua = -Q/16 + ((a + 30) >> 5) + shifted(t, V(151 * 32768));
    store<N>(out.total[0]+h, step(p, up, V(6*Q)));
    store<N>(out.total[1]+h, step(m, um, V(4*Q)));
    store<N>(out.total[2]+h, step(t, ut, V(3*Q)));
    store<N>(out.total[3]+h, step(a, ua, load<N>(k3 + mod11)));
}

template<int N, bool audit>
static inline void orchard(const Bank& in, Bank& out, int k, int* visits) {
    if constexpr (audit) {
        check(*visits == first+k);
        *visits += N;
    }
    const int h = first+k;
    const V p = load<N>(in.total[0]+h), m = load<N>(in.total[1]+h);
    const V t = load<N>(in.total[2]+h), a = load<N>(in.total[3]+h);
    V pollinated{};
    for (int j = 0; j < N; ++j) pollinated[j] = in.detail[k+j].flags >> 7;
    store<N>(out.total[0]+h, grow(p, pollinated));
    store<N>(out.total[1]+h, grow(m, (p < 4 * Q) ? -1 : ((m < 3 * Q) ? 1 : 0)));
    store<N>(out.total[2]+h, t);
    store<N>(out.total[3]+h, a);
}

// A zero mass has zero gain for this pinned, bounded, multiplicative profile.
// The three empty columns still have authoritative output in every occupied chunk.
template<int N, bool audit> static inline void producer(const Bank& in, Bank& out, int h, int* visits) {
    if constexpr (audit) {
        check(*visits == h);
        *visits += N;
    }
    const V p = load<N>(in.total[0]+h);
    const V up = Q/2 - shifted(p, V(10922 * 16384));
    store<N>(out.total[0]+h, step(p, up, V(6*Q)));
    for (int lane=1; lane<4; ++lane) store<N>(out.total[lane]+h, V{});
}

template<int N, bool audit>
static inline bool sparseSpan(const Bank& in, Bank& out, int h, int* visits,
                              const uint64_t* nonEmpty = nullptr) {
    static_assert(N == 22 || N == 32);
    if (nonEmpty != nullptr) {
        constexpr uint64_t spanBits = (N == 32) ? 0xFFFFFFFFull : ((1ull << 22) - 1ull);
        if ((nonEmpty[h >> 6] & (spanBits << (h & 63))) != 0) return false;
    } else {
        const auto& x = in.total;
        if ((x[1][h] | x[2][h] | x[3][h]) != 0) return false;
        if ((x[1][h + N - 1] | x[2][h + N - 1] | x[3][h + N - 1]) != 0) return false;
        V acc{};
        int k = h;
        if constexpr (N % 4 == 2) {
            acc |= load<2>(x[1] + k) | load<2>(x[2] + k) | load<2>(x[3] + k);
            k += 2;
        }
        for (; k < h + N; k += 4)
            acc |= load<4>(x[1] + k) | load<4>(x[2] + k) | load<4>(x[3] + k);
        if ((acc[0] | acc[1] | acc[2] | acc[3]) != 0) return false;
    }
    if constexpr (N%4 == 2) producer<2,audit>(in, out, h, visits);
    for (int k=h+N%4; k<h+N; k+=4) producer<4,audit>(in,out,k,visits);
    return true;
}

template<bool audit = false, int width = 32, bool sparse = false>
JOB void vectorChunk(const Bank& opening, const Bank& prepared,
                     Bank& dst, int start, int* visits = nullptr,
                     const uint64_t* nonEmpty = nullptr) {
    static_assert(first == 128 && count == 10);
    static_assert(width == 32 || width == 64 || width == 128);
    int h = start;
    if (start == first) {
        orchard<4, audit>(prepared, dst, 0, visits);
        orchard<4, audit>(prepared, dst, 4, visits);
        orchard<2, audit>(prepared, dst, 8, visits);
        h += count;
        if constexpr (sparse) {
            static_assert(width == 32);
            if (sparseSpan<22,audit>(opening,dst,h,visits,nonEmpty)) return;
        }
        aggregate<2, audit>(opening, dst, h, h % 11, visits);
        h += 2;
    } else if constexpr (sparse) {
        if (sparseSpan<32,audit>(opening,dst,h,visits,nonEmpty)) return;
    }
    int mod11 = h % 11;
    for (; h + 8 <= start + width; h += 8) {
        int m1 = mod11 + 4;
        if (m1 >= 11) m1 -= 11;
        aggregate<4, audit>(opening, dst, h, mod11, visits);
        aggregate<4, audit>(opening, dst, h + 4, m1, visits);
        mod11 = m1 + 4;
        if (mod11 >= 11) mod11 -= 11;
    }
    for (; h < start + width; h += 4) {
        aggregate<4, audit>(opening, dst, h, mod11, visits);
        mod11 += 4;
        if (mod11 >= 11) mod11 -= 11;
    }
}

// This entry has no interruption point between the two four-row operations.
JOB void prepareEight(const Bank& in, Bank& out) {
    for (int k : {0,4}) {
        V p = load<4>(&in.total[0][first+k]), m = load<4>(&in.total[1][first+k]);
        materialize<4,false>(in, out, k, verdict<4>(in, k, p, m), p, m);
    }
}

template<bool packet, bool wide = false> static void stage(Work& w) {
    if constexpr (wide) {
        prepareEight(w.frozen, w.draft);
        canonical<2>(w.frozen, w.draft, 8);
    } else if constexpr (packet) {
        canonical<4>(w.frozen, w.draft, 0);
        canonical<4>(w.frozen, w.draft, 4);
        canonical<2>(w.frozen, w.draft, 8);
    } else for (int k = 0; k < count; ++k) prepare(w.frozen, w.draft, k);
    w.ready = 1023;
}

// The generic scalar share calculation is from bloom.cpp. Both implementations
// consume BS1b's y, with no additional biological step in the detail fold.
template<int N> JOB void apportion(const Bank& frozen, const Bank& staged, const Bank& grown,
                                   Bank& out, int start) {
    for (int k = start; k < start+N; ++k) {
        for (int i = 0; i < 4; ++i) {
            i32 x = frozen.total[i][first+k], y = grown.total[i][first+k];
            auto& lane = out.detail[k].lane[i];
            if constexpr (N == 1) {
                i32 fa = staged.detail[k].lane[i].fa, delta = std::abs(y-x);
                i32 share = fa == x ? delta : delta && fa ? i64(delta)*fa/x : 0;
                lane = y < x ? Cohort{0,0,fa-share} : Cohort{delta-share,share,fa};
            } else {
                i32 adult = std::min(x,y);
                lane = {0,y-adult,adult};
            }
        }
    }
}

template<bool packet, bool wide = false> static void refine(Work& w, const Bank& staged, const Bank& grown) {
    if constexpr (wide) {
        apportion<8>(w.frozen, staged, grown, w.draft, 0);
        apportion<2>(w.frozen, staged, grown, w.draft, 8);
    } else if constexpr (packet) {
        apportion<4>(w.frozen, staged, grown, w.draft, 0);
        apportion<4>(w.frozen, staged, grown, w.draft, 4);
        apportion<2>(w.frozen, staged, grown, w.draft, 8);
    } else for (int k = 0; k < count; ++k) apportion<1>(w.frozen, staged, grown, w.draft, k);
    w.ready = 1023;
}

JOB void settle(const Bank& grown, i32 pinned, bool permit, Output& out) {
    // Route 9, 128 -> 129. Apply a current veto after growth. No stock orders.
    constexpr i32 territory[] = {Q,4*Q,8*Q};
    const auto& a = grown.detail[0];
    const auto& b = grown.detail[1];
    const unsigned ca = a.flags & 3u;
    const unsigned cb = b.flags & 3u;
    check(ca < 3u && cb < 3u);
    i32 excess = a.lane[0].fa - territory[ca];
    i32 room = std::min(territory[cb]-b.lane[0].fa, cap-grown.total[0][129]);
    i32 n = permit ? std::max(0, std::min({pinned, excess, room})) : 0;
    std::memcpy(&out.result, &grown, openingBytes);
    std::memcpy(out.result.crates, grown.crates, count);
    out.result.total[0][128] -= n;
    out.result.total[0][129] += n;
    out.result.detail[0].lane[0].fa -= n;
    out.result.detail[1].lane[0].fa += n;
    out.moved = n;
}

static void emit(const void* src, size_t n) { check(std::fwrite(src, 1, n, stdout) == n); }
template<bool direct, bool packet, bool dump = false, bool original = false, bool simd = false,
         int width = 32, bool wide = false, bool sparse = false>
JOB void replay(Case& test) {
    static_assert((simd || width == 32) && (packet || !wide));
    Work& w = test.work;
    if constexpr (dump) std::memset(&w.draft, 0xff, sizeof(w.draft));
    freeze<sparse>(test.input, w);
    check(eligible(w.frozen));
    if constexpr (original) check(readOriginal(test.original, test.pin, w.out));
    else check(readGroups<direct>(test.input.source, test.bound, w.out));
    int visits = 0;
    const uint64_t* maskPtr = sparse ? w.nonEmpty : nullptr;
    for (int k = 0; k < 128; k += width) {
        if constexpr (simd) vectorChunk<dump,width,sparse>(w.frozen, w.draft, w.draft, k, &visits, maskPtr);
        else nativeChunk<dump>(w.frozen, w.draft, w.draft, k, &visits);
    }
    stage<packet,wide>(w);
    if constexpr (dump) {
        emit(w.out.groups, sizeof(w.out.groups));
        emit(&w.draft, outputBytes);
    }
    check(w.ready == 1023);
    w.ready = 0;
    for (int k = 128; k < 256; k += width) {
        if constexpr (simd) vectorChunk<dump,width,sparse>(w.frozen, w.draft, w.draft, k, &visits, maskPtr);
        else nativeChunk<dump>(w.frozen, w.draft, w.draft, k, &visits);
    }
    if constexpr (dump) check(visits == 256);
    refine<packet,wide>(w, w.draft, w.draft);
    if constexpr (dump) emit(&w.draft, outputBytes);
    check(w.ready == 1023);
    settle(w.draft, w.request, test.permit, w.out);
    if constexpr (dump) {
        emit(&w.out.result, outputBytes);
        emit(&w.out.moved, sizeof(w.out.moved));
    }
}

// Same twenty numeric searches in every width control. No ORD1 or ordered-scan saving.
template<bool dump> constexpr auto widths() {
    return std::array<void (*)(Case&),7>{
        replay<false,false,dump>,
        replay<false,true,dump,false,true,32>,  replay<false,true,dump,false,true,32,true>,
        replay<false,true,dump,false,true,64>,  replay<false,true,dump,false,true,64,true>,
        replay<false,true,dump,false,true,128>, replay<false,true,dump,false,true,128,true>};
}

// Identical numeric searches, native width, stage and fold within each pair.
template<bool dump> constexpr auto emptyColumns() {
    return std::array<void (*)(Case&),4>{
        replay<false,false,dump,false,true>, replay<false,false,dump,false,true,32,false,true>,
        replay<false,true,dump,false,true>,  replay<false,true,dump,false,true,32,false,true>};
}

template<bool sparse = false>
static void measureWidths(Case& t) {
    constexpr int calls = 1024, rounds = 101;
    constexpr auto arms = [] {
        if constexpr (sparse) return emptyColumns<false>();
        else return widths<false>();
    }();
    std::array<int,arms.size()> order{};
    for (size_t i = 0; i < order.size(); ++i) order[i] = i;
    std::mt19937 random(5349);
    for (int r = 0; r < rounds; ++r) {
        std::shuffle(order.begin(), order.end(), random);
        for (int i : order) {
            auto fn = arms[i];
            for (int j = 0; j < 32; ++j) { fn(t); asm volatile("" ::: "memory"); }
            auto start = std::chrono::steady_clock::now();
            for (int j = 0; j < calls; ++j) { fn(t); asm volatile("" ::: "memory"); }
            auto elapsed = std::chrono::steady_clock::now() - start;
            std::printf("%d %d %.4f\n", r, i, std::chrono::duration<double,std::nano>(elapsed).count()/calls);
        }
    }
}

// Keep immutable phase inputs only for isolated measurements. The complete
// replays above use one in-place draft and pay both copies, guard and lookups.
enum Phase { activation, copy, guardRows, linearRead, ordRead, originalRead, firstHalf, prep1, prep442,
             secondHalf, fold1, fold442, publish, scalar, boundScalar, boundPacket, originalPacket,
             vFirst, vSecond, vLinear, vOrdinal, vExact, phaseCount };
constexpr const char* labels[] = {"activate-ORD1", "freeze-copy", "eligibility", "directory-20",
    "ORD1-20", "exact-5x4", "BS1a", "prepare-scalar", "prepare-442", "BS1b", "fold-scalar", "fold-442",
    "route-and-copy", "scalar-directory", "scalar-ORD1", "442-ORD1", "442-exact-5x4",
    "simd-BS1a", "simd-BS1b", "simd-scalar", "simd-442-ORD1", "simd-442-exact"};

static void benchmark(Case& test) {
    auto& w = test.work;
    replay<true, true>(test);
    const Bank grown = w.draft;
    stage<true>(w);
    const Bank staged = w.draft;
    Binding scratch{};
    constexpr int rounds = 31, calls = 1024;
    double ns[phaseCount][rounds];
    std::array<int, phaseCount> order;
    for (int j=0; j<phaseCount; ++j) order[j] = j;
    std::mt19937 random(44128);
    for (int r=0; r<rounds; ++r) {
        std::shuffle(order.begin(), order.end(), random);
        for (int j : order) {
            auto measurePhase = [&](auto fn) {
                for (int i=0; i<64; ++i) { fn(); asm volatile("" ::: "memory"); }
                auto start = std::chrono::steady_clock::now();
                for (int i=0; i<calls; ++i) { fn(); asm volatile("" ::: "memory"); }
                auto elapsed = std::chrono::steady_clock::now() - start;
                ns[j][r] = std::chrono::duration<double,std::nano>(elapsed).count()/calls;
            };
            switch (j) {
                case activation: measurePhase([&]{check(activate(test.input, scratch));}); break;
                case copy: measurePhase([&]{freeze(test.input, w);}); break;
                case guardRows: measurePhase([&]{check(eligible(w.frozen));}); break;
                case linearRead: measurePhase([&]{check(readGroups<false>(test.input.source,test.bound,w.out));}); break;
                case ordRead: measurePhase([&]{check(readGroups<true>(test.input.source,test.bound,w.out));}); break;
                case originalRead: measurePhase([&]{check(readOriginal(test.original,test.pin,w.out));}); break;
                case firstHalf: measurePhase([&]{
                    for (int k=0; k<128; k+=32) nativeChunk(w.frozen, staged, w.draft, k);
                }); break;
                case prep1: measurePhase([&]{stage<false>(w);}); break;
                case prep442: measurePhase([&]{stage<true>(w);}); break;
                case secondHalf: measurePhase([&]{
                    for (int k=128; k<256; k+=32) nativeChunk(w.frozen, staged, w.draft, k);
                }); break;
                case fold1: measurePhase([&]{refine<false>(w, staged, grown);}); break;
                case fold442: measurePhase([&]{refine<true>(w, staged, grown);}); break;
                case publish: measurePhase([&]{settle(grown,w.request,test.permit,w.out);}); break;
                case vFirst: measurePhase([&]{
                    for (int k=0; k<128; k+=32) vectorChunk(w.frozen, staged, w.draft, k);
                }); break;
                case vSecond: measurePhase([&]{
                    for (int k=128; k<256; k+=32) vectorChunk(w.frozen, staged, w.draft, k);
                }); break;
                case vLinear: measurePhase([&]{replay<false,false,false,false,true>(test);}); break;
                case vOrdinal: measurePhase([&]{replay<true,true,false,false,true>(test);}); break;
                case vExact: measurePhase([&]{replay<false,true,false,true,true>(test);}); break;
                case scalar: measurePhase([&]{replay<false,false>(test);}); break;
                case boundScalar: measurePhase([&]{replay<true,false>(test);}); break;
                case boundPacket: measurePhase([&]{replay<true,true>(test);}); break;
                case originalPacket: measurePhase([&]{replay<false,true,false,true>(test);}); break;
            }
        }
    }
    std::printf("%d shuffled rounds x %d calls, 64 warmups, ns per phase or complete replay\n", rounds, calls);
    std::puts("phase                median       p95       max");
    for (int j=0; j<phaseCount; ++j) {
        auto& t = ns[j];
        std::sort(std::begin(t), std::end(t));
        std::printf("%-17s %9.3f %9.3f %9.3f\n", labels[j], t[rounds/2], t[(95*rounds-1)/100], t[rounds-1]);
    }
}

// Compare every allowed individual mass in each ordinary lane, then
// random independent masses. This does not exhaust the joint domain.
static void stress(std::mt19937& rng) {
    constexpr int sweep = cap / 128 + 1;
    constexpr int edges[] = {0,1,2,3,4,15,16,17,Q-1,Q,3*Q-1,3*Q,4*Q-1,4*Q,cap-1,cap};
    for (int n = 0; n < sweep + 1024; ++n) {
        Bank opening{}, staged{};
        for (int h = 0; h < 256; ++h) {
            for (int lane = 0; lane < 4; ++lane) {
                int x = (n*128 + h + lane*19439) % (cap+1);
                if (n >= sweep) x = n&1 ? edges[rng()%16] : int(rng()%(cap+1));
                opening.total[lane][h] = x;
                staged.total[lane][h] = n&1 ? edges[rng()%16] : int(rng()%(cap+1));
            }
        }
        for (auto& row : staged.detail) row.flags = (rng() & 128) | rng()%3;
        Bank scalar = staged, alias = staged, separate;
        std::memset(&separate, 0xff, sizeof(separate));
        int visits = 0;
        for (int k = 0; k < 256; k += 32) {
            nativeChunk(opening, scalar, scalar, k);
            vectorChunk<true>(opening, alias, alias, k, &visits);
            vectorChunk(opening, staged, separate, k);
            check(!std::memcmp(&scalar, &alias, outputBytes));
            for (int i = 0; i < 4; ++i) {
                check(!std::memcmp(&scalar.total[i][k], &separate.total[i][k], 32*sizeof(i32)));
            }
        }
        check(visits == 256);
    }
    // Verify step() has no i32 signed overflow UB when |u| >= 65536 (would overflow u * 32768).
    {
        const V vx = {0, 1, 100, cap};
        const V vu = {100000, 65536, -65536, -100000};
        const V vl = {6*Q, 4*Q, 3*Q, 2*Q};
        const V vy = step(vx, vu, vl);
        for (int i = 0; i < 4; ++i) {
            const i32 ref = std::clamp<i64>(i64(vx[i]) + mul(vx[i], vu[i]), 0, vl[i]);
            check(vy[i] == ref);
        }
    }
}

// All bounded producer masses appear in the 128 ordinary first-half rows.
// Then try one raw unit at every location of each independently guarded lane.
// The ten orchard rows are outside the ordinary specialization.
static void sparseStress() {
    constexpr int sweep = cap/128 + 1;
    for (int n = 0; n < sweep + 3*256; ++n) {
        Bank opening{}, staged{};
        for (int h = 0; h < 256; ++h)
            opening.total[0][h] = (n*128 + h) % (cap+1);
        if (n >= sweep) opening.total[1+(n-sweep)/256][(n-sweep)%256] = 1;
        for (int k = 0; k < count; ++k) {
            staged.total[0][first+k] = 4*Q;
            staged.total[1][first+k] = Q;
            staged.detail[k].flags = 128;
        }
        uint64_t nonEmpty[4]{};
        buildNonEmptyMask(opening, nonEmpty);
        Bank scalar = staged, alias = staged, separate;
        std::memset(&separate, 0xff, sizeof(separate));
        int visits = 0;
        for (int k = 0; k < 256; k += 32) {
            // A nonzero at a zero-capacity cell may produce identical output.
            // Test both the direct fallback and the u64[4] bitmask fast path.
            const int begin = k == first ? k+count : k;
            const int veto = n < sweep ? -1 : (n-sweep)%256;
            const bool accepted = k == first
                ? sparseSpan<22,false>(opening,separate,begin,nullptr)
                : sparseSpan<32,false>(opening,separate,begin,nullptr);
            check(accepted == (veto < begin || veto >= k+32));
            std::memset(&separate, 0xff, sizeof(separate));
            const bool acceptedMask = k == first
                ? sparseSpan<22,false>(opening,separate,begin,nullptr,nonEmpty)
                : sparseSpan<32,false>(opening,separate,begin,nullptr,nonEmpty);
            check(acceptedMask == accepted);
            // The direct branch test wrote into separate. Poison it again
            // so it cannot hide a missing store in the actual dispatch.
            std::memset(&separate, 0xff, sizeof(separate));
            nativeChunk(opening, scalar, scalar, k);
            vectorChunk<true,32,true>(opening, alias, alias, k, &visits, nonEmpty);
            vectorChunk<false,32,true>(opening, staged, separate, k, nullptr, nonEmpty);
            check(!std::memcmp(&scalar, &alias, outputBytes));
            for (int lane = 0; lane < 4; ++lane)
                check(!std::memcmp(&scalar.total[lane][k], &separate.total[lane][k], 32*sizeof(i32)));
        }
        check(visits == 256);
    }
}

static void controls(Case& t) {
    replay<false,false>(t);
    const Output reference = t.work.out;
    auto same = [&] {
        checkBank(t.work.out.result, reference.result);
        check(t.work.out.moved == reference.moved);
        check(!std::memcmp(t.work.out.groups, reference.groups, sizeof(reference.groups)));
    };
    replay<true,false>(t);
    same();
    replay<true,true>(t);
    same();
    replay<false,true,false,true>(t);
    same();
    replay<false,false,false,false,true>(t);
    same();
    replay<true,true,false,false,true>(t);
    same();
    replay<false,true,false,true,true>(t);
    same();
    Original clone = t.original;
    check(!readOriginal(clone, t.pin, t.work.out));
    ++t.original.id.epoch;
    check(!readOriginal(t.original, t.pin, t.work.out));
    --t.original.id.epoch;
    auto changed = t.input;
    check(!readGroups<true>(changed.source, t.bound, t.work.out));
    ++t.input.source.id.epoch;
    check(!readGroups<true>(t.input.source, t.bound, t.work.out));
    --t.input.source.id.epoch;
    Binding candidate{};
    changed.cooked.slot[19][31] ^= 1;
    check(!activate(changed, candidate));
    changed = t.input;
    changed.source.directory[19].ordinal = changed.source.directory[0].ordinal;
    check(!activate(changed, candidate));
    auto bad = t.input.opening;
    ++bad.detail[9].due;
    check(!eligible(bad));
    bad = t.input.opening;
    ++bad.detail[9].lane[3].oy;
    check(!eligible(bad));
}

static bool receive(Case& t, bool exactOnly = false) {
    auto& in = t.input;
    auto& id = exactOnly ? t.original.id : in.source.id;
    size_t bytes = std::fread(&id, 1, sizeof(Identity), stdin);
    if (!bytes && std::feof(stdin)) return false;
    check(bytes == sizeof(Identity));
    auto take = [](void* dst, size_t n){check(std::fread(dst, 1, n, stdin) == n);};
    if (!exactOnly) {
        take(in.source.directory, sizeof(in.source.directory));
        take(in.source.data, sizeof(in.source.data));
        take(&in.cooked, sizeof(in.cooked));
        check(activate(in, t.bound));
    }
    take(&in.opening, openingBytes);
    for (const auto& lane : in.opening.total) for (i32 x : lane) check(x >= 0 && x <= cap);
    if (!exactOnly) take(&t.original.id, sizeof(Identity));
    take(t.original.directory, sizeof(t.original.directory));
    take(t.original.data, sizeof(t.original.data));
    t.pin = {&t.original, t.original.id};
    return true;
}
} // namespace mixed

int main(int argc, char** argv) {
    using namespace mixed;
    Case t;
    if (argc == 2 && !std::strcmp(argv[1], "--exact-dump")) {
        while (receive(t, true)) {
            const uint8_t accepted = readOriginal(t.original, t.pin, t.work.out);
            emit(&accepted, 1);
            if (accepted) for (bool permit : {false, true}) {
                t.permit = permit;
                t.work = {};
                replay<false,true,true,true>(t);
                t.work = {};
                replay<false,true,true,true,true>(t);
            }
        }
        return 0;
    }
    check(receive(t));
    if (argc == 2 && !std::strcmp(argv[1], "--sparse-check")) {
        sparseStress();
        return 0;
    }
    if (argc == 2 && !std::strcmp(argv[1], "--sparse-dump")) {
        do {
            for (bool permit : {false, true}) {
                t.permit = permit;
                for (auto fn : emptyColumns<true>()) {
                    t.work = {};
                    fn(t);
                }
            }
        } while (receive(t));
        return 0;
    }
    if (argc == 2 && !std::strcmp(argv[1], "--sparse-bench")) {
        measureWidths<true>(t);
        return 0;
    }
    if (argc == 2 && !std::strcmp(argv[1], "--width-dump")) {
        do {
            for (bool permit : {false, true}) {
                t.permit = permit;
                for (auto fn : widths<true>()) {
                    t.work = {};
                    fn(t);
                }
            }
        } while (receive(t));
        return 0;
    }
    if (argc == 2 && !std::strcmp(argv[1], "--width-bench")) {
        measureWidths(t);
        return 0;
    }
    if (argc == 2 && !std::strcmp(argv[1], "--dump")) {
        do {
            for (bool permit : {false, true}) {
                t.permit = permit;
                t.work = {};
                replay<false,false,true>(t);
                t.work = {};
                replay<true,false,true>(t);
                t.work = {};
                replay<true,true,true>(t);
                t.work = {};
                replay<false,false,true,false,true>(t);
                t.work = {};
                replay<true,true,true,false,true>(t);
            }
        } while (receive(t));
        return 0;
    }
    controls(t);
    if (argc == 2 && !std::strcmp(argv[1], "--check")) {
        // Keep the included preparation kernels' independent regression.
        std::mt19937 rng(4405);
        Trial original;
        seed(original, rng, 0);
        verify(original, 0);
        checkLeases(original);
        independent(original);
        stress(rng);
        return 0;
    }
    check(argc == 1);
    benchmark(t);
}
