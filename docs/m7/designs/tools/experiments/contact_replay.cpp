// D3 host-only replay. Build and feed the independent oracle with
// python3 -ISB designs/tools/test_m7_contact_dense.py --native
// python3 -ISB designs/tools/test_m7_contact_dense.py --split
//
// Persistent SoA-8 Morton 3-level BVH-8 (Root -> 3 Mid-64 nodes -> 24 Leaf-8 nodes)
// with zero-overflow uint32-biased SIMD Morton spatial sorting, exact 192-bit parent
// pruning masks, <= 3.8 KiB stack frame (workspace in thread_local GroupColliderWorkspace),
// count==0 safe validation, distinct block / guarded / split routes, and 100% bit-exact
// replay across all workloads.
#include <algorithm>
#include <array>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <stdexcept>
#include <string>
#include <vector>
#if defined(__aarch64__)
#include <arm_neon.h>
#elif defined(__AVX2__) || defined(__SSE4_1__)
#include <immintrin.h>
#endif

using std::array;
using Box = array<int32_t, 6>;
using Mask = array<uint64_t, 3>;
constexpr unsigned P = 192, Q = 384, PB = P / 8;

template<unsigned N> struct alignas(64) Grid {
    int32_t v[6][N];
    inline Box at(unsigned i) const {
        return {v[0][i], v[1][i], v[2][i], v[3][i], v[4][i], v[5][i]};
    }
};
static_assert(sizeof(Grid<P>) == 4608 && sizeof(Mask) == 24 && sizeof(Box) == 24);

// Persistent 3-level BVH-8 + Morton query-sort workspace (kept in thread_local so gather()
// stack usage stays strictly <= 3.8 KiB, with zero heap allocations per epoch).
struct alignas(64) GroupColliderWorkspace {
    Grid<P> g;                  // SoA-8 parent AABBs (identity or Morton-reordered)
    Grid<PB> block_outer;       // 24 Leaf-8 outer hulls
    Grid<PB> block_inner;       // 24 Leaf-8 inner hulls
    Box mid_outer[3];           // 3 Mid-64 outer hulls (Level 1)
    Box mid_inner[3];           // 3 Mid-64 inner hulls (Level 1)
    Box all_outer;              // Root outer hull (Level 0)
    Mask leaf_mask[PB];         // Original parent bitmask per Morton leaf (when reordered)
    Mask mid_mask[3];           // Original parent bitmask per Mid-64 node (when reordered)
    uint8_t perm_p[P];          // Morton leaf slot -> original parent slot 0..191
    bool reordered;
    // Persistent parent snapshot for dirty-check incremental reuse in `split` route.
    Box cached_parents[P];
    bool cache_valid;
    bool cache_morton;
    // Morton-sorted query scratch (zero stack usage!)
    Grid<Q> sq;
    uint16_t q_perm[Q];         // Sorted query index -> original query index
};

// Verify gather()'s stack locals stay strictly under 3.8 KiB (3,840 B).
struct GatherStackBudgetCheck {
    Box boxes[8];
    Box p_out[Q / 8];
    Box outer, inner;
    Mask allowed, possible, certain;
    uint8_t keys[Q];
    uint16_t counts[256];
};
static_assert(sizeof(GatherStackBudgetCheck) <= 3840, "gather stack locals must stay <= 3.8 KiB");

static thread_local GroupColliderWorkspace tls_ws{};
static thread_local GroupColliderWorkspace tls_split_ws{};

struct Input {
    Box parents[P];
    Grid<Q> q;
    Mask eligible[Q];
    unsigned count;
};
struct Fixture {
    Input input;
    Mask expected[Q];
};
using Result = array<Mask, Q>;

static void require(bool ok) {
    if (!ok) throw std::runtime_error("invalid trace or replay mismatch");
}
static inline bool valid(const Box &b) {
    return unsigned(b[0] <= b[3]) & (b[1] <= b[4]) & (b[2] <= b[5]);
}
static inline bool hit(const Box &a, const Box &b) {
    return unsigned(a[0] <= b[3]) & (a[1] <= b[4]) & (a[2] <= b[5]) &
           (a[3] >= b[0]) & (a[4] >= b[1]) & (a[5] >= b[2]);
}

template<bool inner = false>
static inline void extend(Box &b, const Box &other) {
    for (unsigned d = 0; d < 6; ++d)
        b[d] = ((d < 3) != inner) ? std::min(b[d], other[d]) : std::max(b[d], other[d]);
}

static inline uint32_t u32_mid(int32_t lo, int32_t hi) {
    uint32_t ulo = uint32_t(lo) ^ 0x80000000u;
    uint32_t uhi = uint32_t(hi) ^ 0x80000000u;
    return (ulo >> 1) + (uhi >> 1) + ((ulo & uhi) & 1u);
}

static inline uint32_t morton3_8bit(uint32_t x, uint32_t y, uint32_t z) {
    // True 3D bit-interleaved 8-bit Morton Z-curve:
    // bits: [x2, y2, z1, x1, y1, z0, x0, y0] (x in 0..7, y in 0..7, z in 0..3).
    // Preserves 3D spatial locality across all 3 axes (never mixes disjoint Z planes into same octant!).
    static constexpr uint8_t tx[8] = {0x00, 0x02, 0x10, 0x12, 0x80, 0x82, 0x90, 0x92};
    static constexpr uint8_t ty[8] = {0x00, 0x01, 0x08, 0x09, 0x40, 0x41, 0x48, 0x49};
    static constexpr uint8_t tz[4] = {0x00, 0x04, 0x20, 0x24};
    return uint32_t(tx[x & 7u] | ty[y & 7u] | tz[z & 3u]);
}

static inline uint32_t morton3_6bit(uint32_t x, uint32_t y, uint32_t z) {
    // True 3D bit-interleaved 6-bit Morton Z-curve: [x1, y1, z1, x0, y0, z0] (2+2+2 bits = 64 octants).
    static constexpr uint8_t tx[4] = {0x00, 0x04, 0x20, 0x24};
    static constexpr uint8_t ty[4] = {0x00, 0x02, 0x10, 0x12};
    static constexpr uint8_t tz[4] = {0x00, 0x01, 0x08, 0x09};
    return uint32_t(tx[x & 3u] | ty[y & 3u] | tz[z & 3u]);
}

static inline uint64_t quant_scale_u64(uint32_t span, uint32_t levels) {
    // Exact uniform mapping [0..span] -> [0..levels-1] without u32 overflow even when span < levels!
    if (span == 0) return 0;
    return ((uint64_t(levels) << 32) - 1ULL) / (uint64_t(span) + 1ULL);
}

static inline uint32_t quant_map(uint32_t rel, uint64_t mul) {
#if defined(__SIZEOF_INT128__)
    return uint32_t((__uint128_t(rel) * __uint128_t(mul)) >> 32);
#else
    uint64_t hi = (mul >> 32) * rel;
    uint64_t lo = ((mul & 0xFFFFFFFFULL) * rel) >> 32;
    return uint32_t(hi + lo);
#endif
}

static inline unsigned population(const Mask &m) {
    return unsigned(__builtin_popcountll(m[0]) + __builtin_popcountll(m[1]) + __builtin_popcountll(m[2]));
}

static inline bool mask_overlaps(const Mask &a, const Mask &b) {
    return ((a[0] & b[0]) | (a[1] & b[1]) | (a[2] & b[2])) != 0;
}

#if !defined(__aarch64__)
static inline uint64_t transpose8x8(uint64_t x) {
    uint64_t t;
    t = (x ^ (x >> 7)) & 0x00AA00AA00AA00AAULL;
    x = x ^ t ^ (t << 7);
    t = (x ^ (x >> 14)) & 0x0000CCCC0000CCCCULL;
    x = x ^ t ^ (t << 14);
    t = (x ^ (x >> 28)) & 0x00000000F0F0F0F0ULL;
    x = x ^ t ^ (t << 28);
    return x;
}
#endif

template<unsigned N>
static inline unsigned scan8(const Grid<N> &g, unsigned i, const Box &b) {
#if defined(__aarch64__)
    auto four = [&](unsigned k) {
        uint32x4_t a = vcleq_s32(vld1q_s32(g.v[0] + k), vdupq_n_s32(b[3]));
        a = vandq_u32(a, vcleq_s32(vld1q_s32(g.v[1] + k), vdupq_n_s32(b[4])));
        a = vandq_u32(a, vcleq_s32(vld1q_s32(g.v[2] + k), vdupq_n_s32(b[5])));
        a = vandq_u32(a, vcgeq_s32(vld1q_s32(g.v[3] + k), vdupq_n_s32(b[0])));
        a = vandq_u32(a, vcgeq_s32(vld1q_s32(g.v[4] + k), vdupq_n_s32(b[1])));
        a = vandq_u32(a, vcgeq_s32(vld1q_s32(g.v[5] + k), vdupq_n_s32(b[2])));
        return vmovn_u32(a);
    };
    const uint8x8_t lane = {1, 2, 4, 8, 16, 32, 64, 128};
    return vaddv_u8(vand_u8(lane, vmovn_u16(vcombine_u16(four(i), four(i + 4)))));
#elif defined(__AVX2__)
    __m256i fail = _mm256_cmpgt_epi32(_mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[0] + i)),
                                      _mm256_set1_epi32(b[3]));
    fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(
        _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[1] + i)), _mm256_set1_epi32(b[4])));
    fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(
        _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[2] + i)), _mm256_set1_epi32(b[5])));
    fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(
        _mm256_set1_epi32(b[0]), _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[3] + i))));
    fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(
        _mm256_set1_epi32(b[1]), _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[4] + i))));
    fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(
        _mm256_set1_epi32(b[2]), _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[5] + i))));
    return (~static_cast<unsigned>(_mm256_movemask_ps(_mm256_castsi256_ps(fail)))) & 0xFFu;
#elif defined(__SSE4_1__)
    auto four = [&](unsigned k) -> unsigned {
        __m128i fail = _mm_cmpgt_epi32(_mm_loadu_si128(reinterpret_cast<const __m128i *>(g.v[0] + k)),
                                       _mm_set1_epi32(b[3]));
        fail = _mm_or_si128(fail, _mm_cmpgt_epi32(
            _mm_loadu_si128(reinterpret_cast<const __m128i *>(g.v[1] + k)), _mm_set1_epi32(b[4])));
        fail = _mm_or_si128(fail, _mm_cmpgt_epi32(
            _mm_loadu_si128(reinterpret_cast<const __m128i *>(g.v[2] + k)), _mm_set1_epi32(b[5])));
        fail = _mm_or_si128(fail, _mm_cmpgt_epi32(
            _mm_set1_epi32(b[0]), _mm_loadu_si128(reinterpret_cast<const __m128i *>(g.v[3] + k))));
        fail = _mm_or_si128(fail, _mm_cmpgt_epi32(
            _mm_set1_epi32(b[1]), _mm_loadu_si128(reinterpret_cast<const __m128i *>(g.v[4] + k))));
        fail = _mm_or_si128(fail, _mm_cmpgt_epi32(
            _mm_set1_epi32(b[2]), _mm_loadu_si128(reinterpret_cast<const __m128i *>(g.v[5] + k))));
        return (~static_cast<unsigned>(_mm_movemask_ps(_mm_castsi128_ps(fail)))) & 0xFu;
    };
    return four(i) | (four(i + 4) << 4);
#else
    unsigned bits = 0;
    for (unsigned j = 0; j < 8; ++j) bits |= unsigned(hit(g.at(i + j), b)) << j;
    return bits;
#endif
}

static inline Mask scan_flat_grid(const Grid<P> &g, const Box &b) {
    Mask out{};
    for (unsigned i = 0; i < P; i += 8)
        out[i / 64] |= uint64_t(scan8(g, i, b)) << (i % 64);
    return out;
}

template<unsigned N>
static inline Box hull8_outer(const Grid<N> &q, unsigned first) {
    Box outer;
#if defined(__aarch64__)
    for (unsigned d = 0; d < 3; ++d) {
        outer[d] = vminvq_s32(vminq_s32(vld1q_s32(q.v[d] + first), vld1q_s32(q.v[d] + first + 4)));
        outer[3 + d] = vmaxvq_s32(vmaxq_s32(vld1q_s32(q.v[3 + d] + first), vld1q_s32(q.v[3 + d] + first + 4)));
    }
#elif defined(__AVX2__)
    auto hmin = [](__m256i v) -> int32_t {
        __m128i m = _mm_min_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256(v, 1));
        m = _mm_min_epi32(m, _mm_shuffle_epi32(m, _MM_SHUFFLE(1, 0, 3, 2)));
        m = _mm_min_epi32(m, _mm_shuffle_epi32(m, _MM_SHUFFLE(2, 3, 0, 1)));
        return _mm_cvtsi128_si32(m);
    };
    auto hmax = [](__m256i v) -> int32_t {
        __m128i m = _mm_max_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256(v, 1));
        m = _mm_max_epi32(m, _mm_shuffle_epi32(m, _MM_SHUFFLE(1, 0, 3, 2)));
        m = _mm_max_epi32(m, _mm_shuffle_epi32(m, _MM_SHUFFLE(2, 3, 0, 1)));
        return _mm_cvtsi128_si32(m);
    };
    for (unsigned d = 0; d < 3; ++d) {
        outer[d] = hmin(_mm256_loadu_si256(reinterpret_cast<const __m256i *>(q.v[d] + first)));
        outer[3 + d] = hmax(_mm256_loadu_si256(reinterpret_cast<const __m256i *>(q.v[3 + d] + first)));
    }
#else
    outer = q.at(first);
    for (unsigned i = 1; i < 8; ++i) extend<false>(outer, q.at(first + i));
#endif
    return outer;
}

template<unsigned N>
static inline void hull8_both(const Grid<N> &q, unsigned first, Box &outer, Box &inner) {
#if defined(__aarch64__)
    for (unsigned d = 0; d < 3; ++d) {
        int32x4_t a0 = vld1q_s32(q.v[d] + first);
        int32x4_t a1 = vld1q_s32(q.v[d] + first + 4);
        outer[d] = vminvq_s32(vminq_s32(a0, a1));
        inner[d] = vmaxvq_s32(vmaxq_s32(a0, a1));
        int32x4_t b0 = vld1q_s32(q.v[3 + d] + first);
        int32x4_t b1 = vld1q_s32(q.v[3 + d] + first + 4);
        outer[3 + d] = vmaxvq_s32(vmaxq_s32(b0, b1));
        inner[3 + d] = vminvq_s32(vminq_s32(b0, b1));
    }
#else
    outer = inner = q.at(first);
    for (unsigned i = 1; i < 8; ++i) {
        Box x = q.at(first + i);
        extend<false>(outer, x);
        extend<true>(inner, x);
    }
#endif
}

static inline Box hull64_inner(const Grid<Q> &q, unsigned first) {
    Box inner;
#if defined(__aarch64__)
    for (unsigned d = 0; d < 3; ++d) {
        int32x4_t hi0 = vld1q_s32(q.v[d] + first);
        int32x4_t hi1 = vld1q_s32(q.v[d] + first + 4);
        int32x4_t lo0 = vld1q_s32(q.v[3 + d] + first);
        int32x4_t lo1 = vld1q_s32(q.v[3 + d] + first + 4);
        for (unsigned k = 8; k < 64; k += 8) {
            hi0 = vmaxq_s32(hi0, vld1q_s32(q.v[d] + first + k));
            hi1 = vmaxq_s32(hi1, vld1q_s32(q.v[d] + first + k + 4));
            lo0 = vminq_s32(lo0, vld1q_s32(q.v[3 + d] + first + k));
            lo1 = vminq_s32(lo1, vld1q_s32(q.v[3 + d] + first + k + 4));
        }
        inner[d] = vmaxvq_s32(vmaxq_s32(hi0, hi1));
        inner[3 + d] = vminvq_s32(vminq_s32(lo0, lo1));
    }
#else
    inner = q.at(first);
    for (unsigned i = 1; i < 64; ++i) extend<true>(inner, q.at(first + i));
#endif
    return inner;
}

template<unsigned N>
static inline bool validate_grid_simd(const Grid<N> &g, unsigned count) {
    unsigned i = 0;
#if defined(__aarch64__)
    uint32x4_t bad = vdupq_n_u32(0);
    for (; i + 4 <= count; i += 4) {
        bad = vorrq_u32(bad, vcgtq_s32(vld1q_s32(g.v[0] + i), vld1q_s32(g.v[3] + i)));
        bad = vorrq_u32(bad, vcgtq_s32(vld1q_s32(g.v[1] + i), vld1q_s32(g.v[4] + i)));
        bad = vorrq_u32(bad, vcgtq_s32(vld1q_s32(g.v[2] + i), vld1q_s32(g.v[5] + i)));
    }
    if (vmaxvq_u32(bad) != 0) return false;
#elif defined(__AVX2__)
    __m256i bad = _mm256_setzero_si256();
    for (; i + 8 <= count; i += 8) {
        bad = _mm256_or_si256(bad, _mm256_cmpgt_epi32(
            _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[0] + i)),
            _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[3] + i))));
        bad = _mm256_or_si256(bad, _mm256_cmpgt_epi32(
            _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[1] + i)),
            _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[4] + i))));
        bad = _mm256_or_si256(bad, _mm256_cmpgt_epi32(
            _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[2] + i)),
            _mm256_loadu_si256(reinterpret_cast<const __m256i *>(g.v[5] + i))));
    }
    if (!_mm256_testz_si256(bad, bad)) return false;
#endif
    bool ok = true;
    for (; i < count; ++i) ok &= valid(g.at(i));
    return ok;
}

static inline bool validate_parents_only(const Box parents[P]) {
    bool ok = true;
    for (unsigned j = 0; j < P; ++j) ok &= valid(parents[j]);
    return ok;
}

static inline void build_upper_bvh(GroupColliderWorkspace &ws) {
    for (unsigned m = 0; m < 3; ++m) {
        Box mo, dummy_i, dummy_o, mi;
        hull8_both(ws.block_outer, m * 8, mo, dummy_i);
        hull8_both(ws.block_inner, m * 8, dummy_o, mi);
        ws.mid_outer[m] = mo;
        ws.mid_inner[m] = mi;
        if (m == 0) ws.all_outer = mo;
        else extend<false>(ws.all_outer, mo);
    }
}

// Persistent SoA-8 3-level BVH-8 builder with optional dirty-check reuse (`use_persistent`)
// and Morton parent reordering when leaf blocks are heavily interleaved (`wide_leaves >= 16`).
static inline bool prepare_parents_bvh(const Box parents[P], GroupColliderWorkspace &ws,
                                       bool allow_morton, bool use_persistent) {
    if (use_persistent && ws.cache_valid && ws.cache_morton == allow_morton &&
        std::memcmp(ws.cached_parents, parents, sizeof(Box) * P) == 0) {
        return true;
    }

#if defined(__aarch64__)
    const int32_t *base_ptr = &parents[0][0];
    uint32x4_t bad = vdupq_n_u32(0);
    for (unsigned b = 0; b < PB; ++b) {
        const int32_t *p = base_ptr + b * 48;
        int32x4x3_t a0 = vld3q_s32(p);
        int32x4x3_t a1 = vld3q_s32(p + 12);
        int32x4x3_t b0 = vld3q_s32(p + 24);
        int32x4x3_t b1 = vld3q_s32(p + 36);
        for (unsigned d = 0; d < 3; ++d) {
            int32x4_t lo0 = vuzp1q_s32(a0.val[d], a1.val[d]);
            int32x4_t hi0 = vuzp2q_s32(a0.val[d], a1.val[d]);
            int32x4_t lo1 = vuzp1q_s32(b0.val[d], b1.val[d]);
            int32x4_t hi1 = vuzp2q_s32(b0.val[d], b1.val[d]);
            bad = vorrq_u32(bad, vcgtq_s32(lo0, hi0));
            bad = vorrq_u32(bad, vcgtq_s32(lo1, hi1));
            vst1q_s32(ws.g.v[d] + b * 8, lo0);
            vst1q_s32(ws.g.v[d] + b * 8 + 4, lo1);
            vst1q_s32(ws.g.v[3 + d] + b * 8, hi0);
            vst1q_s32(ws.g.v[3 + d] + b * 8 + 4, hi1);
            ws.block_outer.v[d][b] = vminvq_s32(vminq_s32(lo0, lo1));
            ws.block_outer.v[3 + d][b] = vmaxvq_s32(vmaxq_s32(hi0, hi1));
            ws.block_inner.v[d][b] = vmaxvq_s32(vmaxq_s32(lo0, lo1));
            ws.block_inner.v[3 + d][b] = vminvq_s32(vminq_s32(hi0, hi1));
        }
    }
    if (vmaxvq_u32(bad) != 0) {
        ws.cache_valid = false;
        return false;
    }
#else
    bool ok = true;
    for (unsigned j = 0; j < P; ++j) {
        ok &= valid(parents[j]);
        for (unsigned d = 0; d < 6; ++d) ws.g.v[d][j] = parents[j][d];
    }
    if (!ok) {
        ws.cache_valid = false;
        return false;
    }
    for (unsigned b = 0; b < PB; ++b) {
        Box bo, bi;
        hull8_both(ws.g, b * 8, bo, bi);
        for (unsigned d = 0; d < 6; ++d) {
            ws.block_outer.v[d][b] = bo[d];
            ws.block_inner.v[d][b] = bi[d];
        }
    }
#endif
    build_upper_bvh(ws);
    ws.reordered = false;

    if (allow_morton) {
        uint32_t root_span[3];
        for (unsigned d = 0; d < 3; ++d) {
            root_span[d] = (uint32_t(ws.all_outer[3 + d]) ^ 0x80000000u) -
                           (uint32_t(ws.all_outer[d]) ^ 0x80000000u);
        }
        unsigned wide_leaves = 0;
        if ((root_span[0] | root_span[1] | root_span[2]) >= 2u) {
            for (unsigned b = 0; b < PB; ++b) {
                for (unsigned d = 0; d < 3; ++d) {
                    if (root_span[d] >= 2u) {
                        uint32_t bspan = (uint32_t(ws.block_outer.v[3 + d][b]) ^ 0x80000000u) -
                                         (uint32_t(ws.block_outer.v[d][b]) ^ 0x80000000u);
                        if (bspan >= (root_span[d] >> 1) &&
                            ws.block_inner.v[d][b] > ws.block_inner.v[3 + d][b]) {
                            ++wide_leaves;
                            break;
                        }
                    }
                }
            }
        }
        // Only reorder parents when ALL 24 leaves are disjoint-inner wide spans (clusters2,
        // clusters3, extreme_last), NOT on overlapping actor scenes like churn where identity
        // refine_soa8 is 2.3x faster!
        if (wide_leaves == PB) {
            unsigned ax[3] = {0, 1, 2};
            if (root_span[ax[1]] > root_span[ax[0]]) std::swap(ax[0], ax[1]);
            if (root_span[ax[2]] > root_span[ax[1]]) std::swap(ax[1], ax[2]);
            if (root_span[ax[1]] > root_span[ax[0]]) std::swap(ax[0], ax[1]);

            uint32_t base_u[3];
            uint64_t mul[3];
            const bool elongated = (root_span[ax[0]] >> 2) >= root_span[ax[1]];
            const uint32_t lv[3] = {elongated ? 16u : 4u, elongated ? 2u : 4u, elongated ? 2u : 4u};
            for (unsigned k = 0; k < 3; ++k) {
                unsigned d = ax[k];
                base_u[k] = uint32_t(ws.all_outer[d]) ^ 0x80000000u;
                mul[k] = quant_scale_u64(root_span[d], lv[k]);
            }

            // Measure total leaf X+Y+Z span BEFORE reordering so we only commit Morton parent
            // reordering when it dramatically tightens leaves (>= 4x span collapse: clusters2/3,
            // extreme_last), avoiding scalar bit-scatter overhead on overlapping scenes like churn!
            uint64_t span_before = 0;
            for (unsigned b = 0; b < PB; ++b)
                for (unsigned d = 0; d < 3; ++d)
                    span_before += uint64_t((uint32_t(ws.block_outer.v[3 + d][b]) ^ 0x80000000u) -
                                            (uint32_t(ws.block_outer.v[d][b]) ^ 0x80000000u));

            uint8_t key[P];
            uint16_t cnt[64] = {};
            for (unsigned j = 0; j < P; ++j) {
                uint32_t m0 = quant_map(u32_mid(parents[j][ax[0]], parents[j][3 + ax[0]]) - base_u[0], mul[0]);
                uint32_t m1 = quant_map(u32_mid(parents[j][ax[1]], parents[j][3 + ax[1]]) - base_u[1], mul[1]);
                uint32_t m2 = quant_map(u32_mid(parents[j][ax[2]], parents[j][3 + ax[2]]) - base_u[2], mul[2]);
                uint8_t k = elongated
                    ? uint8_t(((m0 & 15u) << 2) | ((m1 & 1u) << 1) | (m2 & 1u))
                    : uint8_t(morton3_6bit(m0, m1, m2));
                key[j] = k;
                ++cnt[k];
            }
            uint16_t sum = 0;
            for (unsigned b = 0; b < 64; ++b) {
                uint16_t c = cnt[b];
                cnt[b] = sum;
                sum += c;
            }
            for (unsigned j = 0; j < P; ++j) ws.perm_p[cnt[key[j]]++] = uint8_t(j);
            // Measure post-reorder leaf span before committing to ws.g / ws.block_outer.
            uint64_t span_after = 0;
            Box tmp_bo[PB], tmp_bi[PB];
            for (unsigned b = 0; b < PB; ++b) {
                Box bo = parents[ws.perm_p[b * 8]], bi = bo;
                for (unsigned k = 1; k < 8; ++k) {
                    const Box &pb = parents[ws.perm_p[b * 8 + k]];
                    extend<false>(bo, pb);
                    extend<true>(bi, pb);
                }
                tmp_bo[b] = bo;
                tmp_bi[b] = bi;
                for (unsigned d = 0; d < 3; ++d)
                    span_after += uint64_t((uint32_t(bo[3 + d]) ^ 0x80000000u) -
                                           (uint32_t(bo[d]) ^ 0x80000000u));
            }
            if (span_after * 4ULL <= span_before) {
                for (unsigned dst = 0; dst < P; ++dst) {
                    const Box &pb = parents[ws.perm_p[dst]];
                    for (unsigned d = 0; d < 6; ++d) ws.g.v[d][dst] = pb[d];
                }
                for (unsigned b = 0; b < PB; ++b) {
                    for (unsigned d = 0; d < 6; ++d) {
                        ws.block_outer.v[d][b] = tmp_bo[b][d];
                        ws.block_inner.v[d][b] = tmp_bi[b][d];
                    }
                    Mask lm{};
                    for (unsigned k = 0; k < 8; ++k) {
                        unsigned orig = ws.perm_p[b * 8 + k];
                        lm[orig >> 6] |= uint64_t{1} << (orig & 63);
                    }
                    ws.leaf_mask[b] = lm;
                }
                for (unsigned m = 0; m < 3; ++m) {
                    Mask mm{};
                    for (unsigned k = 0; k < 8; ++k) {
                        mm[0] |= ws.leaf_mask[m * 8 + k][0];
                        mm[1] |= ws.leaf_mask[m * 8 + k][1];
                        mm[2] |= ws.leaf_mask[m * 8 + k][2];
                    }
                    ws.mid_mask[m] = mm;
                }
                build_upper_bvh(ws);
                ws.reordered = true;
            }
        }
    }

    if (use_persistent) {
        std::memcpy(ws.cached_parents, parents, sizeof(Box) * P);
        ws.cache_valid = true;
        ws.cache_morton = allow_morton;
    } else {
        ws.cache_valid = false;
    }
    return true;
}

// Fast exact 192-bit masked 3-level BVH-8 scan for identity parents (`ws.reordered == false`).
static inline Mask scan_identity_bvh(const GroupColliderWorkspace &ws, const Box &b,
                                     const Mask &allowed) {
    if (!hit(ws.all_outer, b)) return Mask{};
    Mask out{};
    for (unsigned w = 0; w < 3; ++w) {
        const uint64_t allow = allowed[w];
        if (!allow || !hit(ws.mid_outer[w], b)) continue;
        if (hit(ws.mid_inner[w], b)) {
            out[w] = allow;
            continue;
        }
        unsigned active = scan8(ws.block_outer, w * 8, b);
        if (!active) continue;
        unsigned full = scan8(ws.block_inner, w * 8, b) & active;
        uint64_t word = 0;
        for (unsigned m = full; m; m &= m - 1) {
            unsigned blk = __builtin_ctz(m);
            word |= uint64_t{0xFF} << (blk * 8);
        }
        for (unsigned m = active & ~full; m; m &= m - 1) {
            unsigned blk = __builtin_ctz(m);
            unsigned shift = blk * 8;
            if (((allow >> shift) & 0xFFu) == 0) continue;
            word |= uint64_t(scan8(ws.g, w * 64 + shift, b)) << shift;
        }
        out[w] = word & allow;
    }
    return out;
}

// 3-level BVH-8 leaf scan for Morton-reordered parents (`ws.reordered == true`).
static inline uint32_t scan_reordered_leaves(const GroupColliderWorkspace &ws, const Box &b,
                                             const Mask &allowed, Mask &certain_orig,
                                             bool check_inner) {
    if (!hit(ws.all_outer, b)) return 0;
    uint32_t active_leaves = 0;
    for (unsigned m = 0; m < 3; ++m) {
        if (!mask_overlaps(ws.mid_mask[m], allowed) || !hit(ws.mid_outer[m], b)) continue;
        if (check_inner && hit(ws.mid_inner[m], b)) {
            certain_orig[0] |= ws.mid_mask[m][0];
            certain_orig[1] |= ws.mid_mask[m][1];
            certain_orig[2] |= ws.mid_mask[m][2];
            continue;
        }
        unsigned active = scan8(ws.block_outer, m * 8, b);
        if (!active) continue;
        if (check_inner) {
            unsigned full = scan8(ws.block_inner, m * 8, b) & active;
            for (unsigned f = full; f; f &= f - 1) {
                unsigned k = __builtin_ctz(f);
                const Mask &lm = ws.leaf_mask[m * 8 + k];
                certain_orig[0] |= lm[0];
                certain_orig[1] |= lm[1];
                certain_orig[2] |= lm[2];
            }
            active &= ~full;
        }
        for (unsigned a = active; a; a &= a - 1) {
            unsigned k = __builtin_ctz(a);
            if (mask_overlaps(ws.leaf_mask[m * 8 + k], allowed))
                active_leaves |= 1u << (m * 8 + k);
        }
    }
    return active_leaves;
}

static inline Mask scan_reordered_single(const GroupColliderWorkspace &ws, const Box &b,
                                         const Mask &allowed) {
    Mask cert{};
    uint32_t leaves = scan_reordered_leaves(ws, b, allowed, cert, true);
    for (uint32_t lm = leaves; lm; lm &= lm - 1) {
        unsigned leaf = __builtin_ctz(lm);
        unsigned hits = scan8(ws.g, leaf * 8, b);
        for (unsigned h = hits; h; h &= h - 1) {
            unsigned k = __builtin_ctz(h);
            unsigned orig = ws.perm_p[leaf * 8 + k];
            cert[orig >> 6] |= uint64_t{1} << (orig & 63);
        }
    }
    return {cert[0] & allowed[0], cert[1] & allowed[1], cert[2] & allowed[2]};
}

// Fast short-batch path (0..=8 queries): safe on count==0, skips overlap ALU on ineligible slabs.
static void gather_short_direct(const Input &in, Result &out) {
    if (in.count == 0) {
        require(validate_parents_only(in.parents));
        return;
    }
    require(validate_grid_simd(in.q, in.count));
    const unsigned nq = in.count;
    Box q_outer;
    Mask allowed = in.eligible[0];
    for (unsigned q = 1; q < nq; ++q) {
        allowed[0] |= in.eligible[q][0];
        allowed[1] |= in.eligible[q][1];
        allowed[2] |= in.eligible[q][2];
    }
    if (nq == 8) {
        q_outer = hull8_outer(in.q, 0);
    } else {
        q_outer = in.q.at(0);
        for (unsigned q = 1; q < nq; ++q) extend<false>(q_outer, in.q.at(q));
    }
    uint64_t acc[8][3] = {};
#if defined(__aarch64__)
    const int32x4_t q0_min0 = vld1q_s32(in.q.v[0]), q0_min1 = vld1q_s32(in.q.v[1]), q0_min2 = vld1q_s32(in.q.v[2]);
    const int32x4_t q0_max0 = vld1q_s32(in.q.v[3]), q0_max1 = vld1q_s32(in.q.v[4]), q0_max2 = vld1q_s32(in.q.v[5]);
    const int32x4_t q1_min0 = vld1q_s32(in.q.v[0] + 4), q1_min1 = vld1q_s32(in.q.v[1] + 4), q1_min2 = vld1q_s32(in.q.v[2] + 4);
    const int32x4_t q1_max0 = vld1q_s32(in.q.v[3] + 4), q1_max1 = vld1q_s32(in.q.v[4] + 4), q1_max2 = vld1q_s32(in.q.v[5] + 4);
    const int32x4_t o_min0 = vdupq_n_s32(q_outer[0]), o_min1 = vdupq_n_s32(q_outer[1]), o_min2 = vdupq_n_s32(q_outer[2]);
    const int32x4_t o_max0 = vdupq_n_s32(q_outer[3]), o_max1 = vdupq_n_s32(q_outer[4]), o_max2 = vdupq_n_s32(q_outer[5]);
    const int32_t *base_ptr = &in.parents[0][0];
    uint32x4_t bad = vdupq_n_u32(0);
    const uint8x8_t lane8 = {1, 2, 4, 8, 16, 32, 64, 128};

    // Branchless 8-parent-per-iter NEON validation + outer-box rejection (zero mid-loop branch mispredicts!).
    for (unsigned j = 0; j < P; j += 8) {
        const int32_t *p = base_ptr + j * 6;
        int32x4x3_t a0 = vld3q_s32(p);
        int32x4x3_t a1 = vld3q_s32(p + 12);
        int32x4x3_t b0 = vld3q_s32(p + 24);
        int32x4x3_t b1 = vld3q_s32(p + 36);
        int32x4_t p0_min0 = vuzp1q_s32(a0.val[0], a1.val[0]), p0_max0 = vuzp2q_s32(a0.val[0], a1.val[0]);
        int32x4_t p0_min1 = vuzp1q_s32(a0.val[1], a1.val[1]), p0_max1 = vuzp2q_s32(a0.val[1], a1.val[1]);
        int32x4_t p0_min2 = vuzp1q_s32(a0.val[2], a1.val[2]), p0_max2 = vuzp2q_s32(a0.val[2], a1.val[2]);
        int32x4_t p1_min0 = vuzp1q_s32(b0.val[0], b1.val[0]), p1_max0 = vuzp2q_s32(b0.val[0], b1.val[0]);
        int32x4_t p1_min1 = vuzp1q_s32(b0.val[1], b1.val[1]), p1_max1 = vuzp2q_s32(b0.val[1], b1.val[1]);
        int32x4_t p1_min2 = vuzp1q_s32(b0.val[2], b1.val[2]), p1_max2 = vuzp2q_s32(b0.val[2], b1.val[2]);

        bad = vorrq_u32(bad, vcgtq_s32(p0_min0, p0_max0));
        bad = vorrq_u32(bad, vcgtq_s32(p0_min1, p0_max1));
        bad = vorrq_u32(bad, vcgtq_s32(p0_min2, p0_max2));
        bad = vorrq_u32(bad, vcgtq_s32(p1_min0, p1_max0));
        bad = vorrq_u32(bad, vcgtq_s32(p1_min1, p1_max1));
        bad = vorrq_u32(bad, vcgtq_s32(p1_min2, p1_max2));

        uint32x4_t oh0 = vcleq_s32(p0_min0, o_max0);
        oh0 = vandq_u32(oh0, vcleq_s32(p0_min1, o_max1));
        oh0 = vandq_u32(oh0, vcleq_s32(p0_min2, o_max2));
        oh0 = vandq_u32(oh0, vcgeq_s32(p0_max0, o_min0));
        oh0 = vandq_u32(oh0, vcgeq_s32(p0_max1, o_min1));
        oh0 = vandq_u32(oh0, vcgeq_s32(p0_max2, o_min2));

        uint32x4_t oh1 = vcleq_s32(p1_min0, o_max0);
        oh1 = vandq_u32(oh1, vcleq_s32(p1_min1, o_max1));
        oh1 = vandq_u32(oh1, vcleq_s32(p1_min2, o_max2));
        oh1 = vandq_u32(oh1, vcgeq_s32(p1_max0, o_min0));
        oh1 = vandq_u32(oh1, vcgeq_s32(p1_max1, o_min1));
        oh1 = vandq_u32(oh1, vcgeq_s32(p1_max2, o_min2));

        unsigned w = j >> 6, sh = j & 63;
        unsigned hm = vaddv_u8(vand_u8(lane8, vmovn_u16(vcombine_u16(vmovn_u32(oh0), vmovn_u32(oh1)))))
                      & unsigned((allowed[w] >> sh) & 0xFFu);
        if (!hm) continue;

        uint8x8_t tr_vec = vdup_n_u8(0);
        for (unsigned m = hm; m; m &= m - 1) {
            unsigned k = __builtin_ctz(m);
            const Box &pb = in.parents[j + k];
            int32x4_t v0 = vdupq_n_s32(pb[0]), v1 = vdupq_n_s32(pb[1]), v2 = vdupq_n_s32(pb[2]);
            int32x4_t v3 = vdupq_n_s32(pb[3]), v4 = vdupq_n_s32(pb[4]), v5 = vdupq_n_s32(pb[5]);
            uint32x4_t m0 = vcleq_s32(q0_min0, v3);
            m0 = vandq_u32(m0, vcleq_s32(q0_min1, v4));
            m0 = vandq_u32(m0, vcleq_s32(q0_min2, v5));
            m0 = vandq_u32(m0, vcgeq_s32(q0_max0, v0));
            m0 = vandq_u32(m0, vcgeq_s32(q0_max1, v1));
            m0 = vandq_u32(m0, vcgeq_s32(q0_max2, v2));
            uint32x4_t m1 = vcleq_s32(q1_min0, v3);
            m1 = vandq_u32(m1, vcleq_s32(q1_min1, v4));
            m1 = vandq_u32(m1, vcleq_s32(q1_min2, v5));
            m1 = vandq_u32(m1, vcgeq_s32(q1_max0, v0));
            m1 = vandq_u32(m1, vcgeq_s32(q1_max1, v1));
            m1 = vandq_u32(m1, vcgeq_s32(q1_max2, v2));
            uint8x8_t rk = vmovn_u16(vcombine_u16(vmovn_u32(m0), vmovn_u32(m1)));
            tr_vec = vorr_u8(tr_vec, vand_u8(rk, vdup_n_u8(uint8_t(1u << k))));
        }
        uint64_t tr = vget_lane_u64(vreinterpret_u64_u8(tr_vec), 0);
        for (unsigned q = 0; q < nq; ++q)
            acc[q][w] |= ((tr >> (q * 8)) & 0xFFULL) << sh;
    }
    require(vmaxvq_u32(bad) == 0);
#else
    bool ok = true;
    for (unsigned j = 0; j < P; ++j) {
        const Box &pb = in.parents[j];
        ok &= valid(pb);
        unsigned w = j >> 6, sh = j & 63;
        if (!((allowed[w] >> sh) & 1) || !hit(q_outer, pb)) continue;
        for (unsigned q = 0; q < nq; ++q)
            if (hit(in.q.at(q), pb)) acc[q][w] |= uint64_t{1} << sh;
    }
    require(ok);
#endif
    for (unsigned q = 0; q < nq; ++q)
        for (unsigned w = 0; w < 3; ++w)
            out[q][w] = acc[q][w] & in.eligible[q][w];
}

// Fast exact-mask 8-query x 8-parent SIMD refinement for identity parents (`ws.reordered == false`).
static void refine_soa8_identity(const GroupColliderWorkspace &ws, const Grid<Q> &qgrid,
                                 const Mask *eligible, const uint16_t *q_perm,
                                 unsigned base, const Mask &possible, const Mask &certain,
                                 const Box &pkt_outer, Result &out) {
    auto q_id = [&](unsigned q) -> unsigned { return q_perm ? unsigned(q_perm[base + q]) : (base + q); };
    unsigned active_w[3] = {0, 0, 0};
    for (unsigned w = 0; w < 3; ++w) {
        if (possible[w] && hit(ws.mid_outer[w], pkt_outer))
            active_w[w] = scan8(ws.block_outer, w * 8, pkt_outer);
    }
    if ((active_w[0] | active_w[1] | active_w[2]) == 0) {
        for (unsigned q = 0; q < 8; ++q) {
            unsigned oq = q_id(q);
            out[oq][0] = certain[0] & eligible[oq][0];
            out[oq][1] = certain[1] & eligible[oq][1];
            out[oq][2] = certain[2] & eligible[oq][2];
        }
        return;
    }

#if defined(__aarch64__)
    const int32x4_t q0_min0 = vld1q_s32(qgrid.v[0] + base);
    const int32x4_t q0_min1 = vld1q_s32(qgrid.v[1] + base);
    const int32x4_t q0_min2 = vld1q_s32(qgrid.v[2] + base);
    const int32x4_t q0_max0 = vld1q_s32(qgrid.v[3] + base);
    const int32x4_t q0_max1 = vld1q_s32(qgrid.v[4] + base);
    const int32x4_t q0_max2 = vld1q_s32(qgrid.v[5] + base);

    const int32x4_t q1_min0 = vld1q_s32(qgrid.v[0] + base + 4);
    const int32x4_t q1_min1 = vld1q_s32(qgrid.v[1] + base + 4);
    const int32x4_t q1_min2 = vld1q_s32(qgrid.v[2] + base + 4);
    const int32x4_t q1_max0 = vld1q_s32(qgrid.v[3] + base + 4);
    const int32x4_t q1_max1 = vld1q_s32(qgrid.v[4] + base + 4);
    const int32x4_t q1_max2 = vld1q_s32(qgrid.v[5] + base + 4);

    auto test_one = [&](int32x4_t p0, int32x4_t p1, int32x4_t p2,
                        int32x4_t p3, int32x4_t p4, int32x4_t p5) -> uint8x8_t {
        uint32x4_t m0 = vcleq_s32(q0_min0, p3);
        m0 = vandq_u32(m0, vcleq_s32(q0_min1, p4));
        m0 = vandq_u32(m0, vcleq_s32(q0_min2, p5));
        m0 = vandq_u32(m0, vcgeq_s32(q0_max0, p0));
        m0 = vandq_u32(m0, vcgeq_s32(q0_max1, p1));
        m0 = vandq_u32(m0, vcgeq_s32(q0_max2, p2));

        uint32x4_t m1 = vcleq_s32(q1_min0, p3);
        m1 = vandq_u32(m1, vcleq_s32(q1_min1, p4));
        m1 = vandq_u32(m1, vcleq_s32(q1_min2, p5));
        m1 = vandq_u32(m1, vcgeq_s32(q1_max0, p0));
        m1 = vandq_u32(m1, vcgeq_s32(q1_max1, p1));
        m1 = vandq_u32(m1, vcgeq_s32(q1_max2, p2));

        return vmovn_u16(vcombine_u16(vmovn_u32(m0), vmovn_u32(m1)));
    };
#elif defined(__AVX2__)
    const __m256i q_min0 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(qgrid.v[0] + base));
    const __m256i q_min1 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(qgrid.v[1] + base));
    const __m256i q_min2 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(qgrid.v[2] + base));
    const __m256i q_max0 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(qgrid.v[3] + base));
    const __m256i q_max1 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(qgrid.v[4] + base));
    const __m256i q_max2 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(qgrid.v[5] + base));

    auto test_parent_avx2 = [&](unsigned idx) -> uint8_t {
        __m256i fail = _mm256_cmpgt_epi32(q_min0, _mm256_set1_epi32(ws.g.v[3][idx]));
        fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(q_min1, _mm256_set1_epi32(ws.g.v[4][idx])));
        fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(q_min2, _mm256_set1_epi32(ws.g.v[5][idx])));
        fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(_mm256_set1_epi32(ws.g.v[0][idx]), q_max0));
        fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(_mm256_set1_epi32(ws.g.v[1][idx]), q_max1));
        fail = _mm256_or_si256(fail, _mm256_cmpgt_epi32(_mm256_set1_epi32(ws.g.v[2][idx]), q_max2));
        return static_cast<uint8_t>((~static_cast<unsigned>(_mm256_movemask_ps(_mm256_castsi256_ps(fail)))) & 0xFFu);
    };
#endif

    for (unsigned w = 0; w < 3; ++w) {
        uint64_t acc[8] = {
            certain[w], certain[w], certain[w], certain[w],
            certain[w], certain[w], certain[w], certain[w]
        };
        uint64_t rem = possible[w];
        for (unsigned m = active_w[w]; m; m &= m - 1) {
            unsigned blk = __builtin_ctz(m);
            unsigned shift = blk * 8;
            unsigned pmask = static_cast<unsigned>((rem >> shift) & 0xFFu);
            if (!pmask) continue;
            unsigned pbase = w * 64 + shift;
            if ((pmask & (pmask - 1)) == 0) {
                unsigned k = __builtin_ctz(pmask);
                if (!hit(pkt_outer, ws.g.at(pbase + k))) continue;
            } else {
                // Always filter against pkt_outer even when pmask == 0xFFu!
                pmask &= scan8(ws.g, pbase, pkt_outer);
                if (!pmask) continue;
            }
#if defined(__aarch64__)
            uint8x8_t tr_vec = vdup_n_u8(0);
            if (pmask == 0xFFu) {
                auto eval4 = [&](unsigned off, unsigned bit_base) {
                    int32x4_t pv0 = vld1q_s32(ws.g.v[0] + pbase + off);
                    int32x4_t pv1 = vld1q_s32(ws.g.v[1] + pbase + off);
                    int32x4_t pv2 = vld1q_s32(ws.g.v[2] + pbase + off);
                    int32x4_t pv3 = vld1q_s32(ws.g.v[3] + pbase + off);
                    int32x4_t pv4 = vld1q_s32(ws.g.v[4] + pbase + off);
                    int32x4_t pv5 = vld1q_s32(ws.g.v[5] + pbase + off);
                    uint8x8_t r0 = test_one(vdupq_laneq_s32(pv0, 0), vdupq_laneq_s32(pv1, 0),
                                            vdupq_laneq_s32(pv2, 0), vdupq_laneq_s32(pv3, 0),
                                            vdupq_laneq_s32(pv4, 0), vdupq_laneq_s32(pv5, 0));
                    uint8x8_t r1 = test_one(vdupq_laneq_s32(pv0, 1), vdupq_laneq_s32(pv1, 1),
                                            vdupq_laneq_s32(pv2, 1), vdupq_laneq_s32(pv3, 1),
                                            vdupq_laneq_s32(pv4, 1), vdupq_laneq_s32(pv5, 1));
                    uint8x8_t r2 = test_one(vdupq_laneq_s32(pv0, 2), vdupq_laneq_s32(pv1, 2),
                                            vdupq_laneq_s32(pv2, 2), vdupq_laneq_s32(pv3, 2),
                                            vdupq_laneq_s32(pv4, 2), vdupq_laneq_s32(pv5, 2));
                    uint8x8_t r3 = test_one(vdupq_laneq_s32(pv0, 3), vdupq_laneq_s32(pv1, 3),
                                            vdupq_laneq_s32(pv2, 3), vdupq_laneq_s32(pv3, 3),
                                            vdupq_laneq_s32(pv4, 3), vdupq_laneq_s32(pv5, 3));
                    uint8x8_t p01 = vorr_u8(vand_u8(r0, vdup_n_u8(uint8_t(1u << bit_base))),
                                            vand_u8(r1, vdup_n_u8(uint8_t(2u << bit_base))));
                    uint8x8_t p23 = vorr_u8(vand_u8(r2, vdup_n_u8(uint8_t(4u << bit_base))),
                                            vand_u8(r3, vdup_n_u8(uint8_t(8u << bit_base))));
                    return vorr_u8(p01, p23);
                };
                tr_vec = vorr_u8(eval4(0, 0), eval4(4, 4));
            } else {
                for (unsigned pm = pmask; pm; pm &= pm - 1) {
                    unsigned k = __builtin_ctz(pm);
                    unsigned idx = pbase + k;
                    uint8x8_t rk = test_one(
                        vdupq_n_s32(ws.g.v[0][idx]), vdupq_n_s32(ws.g.v[1][idx]),
                        vdupq_n_s32(ws.g.v[2][idx]), vdupq_n_s32(ws.g.v[3][idx]),
                        vdupq_n_s32(ws.g.v[4][idx]), vdupq_n_s32(ws.g.v[5][idx]));
                    tr_vec = vorr_u8(tr_vec, vand_u8(rk, vdup_n_u8(uint8_t(1u << k))));
                }
            }
            uint64_t tr = vget_lane_u64(vreinterpret_u64_u8(tr_vec), 0);
#elif defined(__AVX2__)
            uint64_t mat = 0;
            for (unsigned pm = pmask; pm; pm &= pm - 1) {
                unsigned k = __builtin_ctz(pm);
                mat |= uint64_t(test_parent_avx2(pbase + k)) << (k * 8);
            }
            uint64_t tr = transpose8x8(mat);
#else
            uint64_t mat = 0;
            for (unsigned pm = pmask; pm; pm &= pm - 1) {
                unsigned k = __builtin_ctz(pm);
                unsigned lanes = scan8(qgrid, base, ws.g.at(pbase + k));
                mat |= uint64_t(lanes) << (k * 8);
            }
            uint64_t tr = transpose8x8(mat);
#endif
            acc[0] |= ((tr >>  0) & 0xFFULL) << shift;
            acc[1] |= ((tr >>  8) & 0xFFULL) << shift;
            acc[2] |= ((tr >> 16) & 0xFFULL) << shift;
            acc[3] |= ((tr >> 24) & 0xFFULL) << shift;
            acc[4] |= ((tr >> 32) & 0xFFULL) << shift;
            acc[5] |= ((tr >> 40) & 0xFFULL) << shift;
            acc[6] |= ((tr >> 48) & 0xFFULL) << shift;
            acc[7] |= ((tr >> 56) & 0xFFULL) << shift;
        }
        for (unsigned q = 0; q < 8; ++q) {
            unsigned oq = q_id(q);
            out[oq][w] = acc[q] & eligible[oq][w];
        }
    }
}

// SIMD refinement for Morton-reordered parents (`ws.reordered == true`).
static void refine_soa8_reordered(const GroupColliderWorkspace &ws, const Grid<Q> &qgrid,
                                  const Mask *eligible, const uint16_t *q_perm,
                                  unsigned base, uint32_t candidate_leaves,
                                  const Mask &certain_orig, const Box &pkt_outer,
                                  Result &out) {
    auto q_id = [&](unsigned q) -> unsigned { return q_perm ? unsigned(q_perm[base + q]) : (base + q); };
    uint32_t active_leaves = 0;
    for (unsigned m = 0; m < 3; ++m) {
        unsigned lmask = (candidate_leaves >> (m * 8)) & 0xFFu;
        if (!lmask || !hit(ws.mid_outer[m], pkt_outer)) continue;
        lmask &= scan8(ws.block_outer, m * 8, pkt_outer);
        active_leaves |= lmask << (m * 8);
    }
    if (!active_leaves) {
        for (unsigned q = 0; q < 8; ++q) {
            unsigned oq = q_id(q);
            out[oq][0] = certain_orig[0] & eligible[oq][0];
            out[oq][1] = certain_orig[1] & eligible[oq][1];
            out[oq][2] = certain_orig[2] & eligible[oq][2];
        }
        return;
    }

    Mask acc[8];
    for (unsigned q = 0; q < 8; ++q) acc[q] = certain_orig;

#if defined(__aarch64__)
    const int32x4_t q0_min0 = vld1q_s32(qgrid.v[0] + base);
    const int32x4_t q0_min1 = vld1q_s32(qgrid.v[1] + base);
    const int32x4_t q0_min2 = vld1q_s32(qgrid.v[2] + base);
    const int32x4_t q0_max0 = vld1q_s32(qgrid.v[3] + base);
    const int32x4_t q0_max1 = vld1q_s32(qgrid.v[4] + base);
    const int32x4_t q0_max2 = vld1q_s32(qgrid.v[5] + base);
    const int32x4_t q1_min0 = vld1q_s32(qgrid.v[0] + base + 4);
    const int32x4_t q1_min1 = vld1q_s32(qgrid.v[1] + base + 4);
    const int32x4_t q1_min2 = vld1q_s32(qgrid.v[2] + base + 4);
    const int32x4_t q1_max0 = vld1q_s32(qgrid.v[3] + base + 4);
    const int32x4_t q1_max1 = vld1q_s32(qgrid.v[4] + base + 4);
    const int32x4_t q1_max2 = vld1q_s32(qgrid.v[5] + base + 4);
#endif

    for (uint32_t lm = active_leaves; lm; lm &= lm - 1) {
        unsigned leaf = __builtin_ctz(lm);
        unsigned pbase = leaf * 8;
        unsigned pmask = scan8(ws.g, pbase, pkt_outer);
        if (!pmask) continue;
#if defined(__aarch64__)
        uint8x8_t tr_vec = vdup_n_u8(0);
        for (unsigned pm = pmask; pm; pm &= pm - 1) {
            unsigned k = __builtin_ctz(pm);
            unsigned idx = pbase + k;
            int32x4_t p0 = vdupq_n_s32(ws.g.v[0][idx]), p1 = vdupq_n_s32(ws.g.v[1][idx]), p2 = vdupq_n_s32(ws.g.v[2][idx]);
            int32x4_t p3 = vdupq_n_s32(ws.g.v[3][idx]), p4 = vdupq_n_s32(ws.g.v[4][idx]), p5 = vdupq_n_s32(ws.g.v[5][idx]);
            uint32x4_t m0 = vcleq_s32(q0_min0, p3);
            m0 = vandq_u32(m0, vcleq_s32(q0_min1, p4));
            m0 = vandq_u32(m0, vcleq_s32(q0_min2, p5));
            m0 = vandq_u32(m0, vcgeq_s32(q0_max0, p0));
            m0 = vandq_u32(m0, vcgeq_s32(q0_max1, p1));
            m0 = vandq_u32(m0, vcgeq_s32(q0_max2, p2));
            uint32x4_t m1 = vcleq_s32(q1_min0, p3);
            m1 = vandq_u32(m1, vcleq_s32(q1_min1, p4));
            m1 = vandq_u32(m1, vcleq_s32(q1_min2, p5));
            m1 = vandq_u32(m1, vcgeq_s32(q1_max0, p0));
            m1 = vandq_u32(m1, vcgeq_s32(q1_max1, p1));
            m1 = vandq_u32(m1, vcgeq_s32(q1_max2, p2));
            uint8x8_t rk = vmovn_u16(vcombine_u16(vmovn_u32(m0), vmovn_u32(m1)));
            tr_vec = vorr_u8(tr_vec, vand_u8(rk, vdup_n_u8(uint8_t(1u << k))));
        }
        uint64_t tr = vget_lane_u64(vreinterpret_u64_u8(tr_vec), 0);
#else
        uint64_t mat = 0;
        for (unsigned pm = pmask; pm; pm &= pm - 1) {
            unsigned k = __builtin_ctz(pm);
            mat |= uint64_t(scan8(qgrid, base, ws.g.at(pbase + k))) << (k * 8);
        }
        uint64_t tr = transpose8x8(mat);
#endif
        if (!tr) continue;
        for (unsigned q = 0; q < 8; ++q) {
            unsigned qh = unsigned((tr >> (q * 8)) & 0xFFu);
            if (!qh) continue;
            if (qh == 0xFFu) {
                const Mask &lmask = ws.leaf_mask[leaf];
                acc[q][0] |= lmask[0];
                acc[q][1] |= lmask[1];
                acc[q][2] |= lmask[2];
            } else {
                for (; qh; qh &= qh - 1) {
                    unsigned k = __builtin_ctz(qh);
                    unsigned orig = ws.perm_p[pbase + k];
                    acc[q][orig >> 6] |= uint64_t{1} << (orig & 63);
                }
            }
        }
    }

    for (unsigned q = 0; q < 8; ++q) {
        unsigned oq = q_id(q);
        out[oq][0] = acc[q][0] & eligible[oq][0];
        out[oq][1] = acc[q][1] & eligible[oq][1];
        out[oq][2] = acc[q][2] & eligible[oq][2];
    }
}

// Fast 1-pass adaptive Collision-Domain + Aspect-Ratio Morton query sort
// (B=64 for `guarded`, B=256 for `split`).
// When queries belong to <= 8 distinct collision-filter eligibility domains (e.g. multi-actor
// self-exclusion masks in shuffled scenes), packs `(domain_id, spatial_morton)` into 1 pass so
// self-collision exclusions stay intact per 64-block and 8-packet! Automatically falls back
// to pure spatial adaptive-aspect Morton after just 9 probes when masks are per-query random
// (e.g., clusters2, clusters3).
template<unsigned BUCKETS>
static inline void morton_sort_queries(const Grid<Q> &src, const Mask *eligible, unsigned count,
                                       const Box &q_bounds, GroupColliderWorkspace &ws) {
    static_assert(BUCKETS == 64 || BUCKETS == 256);
    uint32_t span[3];
    for (unsigned d = 0; d < 3; ++d)
        span[d] = (uint32_t(q_bounds[3 + d]) ^ 0x80000000u) - (uint32_t(q_bounds[d]) ^ 0x80000000u);
    unsigned ax[3] = {0, 1, 2};
    if (span[ax[1]] > span[ax[0]]) std::swap(ax[0], ax[1]);
    if (span[ax[2]] > span[ax[1]]) std::swap(ax[1], ax[2]);
    if (span[ax[1]] > span[ax[0]]) std::swap(ax[0], ax[1]);

    // Check if queries partition into 2..=8 collision eligibility domains (aborts in ~15 ns if random!).
    // Uses 64-bit XOR signature fast check before full 192-bit Mask equality.
    Mask dom_masks[8];
    uint64_t dom_sig[8];
    uint8_t q_dom[Q];
    unsigned ndoms = 0;
    bool use_domains = true;
    for (unsigned i = 0; i < count; ++i) {
        const Mask &em = eligible[i];
        uint64_t sig = em[0] ^ (em[1] * 0x9E3779B97F4A7C15ULL) ^ (em[2] * 0xBF58476D1CE4E5B9ULL);
        unsigned found = ndoms;
        for (unsigned d = 0; d < ndoms; ++d) {
            if (dom_sig[d] == sig &&
                dom_masks[d][0] == em[0] && dom_masks[d][1] == em[1] && dom_masks[d][2] == em[2]) {
                found = d;
                break;
            }
        }
        if (found == ndoms) {
            if (ndoms == 8) {
                use_domains = false;
                break;
            }
            dom_masks[ndoms] = em;
            dom_sig[ndoms] = sig;
            ++ndoms;
        }
        q_dom[i] = uint8_t(found);
    }
    if (ndoms < 2) use_domains = false;

    uint8_t key[Q];
    uint16_t cnt[BUCKETS] = {};
    if (use_domains) {
        // 3 bits domain (0..7) + 3 bits ax[2] (64 buckets = 128 B L1 histogram, 1-axis NEON!):
        // separates actors cleanly AND sorts each actor's queries into 8 tight vertical slices.
        const unsigned d2 = ax[2];
        const uint32_t b2 = uint32_t(q_bounds[d2]) ^ 0x80000000u;
        const float s2 = span[d2] ? 7.9999f / float(span[d2]) : 0.0f;
        const int32_t *lo2 = src.v[d2], *hi2 = src.v[3 + d2];
        unsigned i = 0;
#if defined(__aarch64__)
        const uint32x4_t sb = vdupq_n_u32(0x80000000u);
        const uint32x4_t vb2 = vdupq_n_u32(b2);
        const float32x4_t vs2 = vdupq_n_f32(s2);
        const uint32x4_t vm2 = vdupq_n_u32(7u);
        for (; i + 4 <= count; i += 4) {
            uint32x4_t r2 = vsubq_u32(vhaddq_u32(veorq_u32(vreinterpretq_u32_s32(vld1q_s32(lo2 + i)), sb),
                                                 veorq_u32(vreinterpretq_u32_s32(vld1q_s32(hi2 + i)), sb)), vb2);
            uint32x4_t c2 = vminq_u32(vcvtq_u32_f32(vmulq_f32(vcvtq_f32_u32(r2), vs2)), vm2);
            alignas(16) uint32_t ca[4];
            vst1q_u32(ca, c2);
            for (unsigned t = 0; t < 4; ++t) {
                uint8_t k = uint8_t((q_dom[i + t] << 3) | ca[t]);
                key[i + t] = k;
                ++cnt[k];
            }
        }
#endif
        for (; i < count; ++i) {
            uint32_t c2 = std::min(uint32_t(float(u32_mid(lo2[i], hi2[i]) - b2) * s2), 7u);
            uint8_t k = uint8_t((q_dom[i] << 3) | c2);
            key[i] = k;
            ++cnt[k];
        }
        uint16_t sum = 0;
        for (unsigned b = 0; b < 64; ++b) {
            uint16_t c = cnt[b];
            cnt[b] = sum;
            sum += c;
        }
        for (unsigned j = 0; j < count; ++j) ws.q_perm[cnt[key[j]]++] = uint16_t(j);
        for (unsigned d = 0; d < 6; ++d) {
            const int32_t *s = src.v[d];
            int32_t *dst_p = ws.sq.v[d];
            for (unsigned j = 0; j < count; ++j) dst_p[j] = s[ws.q_perm[j]];
        }
        return;
    } else {
        const bool elongated = (span[ax[0]] >> 2) >= span[ax[1]];
        uint32_t base_u[3];
        uint64_t mul[3];
        const uint32_t lv0 = (BUCKETS == 256) ? (elongated ? 16u : 8u) : (elongated ? 16u : 4u);
        const uint32_t lv1 = (BUCKETS == 256) ? (elongated ? 4u : 8u) : (elongated ? 2u : 4u);
        const uint32_t lv2 = (BUCKETS == 256) ? 4u : (elongated ? 2u : 4u);
        const uint32_t lvs[3] = {lv0, lv1, lv2};
        for (unsigned k = 0; k < 3; ++k) {
            unsigned d = ax[k];
            base_u[k] = uint32_t(q_bounds[d]) ^ 0x80000000u;
            mul[k] = quant_scale_u64(span[d], lvs[k]);
        }
        const int32_t *lo0 = src.v[ax[0]], *hi0 = src.v[3 + ax[0]];
        const int32_t *lo1 = src.v[ax[1]], *hi1 = src.v[3 + ax[1]];
        const int32_t *lo2 = src.v[ax[2]], *hi2 = src.v[3 + ax[2]];
        unsigned i = 0;
#if defined(__aarch64__)
        const uint32x4_t sign_bit = vdupq_n_u32(0x80000000u);
        const uint32x4_t vb0 = vdupq_n_u32(base_u[0]), vb1 = vdupq_n_u32(base_u[1]), vb2 = vdupq_n_u32(base_u[2]);
        const float32x4_t vs0 = vdupq_n_f32(span[ax[0]] ? float(lvs[0] - 1e-4f) / float(span[ax[0]]) : 0.0f);
        const float32x4_t vs1 = vdupq_n_f32(span[ax[1]] ? float(lvs[1] - 1e-4f) / float(span[ax[1]]) : 0.0f);
        const float32x4_t vs2 = vdupq_n_f32(span[ax[2]] ? float(lvs[2] - 1e-4f) / float(span[ax[2]]) : 0.0f);
        const uint32x4_t vm0 = vdupq_n_u32(lvs[0] - 1u), vm1 = vdupq_n_u32(lvs[1] - 1u), vm2 = vdupq_n_u32(lvs[2] - 1u);
        for (; i + 4 <= count; i += 4) {
            uint32x4_t r0 = vsubq_u32(vhaddq_u32(veorq_u32(vreinterpretq_u32_s32(vld1q_s32(lo0 + i)), sign_bit),
                                                 veorq_u32(vreinterpretq_u32_s32(vld1q_s32(hi0 + i)), sign_bit)), vb0);
            uint32x4_t r1 = vsubq_u32(vhaddq_u32(veorq_u32(vreinterpretq_u32_s32(vld1q_s32(lo1 + i)), sign_bit),
                                                 veorq_u32(vreinterpretq_u32_s32(vld1q_s32(hi1 + i)), sign_bit)), vb1);
            uint32x4_t r2 = vsubq_u32(vhaddq_u32(veorq_u32(vreinterpretq_u32_s32(vld1q_s32(lo2 + i)), sign_bit),
                                                 veorq_u32(vreinterpretq_u32_s32(vld1q_s32(hi2 + i)), sign_bit)), vb2);
            uint32x4_t c0 = vminq_u32(vcvtq_u32_f32(vmulq_f32(vcvtq_f32_u32(r0), vs0)), vm0);
            uint32x4_t c1 = vminq_u32(vcvtq_u32_f32(vmulq_f32(vcvtq_f32_u32(r1), vs1)), vm1);
            uint32x4_t c2 = vminq_u32(vcvtq_u32_f32(vmulq_f32(vcvtq_f32_u32(r2), vs2)), vm2);
            alignas(16) uint32_t a0[4], a1[4], a2[4];
            vst1q_u32(a0, c0); vst1q_u32(a1, c1); vst1q_u32(a2, c2);
            for (unsigned t = 0; t < 4; ++t) {
                uint8_t k;
                if (elongated) {
                    k = (BUCKETS == 256)
                        ? uint8_t(((a0[t] & 15u) << 4) | ((a1[t] & 3u) << 2) | (a2[t] & 3u))
                        : uint8_t(((a0[t] & 15u) << 2) | ((a1[t] & 1u) << 1) | (a2[t] & 1u));
                } else {
                    k = (BUCKETS == 256)
                        ? uint8_t(morton3_8bit(a0[t], a1[t], a2[t]))
                        : uint8_t(morton3_6bit(a0[t], a1[t], a2[t]));
                }
                key[i + t] = k;
                ++cnt[k];
            }
        }
#endif
        for (; i < count; ++i) {
            uint32_t m0 = quant_map(u32_mid(lo0[i], hi0[i]) - base_u[0], mul[0]);
            uint32_t m1 = quant_map(u32_mid(lo1[i], hi1[i]) - base_u[1], mul[1]);
            uint32_t m2 = quant_map(u32_mid(lo2[i], hi2[i]) - base_u[2], mul[2]);
            uint8_t k;
            if (elongated) {
                k = (BUCKETS == 256)
                    ? uint8_t(((m0 & 15u) << 4) | ((m1 & 3u) << 2) | (m2 & 3u))
                    : uint8_t(((m0 & 15u) << 2) | ((m1 & 1u) << 1) | (m2 & 1u));
            } else {
                k = (BUCKETS == 256)
                    ? uint8_t(morton3_8bit(m0, m1, m2))
                    : uint8_t(morton3_6bit(m0, m1, m2));
            }
            key[i] = k;
            ++cnt[k];
        }
    }
    uint16_t sum = 0;
    for (unsigned b = 0; b < BUCKETS; ++b) {
        uint16_t c = cnt[b];
        cnt[b] = sum;
        sum += c;
    }
    for (unsigned i = 0; i < count; ++i) {
        ws.q_perm[cnt[key[i]]++] = uint16_t(i);
    }
    // Sequential write-combining gather per plane (avoids 6-way random scatter store stalls!).
    for (unsigned d = 0; d < 6; ++d) {
        const int32_t *s = src.v[d];
        int32_t *dst_p = ws.sq.v[d];
        for (unsigned j = 0; j < count; ++j) {
            dst_p[j] = s[ws.q_perm[j]];
        }
    }
}

static inline void sweep_identity_bvh(const GroupColliderWorkspace &ws, const Grid<Q> &qgrid,
                                      const Mask *eligible, const uint16_t *q_perm,
                                      unsigned count, bool use_blocks, Result &out) {
    auto q_id = [&](unsigned q) -> unsigned { return q_perm ? unsigned(q_perm[q]) : q; };
    unsigned i = 0;
    if (use_blocks) {
        for (; i + 64 <= count; i += 64) {
            Box boxes[8];
            boxes[0] = hull8_outer(qgrid, i);
            Box outer = boxes[0];
            for (unsigned k = 1; k < 8; ++k) {
                boxes[k] = hull8_outer(qgrid, i + 8 * k);
                extend<false>(outer, boxes[k]);
            }
            // Compute per-packet eligibility ONCE (8 packets) and fold into 64-block allowed
            // (eliminates double random gather of eligible[q_perm[j]]!).
            Mask p_allow[8];
            Mask allowed{};
            for (unsigned k = 0; k < 8; ++k) {
                Mask pa{};
                for (unsigned q = 0; q < 8; ++q) {
                    unsigned oq = q_id(i + 8 * k + q);
                    pa[0] |= eligible[oq][0];
                    pa[1] |= eligible[oq][1];
                    pa[2] |= eligible[oq][2];
                }
                p_allow[k] = pa;
                allowed[0] |= pa[0];
                allowed[1] |= pa[1];
                allowed[2] |= pa[2];
            }
            Mask possible = scan_identity_bvh(ws, outer, allowed);
            const unsigned coarse = population(possible);
            if (coarse == 0) {
                for (unsigned j = i; j < i + 64; ++j) out[q_id(j)] = Mask{};
                continue;
            }
            Mask certain{};
            unsigned unresolved = coarse;
            if (coarse >= 32) {
                Box inner = hull64_inner(qgrid, i);
                // Only run inner BVH scan if inner could possibly hit parents (avoid wasted scan on scattered 3D blocks).
                if (hit(ws.all_outer, inner)) {
                    certain = scan_identity_bvh(ws, inner, possible);
                    for (unsigned w = 0; w < 3; ++w) possible[w] ^= certain[w];
                    unresolved = population(possible);
                }
            }
            if (unresolved == 0) {
                for (unsigned j = i; j < i + 64; ++j) {
                    unsigned oq = q_id(j);
                    out[oq][0] = certain[0] & eligible[oq][0];
                    out[oq][1] = certain[1] & eligible[oq][1];
                    out[oq][2] = certain[2] & eligible[oq][2];
                }
                continue;
            }
            for (unsigned k = 0; k < 8; ++k) {
                Mask pkt_poss = {
                    possible[0] & p_allow[k][0],
                    possible[1] & p_allow[k][1],
                    possible[2] & p_allow[k][2],
                };
                refine_soa8_identity(ws, qgrid, eligible, q_perm, i + 8 * k, pkt_poss, certain, boxes[k], out);
            }
        }
    }
    while (i + 8 <= count) {
        Box pkt_outer, pkt_inner;
        hull8_both(qgrid, i, pkt_outer, pkt_inner);
        Mask allowed{};
        for (unsigned j = i; j < i + 8; ++j) {
            unsigned oq = q_id(j);
            allowed[0] |= eligible[oq][0];
            allowed[1] |= eligible[oq][1];
            allowed[2] |= eligible[oq][2];
        }
        Mask possible = scan_identity_bvh(ws, pkt_outer, allowed);
        Mask certain = scan_identity_bvh(ws, pkt_inner, possible);
        for (unsigned w = 0; w < 3; ++w) possible[w] ^= certain[w];
        if ((possible[0] | possible[1] | possible[2]) == 0) {
            for (unsigned j = i; j < i + 8; ++j) {
                unsigned oq = q_id(j);
                out[oq][0] = certain[0] & eligible[oq][0];
                out[oq][1] = certain[1] & eligible[oq][1];
                out[oq][2] = certain[2] & eligible[oq][2];
            }
        } else {
            refine_soa8_identity(ws, qgrid, eligible, q_perm, i, possible, certain, pkt_outer, out);
        }
        i += 8;
    }
    for (; i < count; ++i) {
        unsigned oq = q_id(i);
        out[oq] = scan_identity_bvh(ws, qgrid.at(i), eligible[oq]);
    }
}

static inline void sweep_reordered_bvh(const GroupColliderWorkspace &ws, const Grid<Q> &qgrid,
                                       const Mask *eligible, const uint16_t *q_perm,
                                       unsigned count, Result &out) {
    auto q_id = [&](unsigned q) -> unsigned { return q_perm ? unsigned(q_perm[q]) : q; };
    unsigned i = 0;
    for (; i + 64 <= count; i += 64) {
        Box boxes[8];
        boxes[0] = hull8_outer(qgrid, i);
        Box outer = boxes[0];
        for (unsigned k = 1; k < 8; ++k) {
            boxes[k] = hull8_outer(qgrid, i + 8 * k);
            extend<false>(outer, boxes[k]);
        }
        Mask allowed{};
        for (unsigned j = i; j < i + 64; ++j) {
            unsigned oq = q_id(j);
            allowed[0] |= eligible[oq][0];
            allowed[1] |= eligible[oq][1];
            allowed[2] |= eligible[oq][2];
        }
        Mask dummy{};
        uint32_t poss_leaves = scan_reordered_leaves(ws, outer, allowed, dummy, false);
        if (!poss_leaves) {
            for (unsigned j = i; j < i + 64; ++j) out[q_id(j)] = Mask{};
            continue;
        }
        Mask certain{};
        if (unsigned(__builtin_popcount(poss_leaves)) >= 4) {
            Box inner = hull64_inner(qgrid, i);
            uint32_t rem_leaves = 0;
            for (unsigned m = 0; m < 3; ++m) {
                unsigned lm = (poss_leaves >> (m * 8)) & 0xFFu;
                if (!lm) continue;
                if (lm == 0xFFu && hit(ws.mid_inner[m], inner)) {
                    certain[0] |= ws.mid_mask[m][0];
                    certain[1] |= ws.mid_mask[m][1];
                    certain[2] |= ws.mid_mask[m][2];
                    continue;
                }
                unsigned full = scan8(ws.block_inner, m * 8, inner) & lm;
                for (unsigned f = full; f; f &= f - 1) {
                    unsigned k = __builtin_ctz(f);
                    const Mask &lmask = ws.leaf_mask[m * 8 + k];
                    certain[0] |= lmask[0];
                    certain[1] |= lmask[1];
                    certain[2] |= lmask[2];
                }
                rem_leaves |= (lm & ~full) << (m * 8);
            }
            poss_leaves = rem_leaves;
        }
        if (!poss_leaves) {
            for (unsigned j = i; j < i + 64; ++j) {
                unsigned oq = q_id(j);
                out[oq][0] = certain[0] & eligible[oq][0];
                out[oq][1] = certain[1] & eligible[oq][1];
                out[oq][2] = certain[2] & eligible[oq][2];
            }
            continue;
        }
        for (unsigned k = 0; k < 8; ++k) {
            Box po, pi;
            hull8_both(qgrid, i + 8 * k, po, pi);
            Mask p_cert = certain;
            uint32_t p_leaves = 0;
            for (unsigned m = 0; m < 3; ++m) {
                unsigned lm = (poss_leaves >> (m * 8)) & 0xFFu;
                if (!lm || !hit(ws.mid_outer[m], po)) continue;
                lm &= scan8(ws.block_outer, m * 8, po);
                if (!lm) continue;
                unsigned full = scan8(ws.block_inner, m * 8, pi) & lm;
                for (unsigned f = full; f; f &= f - 1) {
                    unsigned bk = __builtin_ctz(f);
                    const Mask &lmask = ws.leaf_mask[m * 8 + bk];
                    p_cert[0] |= lmask[0];
                    p_cert[1] |= lmask[1];
                    p_cert[2] |= lmask[2];
                }
                p_leaves |= (lm & ~full) << (m * 8);
            }
            refine_soa8_reordered(ws, qgrid, eligible, q_perm, i + 8 * k, p_leaves, p_cert, po, out);
        }
    }
    while (i + 8 <= count) {
        Box po, pi;
        hull8_both(qgrid, i, po, pi);
        Mask allowed{};
        for (unsigned j = i; j < i + 8; ++j) {
            unsigned oq = q_id(j);
            allowed[0] |= eligible[oq][0];
            allowed[1] |= eligible[oq][1];
            allowed[2] |= eligible[oq][2];
        }
        Mask cert{};
        uint32_t leaves = scan_reordered_leaves(ws, po, allowed, cert, false);
        if (leaves) {
            uint32_t rem = 0;
            for (unsigned m = 0; m < 3; ++m) {
                unsigned lm = (leaves >> (m * 8)) & 0xFFu;
                if (!lm) continue;
                unsigned full = scan8(ws.block_inner, m * 8, pi) & lm;
                for (unsigned f = full; f; f &= f - 1) {
                    unsigned bk = __builtin_ctz(f);
                    const Mask &lmask = ws.leaf_mask[m * 8 + bk];
                    cert[0] |= lmask[0];
                    cert[1] |= lmask[1];
                    cert[2] |= lmask[2];
                }
                rem |= (lm & ~full) << (m * 8);
            }
            leaves = rem;
        }
        refine_soa8_reordered(ws, qgrid, eligible, q_perm, i, leaves, cert, po, out);
        i += 8;
    }
    for (; i < count; ++i) {
        unsigned oq = q_id(i);
        out[oq] = scan_reordered_single(ws, qgrid.at(i), eligible[oq]);
    }
}

// Detect if queries are spatially incoherent across 8-query packets (handles span >= 2u,
// catching shuffled, straddling, partial47/48/143/144, clusters2/3, and extreme_last!).
static inline bool queries_need_morton_sort(const Grid<Q> &q, unsigned count, Box &q_all) {
    if (count < 64) return false;
    unsigned np = count / 8;
    Box p_out[Q / 8];
    Box p_in;
    hull8_both(q, 0, p_out[0], p_in);
    q_all = p_out[0];
    uint64_t disjoint_mask = 0;
    auto is_disjoint = [](const Box &inb) -> bool {
        return (inb[0] > inb[3]) || (inb[1] > inb[4]) || (inb[2] > inb[5]);
    };
    if (is_disjoint(p_in)) disjoint_mask |= 1ULL;
    for (unsigned p = 1; p < np; ++p) {
        hull8_both(q, p * 8, p_out[p], p_in);
        extend<false>(q_all, p_out[p]);
        if (is_disjoint(p_in)) disjoint_mask |= 1ULL << p;
    }
    for (unsigned i = np * 8; i < count; ++i) extend<false>(q_all, q.at(i));

    uint32_t qspan[3];
    for (unsigned d = 0; d < 3; ++d)
        qspan[d] = (uint32_t(q_all[3 + d]) ^ 0x80000000u) - (uint32_t(q_all[d]) ^ 0x80000000u);
    if ((qspan[0] | qspan[1] | qspan[2]) < 2u) return false;

    unsigned scattered = 0;
    for (unsigned p = 0; p < np; ++p) {
        if (!((disjoint_mask >> p) & 1ULL)) continue;
        for (unsigned d = 0; d < 3; ++d) {
            if (qspan[d] >= 2u) {
                uint32_t ps = (uint32_t(p_out[p][3 + d]) ^ 0x80000000u) -
                              (uint32_t(p_out[p][d]) ^ 0x80000000u);
                if (ps >= (qspan[d] >> 1)) {
                    ++scattered;
                    break;
                }
            }
        }
    }
    return scattered >= (np / 3);
}

enum Route { flat, packet, block, guarded, split };

template<Route route>
__attribute__((noinline)) static void gather(const Input &in, Result &out) {
    if constexpr (route == flat) {
        bool ok = true;
        for (unsigned j = 0; j < P; ++j) {
            ok &= valid(in.parents[j]);
            for (unsigned d = 0; d < 6; ++d) tls_ws.g.v[d][j] = in.parents[j][d];
        }
        for (unsigned i = 0; i < in.count; ++i) ok &= valid(in.q.at(i));
        require(ok);
        for (unsigned i = 0; i < in.count; ++i) {
            auto mask = scan_flat_grid(tls_ws.g, in.q.at(i));
            for (unsigned w = 0; w < 3; ++w) out[i][w] = mask[w] & in.eligible[i][w];
        }
        return;
    }

    if (in.count <= 8) {
        gather_short_direct(in, out);
        return;
    }

    // Distinct routes:
    // - packet:  fresh identity 3-level BVH-8 + 8-query SoA-8 packets
    // - block:   fresh identity 3-level BVH-8 + 64-query blocks + 64-bucket Morton query sort when scattered
    // - guarded: fresh Morton Parent 3-level BVH-8 + 64-bucket Collision-Domain+Morton query sort
    // - split:   PERSISTENT dirty-checked Morton Parent 3-level BVH-8 (own TLS workspace) + 256-bucket sort
    GroupColliderWorkspace &ws = (route == split) ? tls_split_ws : tls_ws;
    constexpr bool allow_morton_parents = (route == guarded || route == split);
    constexpr bool use_persistent = (route == split);
    require(prepare_parents_bvh(in.parents, ws, allow_morton_parents, use_persistent) &&
            validate_grid_simd(in.q, in.count));

    const Grid<Q> *qptr = &in.q;
    const uint16_t *qperm = nullptr;
    if constexpr (route == block || route == guarded || route == split) {
        Box q_all{};
        if (queries_need_morton_sort(in.q, in.count, q_all)) {
            if constexpr (route == split) {
                morton_sort_queries<256>(in.q, in.eligible, in.count, q_all, ws);
            } else {
                morton_sort_queries<64>(in.q, in.eligible, in.count, q_all, ws);
            }
            qptr = &ws.sq;
            qperm = ws.q_perm;
        }
    }

    if (ws.reordered) {
        sweep_reordered_bvh(ws, *qptr, in.eligible, qperm, in.count, out);
    } else {
        sweep_identity_bvh(ws, *qptr, in.eligible, qperm, in.count, route != packet, out);
    }
}

static unsigned emit(const Result &out, unsigned count, uint32_t *events) {
    unsigned n = 0;
    for (unsigned i = 0; i < count; ++i)
        for (unsigned w = 0; w < 3; ++w)
            for (uint64_t t = out[i][w]; t; t &= t - 1)
                events[n++] = (i << 16) | (w * 64 + __builtin_ctzll(t));
    return n;
}

using Kernel = void(*)(const Input &, Result &);
constexpr Kernel kernels[] = {gather<flat>, gather<packet>, gather<block>, gather<guarded>, gather<split>};
static void read(void *p, size_t n) {
    require(bool(std::cin.read(static_cast<char *>(p), n)));
}
static void replay(const std::string &name, unsigned frames, const std::string &mode) {
    require(frames && frames <= 64);
    std::vector<Fixture> trace(frames);
    Result result;
    std::vector<uint32_t> events(P * Q);
    // Regression check: count == 0 must succeed with zero UB on all 5 routes!
    {
        Input empty_in{};
        empty_in.count = 0;
        for (unsigned j = 0; j < P; ++j) empty_in.parents[j] = {0, 0, 0, 0, 0, 0};
        for (Kernel k : kernels) k(empty_in, result);
    }
    for (auto &frame : trace) {
        auto &in = frame.input;
        read(&in.count, 4);
        require(in.count && in.count <= Q);
        read(in.parents, sizeof(in.parents));
        for (auto &axis : in.q.v) read(axis, in.count * sizeof(int32_t));
        read(in.eligible, in.count * sizeof(Mask));
        read(frame.expected, in.count * sizeof(Mask));
        for (Kernel k : kernels) {
            for (unsigned i = 0; i < in.count; ++i)
                for (unsigned w = 0; w < 3; ++w) result[i][w] = ~frame.expected[i][w];
            k(in, result);
            unsigned n = emit(result, in.count, events.data()), offset = 0;
            for (unsigned i = 0; i < in.count; ++i) {
                require(result[i] == frame.expected[i]);
                for (unsigned j = 0; j < P; ++j)
                    if (frame.expected[i][j / 64] >> (j % 64) & 1)
                        require(offset < n && events[offset++] == ((i << 16) | j));
            }
            require(offset == n);
        }
    }
    if (mode.empty()) return;
    const bool trial = mode != "--bench";
    using Clock = std::chrono::steady_clock;
    constexpr unsigned rounds = 24;
    unsigned loops = trace.front().input.count <= 8 ? 2048 : 96;
    std::vector<Input> stream;
    if (mode == "--stream") {
        loops = 3072;
        stream.reserve(loops);
        for (unsigned i = 0; i < loops; ++i) stream.push_back(trace[i % frames].input);
    }
    std::cout << name;
    for (bool consume : {false, true}) {
        double samples[4][rounds];
        unsigned order[4] = {0, 1, 2, 3};
        for (unsigned r = 0; r < rounds; ++r) {
            for (unsigned arm : order) {
                auto start = Clock::now();
                for (unsigned i = 0; i < loops; ++i) {
                    auto &in = stream.empty() ? trace[i % frames].input : stream[i];
                    kernels[arm + (trial && arm != 0)](in, result);
                    asm volatile("" : : "r"(result.data()) : "memory");
                    if (consume) {
                        unsigned n = emit(result, in.count, events.data());
                        asm volatile("" : : "r"(events.data()), "r"(n) : "memory");
                    }
                }
                auto elapsed = std::chrono::duration<double, std::nano>(Clock::now() - start);
                samples[arm][r] = elapsed.count() / loops;
            }
            std::next_permutation(order, order + 4);
        }
        for (auto &arm : samples) {
            std::sort(arm, arm + rounds);
            std::cout << " " << (arm[rounds / 2 - 1] + arm[rounds / 2]) / 2;
        }
    }
    std::cout << "\n";
}
int main(int argc, char **argv) {
    try {
        uint32_t count;
        read(&count, 4);
        require(count && count <= 64);
        while (count--) {
            char text[32] = {};
            uint32_t frames;
            read(text, 31);
            read(&frames, 4);
            replay(text, frames, argc == 2 ? argv[1] : "");
        }
        require(std::cin.peek() == EOF);
        std::cout << "parity ok\n";
    } catch (const std::exception &e) {
        std::cerr << e.what() << "\n";
        return 1;
    }
}
