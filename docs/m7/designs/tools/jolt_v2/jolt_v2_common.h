// Sapphire Engine M7 — PhysicsCore v2 Real Upstream Jolt 5.7.0 C++17 Suite
// Jolt side of the shared header: the allocation guard and the timing helpers. The extern "C"
// Rust <-> C++ contract is in jolt_v2_abi.h. The cross-language layouts, ScopedDeterministicFpMode
// and every rule that needs no Jolt type are in jolt_v2_pure.h and jolt_v2_delta.h.
#pragma once

#include <Jolt/Jolt.h>
#include <Jolt/Core/Core.h>
#include <Jolt/Math/Math.h>
#include <Jolt/Core/Memory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/Body/BodyID.h>
#include <Jolt/Physics/Character/CharacterVirtual.h>
#include <Jolt/Physics/Collision/ObjectLayer.h>
#include <Jolt/Physics/PhysicsUpdateContext.h>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <vector>

// AddressSanitizer sees a slot of the arena below, or the temporary stack, as one valid buffer. These
// calls leave only the requested bytes valid. In every other build they do nothing.
#if defined(__has_feature)
#if __has_feature(address_sanitizer)
#include <sanitizer/asan_interface.h>
#endif
#endif
#ifndef ASAN_POISON_MEMORY_REGION
#define ASAN_POISON_MEMORY_REGION(ptr, size) ((void)(ptr), (void)(size))
#define ASAN_UNPOISON_MEMORY_REGION(ptr, size) ((void)(ptr), (void)(size))
#endif

// jolt_v2_pure.h splits a u64 mask word before it calls this: the Jolt function takes uint32 only.
#define SAPPHIRE_JOLT_V2_CTZ32 JPH::CountTrailingZeros
#include "jolt_v2_pure.h"
#include "jolt_v2_abi.h"

#if !defined(JPH_CROSS_PLATFORM_DETERMINISTIC) || !defined(JPH_DOUBLE_PRECISION)
#error "jolt_v2 requires D7 profile: JPH_DOUBLE_PRECISION and JPH_CROSS_PLATFORM_DETERMINISTIC"
#endif
#if defined(JPH_DEBUG_RENDERER)
#error "JPH_DEBUG_RENDERER must remain OFF in all Sapphire builds to preserve JPH_VERSION_ID"
#endif

static_assert(JPH_CACHE_LINE_SIZE == 128, "Expected 128 B cache line alignment");
static_assert(sizeof(JPH::ObjectLayer) == 8, "Expected 64-bit ObjectLayer");
static_assert(sizeof(JPH::BodyPair) == 8, "Expected 8 B BodyPair");
static_assert(sizeof(JPH::CharacterContact) == 160, "Expected 160 B CharacterContact");

namespace sapphire::jolt_v2 {

// Canonical 64-byte off-step simulation state sample (no padding or hidden state).
struct Sample64 {
    double position[3];
    float rotation[4];
    float linear[3];
    float angular[3];
};
static_assert(sizeof(Sample64) == 64, "Sample64 must be exactly 64 bytes");

// Canonical FNV-1a 64-bit hash with -0.0 canonicalization.
inline uint64_t fnv1a_init() { return 14695981039346656037ULL; }
inline uint64_t fnv1a_bytes(uint64_t h, const void *data, size_t n) {
    const auto *p = static_cast<const uint8_t *>(data);
    for (size_t i = 0; i < n; ++i) {
        h ^= static_cast<uint64_t>(p[i]);
        h *= 1099511628211ULL;
    }
    return h;
}
inline uint32_t canon_f32_bits(float v) {
    if (v == 0.0f) return 0u;
    uint32_t bits = 0;
    std::memcpy(&bits, &v, sizeof(bits));
    return bits;
}
inline uint64_t canon_f64_bits(double v) {
    if (v == 0.0) return 0ULL;
    uint64_t bits = 0;
    std::memcpy(&bits, &v, sizeof(bits));
    return bits;
}
inline uint64_t hash_sample(uint64_t h, const Sample64 &s) {
    for (double d : s.position) {
        uint64_t b = canon_f64_bits(d);
        h = fnv1a_bytes(h, &b, sizeof(b));
    }
    for (float f : s.rotation) {
        uint32_t b = canon_f32_bits(f);
        h = fnv1a_bytes(h, &b, sizeof(b));
    }
    for (float f : s.linear) {
        uint32_t b = canon_f32_bits(f);
        h = fnv1a_bytes(h, &b, sizeof(b));
    }
    for (float f : s.angular) {
        uint32_t b = canon_f32_bits(f);
        h = fnv1a_bytes(h, &b, sizeof(b));
    }
    return h;
}

// Monotonic wall & thread CPU timers (nanoseconds).
inline uint64_t now_thread_ns() {
    struct timespec ts {};
    clock_gettime(CLOCK_THREAD_CPUTIME_ID, &ts);
    return static_cast<uint64_t>(ts.tv_sec) * 1000000000ULL + static_cast<uint64_t>(ts.tv_nsec);
}
inline uint64_t now_wall_ns() {
    struct timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec) * 1000000000ULL + static_cast<uint64_t>(ts.tv_nsec);
}

inline double median_vec(std::vector<double> v) {
    if (v.empty()) return 0.0;
    std::sort(v.begin(), v.end());
    size_t m = v.size() / 2;
    return (v.size() & 1u) ? v[m] : 0.5 * (v[m - 1] + v[m]);
}

// Pre-committed scratch slots for Jolt's short-lived allocations, plus counters. While armed:
//   - a JPH::Allocate request that fits a free 64 KiB slot is served from the arena (arena_hits);
//   - every other JPH request, and every global operator new, is a backing allocation.
// "0 backing heap allocations, N served from the arena" is the claim; N is not zero. With `tally`
// set, requested_bytes sums what the armed code asked for, and the arena is not used.
struct AllocGuardState {
    std::atomic<bool> armed{false};
    std::atomic<uint64_t> backing_allocs{0};
    std::atomic<uint64_t> backing_bytes{0};
    std::atomic<uint64_t> arena_hits{0};
    std::atomic<bool> tally{false};
    std::atomic<uint64_t> requested_bytes{0};

    static constexpr size_t kNumSlots = 32;
    static constexpr size_t kSlotSize = 65536;
    alignas(128) uint8_t pool[kNumSlots][kSlotSize];
    std::atomic<uint32_t> slot_mask{0};

    bool owns_ptr(const void *p) const {
        auto addr = reinterpret_cast<uintptr_t>(p);
        auto base = reinterpret_cast<uintptr_t>(&pool[0][0]);
        auto end = base + kNumSlots * kSlotSize;
        return addr >= base && addr < end;
    }

    void *try_take_slot(size_t n) {
        if (n == 0 || n > kSlotSize || tally.load(std::memory_order_relaxed)) return nullptr;
        uint32_t cur = slot_mask.load(std::memory_order_relaxed);
        while (true) {
            uint32_t free_bits = ~cur;
            if (free_bits == 0) return nullptr;
            uint32_t idx = JPH::CountTrailingZeros(free_bits);
            uint32_t next = cur | (1u << idx);
            if (slot_mask.compare_exchange_weak(cur, next, std::memory_order_acquire, std::memory_order_relaxed)) {
                arena_hits.fetch_add(1, std::memory_order_relaxed);
                resize_slot(pool[idx], n);
                return pool[idx];
            }
        }
    }

    // `p` is the start of a slot that the caller holds; its first n bytes are valid from now on.
    static void resize_slot(void *p, size_t n) {
        ASAN_POISON_MEMORY_REGION(p, kSlotSize);
        ASAN_UNPOISON_MEMORY_REGION(p, n);
    }

    bool try_release_slot(void *p) {
        if (!owns_ptr(p)) return false;
        resize_slot(p, 0); // before another thread can take it
        auto addr = reinterpret_cast<uintptr_t>(p);
        auto base = reinterpret_cast<uintptr_t>(&pool[0][0]);
        uint32_t idx = static_cast<uint32_t>((addr - base) / kSlotSize);
        slot_mask.fetch_and(~(1u << idx), std::memory_order_release);
        return true;
    }

    void reset_counters() {
        backing_allocs.store(0, std::memory_order_seq_cst);
        backing_bytes.store(0, std::memory_order_seq_cst);
        arena_hits.store(0, std::memory_order_seq_cst);
        requested_bytes.store(0, std::memory_order_seq_cst);
    }
    void note_backing(size_t n) {
        backing_allocs.fetch_add(1, std::memory_order_relaxed);
        backing_bytes.fetch_add(n, std::memory_order_relaxed);
        requested_bytes.fetch_add(n, std::memory_order_relaxed);
    }
};

// Provided in jolt_v2_bench.cpp
AllocGuardState &alloc_guard();
void install_jolt_alloc_guard_once();

// Arms the guard for one block and adds what it saw to the caller's totals.
struct ArmedAllocGuard {
    uint64_t &backing;
    uint64_t &arena;
    ArmedAllocGuard(uint64_t &io_backing, uint64_t &io_arena) : backing(io_backing), arena(io_arena) {
        alloc_guard().reset_counters();
        alloc_guard().armed.store(true, std::memory_order_seq_cst);
    }
    ~ArmedAllocGuard() {
        auto &g = alloc_guard();
        g.armed.store(false, std::memory_order_seq_cst);
        backing += g.backing_allocs.load(std::memory_order_seq_cst);
        arena += g.arena_hits.load(std::memory_order_seq_cst);
    }
    ArmedAllocGuard(const ArmedAllocGuard &) = delete;
    ArmedAllocGuard &operator=(const ArmedAllocGuard &) = delete;
};

// Bytes that `make` requests from JPH::Allocate and operator new. Nothing is freed from the sum.
template <class F>
inline uint64_t measure_requested_bytes(F &&make) {
    auto &g = alloc_guard();
    g.reset_counters();
    g.tally.store(true, std::memory_order_seq_cst);
    g.armed.store(true, std::memory_order_seq_cst);
    make();
    g.armed.store(false, std::memory_order_seq_cst);
    g.tally.store(false, std::memory_order_seq_cst);
    return g.requested_bytes.load(std::memory_order_seq_cst);
}

// Peak-tracking TempAllocator wrapper.
struct PeakTempAllocator final : public JPH::TempAllocator {
    JPH::TempAllocatorImpl inner;
    size_t peak = 0;

    explicit PeakTempAllocator(JPH::uint size_bytes) : inner(size_bytes) {
        void *all = inner.Allocate(size_bytes);
        ASAN_POISON_MEMORY_REGION(all, size_bytes);
        inner.Free(all, size_bytes);
    }
    ~PeakTempAllocator() override {
        const JPH::uint size_bytes = static_cast<JPH::uint>(inner.GetSize());
        void *all = inner.Allocate(size_bytes);
        ASAN_UNPOISON_MEMORY_REGION(all, size_bytes);
        inner.Free(all, size_bytes);
    }
    void *Allocate(JPH::uint inSize) override {
        void *p = inner.Allocate(inSize);
        ASAN_UNPOISON_MEMORY_REGION(p, inSize);
        size_t u = inner.GetUsage();
        if (u > peak) peak = u;
        return p;
    }
    void Free(void *inAddress, JPH::uint inSize) override {
        ASAN_POISON_MEMORY_REGION(inAddress, inSize);
        inner.Free(inAddress, inSize);
    }
    void ResetPeak() { peak = 0; }
};

// Every controller of the suite starts from this, so that a move never needs more than the lane span.
struct SpanCharacterSettings final : public JPH::CharacterVirtualSettings {
    SpanCharacterSettings() { mMaxNumHits = FixedContactSpan256::kMaxQueryHits; }
};
inline bool fits_span(const JPH::CharacterVirtual &ch) { return ch.GetMaxNumHits() <= FixedContactSpan256::kMaxQueryHits; }

} // namespace sapphire::jolt_v2
