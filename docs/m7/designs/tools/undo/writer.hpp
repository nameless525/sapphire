// Offline private SZV-512 writer + FieldDeltaLogProbe LIFO field-delta log.
// The 74,752 B ring is the legacy control. The canonical two-tier 81,920 B form is in two_tier.hpp.
// Single owner, fenced image, disjoint input buffers.
// No allocation, callbacks or cancellation inside a swap or conversion.
#pragma once

#include <algorithm>
#include <array>
#include <cassert>
#include <cstdint>
#include <cstring>

#if defined(__ARM_NEON) || defined(__aarch64__)
#include <arm_neon.h>
#define UNDO_HAS_ASIMD 1
#elif defined(__AVX2__)
#include <immintrin.h>
#define UNDO_HAS_AVX2 1
#endif

#if __BYTE_ORDER__ != __ORDER_LITTLE_ENDIAN__
#error "This host control uses little-endian loads"
#endif

namespace undo {
using Byte = uint8_t;
using U = uint32_t;
constexpr U ringSize = 74752, reserve = 10240, header = 16, stripe = 512, slot = 518;

namespace detail {

struct ByteLuts {
    Byte popcnt[256]{};
    Byte compress[256][8]{};
    Byte expand[256][8]{};

    constexpr ByteLuts() {
        for (U m = 0; m < 256; ++m) {
            U c = 0;
            for (U j = 0; j < 8; ++j) {
                if ((m >> j) & 1u) {
                    compress[m][c] = Byte(j);
                    expand[m][j] = Byte(c);
                    ++c;
                } else {
                    expand[m][j] = 0x80;
                }
            }
            popcnt[m] = Byte(c);
        }
    }
};

struct WordLuts {
    Byte popcnt[16]{};
    Byte compress[16][16]{};

    constexpr WordLuts() {
        for (U m = 0; m < 16; ++m) {
            U out = 0, c = 0;
            for (U w = 0; w < 4; ++w) {
                if ((m >> w) & 1u) {
                    for (U b = 0; b < 4; ++b) compress[m][out++] = Byte(w * 4 + b);
                    ++c;
                }
            }
            popcnt[m] = Byte(c);
        }
    }
};

inline constexpr ByteLuts kByteLuts{};
inline constexpr WordLuts kWordLuts{};
inline constexpr U kLenMask[5] = {0u, 0x000000FFu, 0x0000FFFFu, 0x00FFFFFFu, 0xFFFFFFFFu};

inline void copyFast(Byte* __restrict dst, const Byte* __restrict src, U n) {
    if (n <= 16u) {
        if (n >= 8u) {
            uint64_t lo, hi;
            std::memcpy(&lo, src, 8);
            std::memcpy(&hi, src + n - 8, 8);
            std::memcpy(dst, &lo, 8);
            std::memcpy(dst + n - 8, &hi, 8);
        } else if (n >= 4u) {
            uint32_t lo, hi;
            std::memcpy(&lo, src, 4);
            std::memcpy(&hi, src + n - 4, 4);
            std::memcpy(dst, &lo, 4);
            std::memcpy(dst + n - 4, &hi, 4);
        } else if (n >= 2u) {
            uint16_t lo;
            std::memcpy(&lo, src, 2);
            std::memcpy(dst, &lo, 2);
            dst[n - 1] = src[n - 1];
        } else if (n == 1u) {
            dst[0] = src[0];
        }
        return;
    }
#if defined(UNDO_HAS_ASIMD)
    if (n == stripe) {
        for (U i = 0; i < stripe; i += 64) {
            uint8x16_t v0 = vld1q_u8(src + i + 0);
            uint8x16_t v1 = vld1q_u8(src + i + 16);
            uint8x16_t v2 = vld1q_u8(src + i + 32);
            uint8x16_t v3 = vld1q_u8(src + i + 48);
            vst1q_u8(dst + i + 0,  v0);
            vst1q_u8(dst + i + 16, v1);
            vst1q_u8(dst + i + 32, v2);
            vst1q_u8(dst + i + 48, v3);
        }
        return;
    }
#endif
    std::memcpy(dst, src, n);
}

inline void swap512Contiguous(Byte* a, Byte* b) {
#if defined(UNDO_HAS_ASIMD)
    for (U i = 0; i < stripe; i += 32) {
        uint8x16_t a0 = vld1q_u8(a + i);
        uint8x16_t a1 = vld1q_u8(a + i + 16);
        uint8x16_t b0 = vld1q_u8(b + i);
        uint8x16_t b1 = vld1q_u8(b + i + 16);
        vst1q_u8(a + i, b0);
        vst1q_u8(a + i + 16, b1);
        vst1q_u8(b + i, a0);
        vst1q_u8(b + i + 16, a1);
    }
#elif defined(UNDO_HAS_AVX2)
    for (U i = 0; i < stripe; i += 32) {
        __m256i va = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(a + i));
        __m256i vb = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(b + i));
        _mm256_storeu_si256(reinterpret_cast<__m256i*>(a + i), vb);
        _mm256_storeu_si256(reinterpret_cast<__m256i*>(b + i), va);
    }
#else
    for (U i = 0; i < stripe; i += 8) {
        uint64_t x, y;
        std::memcpy(&x, a + i, 8);
        std::memcpy(&y, b + i, 8);
        std::memcpy(a + i, &y, 8);
        std::memcpy(b + i, &x, 8);
    }
#endif
}

inline void xorContiguous(Byte* dst, const Byte* src, U n) {
    U i = 0;
#if defined(UNDO_HAS_ASIMD)
    for (; i + 32 <= n; i += 32) {
        uint8x16_t d0 = vld1q_u8(dst + i);
        uint8x16_t d1 = vld1q_u8(dst + i + 16);
        uint8x16_t s0 = vld1q_u8(src + i);
        uint8x16_t s1 = vld1q_u8(src + i + 16);
        vst1q_u8(dst + i, veorq_u8(d0, s0));
        vst1q_u8(dst + i + 16, veorq_u8(d1, s1));
    }
    for (; i + 16 <= n; i += 16) {
        vst1q_u8(dst + i, veorq_u8(vld1q_u8(dst + i), vld1q_u8(src + i)));
    }
#elif defined(UNDO_HAS_AVX2)
    for (; i + 32 <= n; i += 32) {
        __m256i vd = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(dst + i));
        __m256i vs = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(src + i));
        _mm256_storeu_si256(reinterpret_cast<__m256i*>(dst + i), _mm256_xor_si256(vd, vs));
    }
#endif
    for (; i + 8 <= n; i += 8) {
        uint64_t a, b;
        std::memcpy(&a, dst + i, 8);
        std::memcpy(&b, src + i, 8);
        a ^= b;
        std::memcpy(dst + i, &a, 8);
    }
    for (; i < n; ++i) dst[i] ^= src[i];
}

// Compute 512 B XOR diff plus canonical byteMap[8], wordMap[2], nz, words, packed
// in a single SIMD pass (zero branches, zero ring wrap checks).
struct StripeStats {
    uint64_t byteMap[8];
    uint64_t wordMap[2];
    U nz;
    U words;
    U packed;
};

inline void analyzeStripe512(const Byte* oldBytes, const Byte* nowBytes,
                             Byte* diffOut, StripeStats& st) {
    U nz = 0, words = 0, packed = 0;
    st.wordMap[0] = 0;
    st.wordMap[1] = 0;

#if defined(UNDO_HAS_ASIMD)
    const uint8x16_t zero = vdupq_n_u8(0);
    alignas(16) static constexpr Byte kBitWeights[16] = {
        1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128
    };
    const uint8x16_t weights = vld1q_u8(kBitWeights);

    for (U c = 0; c < 8; ++c) {
        const U off = c * 64;
        uint8x16_t d0 = veorq_u8(vld1q_u8(oldBytes + off + 0),  vld1q_u8(nowBytes + off + 0));
        uint8x16_t d1 = veorq_u8(vld1q_u8(oldBytes + off + 16), vld1q_u8(nowBytes + off + 16));
        uint8x16_t d2 = veorq_u8(vld1q_u8(oldBytes + off + 32), vld1q_u8(nowBytes + off + 32));
        uint8x16_t d3 = veorq_u8(vld1q_u8(oldBytes + off + 48), vld1q_u8(nowBytes + off + 48));
        vst1q_u8(diffOut + off + 0,  d0);
        vst1q_u8(diffOut + off + 16, d1);
        vst1q_u8(diffOut + off + 32, d2);
        vst1q_u8(diffOut + off + 48, d3);

        uint8x16_t w0 = vandq_u8(vmvnq_u8(vceqq_u8(d0, zero)), weights);
        uint8x16_t w1 = vandq_u8(vmvnq_u8(vceqq_u8(d1, zero)), weights);
        uint8x16_t w2 = vandq_u8(vmvnq_u8(vceqq_u8(d2, zero)), weights);
        uint8x16_t w3 = vandq_u8(vmvnq_u8(vceqq_u8(d3, zero)), weights);

        uint8x16_t p01 = vpaddq_u8(w0, w1);
        uint8x16_t p23 = vpaddq_u8(w2, w3);
        uint8x16_t q = vpaddq_u8(p01, p23);
        uint8x16_t r = vpaddq_u8(q, q);
        uint64_t bmask = vgetq_lane_u64(vreinterpretq_u64_u8(r), 0);
        st.byteMap[c] = bmask;
        if (!bmask) continue;

        nz += U(__builtin_popcountll(bmask));
        constexpr uint64_t nib = 0x1111111111111111ULL;
        uint64_t m3 = (bmask >> 3) & nib;
        uint64_t m2 = ((bmask >> 2) & nib) | m3;
        uint64_t m1 = ((bmask >> 1) & nib) | m2;
        uint64_t m0 = (bmask & nib) | m1;
        U wc = U(__builtin_popcountll(m0));
        words += wc;
        packed += wc + U(__builtin_popcountll(m1)) + U(__builtin_popcountll(m2))
                     + U(__builtin_popcountll(m3));

        // Pack bit 0 of each 4-bit nibble into 16 contiguous word-map bits.
        uint64_t x = m0;
        x = (x | (x >> 3)) & 0x0303030303030303ULL;
        x = (x | (x >> 6)) & 0x000F000F000F000FULL;
        x = (x | (x >> 12)) & 0x000000FF000000FFULL;
        uint16_t w16 = uint16_t(x | (x >> 24));
        st.wordMap[c >> 2] |= uint64_t(w16) << (16 * (c & 3));
    }
#elif defined(UNDO_HAS_AVX2)
    const __m256i zero = _mm256_setzero_si256();
    for (U c = 0; c < 8; ++c) {
        const U off = c * 64;
        __m256i d0 = _mm256_xor_si256(
            _mm256_loadu_si256(reinterpret_cast<const __m256i*>(oldBytes + off)),
            _mm256_loadu_si256(reinterpret_cast<const __m256i*>(nowBytes + off)));
        __m256i d1 = _mm256_xor_si256(
            _mm256_loadu_si256(reinterpret_cast<const __m256i*>(oldBytes + off + 32)),
            _mm256_loadu_si256(reinterpret_cast<const __m256i*>(nowBytes + off + 32)));
        _mm256_storeu_si256(reinterpret_cast<__m256i*>(diffOut + off), d0);
        _mm256_storeu_si256(reinterpret_cast<__m256i*>(diffOut + off + 32), d1);

        uint32_t mlo = ~uint32_t(_mm256_movemask_epi8(_mm256_cmpeq_epi8(d0, zero)));
        uint32_t mhi = ~uint32_t(_mm256_movemask_epi8(_mm256_cmpeq_epi8(d1, zero)));
        uint64_t bmask = uint64_t(mlo) | (uint64_t(mhi) << 32);
        st.byteMap[c] = bmask;
        if (!bmask) continue;

        nz += U(__builtin_popcountll(bmask));
        constexpr uint64_t nib = 0x1111111111111111ULL;
        uint64_t m3 = (bmask >> 3) & nib;
        uint64_t m2 = ((bmask >> 2) & nib) | m3;
        uint64_t m1 = ((bmask >> 1) & nib) | m2;
        uint64_t m0 = (bmask & nib) | m1;
        U wc = U(__builtin_popcountll(m0));
        words += wc;
        packed += wc + U(__builtin_popcountll(m1)) + U(__builtin_popcountll(m2))
                     + U(__builtin_popcountll(m3));

        uint64_t x = m0;
        x = (x | (x >> 3)) & 0x0303030303030303ULL;
        x = (x | (x >> 6)) & 0x000F000F000F000FULL;
        x = (x | (x >> 12)) & 0x000000FF000000FFULL;
        uint16_t w16 = uint16_t(x | (x >> 24));
        st.wordMap[c >> 2] |= uint64_t(w16) << (16 * (c & 3));
    }
#else
    for (U c = 0; c < 8; ++c) {
        const U off = c * 64;
        uint64_t bmask = 0;
        for (U b = 0; b < 8; ++b) {
            uint64_t x, y;
            std::memcpy(&x, oldBytes + off + b * 8, 8);
            std::memcpy(&y, nowBytes + off + b * 8, 8);
            uint64_t d = x ^ y;
            std::memcpy(diffOut + off + b * 8, &d, 8);
            if (!d) continue;
            constexpr uint64_t low = 0x7f7f7f7f7f7f7f7fULL;
            uint64_t hi = (((d & low) + low) | d) & ~low;
            // Compress the 8 MSBs into an 8-bit mask.
            uint64_t byteBits = ((hi >> 7) * 0x0102040810204080ULL) >> 56;
            bmask |= byteBits << (b * 8);
        }
        st.byteMap[c] = bmask;
        if (!bmask) continue;

        nz += U(__builtin_popcountll(bmask));
        constexpr uint64_t nib = 0x1111111111111111ULL;
        uint64_t m3 = (bmask >> 3) & nib;
        uint64_t m2 = ((bmask >> 2) & nib) | m3;
        uint64_t m1 = ((bmask >> 1) & nib) | m2;
        uint64_t m0 = (bmask & nib) | m1;
        U wc = U(__builtin_popcountll(m0));
        words += wc;
        packed += wc + U(__builtin_popcountll(m1)) + U(__builtin_popcountll(m2))
                     + U(__builtin_popcountll(m3));

        uint64_t x = m0;
        x = (x | (x >> 3)) & 0x0303030303030303ULL;
        x = (x | (x >> 6)) & 0x000F000F000F000FULL;
        x = (x | (x >> 12)) & 0x000000FF000000FFULL;
        uint16_t w16 = uint16_t(x | (x >> 24));
        st.wordMap[c >> 2] |= uint64_t(w16) << (16 * (c & 3));
    }
#endif
    st.nz = nz;
    st.words = words;
    st.packed = packed;
}

// Encode a 512 B stripe into canonical SZV-512 payload inside outBuf (must hold >= 544 B).
// Returns (mode << 14) | size, or 0 if stripe is completely unchanged.
inline U encodeStripeSzv512(const Byte* oldBytes, const Byte* nowBytes, Byte* outBuf) {
    alignas(16) Byte diff[stripe];
    StripeStats st;
    analyzeStripe512(oldBytes, nowBytes, diff, st);
    if (!st.words) return 0;

    U mode = 0, size = stripe;
    auto offer = [&](U candidate, U total) {
        if (total < size) { mode = candidate; size = total; }
    };
    offer(1, 64 + st.nz);
    offer(2, 16 + st.words * 4);
    offer(3, 16 + (st.words + 3) / 4 + st.packed);

    if (mode == 0) {
        std::memcpy(outBuf, diff, stripe);
    } else if (mode == 1) {
        std::memcpy(outBuf, st.byteMap, 64);
        const Byte* bmap = outBuf;
        Byte* p = outBuf + 64;
        for (U k = 0; k < 64; ++k) {
            Byte m = bmap[k];
            if (!m) continue;
            if (m == 0xFF) {
                std::memcpy(p, diff + k * 8, 8);
                p += 8;
                continue;
            }
#if defined(UNDO_HAS_ASIMD)
            uint8x8_t v = vld1_u8(diff + k * 8);
            uint8x8_t idx = vld1_u8(kByteLuts.compress[m]);
            vst1_u8(p, vtbl1_u8(v, idx));
            p += kByteLuts.popcnt[m];
#else
            const Byte* src = diff + k * 8;
            for (U bits = m; bits; bits &= bits - 1) {
                *p++ = src[__builtin_ctz(bits)];
            }
#endif
        }
        assert(U(p - outBuf) == size);
    } else if (mode == 2) {
        std::memcpy(outBuf, st.wordMap, 16);
        Byte* p = outBuf + 16;
#if defined(UNDO_HAS_ASIMD)
        for (U m = 0; m < 2; ++m) {
            uint64_t wm = st.wordMap[m];
            if (!wm) continue;
            for (U g = 0; g < 16; ++g, wm >>= 4) {
                U nib = U(wm & 0xFu);
                if (!nib) continue;
                uint8x16_t v = vld1q_u8(diff + m * 256 + g * 16);
                uint8x16_t idx = vld1q_u8(kWordLuts.compress[nib]);
                vst1q_u8(p, vqtbl1q_u8(v, idx));
                p += U(kWordLuts.popcnt[nib]) * 4;
            }
        }
#else
        for (U m = 0; m < 2; ++m) {
            for (uint64_t bits = st.wordMap[m]; bits; bits &= bits - 1) {
                U off = m * 256 + 4 * U(__builtin_ctzll(bits));
                std::memcpy(p, diff + off, 4);
                p += 4;
            }
        }
#endif
        assert(U(p - outBuf) == size);
    } else {
        std::memcpy(outBuf, st.wordMap, 16);
        const U codeBytes = (st.words + 3) / 4;
        Byte* codes = outBuf + 16;
        Byte* p = codes + codeBytes;

        // Fast path: every changed word is 1-byte wide (all width codes are 0).
        if (st.packed == st.words) {
            std::memset(codes, 0, codeBytes);
            if (st.words == 128) {
#if defined(UNDO_HAS_ASIMD)
                alignas(16) static constexpr Byte kEvery4th[16] = {
                    0, 4, 8, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
                };
                const uint8x16_t sel = vld1q_u8(kEvery4th);
                for (U i = 0; i < stripe; i += 64) {
                    uint8x16_t a0 = vqtbl1q_u8(vld1q_u8(diff + i + 0),  sel);
                    uint8x16_t a1 = vqtbl1q_u8(vld1q_u8(diff + i + 16), sel);
                    uint8x16_t a2 = vqtbl1q_u8(vld1q_u8(diff + i + 32), sel);
                    uint8x16_t a3 = vqtbl1q_u8(vld1q_u8(diff + i + 48), sel);
                    uint32_t u0 = vgetq_lane_u32(vreinterpretq_u32_u8(a0), 0);
                    uint32_t u1 = vgetq_lane_u32(vreinterpretq_u32_u8(a1), 0);
                    uint32_t u2 = vgetq_lane_u32(vreinterpretq_u32_u8(a2), 0);
                    uint32_t u3 = vgetq_lane_u32(vreinterpretq_u32_u8(a3), 0);
                    std::memcpy(p + 0,  &u0, 4);
                    std::memcpy(p + 4,  &u1, 4);
                    std::memcpy(p + 8,  &u2, 4);
                    std::memcpy(p + 12, &u3, 4);
                    p += 16;
                }
#else
                for (U i = 0; i < stripe; i += 4) *p++ = diff[i];
#endif
            } else {
                for (U m = 0; m < 2; ++m) {
                    for (uint64_t bits = st.wordMap[m]; bits; bits &= bits - 1) {
                        *p++ = diff[m * 256 + 4 * U(__builtin_ctzll(bits))];
                    }
                }
            }
        } else {
            U rank = 0;
            Byte curCode = 0;
            for (U m = 0; m < 2; ++m) {
                for (uint64_t bits = st.wordMap[m]; bits; bits &= bits - 1) {
                    U v;
                    std::memcpy(&v, diff + m * 256 + 4 * U(__builtin_ctzll(bits)), 4);
                    U len = 4 - U(__builtin_clz(v)) / 8;
                    std::memcpy(p, &v, 4);
                    p += len;
                    curCode |= Byte((len - 1) << (2 * (rank & 3)));
                    ++rank;
                    if ((rank & 3) == 0) {
                        codes[(rank >> 2) - 1] = curCode;
                        curCode = 0;
                    }
                }
            }
            if (rank & 3) codes[rank >> 2] = curCode;
        }
        assert(U(p - outBuf) == size);
    }
    return (mode << 14) | size;
}

// Decode a contiguous sealed SZV-512 frame payload [cur .. cur + payloadLen) into image.
inline void restoreContiguousSzv512(const Byte* cur, U payloadLen, Byte* image, U extent) {
    const Byte* const endPtr = cur + payloadLen;
    while (cur < endPtr) {
        U id;
        uint16_t code;
        std::memcpy(&id, cur, 4);
        std::memcpy(&code, cur + 4, 2);
        const U base = id * stripe;
        const U n = std::min(stripe, extent - base);
        const U mode = code >> 14;
        const U sz = code & 16383u;
        const Byte* mask = cur + 6;
        const Byte* nextRec = mask + sz;
        Byte* dst = image + base;

        if (mode == 0) {
            xorContiguous(dst, mask, n);
        } else if (mode == 1) {
            const Byte* pos = mask + 64;
            if (n == stripe) {
                for (U k = 0; k < 64; ++k) {
                    Byte m = mask[k];
                    if (!m) continue;
                    if (m == 0xFF) {
                        uint64_t a, b;
                        std::memcpy(&a, dst + k * 8, 8);
                        std::memcpy(&b, pos, 8);
                        a ^= b;
                        std::memcpy(dst + k * 8, &a, 8);
                        pos += 8;
                        continue;
                    }
#if defined(UNDO_HAS_ASIMD)
                    if (pos + 8 <= nextRec) {
                        uint8x8_t packed8 = vld1_u8(pos);
                        uint8x8_t expanded = vtbl1_u8(packed8, vld1_u8(kByteLuts.expand[m]));
                        uint8x8_t cur8 = vld1_u8(dst + k * 8);
                        vst1_u8(dst + k * 8, veor_u8(cur8, expanded));
                        pos += kByteLuts.popcnt[m];
                        continue;
                    }
#endif
                    Byte* d = dst + k * 8;
                    for (U bits = m; bits; bits &= bits - 1) {
                        d[__builtin_ctz(bits)] ^= *pos++;
                    }
                }
            } else {
                for (U k = 0; k < 64; ++k) {
                    Byte m = mask[k];
                    for (U bits = m; bits; bits &= bits - 1) {
                        U off = k * 8 + U(__builtin_ctz(bits));
                        Byte v = *pos++;
                        if (off < n) dst[off] ^= v;
                    }
                }
            }
            assert(pos == nextRec);
        } else if (mode == 2) {
            const Byte* pos = mask + 16;
            for (U m = 0; m < 2; ++m) {
                uint64_t bits;
                std::memcpy(&bits, mask + m * 8, 8);
                for (; bits; bits &= bits - 1) {
                    U off = m * 256 + 4 * U(__builtin_ctzll(bits));
                    if (off + 4 <= n) {
                        U a, b;
                        std::memcpy(&a, dst + off, 4);
                        std::memcpy(&b, pos, 4);
                        a ^= b;
                        std::memcpy(dst + off, &a, 4);
                        pos += 4;
                    } else {
                        for (U j = 0; j < 4; ++j, ++pos)
                            if (off + j < n) dst[off + j] ^= *pos;
                    }
                }
            }
            assert(pos == nextRec);
        } else {
            uint64_t wm0, wm1;
            std::memcpy(&wm0, mask, 8);
            std::memcpy(&wm1, mask + 8, 8);
            const U words = U(__builtin_popcountll(wm0) + __builtin_popcountll(wm1));
            const Byte* codes = mask + 16;
            const Byte* pos = codes + (words + 3) / 4;
            U rank = 0;
            uint64_t maps[2] = {wm0, wm1};
            if (n == stripe && words == 128 && U(nextRec - pos) == 128) {
#if defined(UNDO_HAS_ASIMD)
                for (U i = 0; i < 128; i += 16) {
                    uint8x16x4_t lane = vld4q_u8(dst + i * 4);
                    lane.val[0] = veorq_u8(lane.val[0], vld1q_u8(pos + i));
                    vst4q_u8(dst + i * 4, lane);
                }
#else
                for (U i = 0; i < 128; ++i) dst[i * 4] ^= pos[i];
#endif
                pos += 128;
            } else if (n == stripe) {
                for (U m = 0; m < 2; ++m) {
                    for (uint64_t bits = maps[m]; bits; bits &= bits - 1) {
                        U off = m * 256 + 4 * U(__builtin_ctzll(bits));
                        U len = 1u + ((codes[rank >> 2] >> (2 * (rank & 3))) & 3u);
                        if (pos + 4 <= nextRec) {
                            U a, b;
                            std::memcpy(&a, dst + off, 4);
                            std::memcpy(&b, pos, 4);
                            a ^= (b & kLenMask[len]);
                            std::memcpy(dst + off, &a, 4);
                            pos += len;
                        } else {
                            for (U j = 0; j < len; ++j) dst[off + j] ^= *pos++;
                        }
                        ++rank;
                    }
                }
            } else {
                for (U m = 0; m < 2; ++m) {
                    for (uint64_t bits = maps[m]; bits; bits &= bits - 1) {
                        U off = m * 256 + 4 * U(__builtin_ctzll(bits));
                        U len = 1u + ((codes[rank >> 2] >> (2 * (rank & 3))) & 3u);
                        for (U j = 0; j < len; ++j, ++pos)
                            if (off + j < n) dst[off + j] ^= *pos;
                        ++rank;
                    }
                }
            }
            assert(pos == nextRec);
        }
        cur = nextRec;
    }
}

} // namespace detail

// All positions are relative to a single private reservation, including scratch.
struct Ring {
    Byte* bytes;
    U start;

    U index(U p) const {
        assert(p < reserve);
        p += start;
        return p < ringSize ? p : p - ringSize;
    }
    Byte& operator[](U p) const { return bytes[index(p)]; }
    void read(U p, void* out, U n) const {
        if (!n) return;
        U i = index(p), a = std::min(n, ringSize - i);
        std::memcpy(out, bytes + i, a);
        if (a < n) std::memcpy(static_cast<Byte*>(out) + a, bytes, n - a);
    }
    void write(U p, const void* src, U n) const {
        if (!n) return;
        U i = index(p), a = std::min(n, ringSize - i);
        std::memcpy(bytes + i, src, a);
        if (a < n) std::memcpy(bytes, static_cast<const Byte*>(src) + a, n - a);
    }
    void zero(U p, U n) const {
        if (!n) return;
        U i = index(p), a = std::min(n, ringSize - i);
        std::memset(bytes + i, 0, a);
        if (a < n) std::memset(bytes, 0, n - a);
    }
    template<class T = U> T get(U p) const {
        T v;
        U i = index(p);
        if (i + sizeof v <= ringSize) std::memcpy(&v, bytes + i, sizeof v);
        else read(p, &v, sizeof v);
        return v;
    }
    template<class T> void put(U p, T v) const { write(p, &v, sizeof v); }
    void move(U dst, U src, U n) const {
        if (!n || dst == src) return;
        U d = index(dst), s = index(src);
        if (std::max(d, s) + n <= ringSize) {
            std::memmove(bytes + d, bytes + s, n);
            return;
        }
        // Bounce through stack chunking so wrapped moves never fall back to byte-by-byte loops.
        Byte tmp[slot];
        if (n <= sizeof tmp) {
            read(src, tmp, n);
            write(dst, tmp, n);
        } else if (dst < src) {
            for (U off = 0; off < n; off += sizeof tmp) {
                U chunk = std::min<U>(sizeof tmp, n - off);
                read(src + off, tmp, chunk);
                write(dst + off, tmp, chunk);
            }
        } else {
            for (U rem = n; rem > 0;) {
                U chunk = std::min<U>(sizeof tmp, rem);
                rem -= chunk;
                read(src + rem, tmp, chunk);
                write(dst + rem, tmp, chunk);
            }
        }
    }
    void swapRaw(U a, U b) const {
        U i = index(a), j = index(b);
        if (std::max(i, j) + stripe <= ringSize) {
            detail::swap512Contiguous(bytes + i, bytes + j);
        } else {
            alignas(16) Byte tmpA[stripe];
            alignas(16) Byte tmpB[stripe];
            read(a, tmpA, stripe);
            read(b, tmpB, stripe);
            write(a, tmpB, stripe);
            write(b, tmpA, stripe);
        }
    }
};

inline U width(U v) { return 4 - __builtin_clz(v) / 8; } // v != 0

template<U scratch, bool fast = true> class Writer {
    static_assert(scratch == 0 || scratch == 64 || scratch == stripe);
    static constexpr bool separate = scratch == 0, staged = scratch == stripe;
    static constexpr U maxCap = 19;
public:
    static constexpr U cap = (reserve - header - scratch) / (slot + (separate ? stripe : 0));
    static constexpr U work = header + cap * slot;
    static constexpr U peak = work + (separate ? cap * stripe : scratch);

    bool begin(Ring area, U free, Byte* data, U size) {
        if (state == Open || state == Sealed || free < reserve || free > ringSize ||
            area.start >= ringSize || size > UINT32_MAX / slot * stripe) return false;
        ring = area;
        image = data;
        extent = size;
        count = done = 0;
        end = header;
        state = Open;
        return true;
    }
    bool store(U start, const Byte* src, U n) {
        if (state != Open) return false;
        if (start > extent || n > extent - start) return fail();
        if (!n) return true;
        // Capture the whole destination before the first byte is written.
        const bool linearRing = ring.start + peak <= ringSize;
        const Byte* const ringBase = ring.bytes + ring.start + header;
        for (U id = start / stripe; id <= (start + n - 1) / stripe; ++id) {
            U i = 0;
            if (linearRing) {
                for (; i < count; ++i) {
                    U k;
                    std::memcpy(&k, ringBase + i * slot, 4);
                    if (k == id) break;
                }
            } else {
                while (i < count && key(i) != id) ++i;
            }
            if (i != count) continue;
            if (count == cap) return fail();
            ring.put(at(count), id);
            U base = id * stripe, size = live(base);
            ring.write(raw(count), image + base, size);
            if (size < stripe) ring.zero(raw(count) + size, stripe - size);
            ++count;
        }
        std::memcpy(image + start, src, n);
        return true;
    }

    // Test hooks stop after the specified number of swaps or conversions.
    U seal(U stop = UINT32_MAX, U stopSwap = UINT32_MAX) {
        if (state != Open) return 0;
        // Stack-local keys & slotMap keep sizeof(Writer) at exactly 48 B (zero owner bloat)
        // while eliminating all O(N^2) ring reads during sorting.
        U keys[maxCap];
        Byte slotMap[maxCap];
        for (U i = 0; i < count; ++i) {
            keys[i] = key(i);
            slotMap[i] = Byte(i);
        }
        if (separate && fast && stopSwap == UINT32_MAX) {
            // Disjoint layout: raw preimages never overlap output; sort lightweight
            // (key, slotMap) index pairs on stack with zero 512 B block swaps.
            for (U i = 1; i < count; ++i) {
                U k = keys[i];
                Byte s = slotMap[i];
                U j = i;
                while (j > 0 && keys[j - 1] > k) {
                    keys[j] = keys[j - 1];
                    slotMap[j] = slotMap[j - 1];
                    --j;
                }
                keys[j] = k;
                slotMap[j] = s;
            }
        } else {
            U swaps = 0;
            for (U i = 0; i < count; ++i) {
                U best = i, id = keys[i];
                for (U j = i + 1; j < count; ++j) {
                    if (keys[j] < id) { best = j; id = keys[j]; }
                }
                if (best != i) {
                    U oldKey = keys[i];
                    keys[best] = oldKey;
                    keys[i] = id;
                    ring.put(at(best), oldKey);
                    ring.put(at(i), id);
                    ring.swapRaw(raw(i), raw(best));
                    if (++swaps == stopSwap) return fail();
                }
            }
        }
        U changed = 0;
        U firstId = 0;
        for (; done < count; ++done) {
            if (done == stop) return failWith(keys, slotMap);
            U old = end;
            encode(keys[done], slotMap[done]);
            if (end != old) {
                if (!changed) firstId = keys[done];
                ++changed;
            }
        }
        // Explicit firstId eliminates undocumented at(0) == header aliasing.
        ring.put(0, firstId);
        ring.put(4, changed);
        ring.put(8, end - header);
        ring.put(12, extent);
        if (done == stop) return failWith(keys, slotMap);
        state = Sealed;
        return end;
    }

    // Only this writer's trusted private prefix, never caller-supplied frames.
    bool restore() {
        return restoreImpl(nullptr, nullptr);
    }

private:
    Ring ring{};
    Byte* image{};
    U extent{}, count{}, done{}, end{};
    enum { Retired, Open, Sealed } state = Retired;

    bool fail() { restore(); return false; }
    bool failWith(const U* keys, const Byte* slotMap) { restoreImpl(keys, slotMap); return false; }
    U at(U i) const { return header + i * slot; }
    U raw(U i) const { return separate ? work + i * stripe : at(i) + 6; }
    U key(U i) const { return ring.get(at(i)); }
    U live(U base) const { return std::min(stripe, extent - base); }

    bool restoreImpl(const U* keys, const Byte* slotMap) {
        if (state == Retired) return false;
        const U payloadLen = end - header;
        if (payloadLen > 0) {
            if constexpr (fast) {
                U startIdx = ring.index(header);
                if (startIdx + payloadLen <= ringSize) {
                    detail::restoreContiguousSzv512(ring.bytes + startIdx, payloadLen, image, extent);
                } else {
                    alignas(16) Byte linearBuf[reserve];
                    ring.read(header, linearBuf, payloadLen);
                    detail::restoreContiguousSzv512(linearBuf, payloadLen, image, extent);
                }
            } else {
                restoreScalar();
            }
        }
        for (U i = done; i < count; ++i) {
            U id = keys ? keys[i] : key(i);
            U rawSlot = slotMap ? U(slotMap[i]) : i;
            U base = id * stripe;
            ring.read(raw(rawSlot), image + base, live(base));
        }
        state = Retired;
        return true;
    }

    void restoreScalar() {
        for (U p = header; p < end;) {
            U base = ring.get(p) * stripe, code = ring.get<uint16_t>(p + 4);
            U mode = code >> 14, mask = p + 6;
            p = mask + (code & 16383);
            if (!mode) {
                U r = ring.index(mask), n = live(base);
                if (r + n <= ringSize) {
                    Byte* left = image + base;
                    const Byte* right = ring.bytes + r;
                    for (U j = 0; j < n; ++j) left[j] ^= right[j];
                } else {
                    Byte tmp[stripe];
                    ring.read(mask, tmp, n);
                    for (U j = 0; j < n; ++j) image[base + j] ^= tmp[j];
                }
                continue;
            }
            U maps = mode == 1 ? 8 : 2, pos = mask + maps * 8, rank = 0;
            if (mode == 3) {
                U words = __builtin_popcountll(ring.get<uint64_t>(mask))
                        + __builtin_popcountll(ring.get<uint64_t>(mask + 8));
                pos += (words + 3) / 4;
            }
            for (U m = 0; m < maps; ++m) {
                for (auto bits = ring.get<uint64_t>(mask + 8 * m); bits; bits &= bits - 1) {
                    U unit = mode == 1 ? 1 : 4, n = unit;
                    U offset = (m * 64 + __builtin_ctzll(bits)) * unit;
                    if (mode == 3) n = 1 + ((ring[mask + 16 + rank / 4] >> (2 * (rank % 4))) & 3);
                    for (U j = 0; j < n; ++j, ++pos)
                        if (offset + j < live(base)) image[base + offset + j] ^= ring[pos];
                    ++rank;
                }
            }
            assert(pos == p);
        }
    }

    void encode(U id, U rawSlot) {
        U base = stripe * id, n = live(base);
        U src = raw(rawSlot), dst = end + 6;
        U r = ring.index(src);

        if constexpr (fast) {
            alignas(16) Byte oldBuf[stripe];
            alignas(16) Byte nowBuf[stripe];
            const Byte* oldPtr;
            const Byte* nowPtr;
            if (r + stripe <= ringSize) {
                oldPtr = ring.bytes + r;
            } else {
                ring.read(src, oldBuf, stripe);
                oldPtr = oldBuf;
            }
            if (n == stripe) {
                nowPtr = image + base;
            } else {
                std::memcpy(nowBuf, image + base, n);
                std::memset(nowBuf + n, 0, stripe - n);
                nowPtr = nowBuf;
            }

            alignas(16) Byte outBuf[544];
            U code = detail::encodeStripeSzv512(oldPtr, nowPtr, outBuf);
            if (!code) return;
            U size = code & 16383u;
            assert(dst + size <= at(done) + slot);
            ring.put(end, id);
            ring.put(end + 4, uint16_t(code));
            ring.write(dst, outBuf, size);
            end = dst + size;
            return;
        }

        // Plain scalar control path (fast == false) kept intact for apples-to-apples ratios.
        U mask = separate ? dst : work;
        bool linear = n == stripe && r + stripe <= ringSize;
        Byte* old = ring.bytes + r;
        Byte* now = image + base;
        auto delta = [&](U i) {
            if (linear) {
                U x, y;
                std::memcpy(&x, old + i, 4);
                std::memcpy(&y, now + i, 4);
                return x ^ y;
            }
            U v = 0;
            if (i + 4 <= n) std::memcpy(&v, now + i, 4);
            else if (i < n) std::memcpy(&v, now + i, n - i);
            return v ^ ring.get(src + i);
        };
        U mode = 0, size = stripe, prefix = 0;
        U nz = 0, words = 0, packed = 0;
        for (U m = 0; m < 2; ++m) {
            uint64_t bits = 0;
            for (U j = 0; j < 64; j += 4) {
                U pos = 256 * m + 4 * j;
                for (U k = 0; k < 4; ++k) {
                    U v = delta(pos + 4 * k);
                    if (!v) continue;
                    bits |= uint64_t(1) << (j + k);
                    ++words;
                    packed += width(v);
                    constexpr U low = 0x7f7f7f7f;
                    nz += __builtin_popcount((((v & low) + low) | v) & ~low);
                }
            }
            ring.put(mask + 8 * m, bits);
        }
        if (!words) return;
        auto offer = [&](U candidate, U pre, U body) {
            if (pre + body < size) { mode = candidate; size = pre + body; prefix = pre; }
        };
        offer(1, 64, nz);
        offer(2, 16, words * 4);
        offer(3, 16 + (words + 3) / 4, packed);

        bool shift = !separate && !staged && prefix;
        U start = (staged ? work : dst) + (shift ? 0 : prefix), out = start;
        if (mode == 0) {
            U d = ring.index(out);
            if (linear && d + stripe <= ringSize) {
                Byte* dest = ring.bytes + d;
                if (dest == old) {
                    for (U i = 0; i < stripe; ++i) dest[i] ^= now[i];
                } else {
                    for (U i = 0; i < stripe; ++i) dest[i] = old[i] ^ now[i];
                }
            } else {
                for (U i = 0; i < stripe; i += 4) ring.put(out + i, delta(i));
            }
            out += stripe;
        } else if (mode == 1) {
            for (U i = 0; i < stripe; i += 8) {
                Byte bits = 0;
                for (U j = 0; j < 8; j += 4) {
                    U v = delta(i + j);
                    for (U k = 0; k < 4; ++k, v >>= 8) {
                        if (Byte(v)) { bits |= 1u << (j + k); ring[out++] = Byte(v); }
                    }
                }
                ring[mask + i / 8] = bits;
            }
        } else {
            U rank = 0;
            for (U m = 0; m < 2; ++m) {
                for (auto bits = ring.get<uint64_t>(mask + 8 * m); bits; bits &= bits - 1) {
                    U v = delta(256 * m + 4 * __builtin_ctzll(bits));
                    U len = 4;
                    if (mode == 3) {
                        len = width(v);
                        auto& code = ring[mask + 16 + rank / 4];
                        if (!(rank % 4)) code = 0;
                        code |= (len - 1) << (2 * (rank % 4));
                        ++rank;
                    }
                    ring.write(out, &v, len);
                    out += len;
                }
            }
        }
        assert(out == start + size - prefix && dst + size <= at(done) + slot);
        if (shift) ring.move(dst + prefix, dst, size - prefix);
        if (staged) ring.move(dst, work, size);
        else if (!separate && prefix) ring.move(dst, work, prefix);
        ring.put(end, id);
        ring.put(end + 4, uint16_t((mode << 14) | size));
        end = dst + size;
    }
};

// One tier, LIFO, no per-field deduplication; does not qualify DeltaRingV4.
// Repeated 4 B writes to one field cost 8 B each, so 1,278 of them fill the reservation.
// - Zero 19-stripe cap cliff (tracks arbitrary distinct stripes up to byte budget)
// - Zero sorting, zero 512 B ring swaps, O(1) seal()
// - Compact 4 B trailer (offset_u24 << 8 | len_u8) for edits <= 255 B below 16 MiB;
//   12 B extended trailer (offset_u32, len_u32, 0u) for arbitrary u32 offsets/lengths.
// - Exact LIFO rollback parity across overlapping, repeated, and wrapped stores.
class FieldDeltaLogProbe {
public:
    static constexpr U magic = 0x34565244u; // "DRV4"
    static constexpr U peak = reserve;

    bool begin(Ring area, U free, Byte* data, U size) {
        if (state == Open || state == Sealed || free < reserve || free > ringSize ||
            area.start >= ringSize || size > UINT32_MAX / slot * stripe) return false;
        ring = area;
        image = data;
        extent = size;
        end = header;
        records = 0;
        linAvail = ringSize - area.start;
        state = Open;
        return true;
    }

    bool store(U start, const Byte* src, U n) {
        if (state != Open) return false;
        if (start > extent || n > extent - start) return fail();
        if (!n) return true;

        const bool compact = (n <= 255u) && (start < (1u << 24));
        const U meta = compact ? 4u : 12u;
        if (n > reserve - end || meta > reserve - end - n) return fail();

        if (end + n + meta <= linAvail) {
            Byte* dst = ring.bytes + ring.start + end;
            detail::copyFast(dst, image + start, n);
            if (compact) {
                U desc = (start << 8) | n;
                std::memcpy(dst + n, &desc, 4);
            } else {
                U ext[3] = {start, n, 0u};
                std::memcpy(dst + n, ext, 12);
            }
        } else {
            ring.write(end, image + start, n);
            if (compact) {
                U desc = (start << 8) | n;
                ring.put(end + n, desc);
            } else {
                U ext[3] = {start, n, 0u};
                ring.write(end + n, ext, 12);
            }
        }
        end += n + meta;
        ++records;
        detail::copyFast(image + start, src, n);
        return true;
    }

    U seal() {
        if (state != Open) return 0;
        U hdr[4] = {magic, records, end - header, extent};
        if (header <= linAvail) {
            std::memcpy(ring.bytes + ring.start, hdr, header);
        } else {
            ring.write(0, hdr, header);
        }
        state = Sealed;
        return end;
    }

    bool restore() {
        if (state == Retired) return false;
        U p = end;
        if (p <= linAvail) {
            const Byte* const base = ring.bytes + ring.start;
            while (p > header) {
                U desc;
                std::memcpy(&desc, base + p - 4, 4);
                U len = desc & 0xFFu;
                if (len != 0u) {
                    U off = desc >> 8;
                    p -= 4u + len;
                    detail::copyFast(image + off, base + p, len);
                } else {
                    U off, bigLen;
                    std::memcpy(&off, base + p - 12, 4);
                    std::memcpy(&bigLen, base + p - 8, 4);
                    p -= 12u + bigLen;
                    detail::copyFast(image + off, base + p, bigLen);
                }
            }
        } else {
            while (p > header) {
                U desc = ring.get(p - 4);
                U len = desc & 0xFFu;
                if (len != 0u) {
                    U off = desc >> 8;
                    p -= 4u + len;
                    ring.read(p, image + off, len);
                } else {
                    U off = ring.get(p - 12);
                    U bigLen = ring.get(p - 8);
                    p -= 12u + bigLen;
                    ring.read(p, image + off, bigLen);
                }
            }
        }
        assert(p == header);
        state = Retired;
        return true;
    }

    U recordCount() const { return records; }

private:
    Ring ring{};
    Byte* image{};
    U extent{}, end{}, records{}, linAvail{};
    enum { Retired, Open, Sealed } state = Retired;

    bool fail() { restore(); return false; }
};

} // namespace undo
