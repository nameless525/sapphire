// Sapphire Engine M7 — jolt_v2: every rule of the suite that needs no Jolt type.
// jolt_v2_bench.cpp and jolt_v2_rollback.cpp call these functions, and jolt_v2_pure_check.cpp tests
// them (with negative controls) on machines that have no Jolt source. Only +, -, *, /, sqrt and
// compares are used, so the results do not depend on libm or on fused arithmetic.
#pragma once

#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <limits>
#include <memory>
#include <vector>

#if defined(__APPLE__) && defined(__aarch64__)
#include <sys/sysctl.h>
#endif

namespace sapphire::jolt_v2 {

// JPH::CountTrailingZeros takes uint32 only (32 for 0), so a u64 mask word must be split.
// jolt_v2_common.h defines the macro as JPH::CountTrailingZeros; the check program uses this loop.
#if defined(SAPPHIRE_JOLT_V2_CTZ32)
inline uint32_t ctz32(uint32_t v) { return SAPPHIRE_JOLT_V2_CTZ32(v); }
#else
inline uint32_t ctz32(uint32_t v) {
    uint32_t n = 0;
    while (n < 32 && ((v >> n) & 1u) == 0) ++n;
    return n;
}
#endif
inline uint32_t ctz64(uint64_t word) {
    const uint32_t lo = static_cast<uint32_t>(word);
    return lo ? ctz32(lo) : 32u + ctz32(static_cast<uint32_t>(word >> 32));
}

// ---------------------------------------------------------------------------------------------
// Layouts shared with physics_core_v2.rs (decision record A3; D7, the paragraphs that name each layout)
// ---------------------------------------------------------------------------------------------
struct alignas(16) QbvhWindow128 {
    float center[3];
    uint32_t count_and_flags; // bits 0..3 leaf count (1..8), bits 4..31 zero
    uint16_t min_x[8];        // IEEE binary16, relative to center, rounded outward
    uint16_t max_x[8];
    uint16_t min_y[8];
    uint16_t max_y[8];
    uint16_t min_z[8];
    uint16_t max_z[8];
    uint16_t leaf_ids[8];     // index into the leaf slab, 0xFFFF in unused lanes
};
static_assert(sizeof(QbvhWindow128) == 128, "QbvhWindow128 must be 128 bytes");
static_assert(alignof(QbvhWindow128) == 16, "QbvhWindow128 align must be 16");
static_assert(offsetof(QbvhWindow128, center) == 0, "QbvhWindow128 center offset");
static_assert(offsetof(QbvhWindow128, count_and_flags) == 12, "QbvhWindow128 count_and_flags offset");
static_assert(offsetof(QbvhWindow128, min_x) == 16, "QbvhWindow128 min_x offset");
static_assert(offsetof(QbvhWindow128, max_x) == 32, "QbvhWindow128 max_x offset");
static_assert(offsetof(QbvhWindow128, min_y) == 48, "QbvhWindow128 min_y offset");
static_assert(offsetof(QbvhWindow128, max_y) == 64, "QbvhWindow128 max_y offset");
static_assert(offsetof(QbvhWindow128, min_z) == 80, "QbvhWindow128 min_z offset");
static_assert(offsetof(QbvhWindow128, max_z) == 96, "QbvhWindow128 max_z offset");
static_assert(offsetof(QbvhWindow128, leaf_ids) == 112, "QbvhWindow128 leaf_ids offset");

struct alignas(8) QbvhWindowTag24 {
    uint64_t handle_gen;     // 0 = empty slot
    uint64_t epoch;
    uint32_t query_mask;
    uint32_t exclusion_hash; // 0 = no exclusions
};
static_assert(sizeof(QbvhWindowTag24) == 24, "QbvhWindowTag24 must be 24 bytes");
static_assert(alignof(QbvhWindowTag24) == 8, "QbvhWindowTag24 align must be 8");
static_assert(offsetof(QbvhWindowTag24, handle_gen) == 0, "QbvhWindowTag24 handle_gen offset");
static_assert(offsetof(QbvhWindowTag24, epoch) == 8, "QbvhWindowTag24 epoch offset");
static_assert(offsetof(QbvhWindowTag24, query_mask) == 16, "QbvhWindowTag24 query_mask offset");
static_assert(offsetof(QbvhWindowTag24, exclusion_hash) == 20, "QbvhWindowTag24 exclusion_hash offset");

struct alignas(8) CharVirtualState120 {
    double pos_f64[3];
    double ground_pos_f64[3];
    float rot_f32[4];
    float vel_f32[3];
    float ground_normal_f32[3];
    float ground_vel_f32[3];
    float last_dt_f32;
    uint32_t ground_body_id;
    uint32_t ground_sub_shape_id;
    uint8_t ground_state;
    uint8_t ground_source; // 0 none, 1 body, 2 peer character
    uint8_t flags;         // bit 0 max hits exceeded, bit 1 supported
    uint8_t contact_count;
    uint16_t shape_variant;
    uint16_t pad;          // 0
};
static_assert(sizeof(CharVirtualState120) == 120, "CharVirtualState120 must be 120 bytes");
static_assert(alignof(CharVirtualState120) == 8, "CharVirtualState120 align must be 8");
static_assert(offsetof(CharVirtualState120, ground_pos_f64) == 24, "CharVirtualState120 ground_pos_f64 offset");
static_assert(offsetof(CharVirtualState120, rot_f32) == 48, "CharVirtualState120 rot_f32 offset");
static_assert(offsetof(CharVirtualState120, vel_f32) == 64, "CharVirtualState120 vel_f32 offset");
static_assert(offsetof(CharVirtualState120, ground_normal_f32) == 76, "CharVirtualState120 ground_normal_f32 offset");
static_assert(offsetof(CharVirtualState120, ground_vel_f32) == 88, "CharVirtualState120 ground_vel_f32 offset");
static_assert(offsetof(CharVirtualState120, last_dt_f32) == 100, "CharVirtualState120 last_dt_f32 offset");
static_assert(offsetof(CharVirtualState120, ground_body_id) == 104, "CharVirtualState120 ground_body_id offset");
static_assert(offsetof(CharVirtualState120, ground_sub_shape_id) == 108, "CharVirtualState120 ground_sub_shape_id offset");
static_assert(offsetof(CharVirtualState120, ground_state) == 112, "CharVirtualState120 ground_state offset");
static_assert(offsetof(CharVirtualState120, contact_count) == 115, "CharVirtualState120 contact_count offset");
static_assert(offsetof(CharVirtualState120, shape_variant) == 116, "CharVirtualState120 shape_variant offset");

struct alignas(8) CharVirtualContact88 {
    double pos_f64[3];
    float linear_vel_f32[3];
    float contact_normal_f32[3];
    float surface_normal_f32[3];
    float distance_f32;
    float fraction_f32;
    uint32_t body_b;
    uint32_t character_id_b;
    uint32_t sub_shape_b;
    uint8_t motion_type_b;
    uint8_t flags;  // 0 sensor, 1 had collision, 2 discarded, 3 can push, 4 back facing
    uint16_t order; // position in the controller's own contact list
    uint8_t pad[4]; // 0
};
static_assert(sizeof(CharVirtualContact88) == 88, "CharVirtualContact88 must be 88 bytes");
static_assert(alignof(CharVirtualContact88) == 8, "CharVirtualContact88 align must be 8");
static_assert(offsetof(CharVirtualContact88, linear_vel_f32) == 24, "CharVirtualContact88 linear_vel_f32 offset");
static_assert(offsetof(CharVirtualContact88, contact_normal_f32) == 36, "CharVirtualContact88 contact_normal_f32 offset");
static_assert(offsetof(CharVirtualContact88, surface_normal_f32) == 48, "CharVirtualContact88 surface_normal_f32 offset");
static_assert(offsetof(CharVirtualContact88, distance_f32) == 60, "CharVirtualContact88 distance_f32 offset");
static_assert(offsetof(CharVirtualContact88, fraction_f32) == 64, "CharVirtualContact88 fraction_f32 offset");
static_assert(offsetof(CharVirtualContact88, body_b) == 68, "CharVirtualContact88 body_b offset");
static_assert(offsetof(CharVirtualContact88, sub_shape_b) == 76, "CharVirtualContact88 sub_shape_b offset");
static_assert(offsetof(CharVirtualContact88, motion_type_b) == 80, "CharVirtualContact88 motion_type_b offset");
static_assert(offsetof(CharVirtualContact88, order) == 82, "CharVirtualContact88 order offset");
static_assert(offsetof(CharVirtualContact88, pad) == 84, "CharVirtualContact88 pad offset");

struct alignas(8) MoverSupportSoa8V2 {
    double cell_origin_f64[3];
    uint64_t static_bp_epoch;
    float px[8], py[8], pz[8];
    float vx[8], vy[8], vz[8];
    float safe_disk_cx[8], safe_disk_cz[8];
    float safe_radius_m[8]; // raw clearance: radius and skin are subtracted at the test
    uint32_t flags[8];      // bit 0 a Channel 0 mover is near, bit 1 Channel 4 low friction
    float support_nx[8], support_ny[8], support_nz[8];
    float support_d[8];     // n.p = d in cell-local coordinates
    uint32_t ground_body_id[8];
    uint32_t reserved[8];   // 0
};
static_assert(sizeof(MoverSupportSoa8V2) == 544, "MoverSupportSoa8V2 must be 544 bytes");
static_assert(alignof(MoverSupportSoa8V2) == 8, "MoverSupportSoa8V2 align must be 8");
static_assert(offsetof(MoverSupportSoa8V2, static_bp_epoch) == 24, "MoverSupportSoa8V2 static_bp_epoch offset");
static_assert(offsetof(MoverSupportSoa8V2, px) == 32, "MoverSupportSoa8V2 px offset");
static_assert(offsetof(MoverSupportSoa8V2, vx) == 128, "MoverSupportSoa8V2 vx offset");
static_assert(offsetof(MoverSupportSoa8V2, safe_disk_cx) == 224, "MoverSupportSoa8V2 safe_disk_cx offset");
static_assert(offsetof(MoverSupportSoa8V2, safe_radius_m) == 288, "MoverSupportSoa8V2 safe_radius_m offset");
static_assert(offsetof(MoverSupportSoa8V2, flags) == 320, "MoverSupportSoa8V2 flags offset");
static_assert(offsetof(MoverSupportSoa8V2, support_nx) == 352, "MoverSupportSoa8V2 support_nx offset");
static_assert(offsetof(MoverSupportSoa8V2, support_d) == 448, "MoverSupportSoa8V2 support_d offset");
static_assert(offsetof(MoverSupportSoa8V2, ground_body_id) == 480, "MoverSupportSoa8V2 ground_body_id offset");
static_assert(offsetof(MoverSupportSoa8V2, reserved) == 512, "MoverSupportSoa8V2 reserved offset");

// Truth 9: FlatRoadTile16V2 (16 B, align 4, zero pad)
struct alignas(4) FlatRoadTile16V2 {
    float plane_d_local; // n.p + d = 0 with p from the quadrant origin, n = the renormalized i16 normal
    int16_t nx_q16;
    int16_t ny_q16;
    int16_t nz_q16;
    uint16_t support_lut_idx;
    uint16_t material_id;
    uint16_t flags_slope; // bit 15: not certified, oil or crater, so queries take the mesh (as P5 reads it); bits 0-14: zero
};
static_assert(sizeof(FlatRoadTile16V2) == 16, "FlatRoadTile16V2 must be 16 bytes");
static_assert(alignof(FlatRoadTile16V2) == 4, "FlatRoadTile16V2 align must be 4");
static_assert(offsetof(FlatRoadTile16V2, nx_q16) == 4, "FlatRoadTile16V2 nx_q16 offset");
static_assert(offsetof(FlatRoadTile16V2, support_lut_idx) == 10, "FlatRoadTile16V2 support_lut_idx offset");
static_assert(offsetof(FlatRoadTile16V2, flags_slope) == 14, "FlatRoadTile16V2 flags_slope offset");
constexpr uint16_t kRoadTileUseMesh = 0x8000;

// ---------------------------------------------------------------------------------------------
// Floating-point environment
// ---------------------------------------------------------------------------------------------
#if defined(__aarch64__)
inline bool cpu_has_feat_afp() {
    static const bool has_afp = []() -> bool {
#if defined(__APPLE__)
        int val = 0;
        size_t len = sizeof(val);
        if (sysctlbyname("hw.optional.arm.FEAT_AFP", &val, &len, nullptr, 0) == 0) {
            return val != 0;
        }
#endif
#if defined(__ARM_FEATURE_AFP)
        return true;
#else
        return false;
#endif
    }();
    return has_afp;
}
#endif

// Put this thread in the floating-point mode of D7 ("Floating-point mode"):
//   - ARM64: RMode=0 (nearest-even), trap enables [15:8]=0, DN=1 (default NaN), FZ=0, FZ16=0, and
//            with FEAT_AFP also AH=0 and FIZ=0; the FPSR flags are cleared.
//   - x86-64: MXCSR = 0x1F80 (all traps masked, nearest-even, FTZ=0, DAZ=0, flags clear).
inline void enter_deterministic_fp_mode() {
#if defined(__aarch64__)
    uint64_t fpcr = 0;
    __asm__ volatile("mrs %0, fpcr" : "=r"(fpcr));
    uint64_t clear_mask = (1ULL << 24) | (3ULL << 22) | (1ULL << 19) | (0xFFULL << 8);
    if (cpu_has_feat_afp()) clear_mask |= 3ULL;
    fpcr = (fpcr & ~clear_mask) | (1ULL << 25);
    __asm__ volatile("msr fpcr, %0" : : "r"(fpcr));
    __asm__ volatile("msr fpsr, %0" : : "r"(static_cast<uint64_t>(0)));
#elif defined(__x86_64__)
    uint32_t det = 0x1F80u;
    __asm__ volatile("ldmxcsr %0" : : "m"(det));
#endif
}

// True when the control register of this thread holds the mode that enter_deterministic_fp_mode() sets.
inline bool in_deterministic_fp_mode() {
#if defined(__aarch64__)
    uint64_t fpcr = 0;
    __asm__ volatile("mrs %0, fpcr" : "=r"(fpcr));
    uint64_t mask = (1ULL << 25) | (1ULL << 24) | (3ULL << 22) | (1ULL << 19) | (0xFFULL << 8);
    if (cpu_has_feat_afp()) mask |= 3ULL;
    return (fpcr & mask) == (1ULL << 25);
#elif defined(__x86_64__)
    uint32_t mxcsr = 0;
    __asm__ volatile("stmxcsr %0" : "=m"(mxcsr));
    return (mxcsr & 0xFFC0u) == 0x1F80u; // bits 0..5 are the sticky flags
#else
    return true;
#endif
}

// Test helper: flush to zero and round up. A thread that then skips enter_deterministic_fp_mode() is
// in the wrong mode on every CPU, also where the default of a new thread is already the right one.
inline void enter_wrong_fp_mode() {
#if defined(__aarch64__)
    uint64_t fpcr = 0;
    __asm__ volatile("mrs %0, fpcr" : "=r"(fpcr));
    fpcr = (fpcr & ~((1ULL << 25) | (3ULL << 22))) | (1ULL << 24) | (1ULL << 22);
    __asm__ volatile("msr fpcr, %0" : : "r"(fpcr));
#elif defined(__x86_64__)
    uint32_t wrong = 0x1F80u | (1u << 15) | (2u << 13);
    __asm__ volatile("ldmxcsr %0" : : "m"(wrong));
#endif
}

// Saves the control and status registers, enters the mode, and restores both.
// Pool workers call enter_deterministic_fp_mode() from the thread-init callback instead: the pool
// owns those threads, so there is no caller state to give back.
struct ScopedDeterministicFpMode {
#if defined(__aarch64__)
    uint64_t saved_fpcr = 0;
    uint64_t saved_fpsr = 0;
    ScopedDeterministicFpMode() {
        __asm__ volatile("mrs %0, fpcr" : "=r"(saved_fpcr));
        __asm__ volatile("mrs %0, fpsr" : "=r"(saved_fpsr));
        enter_deterministic_fp_mode();
    }
    ~ScopedDeterministicFpMode() {
        __asm__ volatile("msr fpcr, %0" : : "r"(saved_fpcr));
        __asm__ volatile("msr fpsr, %0" : : "r"(saved_fpsr));
    }
#elif defined(__x86_64__)
    uint32_t saved_mxcsr = 0;
    ScopedDeterministicFpMode() {
        __asm__ volatile("stmxcsr %0" : "=m"(saved_mxcsr));
        enter_deterministic_fp_mode();
    }
    ~ScopedDeterministicFpMode() {
        __asm__ volatile("ldmxcsr %0" : : "m"(saved_mxcsr));
    }
#else
    ScopedDeterministicFpMode() {}
    ~ScopedDeterministicFpMode() {}
#endif
    ScopedDeterministicFpMode(const ScopedDeterministicFpMode &) = delete;
    ScopedDeterministicFpMode &operator=(const ScopedDeterministicFpMode &) = delete;
};

// Folds |a - b| (both in metres) into max_err. A value that is not finite can never pass a gate.
inline void fold_error_m(double &max_err, double a, double b) {
    const double err = std::isfinite(a) && std::isfinite(b) ? std::fabs(a - b)
                                                            : std::numeric_limits<double>::infinity();
    if (!(err <= max_err)) max_err = err;
}

// ---------------------------------------------------------------------------------------------
// Query window: directed binary16 bounds, fill and hit test
// ---------------------------------------------------------------------------------------------
inline float f16_to_f32(uint16_t h) {
    const uint32_t sign = static_cast<uint32_t>(h & 0x8000u) << 16;
    const uint32_t exp = (h >> 10) & 0x1Fu;
    const uint32_t man = h & 0x3FFu;
    uint32_t bits;
    if (exp == 0) {
        const float mag = static_cast<float>(man) * 5.9604644775390625e-8f; // man * 2^-24, exact
        std::memcpy(&bits, &mag, 4);
        bits |= sign;
    } else if (exp == 31) {
        bits = sign | 0x7F800000u | (man << 13);
    } else {
        bits = sign | ((exp + 112u) << 23) | (man << 13);
    }
    float f;
    std::memcpy(&f, &bits, 4);
    return f;
}

// Nearest binary16 at or above v (up) or at or below v (!up). Past +-65,504 in the rounding
// direction the result is an infinity. Returns false, and writes nothing, for NaN.
inline bool f64_to_f16_directed(double v, bool up, uint16_t &out) {
    if (v != v) return false;
    if (v == 0.0) {
        out = 0;
        return true;
    }
    const bool neg = v < 0.0;
    const double a = neg ? -v : v;
    const bool away = up != neg; // the magnitude grows
    const uint16_t sign = neg ? 0x8000u : 0u;
    if (a > 65504.0) {
        out = static_cast<uint16_t>(sign | (away ? 0x7C00u : 0x7BFFu));
        return true;
    }
    uint32_t h;
    if (a < 6.103515625e-5) { // below 2^-14: subnormal, step 2^-24
        const double scaled = a * 16777216.0;
        h = static_cast<uint32_t>(scaled);
        if (away && static_cast<double>(h) != scaled) ++h;
    } else {
        uint64_t bits;
        std::memcpy(&bits, &a, 8);
        const uint32_t exp = static_cast<uint32_t>(bits >> 52) - 1023u + 15u;
        h = (exp << 10) | static_cast<uint32_t>((bits >> 42) & 0x3FFu);
        if (away && (bits & ((1ULL << 42) - 1ULL)) != 0) ++h;
    }
    out = static_cast<uint16_t>(sign | h);
    return true;
}

struct WindowKey {
    uint64_t handle_gen;
    uint64_t epoch;
    uint32_t query_mask;
    uint32_t exclusion_hash;
};
struct LeafBounds {
    double min[3];
    double max[3];
    uint32_t leaf_index; // index into the leaf slab
};
constexpr double kWindowMaxRelative = 65000.0;

inline uint32_t window_leaf_count(const QbvhWindow128 &w) { return w.count_and_flags & 15u; }

// Any mismatch sends the query to the BVH.
inline bool window_hit(const QbvhWindowTag24 &tag, const WindowKey &key) {
    return tag.handle_gen != 0 && tag.handle_gen == key.handle_gen && tag.epoch == key.epoch &&
           tag.query_mask == key.query_mask && tag.exclusion_hash == key.exclusion_hash;
}

// Fills one slot, or leaves it empty and returns false when the window cannot hold the cell:
// no leaves or more than eight, a leaf index of 0xFFFF or more, a NaN, a bound more than 65,000 m
// from the window centre, or a centre more than 2,097,152 m from the world origin on any axis.
inline bool window_fill(const double center_hint[3], const LeafBounds *leaves, size_t count,
                        const WindowKey &key, QbvhWindow128 &win, QbvhWindowTag24 &tag) {
    std::memset(&win, 0, sizeof(win));
    std::memset(&tag, 0, sizeof(tag));
    if (key.handle_gen == 0 || count == 0 || count > 8) return false;
    QbvhWindow128 w;
    std::memset(&w, 0, sizeof(w));
    uint16_t *lo[3] = {w.min_x, w.min_y, w.min_z};
    uint16_t *hi[3] = {w.max_x, w.max_y, w.max_z};
    for (int a = 0; a < 3; ++a) {
        // Eighths are exact in f32 up to 2,097 km.
        const double v = center_hint[a] * 8.0;
        if (!(std::fabs(v) <= 16777216.0)) return false;
        double t = std::trunc(v);
        if (std::fabs(v - t) >= 0.5) t += v < 0.0 ? -1.0 : 1.0;
        w.center[a] = static_cast<float>(t * 0.125);
        for (size_t k = 0; k < 8; ++k) {
            lo[a][k] = 0x7BFFu;
            hi[a][k] = 0xFBFFu;
        }
    }
    for (size_t k = 0; k < 8; ++k) w.leaf_ids[k] = 0xFFFFu;
    for (size_t k = 0; k < count; ++k) {
        if (leaves[k].leaf_index >= 0xFFFFu) return false;
        w.leaf_ids[k] = static_cast<uint16_t>(leaves[k].leaf_index);
        for (int a = 0; a < 3; ++a) {
            const double rel_lo = leaves[k].min[a] - static_cast<double>(w.center[a]);
            const double rel_hi = leaves[k].max[a] - static_cast<double>(w.center[a]);
            if (!(std::fabs(rel_lo) <= kWindowMaxRelative) || !(std::fabs(rel_hi) <= kWindowMaxRelative)) return false;
            if (!f64_to_f16_directed(rel_lo, false, lo[a][k]) || !f64_to_f16_directed(rel_hi, true, hi[a][k])) return false;
        }
    }
    w.count_and_flags = static_cast<uint32_t>(count);
    win = w;
    tag = QbvhWindowTag24{key.handle_gen, key.epoch, key.query_mask, key.exclusion_hash};
    return true;
}

// Ray against one lane, in window-local f32. t is a fraction of dir.
inline bool ray_hits_aabb_local(float ox, float oy, float oz,
                                float inv_dx, float inv_dy, float inv_dz,
                                float min_x, float min_y, float min_z,
                                float max_x, float max_y, float max_z,
                                float t_max) {
    float tx0 = (min_x - ox) * inv_dx;
    float tx1 = (max_x - ox) * inv_dx;
    float tmin = std::min(tx0, tx1);
    float tmax = std::max(tx0, tx1);

    float ty0 = (min_y - oy) * inv_dy;
    float ty1 = (max_y - oy) * inv_dy;
    tmin = std::max(tmin, std::min(ty0, ty1));
    tmax = std::min(tmax, std::max(ty0, ty1));

    float tz0 = (min_z - oz) * inv_dz;
    float tz1 = (max_z - oz) * inv_dz;
    tmin = std::max(tmin, std::min(tz0, tz1));
    tmax = std::min(tmax, std::max(tz0, tz1));

    return tmax >= std::max(0.0f, tmin) && tmin <= t_max;
}

// ---------------------------------------------------------------------------------------------
// Wheels: support distance of a cylinder, vertical hub height, and the certified road tile
// ---------------------------------------------------------------------------------------------
// Distance from the hub to the support plane, measured along the plane normal n:
// h_cyl = R * sqrt(1 - (n . a)^2) + w * |n . a|
inline float wheel_support_distance(const float n[3], const float axle[3], float radius, float half_width) {
    const float nda = n[0] * axle[0] + n[1] * axle[1] + n[2] * axle[2];
    const float sin2 = std::max(0.0f, 1.0f - nda * nda);
    return radius * std::sqrt(sin2) + half_width * std::fabs(nda);
}
// The suspension ray is vertical, so the same clearance along that ray is h_cyl / n_y.
// Hub height = ground_y + this; suspension length = ray distance - this. Needs n_y > 0.
inline float wheel_vertical_offset(const float n[3], const float axle[3], float radius, float half_width) {
    return wheel_support_distance(n, axle, radius, half_width) / n[1];
}
// Independent f64 form. The lowest point of the cylinder along n is found from an explicit basis
// (u, v) of the wheel disc instead of from 1 - (n . a)^2.
inline double wheel_vertical_offset_f64(const double n[3], const double axle[3], double radius, double half_width) {
    const double alen = std::sqrt(axle[0] * axle[0] + axle[1] * axle[1] + axle[2] * axle[2]);
    const double a[3] = {axle[0] / alen, axle[1] / alen, axle[2] / alen};
    double u[3];
    if (std::fabs(a[0]) < 0.6) {
        u[0] = 0.0, u[1] = a[2], u[2] = -a[1];
    } else {
        u[0] = -a[2], u[1] = 0.0, u[2] = a[0];
    }
    const double ulen = std::sqrt(u[0] * u[0] + u[1] * u[1] + u[2] * u[2]);
    for (double &x : u) x /= ulen;
    const double v[3] = {a[1] * u[2] - a[2] * u[1], a[2] * u[0] - a[0] * u[2], a[0] * u[1] - a[1] * u[0]};
    const double nu = n[0] * u[0] + n[1] * u[1] + n[2] * u[2];
    const double nv = n[0] * v[0] + n[1] * v[1] + n[2] * v[2];
    const double na = n[0] * a[0] + n[1] * a[1] + n[2] * a[2];
    return (radius * std::sqrt(nu * nu + nv * nv) + half_width * std::fabs(na)) / n[1];
}

inline void road_tile_normal(const FlatRoadTile16V2 &tile, float n[3]) {
    const float x = static_cast<float>(tile.nx_q16), y = static_cast<float>(tile.ny_q16), z = static_cast<float>(tile.nz_q16);
    const float len = std::sqrt(x * x + y * y + z * z);
    n[0] = x / len, n[1] = y / len, n[2] = z / len;
}
// Height of the stored plane at (x, z), measured from the origin that the cook used: the quadrant origin in a cooked
// table, the window centre in J3.
inline float road_tile_height(const FlatRoadTile16V2 &tile, const float n[3], float x, float z) {
    return -(tile.plane_d_local + n[0] * x + n[2] * z) / n[1];
}
constexpr double kRoadTileToleranceM = 1e-4;

// Cooks a planar tile. `center` is the point of the source surface at the tile centre, from the quadrant origin.
// The unit normal is stored as i16, the reader renormalizes it, and d_local = -(n . center)
// puts the decoded plane through that point. The tile is certified only
// when the decoded plane stays within 1e-4 m of the source plane over the whole tile; the error is
// linear in x and z, so the four corners decide. Because the reader renormalizes, the cook may
// scale the normal before it rounds: it takes the first of 512 scales that certifies.
inline bool road_tile_cook(const double n[3], const double center[3], float half_span, uint16_t lut, uint16_t material,
                           FlatRoadTile16V2 &tile) {
    tile = FlatRoadTile16V2{0.0f, 0, 0, 0, lut, material, kRoadTileUseMesh};
    if (!(n[1] > 0.0)) return false;
    for (int step = 0; step < 512; ++step) {
        int16_t q[3];
        for (int a = 0; a < 3; ++a) {
            const double s = n[a] * static_cast<double>(32767 - step);
            q[a] = static_cast<int16_t>(s < 0.0 ? s - 0.5 : s + 0.5);
        }
        if (q[1] <= 0) return false;
        tile.nx_q16 = q[0], tile.ny_q16 = q[1], tile.nz_q16 = q[2];
        float d[3];
        road_tile_normal(tile, d);
        const double along = static_cast<double>(d[0]) * center[0] + static_cast<double>(d[1]) * center[1] +
                             static_cast<double>(d[2]) * center[2];
        tile.plane_d_local = static_cast<float>(-along);
        bool ok = true;
        for (int c = 0; c < 4; ++c) {
            const float x = static_cast<float>(center[0] + static_cast<double>((c & 1) ? half_span : -half_span));
            const float z = static_cast<float>(center[2] + static_cast<double>((c & 2) ? half_span : -half_span));
            const double source =
                center[1] - (n[0] * (static_cast<double>(x) - center[0]) + n[2] * (static_cast<double>(z) - center[2])) / n[1];
            ok = ok && std::fabs(static_cast<double>(road_tile_height(tile, d, x, z)) - source) <= kRoadTileToleranceM;
        }
        if (ok) {
            tile.flags_slope = 0;
            return true;
        }
    }
    return false;
}

// ---------------------------------------------------------------------------------------------
// Movers: clearance test and bounded contact list
// ---------------------------------------------------------------------------------------------
// The lane may use its stored support plane only when the whole capsule stays inside the disc that
// the clearance query proved: hypot(end - centre) + radius + skin <= safe_radius_m (D7, MoverSupportSoa8V2).
inline bool mover_fast_path(const MoverSupportSoa8V2 &b, size_t lane, float end_x, float end_z,
                            float radius, float skin, uint64_t world_epoch) {
    const float lim = b.safe_radius_m[lane] - radius - skin;
    const float dx = end_x - b.safe_disk_cx[lane], dz = end_z - b.safe_disk_cz[lane];
    return b.static_bp_epoch == world_epoch && (b.flags[lane] & 3u) == 0u && lim >= 0.0f &&
           dx * dx + dz * dz <= lim * lim;
}
inline float mover_support_height(const MoverSupportSoa8V2 &b, size_t lane, float x, float z) {
    return (b.support_d[lane] - b.support_nx[lane] * x - b.support_nz[lane] * z) / b.support_ny[lane];
}

// The contacts of one controller move: 256 records of the size of JPH::CharacterContact (160 B),
// 40 KiB inside the lane's own continuation (LaneContinuation128K below). LaneSpanGuard hands it out.
// The stock CharacterVirtual does not use it yet. A controller with this span sets mMaxNumHits = 255,
// because CharacterVirtual::MoveToContact can add one contact to a full query.
struct FixedContactSpan256 {
    static constexpr size_t kMaxContacts = 256;
    static constexpr size_t kMaxQueryHits = kMaxContacts - 1; // mMaxNumHits
    struct Entry {
        uint32_t body_id;
        uint32_t subshape_id;
        float depth;
        uint32_t is_ground;
        uint8_t rest[144]; // the other CharacterContact fields
    };
    Entry *entries = nullptr; // kMaxContacts records
    size_t count = 0;
    bool overflow = false; // sticky: the controller step must fail, never drop a contact

    // One collision query found `hits` contacts. More than mMaxNumHits fail the move.
    bool admit_query(size_t hits) {
        overflow |= hits > kMaxQueryHits;
        return !overflow;
    }
    // A move that failed is not taken: the last legal position stays.
    template <class Position>
    const Position &position_after(const Position &last_legal, const Position &proposed) const {
        return overflow ? last_legal : proposed;
    }

    bool push(uint32_t body, uint32_t sub, float depth, bool ground) {
        if (count >= kMaxContacts) {
            overflow = true;
            return false;
        }
        Entry &e = entries[count++];
        std::memset(&e, 0, sizeof(e));
        e.body_id = body, e.subshape_id = sub, e.depth = depth, e.is_ground = ground ? 1u : 0u;
        return true;
    }
    // Ground contacts first, then depth, then the IDs, so the kept 16 do not depend on query order.
    size_t retain_top16(std::array<Entry, 16> &out_slice) {
        std::sort(entries, entries + count,
                  [](const Entry &a, const Entry &b) {
                      if (a.is_ground != b.is_ground) return a.is_ground > b.is_ground;
                      if (a.depth != b.depth) return a.depth > b.depth;
                      if (a.body_id != b.body_id) return a.body_id < b.body_id;
                      return a.subshape_id < b.subshape_id;
                  });
        const size_t n = std::min<size_t>(count, 16);
        for (size_t i = 0; i < n; ++i) out_slice[i] = entries[i];
        return n;
    }
};
static_assert(sizeof(FixedContactSpan256::Entry) == 160, "one entry must be the size of CharacterContact");

// One lane has a 64 KiB hot prefix and this 128 KiB continuation. The parts have fixed places:
// the MoveShape spill (80,896 - 65,536 = 15,360 B), the contact span (40,960 B), then 74,752 B for
// nested use. So the span costs no page of its own.
struct alignas(64) LaneContinuation128K {
    std::array<uint8_t, 15360> spill;
    std::array<FixedContactSpan256::Entry, FixedContactSpan256::kMaxContacts> span;
    std::array<uint8_t, 74752> nested;
};
static_assert(sizeof(LaneContinuation128K) == 131072, "a lane continuation must be 128 KiB");
static_assert(sizeof(LaneContinuation128K::span) == 40960, "one lane span must be 40 KiB");
static_assert(offsetof(LaneContinuation128K, span) == 15360, "the span starts above the spill");
static_assert(offsetof(LaneContinuation128K, span) % 64 == 0, "the span must be 64 B aligned");
static_assert(offsetof(LaneContinuation128K, nested) == 56320, "spill and span take 56,320 B");

// Hands out the parts of one continuation. One thread owns a lane, so nothing here is atomic. The
// counters are not part of the 128 KiB. A request that does not fit is refused, never moved.
class LaneAllocator {
public:
    // The first `bytes` of the MoveShape spill; each move starts it again.
    [[nodiscard]] uint8_t *spill(size_t bytes) {
        if (bytes > mem.spill.size()) return refuse();
        reach(bytes);
        return mem.spill.data();
    }
    // Highest byte offset handed out so far. The stop line is sizeof(LaneContinuation128K).
    size_t high_water_bytes() const { return high_water; }
    bool failed() const { return error; } // sticky: a second take of the span, or a part that did not fit

private:
    friend class LaneSpanGuard;
    friend class LaneNestedGuard;
    uint8_t *refuse() {
        error = true;
        return nullptr;
    }
    void reach(size_t end) { high_water = std::max(high_water, end); }

    LaneContinuation128K mem;
    size_t high_water = 0;
    size_t nested_used = 0;
    bool span_taken = false;
    bool error = false;
};

// Takes the contact span for one move and gives it back. A second take on the same lane is an error.
class LaneSpanGuard {
public:
    explicit LaneSpanGuard(LaneAllocator &in_lane) : lane(in_lane), owner(!in_lane.span_taken) {
        if (!owner) {
            lane.refuse();
            return;
        }
        lane.span_taken = true;
        lane.reach(offsetof(LaneContinuation128K, nested));
        contacts.entries = lane.mem.span.data();
    }
    ~LaneSpanGuard() {
        if (owner) lane.span_taken = false;
    }
    LaneSpanGuard(const LaneSpanGuard &) = delete;
    LaneSpanGuard &operator=(const LaneSpanGuard &) = delete;
    FixedContactSpan256 *span() { return owner ? &contacts : nullptr; } // null when refused

private:
    LaneAllocator &lane;
    bool owner;
    FixedContactSpan256 contacts;
};

// Scratch of a nested query, in 64 B steps above the span; last taken, first returned.
class LaneNestedGuard {
public:
    LaneNestedGuard(LaneAllocator &in_lane, size_t bytes) : lane(in_lane), before(in_lane.nested_used) {
        if (bytes > lane.mem.nested.size() - before) {
            lane.refuse();
            return;
        }
        ptr = lane.mem.nested.data() + before;
        lane.nested_used = before + (bytes + 63) / 64 * 64; // the part is a multiple of 64 B
        lane.reach(offsetof(LaneContinuation128K, nested) + lane.nested_used);
    }
    ~LaneNestedGuard() { lane.nested_used = before; }
    LaneNestedGuard(const LaneNestedGuard &) = delete;
    LaneNestedGuard &operator=(const LaneNestedGuard &) = delete;
    uint8_t *data() const { return ptr; } // null when refused

private:
    LaneAllocator &lane;
    size_t before;
    uint8_t *ptr = nullptr;
};
static_assert(sizeof(LaneContinuation128K::nested) % 64 == 0, "nested scratch is handed out in 64 B steps");

// ---------------------------------------------------------------------------------------------
// Group impulse tap: 256 records for each of two collision steps, checked at admission
// ---------------------------------------------------------------------------------------------
// Leaves with explicit contacts are convex, so a pair of leaves has one manifold.
enum class LeafShape : uint8_t { Sphere, Capsule, TaperedCapsule, OtherConvex };
struct ExplicitContact {
    uint32_t leaf_a;
    uint32_t leaf_b;
    LeafShape shape_a;
    LeafShape shape_b;
};
struct GroupTapCapacity { // the refusal
    uint64_t needed;
    uint64_t limit;
};
constexpr uint32_t kGroupTapRecords = 256;

// Most points that one manifold of the pair can have.
inline uint32_t group_tap_point_bound(LeafShape a, LeafShape b) {
    const auto either = [&](LeafShape s) { return a == s || b == s; };
    if (either(LeafShape::Sphere)) return 1;
    if (either(LeafShape::Capsule) || either(LeafShape::TaperedCapsule)) return 2;
    return 4;
}

// The explicit contacts of a frozen group. A proposal whose summed point bound exceeds 256 is
// refused before anything changes, so the current arrangement stays.
struct GroupArrangement {
    std::array<ExplicitContact, kGroupTapRecords> contacts; // each pair needs at least one record
    size_t count = 0;
    uint32_t points = 0; // summed bound of the contacts above

    [[nodiscard]] bool admit(const ExplicitContact *proposed, size_t proposed_count, GroupTapCapacity &refusal) {
        uint64_t needed = 0;
        for (size_t i = 0; i < proposed_count; ++i) needed += group_tap_point_bound(proposed[i].shape_a, proposed[i].shape_b);
        refusal = GroupTapCapacity{needed, kGroupTapRecords};
        if (needed > kGroupTapRecords) return false;
        std::copy(proposed, proposed + proposed_count, contacts.begin());
        count = proposed_count;
        points = static_cast<uint32_t>(needed);
        return true;
    }
};

// ---------------------------------------------------------------------------------------------
// Contact records: per-worker slabs, merge and total order
// ---------------------------------------------------------------------------------------------
struct RawManifoldInput {
    uint8_t kind;
    uint32_t id1;
    uint32_t id2;
    uint32_t sub1;
    uint32_t sub2;
    float penetration;
    float nx, ny, nz;
};
struct CanonicalContact {
    uint64_t key;
    uint32_t b1;
    uint32_t b2;
    uint32_t s1;
    uint32_t s2;
    float penetration;
    float nx, ny, nz;
};
static_assert(sizeof(CanonicalContact) == 40, "CanonicalContact must have no padding: records are compared as bytes");

// The 64-bit key is a radix prefix: 21 body-index bits and 10 sub-shape bits do not identify a
// contact. contact_less() settles equal keys with the four full IDs, as D7 asks for contact ties.
inline CanonicalContact canonicalize_manifold(const RawManifoldInput &r) {
    const bool swap_ord = (r.id2 < r.id1) || (r.id2 == r.id1 && r.sub2 < r.sub1);
    const uint32_t lo_b = swap_ord ? r.id2 : r.id1;
    const uint32_t hi_b = swap_ord ? r.id1 : r.id2;
    const uint32_t lo_s = swap_ord ? r.sub2 : r.sub1;
    const uint32_t hi_s = swap_ord ? r.sub1 : r.sub2;
    const uint64_t key = (static_cast<uint64_t>(r.kind & 3u) << 62) |
                         (static_cast<uint64_t>(lo_b & 0x1FFFFFu) << 41) |
                         (static_cast<uint64_t>(hi_b & 0x1FFFFFu) << 20) |
                         (static_cast<uint64_t>(lo_s & 0x3FFu) << 10) |
                         static_cast<uint64_t>(hi_s & 0x3FFu);
    const float sign = swap_ord ? -1.0f : 1.0f;
    return CanonicalContact{key, lo_b, hi_b, lo_s, hi_s, r.penetration, r.nx * sign, r.ny * sign, r.nz * sign};
}
// Total order. The last step compares the measured bytes, so equal contacts are equal records.
inline bool contact_less(const CanonicalContact &a, const CanonicalContact &b) {
    if (a.key != b.key) return a.key < b.key;
    if (a.b1 != b.b1) return a.b1 < b.b1;
    if (a.b2 != b.b2) return a.b2 < b.b2;
    if (a.s1 != b.s1) return a.s1 < b.s1;
    if (a.s2 != b.s2) return a.s2 < b.s2;
    return std::memcmp(&a.penetration, &b.penetration, 4 * sizeof(float)) < 0;
}
inline bool contacts_identical(const CanonicalContact *a, size_t na, const CanonicalContact *b, size_t nb) {
    return na == nb && (na == 0 || std::memcmp(a, b, na * sizeof(CanonicalContact)) == 0);
}

struct alignas(128) WorkerContactSlab {
    static constexpr uint32_t kCap = 16384;
    std::array<CanonicalContact, kCap> buf;
    uint32_t count = 0;
};
static_assert(alignof(WorkerContactSlab) == 128, "WorkerContactSlab must be 128 B aligned");

struct ContactSortEntry {
    uint64_t key;
    uint32_t slab;
    uint32_t idx;
};

// Fixed buffers for the merge; allocated once by the owner, never inside a step.
struct ContactMergeScratch {
    static constexpr size_t kCap = 32768;
    std::array<ContactSortEntry, kCap> a;
    std::array<ContactSortEntry, kCap> b;
};

// Merges the slabs into out[0..n) in contact_less order: LSD radix on the key, then an insertion
// step inside each run of equal keys. Returns false when the contacts exceed the scratch or out.
// moves counts entry moves and record compares.
inline bool merge_and_radix_sort(const WorkerContactSlab *slabs, size_t slab_count, ContactMergeScratch &scratch,
                                 CanonicalContact *out, size_t out_cap, size_t &out_n, uint64_t &moves) {
    out_n = 0;
    moves = 0;
    size_t total = 0;
    for (size_t w = 0; w < slab_count; ++w) total += slabs[w].count;
    if (total > ContactMergeScratch::kCap || total > out_cap) return false;
    size_t pos = 0;
    for (size_t w = 0; w < slab_count; ++w) {
        for (uint32_t i = 0; i < slabs[w].count; ++i) {
            scratch.a[pos++] = ContactSortEntry{slabs[w].buf[i].key, static_cast<uint32_t>(w), i};
        }
    }
    moves += total;
    ContactSortEntry *src = scratch.a.data();
    ContactSortEntry *dst = scratch.b.data();
    uint32_t counts[256];
    for (int pass = 0; pass < 8; ++pass) {
        std::memset(counts, 0, sizeof(counts));
        const int shift = pass * 8;
        for (size_t i = 0; i < total; ++i) ++counts[(src[i].key >> shift) & 0xFFu];
        bool skip = false;
        for (int bk = 0; bk < 256; ++bk) {
            if (counts[bk] == total) {
                skip = true;
                break;
            }
        }
        if (skip) continue;
        uint32_t sum = 0;
        for (int bk = 0; bk < 256; ++bk) {
            const uint32_t c = counts[bk];
            counts[bk] = sum;
            sum += c;
        }
        for (size_t i = 0; i < total; ++i) dst[counts[(src[i].key >> shift) & 0xFFu]++] = src[i];
        moves += total;
        std::swap(src, dst);
    }
    for (size_t i = 0; i < total; ++i) {
        const CanonicalContact c = slabs[src[i].slab].buf[src[i].idx];
        size_t at = i;
        while (at > 0 && out[at - 1].key == c.key) {
            ++moves;
            if (!contact_less(c, out[at - 1])) break;
            out[at] = out[at - 1];
            --at;
        }
        out[at] = c;
    }
    moves += total;
    out_n = total;
    return true;
}

// Lock-free worker slabs. A full slab or a 17th thread sets a sticky flag, and the step that sees
// the flag must fail: no contact is dropped silently and no two threads share a slab.
struct WorkerSlabSet {
    static constexpr uint32_t kMaxSlabs = 16;
    std::array<WorkerContactSlab, kMaxSlabs> slabs;
    std::array<std::atomic<uint64_t>, kMaxSlabs> owner;
    std::atomic<bool> overflow{false};
    ContactMergeScratch scratch;

    WorkerSlabSet() {
        for (auto &a : owner) a.store(0ULL, std::memory_order_relaxed);
    }
    // Slot of this thread, or kMaxSlabs when every slot belongs to another thread. tid is never 0.
    uint32_t resolve(uint64_t tid) {
        const uint32_t start = static_cast<uint32_t>(tid & (kMaxSlabs - 1u));
        for (uint32_t probe = 0; probe < kMaxSlabs; ++probe) {
            const uint32_t idx = (start + probe) & (kMaxSlabs - 1u);
            uint64_t cur = owner[idx].load(std::memory_order_acquire);
            if (cur == 0ULL && owner[idx].compare_exchange_strong(cur, tid, std::memory_order_acq_rel)) return idx;
            if (cur == tid) return idx;
        }
        return kMaxSlabs;
    }
    bool push(uint64_t tid, const CanonicalContact &c) {
        const uint32_t idx = resolve(tid);
        if (idx == kMaxSlabs || slabs[idx].count >= WorkerContactSlab::kCap) {
            overflow.store(true, std::memory_order_relaxed);
            return false;
        }
        slabs[idx].buf[slabs[idx].count++] = c;
        return true;
    }
    // Starts a new step. The overflow flag stays set: a lost contact is never forgotten.
    void reset_counts() {
        for (auto &s : slabs) s.count = 0;
    }
    bool merge(CanonicalContact *out, size_t out_cap, size_t &out_n, uint64_t &moves) {
        if (!merge_and_radix_sort(slabs.data(), kMaxSlabs, scratch, out, out_cap, out_n, moves)) {
            overflow.store(true, std::memory_order_relaxed);
        }
        return !overflow.load(std::memory_order_relaxed);
    }
};

// ---------------------------------------------------------------------------------------------
// Rigid-body inertia of a damaged compound (M9)
// ---------------------------------------------------------------------------------------------
// Deterministic f64 3x3 symmetric cyclic-Jacobi eigensolver. a = V * diag(eigvals) * V^T, with the
// eigenvectors in the columns of V. Eigenvalues are not sorted. a is destroyed.
inline void jacobi_eigen_3x3_f64(double a[3][3], double eigvals[3], double eigvecs[3][3]) {
    for (int i = 0; i < 3; ++i) {
        for (int j = 0; j < 3; ++j) eigvecs[i][j] = (i == j) ? 1.0 : 0.0;
    }
    static constexpr int pairs[3][2] = {{0, 1}, {0, 2}, {1, 2}};
    for (int sweep = 0; sweep < 12; ++sweep) {
        for (int k = 0; k < 3; ++k) {
            const int p = pairs[k][0];
            const int q = pairs[k][1];
            const double apq = a[p][q];
            if (std::fabs(apq) < 1e-14) continue;
            const double tau = (a[q][q] - a[p][p]) / (2.0 * apq);
            const double t = (tau >= 0.0) ? (1.0 / (tau + std::sqrt(1.0 + tau * tau)))
                                          : (-1.0 / (-tau + std::sqrt(1.0 + tau * tau)));
            const double c = 1.0 / std::sqrt(1.0 + t * t);
            const double s = t * c;
            a[p][p] -= t * apq;
            a[q][q] += t * apq;
            a[p][q] = 0.0;
            a[q][p] = 0.0;
            const int r = 3 - p - q;
            const double arp = c * a[r][p] - s * a[r][q];
            const double arq = s * a[r][p] + c * a[r][q];
            a[r][p] = a[p][r] = arp;
            a[r][q] = a[q][r] = arq;
            for (int i = 0; i < 3; ++i) {
                const double vip = c * eigvecs[i][p] - s * eigvecs[i][q];
                const double viq = s * eigvecs[i][p] + c * eigvecs[i][q];
                eigvecs[i][p] = vip;
                eigvecs[i][q] = viq;
            }
        }
    }
    for (int i = 0; i < 3; ++i) eigvals[i] = a[i][i];
}

struct PartMass {
    double mass;
    double com[3];         // in the shape's own space
    double inertia_sym[6]; // about the part's centre: xx, yy, zz, xy, xz, yz (matrix entries)
};

// Mass-weighted centre, summed in the order of the parts.
inline double centre_of_mass(const PartMass *parts, size_t count, double out[3]) {
    double mass = 0.0;
    out[0] = out[1] = out[2] = 0.0;
    for (size_t k = 0; k < count; ++k) {
        mass += parts[k].mass;
        for (int i = 0; i < 3; ++i) out[i] += parts[k].mass * parts[k].com[i];
    }
    for (int i = 0; i < 3; ++i) out[i] /= mass;
    return mass;
}

// Adds the parts about `about` (Steiner): I += I_i + m_i * (|d|^2 * E - d * d^T), d = c_i - about.
// Pass the centre that the shape really uses. A MutableCompoundShape that is changed without
// AdjustCenterOfMass keeps its old centre, which is not the centre of the parts that remain.
inline double sum_inertia_about(const PartMass *parts, size_t count, const double about[3], double inertia[3][3]) {
    double mass = 0.0;
    for (int i = 0; i < 3; ++i) {
        for (int j = 0; j < 3; ++j) inertia[i][j] = 0.0;
    }
    for (size_t k = 0; k < count; ++k) {
        const PartMass &p = parts[k];
        const double x = p.com[0] - about[0], y = p.com[1] - about[1], z = p.com[2] - about[2];
        mass += p.mass;
        inertia[0][0] += p.inertia_sym[0] + p.mass * (y * y + z * z);
        inertia[1][1] += p.inertia_sym[1] + p.mass * (x * x + z * z);
        inertia[2][2] += p.inertia_sym[2] + p.mass * (x * x + y * y);
        inertia[0][1] += p.inertia_sym[3] - p.mass * x * y;
        inertia[0][2] += p.inertia_sym[4] - p.mass * x * z;
        inertia[1][2] += p.inertia_sym[5] - p.mass * y * z;
    }
    inertia[1][0] = inertia[0][1];
    inertia[2][0] = inertia[0][2];
    inertia[2][1] = inertia[1][2];
    return mass;
}

// Unit quaternion (x, y, z, w) of the columns of V. An eigenvector matrix may be a reflection; one
// column is negated then, which leaves V * diag * V^T unchanged.
inline void rotation_quat_from_eigvecs(const double v[3][3], double q[4]) {
    double m[3][3];
    std::memcpy(m, v, sizeof(m));
    const double det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) -
                       m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) +
                       m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if (det < 0.0) {
        for (int i = 0; i < 3; ++i) m[i][2] = -m[i][2];
    }
    const double tr = m[0][0] + m[1][1] + m[2][2];
    if (tr > 0.0) {
        const double s = 2.0 * std::sqrt(tr + 1.0);
        q[3] = 0.25 * s;
        q[0] = (m[2][1] - m[1][2]) / s;
        q[1] = (m[0][2] - m[2][0]) / s;
        q[2] = (m[1][0] - m[0][1]) / s;
    } else {
        const int i = (m[0][0] >= m[1][1] && m[0][0] >= m[2][2]) ? 0 : (m[1][1] >= m[2][2] ? 1 : 2);
        const int j = (i + 1) % 3, k = (i + 2) % 3;
        const double s = 2.0 * std::sqrt(1.0 + m[i][i] - m[j][j] - m[k][k]);
        q[i] = 0.25 * s;
        q[j] = (m[j][i] + m[i][j]) / s;
        q[k] = (m[k][i] + m[i][k]) / s;
        q[3] = (m[k][j] - m[j][k]) / s;
    }
    const double len = std::sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]);
    for (int i = 0; i < 4; ++i) q[i] /= len;
}

struct PrincipalInertia {
    double mass;
    double diag[3]; // after the floor
    double quat[4]; // x, y, z, w: principal axes in body space
    bool floored;   // the floor changed a value
};
constexpr double kPropInertiaFloor = 0.25;        // M9 props (D8, destruction)
constexpr double kRagdollInertiaFloor = 0.500001; // active ragdolls: satisfies the triangle inequality

inline PrincipalInertia principal_inertia(double mass, double inertia[3][3], double floor_fraction) {
    PrincipalInertia r{};
    double vec[3][3];
    r.mass = mass;
    jacobi_eigen_3x3_f64(inertia, r.diag, vec);
    const double floor = floor_fraction * std::max({r.diag[0], r.diag[1], r.diag[2]});
    for (double &d : r.diag) {
        if (d < floor) {
            d = floor;
            r.floored = true;
        }
    }
    rotation_quat_from_eigvecs(vec, r.quat);
    return r;
}
// R * diag * R^T, the matrix that Jolt uses after SetInverseInertia(1 / diag, quat).
inline void inertia_from_principal(const PrincipalInertia &p, double out[3][3]) {
    const double x = p.quat[0], y = p.quat[1], z = p.quat[2], w = p.quat[3];
    const double r[3][3] = {{1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)},
                            {2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)},
                            {2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)}};
    for (int i = 0; i < 3; ++i) {
        for (int j = 0; j < 3; ++j) {
            out[i][j] = r[i][0] * p.diag[0] * r[j][0] + r[i][1] * p.diag[1] * r[j][1] + r[i][2] * p.diag[2] * r[j][2];
        }
    }
}

// ---------------------------------------------------------------------------------------------
// BS2 octants: 8^3 voxels of 0.5 m, and the box or the triangles they stand for
// ---------------------------------------------------------------------------------------------
struct BrickOctantMask64 {
    std::array<uint64_t, 8> slices{}; // slices[y] bit z * 8 + x
    void fill_solid() { slices.fill(~0ULL); }
    void clear_layers(int first_y, int last_y) {
        for (int y = first_y; y <= last_y; ++y) slices[static_cast<size_t>(y)] = 0;
    }
    bool is_solid(int x, int y, int z) const {
        if (x < 0 || x >= 8 || y < 0 || y >= 8 || z < 0 || z >= 8) return false;
        return ((slices[static_cast<size_t>(y)] >> (z * 8 + x)) & 1ULL) != 0;
    }
};
constexpr float kVoxelM = 0.5f;

// Octant o of a 16^3 prop centred on its body: bit 0 = +x, bit 1 = +y, bit 2 = +z.
inline void octant_center(uint32_t o, float c[3]) {
    c[0] = (o & 1u) ? 2.0f : -2.0f, c[1] = (o & 2u) ? 2.0f : -2.0f, c[2] = (o & 4u) ? 2.0f : -2.0f;
}
// The one box that equals the solid voxels, or false when the voxels are not a box. A mask that is
// not a box needs the mesh path; swapping in a wrong box would change the ground.
inline bool octant_as_box(const BrickOctantMask64 &m, uint32_t o, float center[3], float half[3]) {
    int lo[3] = {8, 8, 8}, hi[3] = {-1, -1, -1}, solid = 0;
    for (int y = 0; y < 8; ++y) {
        for (int z = 0; z < 8; ++z) {
            for (int x = 0; x < 8; ++x) {
                if (!m.is_solid(x, y, z)) continue;
                const int p[3] = {x, y, z};
                for (int a = 0; a < 3; ++a) lo[a] = std::min(lo[a], p[a]), hi[a] = std::max(hi[a], p[a]);
                ++solid;
            }
        }
    }
    if (solid == 0 || solid != (hi[0] - lo[0] + 1) * (hi[1] - lo[1] + 1) * (hi[2] - lo[2] + 1)) return false;
    float oc[3];
    octant_center(o, oc);
    for (int a = 0; a < 3; ++a) {
        half[a] = 0.5f * kVoxelM * static_cast<float>(hi[a] - lo[a] + 1);
        center[a] = oc[a] - 2.0f + 0.5f * kVoxelM * static_cast<float>(hi[a] + lo[a] + 1);
    }
    return true;
}
struct PropVoxels {
    std::array<BrickOctantMask64, 8> octants;
    bool is_solid(int x, int y, int z) const { // 0..15 per axis
        if (x < 0 || x >= 16 || y < 0 || y >= 16 || z < 0 || z >= 16) return false;
        return octants[static_cast<size_t>((x >> 3) | ((y >> 3) << 1) | ((z >> 3) << 2))].is_solid(x & 7, y & 7, z & 7);
    }
    // Calls quad(a, b, c, d) for every exposed voxel face, wound outward, in prop-local metres.
    template <class F>
    void for_each_face(F &&quad) const {
        for (int y = 0; y < 16; ++y) {
            for (int z = 0; z < 16; ++z) {
                for (int x = 0; x < 16; ++x) {
                    if (!is_solid(x, y, z)) continue;
                    const int cell[3] = {x, y, z};
                    for (int a = 0; a < 3; ++a) {
                        for (int s = 0; s < 2; ++s) {
                            int n[3] = {x, y, z};
                            n[a] += s ? 1 : -1;
                            if (is_solid(n[0], n[1], n[2])) continue;
                            const int u = (a + 1) % 3, v = (a + 2) % 3;
                            std::array<std::array<float, 3>, 4> p;
                            for (int k = 0; k < 4; ++k) {
                                const bool ku = k == 1 || k == 2, kv = k >= 2;
                                int g[3];
                                g[a] = cell[a] + s;
                                g[u] = cell[u] + ((s ? ku : kv) ? 1 : 0);
                                g[v] = cell[v] + ((s ? kv : ku) ? 1 : 0);
                                for (int i = 0; i < 3; ++i) p[static_cast<size_t>(k)][static_cast<size_t>(i)] = static_cast<float>(g[i] - 8) * kVoxelM;
                            }
                            quad(p[0], p[1], p[2], p[3]);
                        }
                    }
                }
            }
        }
    }
};

// ---------------------------------------------------------------------------------------------
// Soft prop on foam (D7 4.4): one XPBD contact, checked by verify_d7_soft_prop_xpbd_math()
// ---------------------------------------------------------------------------------------------
// Coulomb bound of one contact substep: the compliant normal impulse plus the inelastic impulse
// that stops an approaching vertex. A separating vertex (vy > 0) adds no inelastic part.
inline float foam_friction_impulse(float mass, float vy, float dlambda, float h, float mu) {
    const float approach = std::max(0.0f, -vy);
    return mu * (dlambda / h + mass * approach);
}

// 64 vertices for 4 substeps of 1/240 s: penetration never exceeds d_max_foam and the energy never
// rises by more than 1e-6 J of rounding.
inline bool verify_d7_soft_prop_xpbd_math() {
    constexpr size_t kVerts = 64;
    const float h = 1.0f / 240.0f;
    const float k_foam = 1800.0f;
    const float alpha_tilde = 1.0f / (k_foam * h * h);
    const float d_max_foam = 0.045f;
    const float mu = 0.55f;
    const float floor_y = 0.21f;
    const float rest_y = 0.25f;

    std::array<float, kVerts> px{}, py{}, pz{}, prev_x{}, prev_y{}, prev_z{}, inv_m{};
    for (size_t i = 0; i < kVerts; ++i) {
        const size_t gx = i % 8, gz = i / 8;
        const bool corner = (gx == 0 || gx == 7) && (gz == 0 || gz == 7);
        inv_m[i] = corner ? 0.0f : (0.8f + 0.01f * static_cast<float>(gx));
        px[i] = static_cast<float>(gx) * 0.4f;
        prev_x[i] = px[i] - 0.002f;
        py[i] = (i % 2 == 0) ? (floor_y - 0.080f) : (floor_y - 0.015f); // half start past the depth floor
        prev_y[i] = py[i] + 0.003f;
        pz[i] = prev_z[i] = static_cast<float>(gz) * 0.4f;
    }
    auto compute_energy = [&]() -> double {
        double e = 0.0;
        const double hd = static_cast<double>(h);
        for (size_t i = 0; i < kVerts; ++i) {
            if (inv_m[i] == 0.0f) continue;
            const double m = 1.0 / static_cast<double>(inv_m[i]);
            const double vx = (static_cast<double>(px[i]) - static_cast<double>(prev_x[i])) / hd;
            const double vy = (static_cast<double>(py[i]) - static_cast<double>(prev_y[i])) / hd;
            const double vz = (static_cast<double>(pz[i]) - static_cast<double>(prev_z[i])) / hd;
            const double dy = static_cast<double>(py[i]) - static_cast<double>(rest_y);
            e += 0.5 * m * (vx * vx + vy * vy + vz * vz) + 0.5 * static_cast<double>(k_foam) * dy * dy;
        }
        return e;
    };
    double e_prev = compute_energy();
    for (int sub = 0; sub < 4; ++sub) {
        for (size_t i = 0; i < kVerts; ++i) {
            if (inv_m[i] == 0.0f) continue;
            const float m = 1.0f / inv_m[i];
            const float vx = (px[i] - prev_x[i]) / h;
            const float vy = (py[i] - prev_y[i]) / h;
            const float vz = (pz[i] - prev_z[i]) / h;
            prev_x[i] = px[i], prev_y[i] = py[i], prev_z[i] = pz[i];
            px[i] += vx * h, py[i] += vy * h, pz[i] += vz * h;

            const float c = py[i] - floor_y; // not clamped before the compliant step
            if (c < 0.0f) {
                const float dlambda = -c / (inv_m[i] + alpha_tilde);
                const float dy = dlambda * inv_m[i];
                py[i] += dy, prev_y[i] += dy; // moves both, so the correction adds no velocity
                const float c_post = py[i] - floor_y;
                if (c_post < -d_max_foam) {
                    const float dx_hard = -d_max_foam - c_post;
                    py[i] += dx_hard, prev_y[i] += dx_hard;
                }
                if (vy < 0.0f) prev_y[i] = py[i]; // inelastic
                const float vt = std::sqrt(vx * vx + vz * vz);
                if (vt > 1e-6f) {
                    const float dv_t = foam_friction_impulse(m, vy, dlambda, h, mu) * inv_m[i];
                    const float scale = std::max(0.0f, 1.0f - dv_t / vt);
                    px[i] = prev_x[i] + vx * scale * h;
                    pz[i] = prev_z[i] + vz * scale * h;
                }
            }
            if (py[i] - floor_y < -d_max_foam - 1e-5f) return false;
            const float c_rest = py[i] - rest_y;
            py[i] += -c_rest / (inv_m[i] + alpha_tilde) * inv_m[i];
        }
        const double e_now = compute_energy();
        if (!(e_now <= e_prev + 1e-6)) return false;
        e_prev = e_now;
    }
    return true;
}

} // namespace sapphire::jolt_v2
