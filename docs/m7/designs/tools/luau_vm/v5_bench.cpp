// Sapphire Luau v5.9 native VM & ABI benchmark suite (15 gates).
// Compiled and run by designs/tools/luau_vm/v5_bench.py against patched Luau 0.740. The list of gates,
// their baselines and what fails a run are in that file. Times are CLOCK_THREAD_CPUTIME_ID paired AB/BA
// medians. This program checks counts, digests and negative controls itself and stops on the first one
// that is wrong; it never judges a percentage.

#include "lua.h"
#include "lualib.h"
#include "ldo.h"
#include "lstate.h"
#include "luacode.h"
#include "Luau/Bytecode.h"
#include "slab_alloc.hpp"

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#if defined(__unix__) || defined(__APPLE__)
#include <time.h>
#endif

#if defined(__ARM_NEON)
#include <arm_neon.h>
#endif
#if defined(__x86_64__) || defined(_M_X64)
#include <immintrin.h>
#endif

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "v5_bench fail line %d: %s\n", __LINE__, #x); exit(1); } } while (0)

// Compile-time ABI proof: canonical D35 §1.1, v5.3 & v5.4 luauF_table[256] slot placement!
static_assert(LBF_SAPPHIRE_ACTOR_HP == 200, "LBF_SAPPHIRE_ACTOR_HP must occupy Sim slot 200");
static_assert(LBF_SAPPHIRE_WORLD_CAL_FAST == 201, "LBF_SAPPHIRE_WORLD_CAL_FAST must occupy slot 201");
static_assert(LBF_SAPPHIRE_SOCIAL_READ_CITIZENS == 202, "LBF_SAPPHIRE_SOCIAL_READ_CITIZENS must occupy slot 202");
static_assert(LBF_SAPPHIRE_SOCIAL_READ_EDGES == 203, "LBF_SAPPHIRE_SOCIAL_READ_EDGES must occupy slot 203");
static_assert(LBF_SAPPHIRE_SOCIAL_SUBMIT_BATCH == 204, "LBF_SAPPHIRE_SOCIAL_SUBMIT_BATCH must occupy slot 204");
static_assert(LBF_SAPPHIRE_ECON_READ_MARKETS == 205, "LBF_SAPPHIRE_ECON_READ_MARKETS must occupy slot 205");
static_assert(LBF_SAPPHIRE_ECON_SUBMIT_ORDERS == 206, "LBF_SAPPHIRE_ECON_SUBMIT_ORDERS must occupy slot 206");
static_assert(LBF_SAPPHIRE_POLITY_READ_BATCH == 207, "LBF_SAPPHIRE_POLITY_READ_BATCH must occupy slot 207");
static_assert(LBF_SAPPHIRE_POLITY_SUBMIT_BATCH == 208, "LBF_SAPPHIRE_POLITY_SUBMIT_BATCH must occupy slot 208");
static_assert(LBF_SAPPHIRE_LIVING_READ_BATCH == 209, "LBF_SAPPHIRE_LIVING_READ_BATCH must occupy slot 209");
static_assert(LBF_SAPPHIRE_LIVING_SUBMIT_BATCH == 210, "LBF_SAPPHIRE_LIVING_SUBMIT_BATCH must occupy slot 210");
static_assert(LBF_SAPPHIRE_FIELDS_SAMPLE_BATCH == 211, "LBF_SAPPHIRE_FIELDS_SAMPLE_BATCH must occupy slot 211");
static_assert(LBF_SAPPHIRE_QUERY_WORLD_BATCH == 212, "LBF_SAPPHIRE_QUERY_WORLD_BATCH must occupy slot 212");
static_assert(LBF_SAPPHIRE_LW_KERNEL_DISPATCH == 213, "LBF_SAPPHIRE_LW_KERNEL_DISPATCH must occupy slot 213");
static_assert(LBF_SAPPHIRE_COOP_FAST == 214, "LBF_SAPPHIRE_COOP_FAST must occupy slot 214");
static_assert(LBF_SAPPHIRE_SAVE_FAST == 215, "LBF_SAPPHIRE_SAVE_FAST must occupy slot 215");
static_assert(LBF_SAPPHIRE_LIVEOPS_FAST == 216, "LBF_SAPPHIRE_LIVEOPS_FAST must occupy slot 216");
static_assert(LBF_SAPPHIRE_PHYS_PACK_CMD == 220, "LBF_SAPPHIRE_PHYS_PACK_CMD must occupy slot 220");
static_assert(LBF_SAPPHIRE_VEH_WHEEL_CONTACTS == 221, "LBF_SAPPHIRE_VEH_WHEEL_CONTACTS must occupy slot 221");
static_assert(LBF_SAPPHIRE_JOBS_DISPATCH == 222, "LBF_SAPPHIRE_JOBS_DISPATCH must occupy slot 222");
static_assert(LBF_SAPPHIRE_STRUCT_SIM_OP == 223, "LBF_SAPPHIRE_STRUCT_SIM_OP must occupy slot 223");
static_assert(LBF_SAPPHIRE_V58_WORLD_ENV == 224, "LBF_SAPPHIRE_V58_WORLD_ENV must occupy slot 224");
static_assert(LBF_SAPPHIRE_V58_NAV_BATCH == 225, "LBF_SAPPHIRE_V58_NAV_BATCH must occupy slot 225");
static_assert(LBF_SAPPHIRE_V58_AI_TACTICAL == 226, "LBF_SAPPHIRE_V58_AI_TACTICAL must occupy slot 226");
static_assert(LBF_SAPPHIRE_V58_MOUNTS_SWARM == 227, "LBF_SAPPHIRE_V58_MOUNTS_SWARM must occupy slot 227");
static_assert(LBF_SAPPHIRE_V58_FIELDS_IMPULSE == 228, "LBF_SAPPHIRE_V58_FIELDS_IMPULSE must occupy slot 228");
static_assert(LBF_SAPPHIRE_PHYS_PACK_RAY == 232, "LBF_SAPPHIRE_PHYS_PACK_RAY must occupy slot 232");
static_assert(LBF_SAPPHIRE_PHYS_UNPACK_RAY_HIT == 233, "LBF_SAPPHIRE_PHYS_UNPACK_RAY_HIT must occupy slot 233");
static_assert(LBF_SAPPHIRE_PHYS_RAYCAST_BATCH == 234, "LBF_SAPPHIRE_PHYS_RAYCAST_BATCH must occupy slot 234");
static_assert(LBF_SAPPHIRE_PHYS_SUBMIT_BATCH == 235, "LBF_SAPPHIRE_PHYS_SUBMIT_BATCH must occupy slot 235");
static_assert(LBF_SAPPHIRE_STAGE_SIM_READ_LW == 236, "LBF_SAPPHIRE_STAGE_SIM_READ_LW must occupy slot 236");
static_assert(LBF_SAPPHIRE_STAGE_MAP_BATCH == 237, "LBF_SAPPHIRE_STAGE_MAP_BATCH must occupy slot 237");
static_assert(LBF_SAPPHIRE_STAGE_UI_BATCH == 238, "LBF_SAPPHIRE_STAGE_UI_BATCH must occupy slot 238");
static_assert(LBF_SAPPHIRE_STAGE_UI_READ == 239, "LBF_SAPPHIRE_STAGE_UI_READ must occupy slot 239");
static_assert(LBF_SAPPHIRE_STAGE_AUDIO_BATCH == 240, "LBF_SAPPHIRE_STAGE_AUDIO_BATCH must occupy slot 240");
static_assert(LBF_SAPPHIRE_STAGE_AUDIO_READ == 241, "LBF_SAPPHIRE_STAGE_AUDIO_READ must occupy slot 241");
static_assert(LBF_SAPPHIRE_STAGE_LOC_BATCH == 242, "LBF_SAPPHIRE_STAGE_LOC_BATCH must occupy slot 242");
static_assert(LBF_SAPPHIRE_STAGE_A11Y_BATCH == 243, "LBF_SAPPHIRE_STAGE_A11Y_BATCH must occupy slot 243");
static_assert(LBF_SAPPHIRE_STAGE_DEBUG_BATCH == 244, "LBF_SAPPHIRE_STAGE_DEBUG_BATCH must occupy slot 244");
static_assert(LBF_SAPPHIRE_STAGE_PROFILER_FAST == 245, "LBF_SAPPHIRE_STAGE_PROFILER_FAST must occupy slot 245");
static_assert(LBF_SAPPHIRE_STAGE_STUDIO_BATCH == 246, "LBF_SAPPHIRE_STAGE_STUDIO_BATCH must occupy slot 246");
static_assert(LBF_SAPPHIRE_STAGE_TELEMETRY_FAST == 247, "LBF_SAPPHIRE_STAGE_TELEMETRY_FAST must occupy slot 247");
static_assert(LBF_SAPPHIRE_V58_STAGE_P2_BATCH == 254, "LBF_SAPPHIRE_V58_STAGE_P2_BATCH must occupy Stage slot 254");
static_assert(LBF_SAPPHIRE_STAGE_RENDER_BATCH == 255, "LBF_SAPPHIRE_STAGE_RENDER_BATCH must occupy Stage slot 255");
static_assert(sizeof(sapphire_v5::SkernelHeader64) == 64 && sizeof(sapphire_v5::SimCmd32) == 32 &&
              sizeof(sapphire_v5::StageCmd32) == 32 && sizeof(sapphire_v5::SeekerState48) == 48,
              "v5.4 Jobs ABI sizes mismatch");
static_assert(sizeof(sapphire_v5::CitizenState48) == 48 && sizeof(sapphire_v5::SocialEdge32) == 32 &&
              sizeof(sapphire_v5::MarketRow32) == 32 && sizeof(sapphire_v5::TradeOrder32) == 32 &&
              sizeof(sapphire_v5::PolityState48) == 48 && sizeof(sapphire_v5::ScheduleSlot32) == 32 &&
              sizeof(sapphire_v5::HabitatRow32) == 32 && sizeof(sapphire_v5::FieldSample32) == 32 &&
              sizeof(sapphire_v5::LivingCmd32) == 32 && sizeof(sapphire_v5::MapPinCmd32) == 32,
              "v5.5 Living-World ABI sizes mismatch");
static_assert(sizeof(sapphire_v5::UiPatchCmd32) == 32 && sizeof(sapphire_v5::UiSpringCmd32) == 32 &&
              sizeof(sapphire_v5::AudioCmd32) == 32 && sizeof(sapphire_v5::AudioRtpcCmd16) == 16 &&
              sizeof(sapphire_v5::LocFormatReq32) == 32 && sizeof(sapphire_v5::A11yNodeCmd32) == 32 &&
              sizeof(sapphire_v5::SdhCueCmd32) == 32 && sizeof(sapphire_v5::DebugTraceCmd32) == 32 &&
              sizeof(sapphire_v5::StudioPatchCmd32) == 32 && sizeof(sapphire_v5::CoopPeerRow32) == 32,
              "v5.6 Pillar 05 ABI sizes mismatch");
static_assert(sizeof(sapphire_v5::AnimCmd32) == 32 && alignof(sapphire_v5::AnimCmd32) == 16 &&
              sizeof(sapphire_v5::VfxSpawnCmd32) == 32 && alignof(sapphire_v5::VfxSpawnCmd32) == 16 &&
              sizeof(sapphire_v5::CrowdInstance32) == 32 && alignof(sapphire_v5::CrowdInstance32) == 16 &&
              sizeof(sapphire_v5::SwarmInstanceData32) == 32 && alignof(sapphire_v5::SwarmInstanceData32) == 16 &&
              sizeof(sapphire_v5::NavPathReq32) == 32 && alignof(sapphire_v5::NavPathReq32) == 16 &&
              sizeof(sapphire_v5::NavPathPt16) == 16 && alignof(sapphire_v5::NavPathPt16) == 16 &&
              sizeof(sapphire_v5::EqsReq32) == 32 && alignof(sapphire_v5::EqsReq32) == 16 &&
              sizeof(sapphire_v5::EqsScorePt16) == 16 && alignof(sapphire_v5::EqsScorePt16) == 16 &&
              sizeof(sapphire_v5::SensoryReport32) == 32 && alignof(sapphire_v5::SensoryReport32) == 16 &&
              sizeof(sapphire_v5::SwarmState32) == 32 && alignof(sapphire_v5::SwarmState32) == 16 &&
              sizeof(sapphire_v5::SwarmCmd32) == 32 && alignof(sapphire_v5::SwarmCmd32) == 16 &&
              sizeof(sapphire_v5::WaterWindSample32) == 32 && alignof(sapphire_v5::WaterWindSample32) == 16 &&
              sizeof(sapphire_v5::SpellImpulseCmd64) == 64 && alignof(sapphire_v5::SpellImpulseCmd64) == 16 &&
              sizeof(sapphire_v5::InteractSplat32) == 32 && alignof(sapphire_v5::InteractSplat32) == 16 &&
              sizeof(sapphire_v5::CinemaTrackCmd32) == 32 && alignof(sapphire_v5::CinemaTrackCmd32) == 16,
              "v5.8 Pillar 02 frozen align(16) wire ABI mismatch");

using namespace sapphire_v5;

// Contention-resilient thread CPU clock (immune to --jobs 8 OS preemption noise!).
static inline uint64_t thread_cpu_ns() noexcept
{
#if defined(CLOCK_THREAD_CPUTIME_ID)
    struct timespec ts{};
    if (clock_gettime(CLOCK_THREAD_CPUTIME_ID, &ts) == 0)
        return uint64_t(ts.tv_sec) * 1000000000ULL + uint64_t(ts.tv_nsec);
#endif
    return uint64_t(std::chrono::duration_cast<std::chrono::nanoseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count());
}

template<class T>
inline void do_not_optimize(const T& v)
{
#if defined(_MSC_VER)
    volatile const T* p = &v;
    (void)p;
#else
    __asm__ __volatile__("" : : "m"(v) : "memory");
#endif
}

static inline unsigned ctz64_p(uint64_t x) noexcept
{
#if defined(_MSC_VER)
    unsigned long i = 0;
    _BitScanForward64(&i, x);
    return unsigned(i);
#else
    return unsigned(__builtin_ctzll(x));
#endif
}

// Medians of 15 warm pairs in AB/BA order. The saving is computed from the two medians as they are printed
// (two decimals), so the published times and the published percentage always agree.
template<class FnA, class FnB>
static void measure_paired(FnA&& fn_a, FnB&& fn_b, double& med_a, double& med_b, double& saved_pct)
{
    fn_a();
    fn_b();
    constexpr int Pairs = 15;
    std::array<double, Pairs> as{}, bs{};
    for (int r = 0; r < Pairs; ++r)
    {
        if (r % 2 == 0)
        {
            as[r] = fn_a();
            bs[r] = fn_b();
        }
        else
        {
            bs[r] = fn_b();
            as[r] = fn_a();
        }
    }
    std::sort(as.begin(), as.end());
    std::sort(bs.begin(), bs.end());
    med_a = std::round(as[Pairs / 2] * 100.0) / 100.0;
    med_b = std::round(bs[Pairs / 2] * 100.0) / 100.0;
    saved_pct = med_a > 0.0 ? 100.0 * (med_a - med_b) / med_a : 0.0;
}

// ============================================================================
// Floor table hooks for patched Luau 0.740 (ThreadFloorSlot[8] + dirty reset up to the high-water mark)
// ============================================================================
struct BenchFloorState
{
    struct Slot { lua_State* owner = nullptr; int32_t frames = 0; int32_t values = 0; };
    std::array<Slot, 8> slots{};
    int last_cleared_slots = 0;
    bool enable_dirty_reset = true;
};
static BenchFloorState g_floor;
extern "C" lua_State* g_sapphire_hot_floor_thread = nullptr;
extern "C" int g_sapphire_last_cleared = 0;
extern "C" int g_sapphire_force_full_wipe = 0;

int sapphireStackFloor(lua_State* L, bool frames) noexcept
{
    if (!g_floor.enable_dirty_reset)
        return 0;
    for (const auto& s : g_floor.slots)
        if (s.owner == L)
            return frames ? s.frames : s.values;
    return 0;
}

void sapphireOnThreadReset(lua_State*, int cleared_slots) noexcept
{
    g_floor.last_cleared_slots = cleared_slots;
    g_sapphire_last_cleared = cleared_slots;
}

// ============================================================================
// Gate 1: slab_vs_malloc and boot_snapshot_restore
//         Every arm boots the full stock library (luaL_openlibs + sandbox), loads the same chunk and runs
//         the same ten calls, so the boot size here is that of the stock library. The shipping runner's
//         library and API tables are not in this bench; `luau_runner --stats` prints their boot size.
// ============================================================================
struct SlabBenchResult
{
    double malloc_us, slab_us, slab_saved_pct;
    double boot_us, restore_us, restore_saved_pct;
    size_t malloc_boot_bytes, slab_boot_bytes, v5_os_allocs, v5_hook_onalloc;
};

static SlabBenchResult bench_slab_vs_malloc()
{
    const char* src = "return function(x) return math.lerp(0, x, 0.5) end";
    size_t bc_sz = 0;
    lua_CompileOptions copts{};
    copts.optimizationLevel = 2;
    copts.debugLevel = 0;
    char* bc = luau_compile(src, std::strlen(src), &copts, &bc_sz);
    CHECK(bc && bc_sz > 0);

    size_t malloc_boot = 0, slab_boot = 0;
    size_t v5_os_allocs = 0, v5_hook_onalloc = 0;
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);

    auto boot = [](lua_State* L) {
        CHECK(L);
        luaL_openlibs(L);
        luaL_sandbox(L);
        luaL_sandboxthread(L);
    };
    auto boot_in_slab = [&]() -> lua_State* {
        slab.reset_arena();
        lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
        CHECK(L);
        SapphireVmSlab::attach_callbacks(L);
        boot(L);
        return L;
    };
    double acc = 0.0;
    auto load_hook = [&](lua_State* L) {
        CHECK(luau_load(L, "=hook", bc, bc_sz, 0) == LUA_OK);
        CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
    };
    auto call_hook = [&](lua_State* L) {
        for (int i = 0; i < 10; ++i)
        {
            lua_pushvalue(L, -1);
            lua_pushnumber(L, double(i + 2));
            CHECK(lua_pcall(L, 1, 1, 0) == LUA_OK);
            acc += lua_tonumber(L, -1);
            lua_pop(L, 1);
        }
    };
    auto run_in_slab = [&](lua_State* L) {
        load_hook(L);
        slab.begin_hook();
        call_hook(L);
        slab.end_hook();
        v5_os_allocs += slab.os_allocs;
        v5_hook_onalloc += slab.hook_onallocate_events;
    };

    lua_State* L_init = boot_in_slab();
    slab_boot = lua_totalbytes(L_init, -1);
    const SlabBootSnapshot snap = slab.capture_boot_snapshot(L_init);
    CHECK(snap.valid && slab.os_allocs == 0);

    constexpr int Cycles = 40;
    auto timed = [&](auto&& cycle) -> double {
        const uint64_t t0 = thread_cpu_ns();
        for (int c = 0; c < Cycles; ++c)
            cycle();
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Cycles);
    };
    auto run_malloc = [&]() -> double {
        return timed([&] {
            lua_State* L = luaL_newstate();
            boot(L);
            malloc_boot = lua_totalbytes(L, -1);
            load_hook(L);
            call_hook(L);
            lua_close(L);
        });
    };
    auto run_slab = [&]() -> double { return timed([&] { run_in_slab(boot_in_slab()); }); };
    auto run_restore = [&]() -> double {
        return timed([&] {
            lua_State* L = slab.restore_boot_snapshot(snap);
            CHECK(L != nullptr);
            run_in_slab(L);
        });
    };

    SlabBenchResult r{};
    measure_paired(run_malloc, run_slab, r.malloc_us, r.slab_us, r.slab_saved_pct);
    measure_paired(run_slab, run_restore, r.boot_us, r.restore_us, r.restore_saved_pct);
    lua_State* L_end = slab.restore_boot_snapshot(snap);
    CHECK(L_end != nullptr);
    lua_close(L_end);
    free(bc);

    CHECK(v5_os_allocs == 0 && v5_hook_onalloc == 0);
    r.malloc_boot_bytes = malloc_boot;
    r.slab_boot_bytes = slab_boot;
    r.v5_os_allocs = v5_os_allocs;
    r.v5_hook_onalloc = v5_hook_onalloc;
    return r;
}

// ============================================================================
// Gate 2: dirty_thread_reset — clear up to the high-water mark vs full 261-slot wipe
//         A real Luau call dirties each of the eight pinned threads before each timed block of resets.
// ============================================================================
struct ResetBenchResult
{
    double v4_ns, v5_ns, saved_pct;
    int v4_bytes, v5_bytes;
    double bytes_saved_pct;
};

static ResetBenchResult bench_dirty_thread_reset()
{
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    CHECK(L);

    const char* src = "return function(x) local a = x + 1; local b = a * 2; return b end";
    size_t bc_sz = 0;
    char* bc = luau_compile(src, std::strlen(src), nullptr, &bc_sz);
    CHECK(bc && luau_load(L, "=shallow", bc, bc_sz, 0) == LUA_OK);
    free(bc);
    CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);

    constexpr int Frames = 64, Values = 256, kThreads = 8;
    std::array<lua_State*, kThreads> cos{};
    g_floor.enable_dirty_reset = true;
    for (int t = 0; t < kThreads; ++t)
    {
        lua_State* co = cos[size_t(t)] = lua_newthread(L);
        luaD_reallocCI(co, Frames);
        luaD_reallocstack(co, Values, 0);
        g_floor.slots[size_t(t)] = {co, Frames, Values};
    }
    lua_State* const co = cos[0];
    g_sapphire_hot_floor_thread = co;
    lua_resetthread(co);

    const int full_bytes = co->stacksize * int(sizeof(TValue));
    CHECK(full_bytes == 4176);

    auto call_on = [&](lua_State* t) {
        lua_xpush(L, t, 1);
        lua_pushinteger(t, 21);
        CHECK(lua_resume(t, nullptr, 1) == LUA_OK && lua_tointeger(t, -1) == 44);
    };
    auto all_nil = [&](lua_State* t) {
        for (int k = 0; k < t->stacksize; ++k)
            CHECK(ttisnil(t->stack + k));
    };
    call_on(co);
    lua_resetthread(co);
    const int dirty_bytes = g_sapphire_last_cleared * int(sizeof(TValue));
    all_nil(co);
    // 1 function slot + LUA_MINSTACK of the base frame.
    CHECK(dirty_bytes == 336);

    // Values pushed and popped in the base frame leave top low; base_ci->top still covers them.
    for (int k = 0; k < 15; ++k)
        lua_pushinteger(co, 1000 + k);
    lua_pop(co, 15);
    lua_resetthread(co);
    all_nil(co);

    for (size_t n = 0; n <= 16; ++n)
    {
        alignas(16) uint8_t buf[17 * 16];
        std::memset(buf, 0xA5, sizeof(buf));
        sapphire_v5::simd_zero_tvalues(buf, n);
        for (size_t b = 0; b < n * 16; ++b) CHECK(buf[b] == 0);
        for (size_t b = n * 16; b < sizeof(buf); ++b) CHECK(buf[b] == 0xA5);
    }

    // The calls and their clock reads are outside the figure: the cost of an empty timed block is taken off.
    constexpr int Iters = 4000;
    auto run_resets = [&](int full_wipe) -> double {
        uint64_t reset_ns = 0, clock_ns = 0;
        for (int i = 0; i < Iters; ++i)
        {
            for (lua_State* t : cos)
                call_on(t);
            const uint64_t e0 = thread_cpu_ns();
            const uint64_t e1 = thread_cpu_ns();
            g_sapphire_force_full_wipe = full_wipe;
            const uint64_t t0 = thread_cpu_ns();
            for (lua_State* t : cos)
                lua_resetthread(t);
            const uint64_t t1 = thread_cpu_ns();
            g_sapphire_force_full_wipe = 0;
            clock_ns += e1 - e0;
            reset_ns += t1 - t0;
        }
        do_not_optimize(co->stack[0]);
        return reset_ns > clock_ns ? double(reset_ns - clock_ns) / double(Iters * kThreads) : 0.0;
    };
    auto run_full = [&]() -> double { return run_resets(1); };
    auto run_dirty = [&]() -> double { return run_resets(0); };

    double v4_ns = 0, v5_ns = 0, pct = 0;
    measure_paired(run_full, run_dirty, v4_ns, v5_ns, pct);
    g_floor.slots.fill({});
    g_sapphire_hot_floor_thread = nullptr;
    lua_close(L);
    return {v4_ns, v5_ns, pct, full_bytes, dirty_bytes,
            100.0 * double(full_bytes - dirty_bytes) / double(full_bytes)};
}

// ============================================================================
// Gate 3: aoe_querybuffer64 (Honest 64-Actor Zero-Table v4 QueryView vs v5.1 BatchView)
// ============================================================================
struct HonestAoeHost
{
    BatchViewSoA view{};
    SapphireCmdRing ring{};
    uint32_t dmg_applied[64]{};
    uint32_t gauge_applied[64]{};
    uint64_t total_dmg = 0;
    uint64_t total_gauge = 0;
    uint64_t ffi_calls = 0;
    int32_t v4_survivor_idx[64]{};
    uint32_t v4_survivor_count = 0;
    uint64_t grant_mask = ~0ULL;

    void reset_64()
    {
        view.count = 64;
        view.survivor_mask_lo = 0xFFFFFFFFFFFFFFFBULL;
        v4_survivor_count = 0;
        for (uint32_t i = 0; i < 64; ++i)
        {
            view.handle64[i] = pack_handle64(200u + i, 3u, KIND_ACTOR);
            view.pos_x[i] = (i % 8 == 5) ? -2.0f : float(i + 1);
            view.pos_y[i] = 0.0f;
            view.pos_z[i] = float(i & 3) * 0.5f;
            view.hp[i] = 100000;
            view.max_hp[i] = 100000;
            dmg_applied[i] = 0;
            gauge_applied[i] = 0;
            if ((view.survivor_mask_lo >> i) & 1ULL)
                v4_survivor_idx[v4_survivor_count++] = int32_t(i);
        }
        ring.clear();
        total_dmg = 0;
        total_gauge = 0;
        ffi_calls = 0;
    }
};

static HonestAoeHost& aoe_h(lua_State* L) { return *static_cast<HonestAoeHost*>(lua_callbacks(L)->userdata); }

static int v4_qv_count(lua_State* L)
{
    auto& h = aoe_h(L);
    ++h.ffi_calls;
    lua_pushinteger(L, int(h.v4_survivor_count));
    return 1;
}
static int v4_qv_pos_x(lua_State* L)
{
    auto& h = aoe_h(L);
    ++h.ffi_calls;
    int slot = luaL_checkinteger(L, 1) - 1;
    int idx = h.v4_survivor_idx[slot & 63];
    lua_pushnumber(L, double(h.view.pos_x[idx]));
    return 1;
}
static int v4_qv_damage(lua_State* L)
{
    auto& h = aoe_h(L);
    ++h.ffi_calls;
    int slot = luaL_checkinteger(L, 1) - 1;
    int idx = h.v4_survivor_idx[slot & 63];
    uint32_t dmg = luaL_checkunsigned(L, 2);
    h.dmg_applied[idx] += dmg;
    h.total_dmg += dmg;
    return 0;
}
static int v4_qv_gauge(lua_State* L)
{
    auto& h = aoe_h(L);
    ++h.ffi_calls;
    int slot = luaL_checkinteger(L, 1) - 1;
    int idx = h.v4_survivor_idx[slot & 63];
    uint32_t g = luaL_checkunsigned(L, 2);
    h.gauge_applied[idx] += g;
    h.total_gauge += g;
    return 0;
}
static int v51_query_batch(lua_State* L)
{
    auto& h = aoe_h(L);
    ++h.ffi_calls;
    lua_pushlightuserdatatagged(L, &h.view, TAG_QUERY_BUF);
    return 1;
}
static int v51_aoe_apply(lua_State* L)
{
    auto& h = aoe_h(L);
    ++h.ffi_calls;
    auto* v = static_cast<BatchViewSoA*>(lua_tolightuserdatatagged(L, 1, TAG_QUERY_BUF));
    const uint32_t dmg = luaL_checkunsigned(L, 2);
    const uint32_t g = luaL_checkunsigned(L, 3);
    const uint64_t mask = v->survivor_mask_lo;
    uint32_t applied = 0;
    const uint64_t payload = (uint64_t(g) << 32) | uint64_t(dmg);
    for (uint32_t i = 0; i < v->count; ++i)
    {
        if (((mask >> i) & 1ULL) && v->pos_x[i] >= 0.0f)
        {
            h.dmg_applied[i] += dmg;
            h.gauge_applied[i] += g;
            h.ring.push(0x1602u, dmg, v->handle64[i], payload);
            h.total_dmg += dmg;
            h.total_gauge += g;
            ++applied;
        }
    }
    lua_pushunsigned(L, applied);
    return 1;
}

struct AoeBenchResult
{
    double v4_ns, v5_ns, saved_pct;
    uint64_t v4_ffi, v5_ffi;
    double ffi_saved_pct;
    size_t v5_hook_onalloc;
};

static AoeBenchResult bench_aoe_honest()
{
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    SapphireVmSlab::attach_callbacks(L);
    HonestAoeHost host;
    lua_callbacks(L)->userdata = &host;
    register_handle64_tags(L);

    lua_pushcfunction(L, v4_qv_count, "qv_count");     lua_setglobal(L, "qv_count");
    lua_pushcfunction(L, v4_qv_pos_x, "qv_pos_x");     lua_setglobal(L, "qv_pos_x");
    lua_pushcfunction(L, v4_qv_damage, "qv_damage");   lua_setglobal(L, "qv_damage");
    lua_pushcfunction(L, v4_qv_gauge, "qv_gauge");     lua_setglobal(L, "qv_gauge");
    lua_pushcfunction(L, v51_query_batch, "q_batch");  lua_setglobal(L, "q_batch");
    lua_pushcfunction(L, v51_aoe_apply, "aoe_apply");  lua_setglobal(L, "aoe_apply");

    const char* v4_src =
        "return function(dmg, g)\n"
        "  local n = qv_count()\n"
        "  for i = 1, n do\n"
        "    if qv_pos_x(i) >= 0 then\n"
        "      qv_damage(i, dmg)\n"
        "      qv_gauge(i, g)\n"
        "    end\n"
        "  end\n"
        "end\n";
    const char* v5_src =
        "return function(dmg, g)\n"
        "  local bv = q_batch()\n"
        "  return aoe_apply(bv, dmg, g)\n"
        "end\n";

    lua_CompileOptions copts{};
    copts.optimizationLevel = 2;
    copts.debugLevel = 0;
    size_t s4 = 0, s5 = 0;
    char* b4 = luau_compile(v4_src, std::strlen(v4_src), &copts, &s4);
    char* b5 = luau_compile(v5_src, std::strlen(v5_src), &copts, &s5);
    CHECK(b4 && luau_load(L, "=v4_aoe", b4, s4, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_v4 = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(b5 && luau_load(L, "=v5_aoe", b5, s5, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_v5 = lua_ref(L, -1); lua_pop(L, 1);
    free(b4); free(b5);

    constexpr int Hooks = 2000;
    uint64_t v4_ffi = 0, v5_ffi = 0;
    size_t v5_onalloc = 0;
    std::array<uint32_t, 64> v4_d{}, v5_d{}, v4_g{}, v5_g{};

    auto run_v4 = [&]() -> double {
        host.reset_64();
        const uint64_t t0 = thread_cpu_ns();
        for (int i = 0; i < Hooks; ++i)
        {
            lua_getref(L, ref_v4);
            lua_pushunsigned(L, 25);
            lua_pushunsigned(L, 10);
            CHECK(lua_pcall(L, 2, 0, 0) == LUA_OK);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        std::memcpy(v4_d.data(), host.dmg_applied, sizeof(v4_d));
        std::memcpy(v4_g.data(), host.gauge_applied, sizeof(v4_g));
        v4_ffi = host.ffi_calls / Hooks;
        return double(dt) / double(Hooks);
    };

    auto run_v5 = [&]() -> double {
        host.reset_64();
        slab.begin_hook();
        const uint64_t t0 = thread_cpu_ns();
        for (int i = 0; i < Hooks; ++i)
        {
            host.ring.clear();
            lua_getref(L, ref_v5);
            lua_pushunsigned(L, 25);
            lua_pushunsigned(L, 10);
            CHECK(lua_pcall(L, 2, 1, 0) == LUA_OK);
            lua_pop(L, 1);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        slab.end_hook();
        std::memcpy(v5_d.data(), host.dmg_applied, sizeof(v5_d));
        std::memcpy(v5_g.data(), host.gauge_applied, sizeof(v5_g));
        v5_ffi = host.ffi_calls / Hooks;
        v5_onalloc = slab.hook_onallocate_events;
        return double(dt) / double(Hooks);
    };

    double v4_ns = 0, v5_ns = 0, pct = 0;
    measure_paired(run_v4, run_v5, v4_ns, v5_ns, pct);
    CHECK(v4_d == v5_d && v4_g == v5_g);
    CHECK(v5_onalloc == 0 && v5_ffi == 2 && v4_ffi > 100);
    lua_close(L);
    return {v4_ns, v5_ns, pct, v4_ffi, v5_ffi,
            100.0 * double(v4_ffi - v5_ffi) / double(v4_ffi), v5_onalloc};
}

// ============================================================================
// Gate 4: pred_vm_v2 (PredOp8 v2.1 SIMD vs real Luau 0.740 :where() closure)
// ============================================================================
struct PredPage
{
    int32_t world_i32[64]{};
    int32_t actor_stats[8][16]{};
    alignas(32) int32_t soa_cols[4][64]{};
    alignas(32) uint32_t soa_dist_sq[64]{};
};

struct PredOp8
{
    uint8_t op, dst;
    uint16_t field;
    uint32_t imm;
};

static inline int32_t sext24(uint32_t imm) noexcept
{
    return static_cast<int32_t>((imm & 0x00FFFFFFu) << 8) >> 8;
}

#if defined(__ARM_NEON)
template<unsigned Mode>
static inline uint64_t simd_soa_cmp_s32_asimd(const int32_t* col, int32_t thr_s) noexcept
{
    const int32x4_t thr = vdupq_n_s32(thr_s);
    static constexpr uint16_t kB[8] = {1, 2, 4, 8, 16, 32, 64, 128};
    const uint16x8_t b8 = vld1q_u16(kB);
    uint64_t m = 0;
    for (unsigned i = 0; i < 64; i += 8)
    {
        const int32x4_t v0 = vld1q_s32(col + i), v1 = vld1q_s32(col + i + 4);
        uint32x4_t c0, c1;
        if constexpr (Mode == 0)      { c0 = vceqq_s32(v0, thr); c1 = vceqq_s32(v1, thr); }
        else if constexpr (Mode == 1) { c0 = vmvnq_u32(vceqq_s32(v0, thr)); c1 = vmvnq_u32(vceqq_s32(v1, thr)); }
        else if constexpr (Mode == 2) { c0 = vcltq_s32(v0, thr); c1 = vcltq_s32(v1, thr); }
        else if constexpr (Mode == 3) { c0 = vcleq_s32(v0, thr); c1 = vcleq_s32(v1, thr); }
        else if constexpr (Mode == 4) { c0 = vcgtq_s32(v0, thr); c1 = vcgtq_s32(v1, thr); }
        else                          { c0 = vcgeq_s32(v0, thr); c1 = vcgeq_s32(v1, thr); }
        uint16x8_t p = vcombine_u16(vmovn_u32(c0), vmovn_u32(c1));
        m |= uint64_t(vaddvq_u16(vandq_u16(p, b8))) << i;
    }
    return m;
}
#endif

static inline uint64_t simd_soa_cmp_s32(const int32_t* col, int32_t thr_s, unsigned mode) noexcept
{
#if defined(__ARM_NEON)
    switch (mode & 7u)
    {
    case 0: return simd_soa_cmp_s32_asimd<0>(col, thr_s);
    case 1: return simd_soa_cmp_s32_asimd<1>(col, thr_s);
    case 2: return simd_soa_cmp_s32_asimd<2>(col, thr_s);
    case 3: return simd_soa_cmp_s32_asimd<3>(col, thr_s);
    case 4: return simd_soa_cmp_s32_asimd<4>(col, thr_s);
    case 5: return simd_soa_cmp_s32_asimd<5>(col, thr_s);
    default: return 0;
    }
#elif defined(__AVX2__)
    const __m256i thr = _mm256_set1_epi32(thr_s);
    const __m256i ones = _mm256_set1_epi32(-1);
    uint64_t m = 0;
    for (unsigned i = 0; i < 64; i += 8)
    {
        const __m256i v = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(col + i));
        __m256i c;
        switch (mode & 7u)
        {
        case 0: c = _mm256_cmpeq_epi32(v, thr); break;
        case 1: c = _mm256_xor_si256(_mm256_cmpeq_epi32(v, thr), ones); break;
        case 2: c = _mm256_cmpgt_epi32(thr, v); break;
        case 3: c = _mm256_xor_si256(_mm256_cmpgt_epi32(v, thr), ones); break;
        case 4: c = _mm256_cmpgt_epi32(v, thr); break;
        case 5: c = _mm256_xor_si256(_mm256_cmpgt_epi32(thr, v), ones); break;
        default: c = _mm256_setzero_si256(); break;
        }
        m |= uint64_t(uint32_t(_mm256_movemask_ps(_mm256_castsi256_ps(c)))) << i;
    }
    return m;
#else
    uint64_t m = 0;
    for (unsigned i = 0; i < 64; ++i)
    {
        int32_t v = col[i];
        bool ok = (mode == 0) ? (v == thr_s) : (mode == 1) ? (v != thr_s) : (mode == 2) ? (v < thr_s) :
                  (mode == 3) ? (v <= thr_s) : (mode == 4) ? (v > thr_s) : (v >= thr_s);
        if (ok) m |= 1ULL << i;
    }
    return m;
#endif
}

static inline uint64_t simd_soa_lt_u32(const uint32_t* col, uint32_t thr_u) noexcept
{
#if defined(__ARM_NEON)
    const uint32x4_t thr = vdupq_n_u32(thr_u);
    static constexpr uint16_t kB[8] = {1, 2, 4, 8, 16, 32, 64, 128};
    const uint16x8_t b8 = vld1q_u16(kB);
    uint64_t m = 0;
    for (unsigned i = 0; i < 64; i += 8)
    {
        uint32x4_t c0 = vcltq_u32(vld1q_u32(col + i), thr);
        uint32x4_t c1 = vcltq_u32(vld1q_u32(col + i + 4), thr);
        uint16x8_t p = vcombine_u16(vmovn_u32(c0), vmovn_u32(c1));
        m |= uint64_t(vaddvq_u16(vandq_u16(p, b8))) << i;
    }
    return m;
#elif defined(__AVX2__)
    const __m256i bias = _mm256_set1_epi32(int(0x80000000u));
    const __m256i thr = _mm256_xor_si256(_mm256_set1_epi32(int(thr_u)), bias);
    uint64_t m = 0;
    for (unsigned i = 0; i < 64; i += 8)
    {
        __m256i v = _mm256_xor_si256(_mm256_loadu_si256(reinterpret_cast<const __m256i*>(col + i)), bias);
        __m256i c = _mm256_cmpgt_epi32(thr, v);
        m |= uint64_t(uint32_t(_mm256_movemask_ps(_mm256_castsi256_ps(c)))) << i;
    }
    return m;
#else
    uint64_t m = 0;
    for (unsigned i = 0; i < 64; ++i) if (col[i] < thr_u) m |= 1ULL << i;
    return m;
#endif
}

__attribute__((noinline))
static uint64_t exec_pred_v21(const PredPage& p, const PredOp8* prog, uint32_t len, uint32_t* cmds_out = nullptr) noexcept
{
    uint64_t r[8]{};
    uint32_t cmds = 0;
    for (uint32_t pc = 0; pc < len; ++pc)
    {
        const PredOp8 ins = prog[pc];
        const unsigned d = ins.dst & 7u, s = ins.dst >> 4;
        switch (ins.op)
        {
        case 0x11: {
            int32_t v = p.world_i32[ins.field & 63u];
            int32_t imm = sext24(ins.imm);
            bool ok = (s == 0) ? (v == imm) : (s == 1) ? (v != imm) : (s == 2) ? (v < imm) :
                      (s == 3) ? (v <= imm) : (s == 4) ? (v > imm) : (v >= imm);
            if (!ok) { uint32_t sk = ins.imm >> 24; if (!sk || pc + sk >= len) { if (cmds_out) *cmds_out = cmds; return 0; } pc += sk; }
            break;
        }
        case 0x12: {
            int32_t v = p.actor_stats[0][ins.field & 15u];
            int32_t imm = sext24(ins.imm);
            bool ok = (s == 0) ? (v == imm) : (s == 1) ? (v != imm) : (s == 2) ? (v < imm) :
                      (s == 3) ? (v <= imm) : (s == 4) ? (v > imm) : (v >= imm);
            if (!ok) { uint32_t sk = ins.imm >> 24; if (!sk || pc + sk >= len) { if (cmds_out) *cmds_out = cmds; return 0; } pc += sk; }
            break;
        }
        case 0x13: r[d] = simd_soa_cmp_s32(p.soa_cols[ins.field & 3u], int32_t(ins.imm), s); break;
        case 0x14: r[d] &= simd_soa_lt_u32(p.soa_dist_sq, ins.imm); break;
        case 0x15: ++cmds; break;
        case 0x17: if (cmds_out) *cmds_out = cmds; return r[d];
        default: return 0;
        }
    }
    if (cmds_out) *cmds_out = cmds;
    return r[0];
}

// The script API of the predicate engine in this bench: same arguments and results as the Luau closure.
// The host holds the page and the program, as a rule's cooked predicate would.
struct PredHost
{
    const PredPage* page;
    const PredOp8* prog;
    uint32_t len;
};
static int pred_where(lua_State* L)
{
    const auto* ph = static_cast<const PredHost*>(lua_callbacks(L)->userdata);
    luaL_checktype(L, 1, LUA_TTABLE);
    luaL_checktype(L, 2, LUA_TTABLE);
    const uint64_t m = exec_pred_v21(*ph->page, ph->prog, ph->len);
    lua_pushunsigned(L, uint32_t(m));
    lua_pushunsigned(L, uint32_t(m >> 32));
    return 2;
}

struct PredBenchResult
{
    double v1_ns, v2_ns, saved_pct;
    double direct_ns; // exec_pred_v21 called from C++, with no VM crossing
    uint64_t parity_mask;
    uint32_t knell_cmds;
};

static PredBenchResult bench_pred_v21()
{
    PredPage page{};
    page.world_i32[0] = -1;
    page.actor_stats[0][0] = 45;
    for (unsigned i = 0; i < 64; ++i)
    {
        page.soa_cols[0][i] = int32_t((i * 17) % 100);
        page.soa_dist_sq[i] = (i % 5 == 0) ? (0x80000100u + i) : (i * 31u % 500u);
    }

    const PredOp8 knell_prog[] = {
        {0x11, (0u << 4), 0, (2u << 24) | (uint32_t(-1) & 0x00FFFFFFu)},
        {0x12, (4u << 4), 0, (1u << 24) | 0u},
        {0x15, 0,         7, 100},
        {0x17, 0,         0, 0},
    };
    uint32_t knell_cmds = 0;
    exec_pred_v21(page, knell_prog, 4, &knell_cmds);
    CHECK(knell_cmds == 1);

    const PredOp8 soa_prog[] = {
        {0x13, (2u << 4) | 0u, 0, 60},
        {0x14, 0,              0, 250},
        {0x17, 0,              0, 0},
    };
    const uint64_t expected_mask = exec_pred_v21(page, soa_prog, 3);
    CHECK(expected_mask != 0);
    const PredOp8 gt_soa_prog[] = {
        {0x13, (4u << 4) | 0u, 0, 60},
        {0x17, 0,              0, 0},
    };
    uint64_t exp_gt = 0;
    for (unsigned i = 0; i < 64; ++i) if (page.soa_cols[0][i] > 60) exp_gt |= 1ULL << i;
    CHECK(exec_pred_v21(page, gt_soa_prog, 2) == exp_gt);

    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    luaL_openlibs(L);
    const char* lua_pred =
        "return function(hp, dist)\n"
        "  local lo, hi = 0, 0\n"
        "  for i = 1, 32 do\n"
        "    if hp[i] < 60 and dist[i] < 250 then lo = bit32.bor(lo, bit32.lshift(1, i - 1)) end\n"
        "  end\n"
        "  for i = 33, 64 do\n"
        "    if hp[i] < 60 and dist[i] < 250 then hi = bit32.bor(hi, bit32.lshift(1, i - 33)) end\n"
        "  end\n"
        "  return lo, hi\n"
        "end\n";
    size_t bsz = 0;
    lua_CompileOptions copts{}; copts.optimizationLevel = 2; copts.debugLevel = 0;
    char* bc = luau_compile(lua_pred, std::strlen(lua_pred), &copts, &bsz);
    CHECK(bc && luau_load(L, "=pred_lua", bc, bsz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    free(bc);
    int fn_ref = lua_ref(L, -1); lua_pop(L, 1);

    lua_createtable(L, 64, 0);
    for (int i = 0; i < 64; ++i) { lua_pushinteger(L, page.soa_cols[0][i]); lua_rawseti(L, -2, i + 1); }
    int hp_ref = lua_ref(L, -1); lua_pop(L, 1);
    lua_createtable(L, 64, 0);
    for (int i = 0; i < 64; ++i) { lua_pushnumber(L, double(page.soa_dist_sq[i])); lua_rawseti(L, -2, i + 1); }
    int dist_ref = lua_ref(L, -1); lua_pop(L, 1);

    lua_getref(L, fn_ref); lua_getref(L, hp_ref); lua_getref(L, dist_ref);
    CHECK(lua_pcall(L, 2, 2, 0) == LUA_OK);
    uint64_t lua_mask = uint64_t(lua_tounsigned(L, -2)) | (uint64_t(lua_tounsigned(L, -1)) << 32);
    lua_pop(L, 2);
    CHECK(lua_mask == expected_mask);

    PredHost pred_host{&page, soa_prog, 3};
    lua_callbacks(L)->userdata = &pred_host;
    lua_pushcfunction(L, pred_where, "pred_where");
    const int where_ref = lua_ref(L, -1); lua_pop(L, 1);

    auto run_script_fn = [&](int ref, int runs) -> double {
        uint64_t acc = 0;
        const uint64_t t0 = thread_cpu_ns();
        for (int i = 0; i < runs; ++i)
        {
            lua_getref(L, ref); lua_getref(L, hp_ref); lua_getref(L, dist_ref);
            CHECK(lua_pcall(L, 2, 2, 0) == LUA_OK);
            acc += uint64_t(lua_tounsigned(L, -2)) | (uint64_t(lua_tounsigned(L, -1)) << 32);
            lua_pop(L, 2);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        CHECK(acc == expected_mask * uint64_t(runs));
        return double(dt) / double(runs);
    };
    auto run_lua = [&]() -> double { return run_script_fn(fn_ref, 1000); };
    auto run_v21 = [&]() -> double { return run_script_fn(where_ref, 20000); };
    auto run_direct = [&]() -> double {
        constexpr int Runs = 65536;
        uint64_t acc = 0;
        const uint64_t t0 = thread_cpu_ns();
        for (int i = 0; i < Runs; ++i)
            acc ^= exec_pred_v21(page, soa_prog, 3);
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / double(Runs);
    };

    double v1_ns = 0, v2_ns = 0, pct = 0;
    measure_paired(run_lua, run_v21, v1_ns, v2_ns, pct);
    std::array<double, 15> direct{};
    for (double& d : direct)
        d = run_direct();
    std::sort(direct.begin(), direct.end());
    lua_close(L);
    return {v1_ns, v2_ns, pct, direct[7], expected_mask, knell_cmds};
}

// ============================================================================
// Gate 5: raycast_batch_256 — 1 buffer Physics.raycast_batch vs 256 per-ray calls
// ============================================================================
struct RayHost {
    float plane_y = 0.0f;
    uint64_t calls = 0;
};
static int rc_single(lua_State* L)
{
    auto* rh = static_cast<RayHost*>(lua_callbacks(L)->userdata);
    ++rh->calls;
    float oy = float(luaL_checknumber(L, 1));
    float dy = float(luaL_checknumber(L, 2));
    float t = (dy < -1e-6f) ? ((rh->plane_y - oy) / dy) : -1.0f;
    lua_pushnumber(L, double(t));
    return 1;
}
static int rc_batch(lua_State* L)
{
    auto* rh = static_cast<RayHost*>(lua_callbacks(L)->userdata);
    ++rh->calls;
    size_t rlen = 0, olen = 0;
    const auto* req = static_cast<const float*>(luaL_checkbuffer(L, 1, &rlen));
    auto* out = static_cast<float*>(luaL_checkbuffer(L, 2, &olen));
    int n = whole_i32(luaL_checknumber(L, 3));
    luaL_argcheck(L, n >= 0 && size_t(n) * 8 <= rlen && size_t(n) * 4 <= olen, 3, "buffer too small");
    const float py = rh->plane_y;
    for (int i = 0; i < n; ++i)
    {
        float oy = req[i * 2 + 0];
        float dy = req[i * 2 + 1];
        out[i] = (dy < -1e-6f) ? ((py - oy) / dy) : -1.0f;
    }
    lua_pushinteger(L, n);
    return 1;
}

struct SimpleGateResult { double base_ns, opt_ns, saved_pct; size_t extra_a, extra_b; };

static SimpleGateResult bench_raycast_batch_256()
{
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    SapphireVmSlab::attach_callbacks(L);
    luaL_openlibs(L);
    RayHost rh;
    lua_callbacks(L)->userdata = &rh;
    lua_pushcfunction(L, rc_single, "rc_single"); lua_setglobal(L, "rc_single");
    lua_pushcfunction(L, rc_batch, "rc_batch");   lua_setglobal(L, "rc_batch");

    auto* req = static_cast<float*>(lua_newbuffer(L, 256 * 2 * sizeof(float)));
    for (int i = 0; i < 256; ++i) { req[i * 2 + 0] = float(i + 1) * 0.5f; req[i * 2 + 1] = -1.0f; }
    int req_ref = lua_ref(L, -1); lua_pop(L, 1);
    auto* out = static_cast<float*>(lua_newbuffer(L, 256 * sizeof(float)));
    int out_ref = lua_ref(L, -1); lua_pop(L, 1);

    const char* s_single =
        "return function(req, out)\n"
        "  local s = 0\n"
        "  for i = 0, 255 do\n"
        "    local t = rc_single(buffer.readf32(req, i * 8), buffer.readf32(req, i * 8 + 4))\n"
        "    buffer.writef32(out, i * 4, t)\n"
        "    s += t\n"
        "  end\n"
        "  return s\n"
        "end\n";
    const char* s_batch =
        "return function(req, out)\n"
        "  rc_batch(req, out, 256)\n"
        "  return buffer.readf32(out, 255 * 4)\n"
        "end\n";

    lua_CompileOptions copts{}; copts.optimizationLevel = 2; copts.debugLevel = 0;
    size_t sz1 = 0, sz2 = 0;
    char* b1 = luau_compile(s_single, std::strlen(s_single), &copts, &sz1);
    char* b2 = luau_compile(s_batch, std::strlen(s_batch), &copts, &sz2);
    CHECK(luau_load(L, "=rc1", b1, sz1, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int r1 = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(luau_load(L, "=rcb", b2, sz2, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int r2 = lua_ref(L, -1); lua_pop(L, 1);
    free(b1); free(b2);

    lua_getref(L, r1); lua_getref(L, req_ref); lua_getref(L, out_ref);
    CHECK(lua_pcall(L, 2, 1, 0) == LUA_OK); lua_pop(L, 1);
    std::array<float, 256> snap1{}, snap2{};
    std::memcpy(snap1.data(), out, sizeof(snap1));
    std::memset(out, 0, sizeof(snap2));
    lua_getref(L, r2); lua_getref(L, req_ref); lua_getref(L, out_ref);
    CHECK(lua_pcall(L, 2, 1, 0) == LUA_OK); lua_pop(L, 1);
    std::memcpy(snap2.data(), out, sizeof(snap2));
    CHECK(snap1 == snap2);

    constexpr int Reps = 1000;
    size_t batch_onalloc = 0;
    auto run_single = [&]() -> double {
        const uint64_t t0 = thread_cpu_ns();
        for (int i = 0; i < Reps; ++i)
        {
            lua_getref(L, r1); lua_getref(L, req_ref); lua_getref(L, out_ref);
            CHECK(lua_pcall(L, 2, 1, 0) == LUA_OK); lua_pop(L, 1);
        }
        return double(thread_cpu_ns() - t0) / double(Reps);
    };
    auto run_batch = [&]() -> double {
        slab.begin_hook();
        const uint64_t t0 = thread_cpu_ns();
        for (int i = 0; i < Reps; ++i)
        {
            lua_getref(L, r2); lua_getref(L, req_ref); lua_getref(L, out_ref);
            CHECK(lua_pcall(L, 2, 1, 0) == LUA_OK); lua_pop(L, 1);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        slab.end_hook();
        batch_onalloc = slab.hook_onallocate_events;
        return double(dt) / double(Reps);
    };

    double base_ns = 0, opt_ns = 0, pct = 0;
    measure_paired(run_single, run_batch, base_ns, opt_ns, pct);
    CHECK(batch_onalloc == 0);
    lua_close(L);
    return {base_ns, opt_ns, pct, batch_onalloc, 256};
}

// ============================================================================
// Gate 6: event_router_steady — EventRouter64V2 Bit-Sliced Tag Matrix vs a scan of all 62 rules
//         Memory is that of the kind -> rule table: RomCsrTable<32> of luau_dispatch.cpp with its rule list,
//         against the v5.0 table that had 32 rule slots for each kind. The routers themselves are larger
//         (4,288 B with 64 rules, 14,912 B with 256); luau_dispatch.cpp reports them.
// ============================================================================
struct RomRuleMeta16 { uint8_t bytes[16]; };
struct alignas(64) RomCsrTable32
{
    std::array<uint8_t, 256> fast_single{};
    std::array<uint32_t, 256> listeners{};
    std::array<uint16_t, 257> offset{};
    std::vector<uint8_t> rules;
    std::array<RomRuleMeta16, 32> meta{};
    std::array<uint64_t, 4> any{};
};
static_assert(sizeof(RomCsrTable32) == 2368, "must match RomCsrTable<32> in luau_dispatch.cpp");
struct alignas(64) RomFixedTable32 // v5.0
{
    std::array<uint8_t, 256> fast_single{};
    std::array<uint32_t, 256> listeners{};
    std::array<uint16_t, 257> offset{};
    std::array<std::array<uint8_t, 32>, 256> rules{};
    std::array<RomRuleMeta16, 32> meta{};
    std::array<uint64_t, 4> any{};
};
static_assert(sizeof(RomFixedTable32) == 10560, "v5.0 fixed table");

static SimpleGateResult bench_event_router_steady()
{
    struct Rule { uint16_t ev; uint64_t rt, rf; };
    struct Ev   { uint16_t ev; uint64_t tags, elig; };
    std::vector<Rule> rules(62);
    for (unsigned r = 0; r < 62; ++r)
    {
        uint64_t rt = 1ULL << (r % 12);
        uint64_t rf = 1ULL << ((r + 5) % 12);
        if (rf == rt) rf = 1ULL << ((r + 6) % 12);
        rules[r] = {uint16_t(r % 16), rt, rf};
    }
    std::array<uint64_t, 256> ev_mask{};
    std::array<uint64_t, 16> rt_mat{}, rf_mat{};
    for (unsigned r = 0; r < 62; ++r)
    {
        uint64_t b = 1ULL << r;
        ev_mask[rules[r].ev] |= b;
        rt_mat[ctz64_p(rules[r].rt)] |= b;
        rf_mat[ctz64_p(rules[r].rf)] |= b;
    }
    std::array<std::array<uint64_t, 16>, 4> nib{};
    const uint64_t all_r = (1ULL << 62) - 1ULL;
    for (unsigned n = 0; n < 4; ++n)
        for (unsigned p = 0; p < 16; ++p)
        {
            uint64_t miss = 0;
            for (unsigned b = 0; b < 4; ++b)
                miss |= ((p >> b) & 1u) ? rf_mat[n * 4 + b] : rt_mat[n * 4 + b];
            nib[n][p] = all_r & ~miss;
        }
    RomCsrTable32 csr;
    for (unsigned kind = 0; kind < 256; ++kind)
    {
        csr.offset[kind] = uint16_t(csr.rules.size());
        for (unsigned r = 0; r < 62; ++r)
            if (rules[r].ev == kind)
                csr.rules.push_back(uint8_t(r));
    }
    csr.offset[256] = uint16_t(csr.rules.size());
    const size_t compact_csr_bytes = sizeof(csr) + csr.rules.size();
    CHECK(compact_csr_bytes == 2430);
    // Frame cost: 14 events, the batch size of the dispatch fixture. It scales both arms alike.
    constexpr double kEventsPerTick = 14.0;

    std::vector<Ev> evs(1024);
    uint64_t rng = 730035;
    for (auto& e : evs)
    {
        rng = rng * 6364136223846793005ULL + 1ULL;
        e = {uint16_t((rng >> 32) % 16), (rng >> 16) & 0xFFFFu, ~0ULL};
    }

    auto scalar_ev = [&](const Ev& e) noexcept -> uint64_t {
        uint64_t m = 0;
        for (unsigned r = 0; r < 62; ++r)
            if (rules[r].ev == e.ev && (e.tags & rules[r].rt) == rules[r].rt && (e.tags & rules[r].rf) == 0)
                m |= 1ULL << r;
        return m;
    };
    auto v2_ev = [&](const Ev& e) noexcept -> uint64_t {
        uint64_t c = ev_mask[e.ev] & e.elig;
        return c & nib[0][e.tags & 15] & nib[1][(e.tags >> 4) & 15]
                 & nib[2][(e.tags >> 8) & 15] & nib[3][(e.tags >> 12) & 15];
    };
    for (const auto& e : evs)
        CHECK(scalar_ev(e) == v2_ev(e));

    constexpr int Reps = 512;
    auto run_base = [&]() -> double {
        uint64_t acc = 0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            for (const auto& e : evs)
                acc = (acc * 1315423911ULL) ^ scalar_ev(e);
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / double(Reps * 1024) * kEventsPerTick;
    };
    auto run_v2 = [&]() -> double {
        uint64_t acc = 0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            for (const auto& e : evs)
                acc = (acc * 1315423911ULL) ^ v2_ev(e);
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / double(Reps * 1024) * kEventsPerTick;
    };

    double base_ns = 0, opt_ns = 0, pct = 0;
    measure_paired(run_base, run_v2, base_ns, opt_ns, pct);
    return {base_ns, opt_ns, pct, compact_csr_bytes, sizeof(RomFixedTable32)};
}

// ============================================================================
// Gate 7: disclosure_lookup_q4096 — constant-time 4-way u16 map vs std::unordered_map
//         The lookup is DisclosureMap::lookup_ct of luau_dispatch.cpp: every query reads the same 12
//         entries (2 buckets x 4 ways + 4 stash slots) and has no branch on the key or on the result.
// ============================================================================
template<class T>
struct CountingAllocator
{
    using value_type = T;
    size_t* bytes;
    explicit CountingAllocator(size_t* b) noexcept : bytes(b) {}
    template<class U> CountingAllocator(const CountingAllocator<U>& o) noexcept : bytes(o.bytes) {}
    T* allocate(size_t n) { *bytes += n * sizeof(T); return std::allocator<T>{}.allocate(n); }
    void deallocate(T* p, size_t n) noexcept { *bytes -= n * sizeof(T); std::allocator<T>{}.deallocate(p, n); }
    template<class U> bool operator==(const CountingAllocator<U>& o) const noexcept { return bytes == o.bytes; }
    template<class U> bool operator!=(const CountingAllocator<U>& o) const noexcept { return bytes != o.bytes; }
};

struct DisclosureMapQ
{
    static constexpr uint32_t kWays = 4, kMaxStash = 4, kProbes = 2 * kWays + kMaxStash;
    struct Entry { uint64_t key; uint32_t val; uint32_t pad; };
    struct Bucket { uint32_t fp = 0; uint16_t idx[kWays]{}; }; // fp byte 0 = free way
    static_assert(sizeof(Entry) == 16 && sizeof(Bucket) == 12);

    std::vector<Entry> store;
    std::vector<Bucket> buckets;
    std::array<uint16_t, kMaxStash> stash{};
    uint32_t stash_len = 0;
    uint32_t bmask = 0;
    size_t drops = 0;

    static uint64_t hash(uint64_t k) noexcept
    {
        k ^= k >> 33; k *= 0xff51afd7ed558ccdULL; k ^= k >> 33; return k;
    }
    bool try_put(uint32_t b, uint8_t f, uint16_t id) noexcept
    {
        for (unsigned w = 0; w < kWays; ++w)
            if (((buckets[b].fp >> (w * 8)) & 0xFFu) == 0)
            {
                buckets[b].fp |= uint32_t(f) << (w * 8);
                buckets[b].idx[w] = id;
                return true;
            }
        return false;
    }
    // Every free way and stash slot holds id 0, so it re-reads entry 0. That is harmless: values are
    // OR-ed, and entry 0 adds its value only when its own key is asked for.
    void build(std::vector<Entry> entries, uint32_t bucket_count)
    {
        store = std::move(entries);
        buckets.assign(bucket_count, Bucket{});
        bmask = bucket_count - 1u;
        uint32_t seed = 0x12345678u;
        for (size_t i = 0; i < store.size(); ++i)
        {
            const uint64_t h = hash(store[i].key);
            const uint32_t b1 = uint32_t(h) & bmask, b2 = uint32_t(h >> 24) & bmask;
            uint8_t fp = uint8_t(h >> 56); if (!fp) fp = 1;
            uint16_t id = uint16_t(i);
            if (try_put(b1, fp, id) || try_put(b2, fp, id)) continue;
            bool ok = false;
            uint32_t cb = b1;
            for (int s = 0; s < 64 && !ok; ++s)
            {
                seed = seed * 1664525u + 1013904223u;
                const unsigned w = seed & 3u;
                const uint16_t vid = buckets[cb].idx[w];
                const uint8_t vfp = uint8_t((buckets[cb].fp >> (w * 8)) & 0xFFu);
                buckets[cb].fp = (buckets[cb].fp & ~(0xFFu << (w * 8))) | (uint32_t(fp) << (w * 8));
                buckets[cb].idx[w] = id;
                const uint64_t vh = hash(store[vid].key);
                const uint32_t ab = (cb == (uint32_t(vh) & bmask)) ? (uint32_t(vh >> 24) & bmask) : (uint32_t(vh) & bmask);
                id = vid; fp = vfp; cb = ab;
                ok = try_put(ab, vfp, vid);
            }
            if (ok) continue;
            if (stash_len < kMaxStash) stash[stash_len++] = id;
            else ++drops;
        }
    }
    uint32_t lookup_ct(uint64_t key, unsigned& probes) const noexcept
    {
        const uint64_t h = hash(key);
        const Bucket& bk1 = buckets[uint32_t(h) & bmask];
        const Bucket& bk2 = buckets[uint32_t(h >> 24) & bmask];
        const Entry* ep = store.data();
        uint32_t out = 0;
        unsigned reads = 0; // counted per read, so a skipped way or stash slot shows
        auto read = [&](uint16_t id) noexcept {
            ++reads;
            const uint64_t d = ep[id].key ^ key;
            const uint32_t eq = uint32_t(((d | (0ULL - d)) >> 63) ^ 1ULL); // 1 when d == 0
            out |= ep[id].val & (0u - eq);
        };
        for (unsigned w = 0; w < kWays; ++w) { read(bk1.idx[w]); read(bk2.idx[w]); }
        for (unsigned s = 0; s < kMaxStash; ++s) read(stash[s]);
        probes += reads;
        return out;
    }
    size_t bytes() const noexcept
    {
        return buckets.size() * sizeof(Bucket) + sizeof(stash) + store.size() * sizeof(Entry);
    }
};

struct DiscResult { double base_ns, opt_ns, saved_pct, ram_saved_pct; size_t map_bytes, base_bytes, drops; unsigned probes_hit, probes_miss; };

static DiscResult bench_disclosure_q4096()
{
    constexpr unsigned Q = 4096, Queries = 4096;
    using Alloc = CountingAllocator<std::pair<const uint64_t, uint32_t>>;
    size_t base_bytes = 0;
    std::unordered_map<uint64_t, uint32_t, std::hash<uint64_t>, std::equal_to<uint64_t>, Alloc> base_map(
        0, std::hash<uint64_t>{}, std::equal_to<uint64_t>{}, Alloc(&base_bytes));
    base_map.reserve(Q);

    std::vector<DisclosureMapQ::Entry> entries;
    entries.reserve(Q);
    for (unsigned i = 0; i < Q; ++i)
    {
        const uint64_t k = (uint64_t((i % 32) + 1) << 32) | uint64_t(1000u + i * 7u);
        const uint32_t v = 0x80000000u | (i + 1u);
        entries.push_back({k, v, 0});
        base_map.emplace(k, v);
    }
    DisclosureMapQ map;
    map.build(std::move(entries), 2048);

    size_t drops = map.drops;
    unsigned probes_hit = 0, probes_miss = 0;
    for (const auto& e : map.store)
    {
        unsigned p = 0;
        if (map.lookup_ct(e.key, p) != e.val) ++drops;
        CHECK(p == DisclosureMapQ::kProbes);
        probes_hit = p;
    }
    CHECK(drops == 0);

    std::vector<uint64_t> qs(Queries);
    uint64_t rng = 730035;
    for (unsigned i = 0; i < Queries; ++i)
    {
        rng = rng * 6364136223846793005ULL + 1ULL;
        qs[i] = (i % 2 == 0) ? map.store[(rng >> 32) % Q].key : ((99ULL << 32) | uint64_t(500000u + i));
    }

    uint64_t ref_sum = 0;
    for (unsigned i = 0; i < Queries; ++i)
    {
        const auto it = base_map.find(qs[i]);
        const uint32_t want = it == base_map.end() ? 0u : it->second;
        CHECK((want != 0u) == (i % 2 == 0));
        unsigned p = 0;
        CHECK(map.lookup_ct(qs[i], p) == want && p == DisclosureMapQ::kProbes);
        if (want == 0u) probes_miss = p;
        ref_sum += want;
    }

    constexpr int Inner = 16;
    auto run_base = [&]() -> double {
        uint64_t acc = 0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Inner; ++r)
            for (uint64_t q : qs)
            {
                const auto it = base_map.find(q);
                acc += it == base_map.end() ? 0u : it->second;
            }
        const uint64_t dt = thread_cpu_ns() - t0;
        CHECK(acc == ref_sum * Inner);
        return double(dt) / double(Queries * Inner);
    };
    auto run_opt = [&]() -> double {
        uint64_t acc = 0;
        unsigned probes = 0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Inner; ++r)
            for (uint64_t q : qs)
                acc += map.lookup_ct(q, probes);
        const uint64_t dt = thread_cpu_ns() - t0;
        CHECK(acc == ref_sum * Inner && probes == DisclosureMapQ::kProbes * Queries * Inner);
        return double(dt) / double(Queries * Inner);
    };

    double base_ns = 0, opt_ns = 0, pct = 0;
    measure_paired(run_base, run_opt, base_ns, opt_ns, pct);
    const size_t map_bytes = map.bytes();
    const double ram_pct = 100.0 * (double(base_bytes) - double(map_bytes)) / double(base_bytes);
    return {base_ns, opt_ns, pct, ram_pct, map_bytes, base_bytes, drops, probes_hit, probes_miss};
}

// ============================================================================
// Gate 8: fastcall_abi_crossing — REAL Luau 0.740 VM LOP_FASTCALL1
//         (LBF_SAPPHIRE_ACTOR_HP @ slot 200 + branchless u64 grant mask)
//         Baseline: a plain C function with the same grant check. The old grant check (two string-keyed
//         table reads) against that same C function is a separate figure, grant_check_saved_pct.
//         Times are microseconds for 1,000 calls.
// ============================================================================
static int fc_generic_actor_hp(lua_State* L)
{
    lua_getglobal(L, "__grants");
    lua_getfield(L, -1, "actor");
    bool allowed = lua_toboolean(L, -1) != 0;
    lua_pop(L, 2);
    if (!allowed) luaL_error(L, "denied");
    auto* fh = static_cast<FastcallHost*>(lua_callbacks(L)->userdata);
    int idx = luaL_checkinteger(L, 1);
    lua_pushinteger(L, fh->hp_table[idx & 1023]);
    return 1;
}

static int fc_fallback_actor_hp(lua_State* L)
{
    auto* fh = static_cast<FastcallHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(fh->grant_mask, kGrantSimActor))
        luaL_error(L, "SAP005: denied");
    int idx = luaL_checkinteger(L, 1);
    lua_pushinteger(L, fh->hp_table[idx & 1023]);
    return 1;
}

struct FastcallBenchResult { double base_us, opt_us, saved_pct, table_grant_us, grant_check_saved_pct; uint64_t hits; };

static FastcallBenchResult bench_fastcall_abi_crossing()
{
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    FastcallHost fh;
    for (int i = 0; i < 1024; ++i) fh.hp_table[i] = 100 + i;
    lua_callbacks(L)->userdata = &fh;

    lua_createtable(L, 0, 4);
    lua_pushboolean(L, 1); lua_setfield(L, -2, "actor");
    lua_setglobal(L, "__grants");
    lua_pushcfunction(L, fc_generic_actor_hp, "actor_hp_slow");
    lua_setglobal(L, "actor_hp_slow");
    // Same function as Actor.hp, under a name that is not a builtin, so every call is a real C call.
    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, fc_fallback_actor_hp, "hp");
    lua_setfield(L, -2, "hp");
    lua_setglobal(L, "ActorC");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, fc_fallback_actor_hp, "hp");
    lua_setfield(L, -2, "hp");
    lua_setglobal(L, "Actor");

    luaL_sandbox(L);
    luaL_sandboxthread(L);

    const char* src_generic =
        "return function()\n"
        "  local s = 0\n"
        "  for i = 0, 999 do s += actor_hp_slow(i) end\n"
        "  return s\n"
        "end\n";
    const char* src_c_call =
        "return function()\n"
        "  local s = 0\n"
        "  for i = 0, 999 do s += ActorC.hp(i) end\n"
        "  return s\n"
        "end\n";
    const char* src_fastcall =
        "return function()\n"
        "  local s = 0\n"
        "  for i = 0, 999 do s += Actor.hp(i) end\n"
        "  return s\n"
        "end\n";

    lua_CompileOptions copts{}; copts.optimizationLevel = 2; copts.debugLevel = 0;
    size_t sz1 = 0, sz2 = 0, sz3 = 0;
    char* b1 = luau_compile(src_generic, std::strlen(src_generic), &copts, &sz1);
    char* b2 = luau_compile(src_fastcall, std::strlen(src_fastcall), &copts, &sz2);
    char* b3 = luau_compile(src_c_call, std::strlen(src_c_call), &copts, &sz3);
    CHECK(luau_load(L, "=fc_gen", b1, sz1, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_gen = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(luau_load(L, "=fc_fast", b2, sz2, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_fast = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(luau_load(L, "=fc_c", b3, sz3, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_c = lua_ref(L, -1); lua_pop(L, 1);
    free(b1); free(b2); free(b3);

    int64_t expected_sum = 0;
    for (int i = 0; i < 1000; ++i) expected_sum += fh.hp_table[i];

    fh.fastcall_hits = 0;
    lua_getref(L, ref_fast);
    CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK && int64_t(lua_tointeger(L, -1)) == expected_sum);
    lua_pop(L, 1);
    CHECK(fh.fastcall_hits == 1000);

    // A host that is not a FastcallHost must not be read as one: the call falls back to the C function.
    fh.host_magic = 0u;
    lua_getref(L, ref_fast);
    CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK && int64_t(lua_tointeger(L, -1)) == expected_sum);
    lua_pop(L, 1);
    CHECK(fh.fastcall_hits == 1000);
    fh.host_magic = FastcallHost::kHostMagic;

    constexpr int Reps = 100;
    auto run_closure = [&](int ref) -> double {
        fh.fastcall_hits = 0;
        int64_t acc = 0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
        {
            lua_getref(L, ref);
            CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
            acc += int64_t(lua_tointeger(L, -1));
            lua_pop(L, 1);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        CHECK(acc == expected_sum * Reps && fh.fastcall_hits == 0);
        return double(dt) / (1000.0 * Reps);
    };
    auto run_table_grant = [&]() -> double { return run_closure(ref_gen); };
    auto run_c_call = [&]() -> double { return run_closure(ref_c); };

    auto run_fastcall = [&]() -> double {
        fh.fastcall_hits = 0;
        int64_t acc = 0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
        {
            lua_getref(L, ref_fast);
            CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
            acc += int64_t(lua_tointeger(L, -1));
            lua_pop(L, 1);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        CHECK(acc == expected_sum * Reps && fh.fastcall_hits == uint64_t(Reps) * 1000ULL);
        return double(dt) / (1000.0 * Reps);
    };

    double base_us = 0, opt_us = 0, pct = 0;
    measure_paired(run_c_call, run_fastcall, base_us, opt_us, pct);
    const uint64_t hits = uint64_t(Reps) * 1000ULL; // checked in run_fastcall
    double table_us = 0, c_us = 0, grant_pct = 0;
    measure_paired(run_table_grant, run_c_call, table_us, c_us, grant_pct);
    lua_close(L);
    return {base_us, opt_us, pct, table_us, grant_pct, hits};
}

// ============================================================================
// Gate 9: stage_render_batch_push — Real Luau 0.740 LBF_SAPPHIRE_STAGE_RENDER_BATCH (slot 255)
//         256 mixed per-frame render updates (128 MaterialParamBlock128 scalars +
//         64 dynamic point lights + 64 mesh LOD/vis) with identical roughness>=0.045
//         clamping, ST8 strobe clamping, and branchless u64 capability grant check!
//         Arm A (v5.1): 256 individual Stage C-closure calls (0 tables allocated).
//         Arm B (v5.2): pre-allocated 4,096 B buffer + inline buffer.writef32 + 1 fastcall!
// ============================================================================
struct StageBatchBenchResult
{
    double v51_us, v52_us, saved_pct;
    uint64_t v51_ffi, v52_ffi;
    double ffi_saved_pct;
    size_t v5_hook_onallocate;
    uint64_t vm_fastcall_hits;
    bool state_digest_equal;
    uint64_t state_digest;
    bool strobe_clamped;
    bool bad_batch_rejected;
};

static int g9_mat_set_scalar(lua_State* L)
{
    auto* ring = static_cast<StageRenderCmdRing*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ring->grant_mask, StageRenderCmdRing::kGrantStageMaterial))
        luaL_error(L, "SAP005: Stage.material denied");
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
        lua_tolightuserdatatagged(L, 1, TAG_RESOURCE)));
    const uint32_t slot = handle64_index(h);
    const uint32_t param_id = luaL_checkunsigned(L, 2);
    const float val = static_cast<float>(luaL_checknumber(L, 3));
    ++ring->single_calls;
    if (!ring->material_live(h))
    {
        ++ring->cmds_rejected;
        lua_pushliteral(L, "stale_handle");
        return 1;
    }
    if (param_id >= StageRenderCmdRing::kMaterialParams || !ring->apply_mat_scalar(slot, static_cast<uint8_t>(param_id), val))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    lua_pushnil(L);
    return 1;
}

static int g9_light_update(lua_State* L)
{
    auto* ring = static_cast<StageRenderCmdRing*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ring->grant_mask, StageRenderCmdRing::kGrantStageLight))
        luaL_error(L, "SAP005: Stage.light denied");
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
        lua_tolightuserdatatagged(L, 1, TAG_RESOURCE)));
    const uint32_t slot = handle64_index(h);
    const float inten = static_cast<float>(luaL_checknumber(L, 2));
    const float radius = static_cast<float>(luaL_checknumber(L, 3));
    ++ring->single_calls;
    if (!ring->lights.is_live(h))
    {
        ++ring->cmds_rejected;
        lua_pushliteral(L, "stale_handle");
        return 1;
    }
    ring->apply_light_update(slot, inten, radius);
    lua_pushnil(L);
    return 1;
}

static int g9_mesh_set_lod(lua_State* L)
{
    auto* ring = static_cast<StageRenderCmdRing*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ring->grant_mask, StageRenderCmdRing::kGrantStageMesh))
        luaL_error(L, "SAP005: Stage.mesh denied");
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
        lua_tolightuserdatatagged(L, 1, TAG_ENTITY)));
    const uint32_t slot = h ? handle64_index(h) : luaL_checkunsigned(L, 1);
    const float lod = static_cast<float>(luaL_checknumber(L, 2));
    const float vis = static_cast<float>(luaL_checknumber(L, 3));
    ++ring->single_calls;
    ring->apply_mesh_lod_vis(slot, lod, vis);
    lua_pushnil(L);
    return 1;
}

static int g9_render_submit_batch_fallback(lua_State* L)
{
    auto* ring = static_cast<StageRenderCmdRing*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ring->grant_mask, StageRenderCmdRing::kGrantStageRender))
        luaL_error(L, "SAP005: Stage.render denied");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int count = whole_i32(luaL_checknumber(L, 2));
    luaL_argcheck(L, count >= 0 && count <= 1024 && size_t(count) * sizeof(RenderCmd16) <= len, 2, "batch bounds");
    if (const char* err = ring->validate_render_batch(raw, static_cast<uint32_t>(count), ring->grant_mask))
    {
        ++ring->cmds_rejected;
        lua_pushstring(L, err);
        return 1;
    }
    ring->drain_render_batch_bytes(raw, static_cast<uint32_t>(count));
    lua_pushnil(L);
    return 1;
}

static StageBatchBenchResult bench_stage_render_batch_push()
{
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    CHECK(L);
    SapphireVmSlab::attach_callbacks(L);
    luaL_openlibs(L);

    StageRenderCmdRing ring{};
    lua_callbacks(L)->userdata = &ring;
    // The scene of both arms: 128 material instances and 64 lights, strict ST8. Slots are 0.. in order.
    std::array<uint64_t, 128> mat_h64{};
    std::array<uint64_t, 64> light_h64{};
    auto reset_scene = [&]() {
        ring.clear_state();
        ring.st8.set_strict(true);
        for (uint32_t i = 0; i < 128; ++i)
            CHECK(ring.alloc_material(mat_h64[i]) && handle64_index(mat_h64[i]) == i);
        for (uint32_t i = 0; i < 64; ++i)
            CHECK(ring.lights.spawn(light_h64[i]) && handle64_index(light_h64[i]) == i);
    };
    reset_scene();
    auto push_h64 = [&](uint64_t h) {
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(h)), TAG_RESOURCE);
    };

    // Register Stage.{render,material,light,mesh} tables
    lua_createtable(L, 0, 4);

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g9_render_submit_batch_fallback, "submit_batch");
    lua_setfield(L, -2, "submit_batch");
    lua_setfield(L, -2, "render");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g9_mat_set_scalar, "set_scalar");
    lua_setfield(L, -2, "set_scalar");
    lua_setfield(L, -2, "material");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g9_light_update, "update_light");
    lua_setfield(L, -2, "update_light");
    lua_setfield(L, -2, "light");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g9_mesh_set_lod, "set_lod_bias");
    lua_setfield(L, -2, "set_lod_bias");
    lua_setfield(L, -2, "mesh");

    lua_setglobal(L, "Stage");

    register_handle64_tags(L);

    // Pre-allocate frame input command stream (256 x 16 B = 4,096 B) + staging cmd_buf (4,096 B)
    // and pre-populate typed Handle64 tables for Arm A (0 per-frame allocations on EITHER arm!).
    auto* in_raw = static_cast<uint8_t*>(lua_newbuffer(L, 256 * sizeof(RenderCmd16)));
    for (uint32_t i = 0; i < 128; ++i)
    {
        RenderCmd16 c{};
        c.wire_cmd_id = StageRenderCmdRing::kWireMatSetScalar;
        c.sub_arg = (i & 1u) == 0 ? 9u : 4u; // alternating ROUGHNESS (9) and EMISSIVE_R (4)
        c.target_or_a0 = i;
        c.val0 = ((i & 1u) == 0) ? (0.01f + float(i & 15u) * 0.05f) : (0.25f + float(i) * 0.05f);
        c.val1 = 0.0f;
        std::memcpy(in_raw + i * sizeof(RenderCmd16), &c, sizeof(c));
    }
    for (uint32_t i = 0; i < 64; ++i)
    {
        RenderCmd16 c{};
        c.wire_cmd_id = StageRenderCmdRing::kWireLightUpdate;
        c.sub_arg = 0u;
        c.target_or_a0 = i;
        c.val0 = 8.0f + float(i & 15u) * 1.5f; // triggers ST8 strict 12.0 clamp!
        c.val1 = 4.0f + float(i & 7u);
        std::memcpy(in_raw + (128u + i) * sizeof(RenderCmd16), &c, sizeof(c));
    }
    for (uint32_t i = 0; i < 64; ++i)
    {
        RenderCmd16 c{};
        c.wire_cmd_id = StageRenderCmdRing::kWireMeshSetLod;
        c.sub_arg = 0u;
        c.target_or_a0 = i;
        c.val0 = -1.0f + float(i % 9u) * 0.25f;
        c.val1 = (i % 3u != 0u) ? 1.0f : 0.0f;
        std::memcpy(in_raw + (192u + i) * sizeof(RenderCmd16), &c, sizeof(c));
    }
    int in_buf_ref = lua_ref(L, -1);
    lua_pop(L, 1);

    (void)lua_newbuffer(L, 256 * sizeof(RenderCmd16));
    int cmd_buf_ref = lua_ref(L, -1);
    lua_pop(L, 1);

    // Pre-built Handle64 lookup tables for Arm A (MaterialInstHandle, LightHandle, Entity)
    lua_createtable(L, 128, 0);
    for (uint32_t i = 0; i < 128; ++i) { push_h64(mat_h64[i]); lua_rawseti(L, -2, int(i + 1)); }
    int mat_h_ref = lua_ref(L, -1); lua_pop(L, 1);

    lua_createtable(L, 64, 0);
    for (uint32_t i = 0; i < 64; ++i) { push_h64(light_h64[i]); lua_rawseti(L, -2, int(i + 1)); }
    int light_h_ref = lua_ref(L, -1); lua_pop(L, 1);

    lua_createtable(L, 64, 0);
    for (uint32_t i = 0; i < 64; ++i) { push_handle64_kind(L, TAG_ENTITY, i, 1u, KIND_ENTITY); lua_rawseti(L, -2, int(i + 1)); }
    int mesh_h_ref = lua_ref(L, -1); lua_pop(L, 1);

    // Sandbox sets safeenv=1 enabling real LOP_FASTCALL2K LBF_SAPPHIRE_STAGE_RENDER_BATCH (slot 255)!
    luaL_sandbox(L);
    luaL_sandboxthread(L);

    // Arm A (v5.1): 256 honest individual Stage C-closure calls via Stage.{material,light,mesh}
    //               with real Handle64 handles, 0 tables allocated, identical dynamic pulse overrides!
    const char* src_v51 =
        "return function(in_buf, mat_h, light_h, mesh_h, phase)\n"
        "  for i = 0, 127 do\n"
        "    local off = i * 16\n"
        "    local pid = buffer.readu16(in_buf, off + 2)\n"
        "    local val = buffer.readf32(in_buf, off + 8)\n"
        "    if i < 8 then val += phase end\n"
        "    Stage.material.set_scalar(mat_h[i + 1], pid, val)\n"
        "  end\n"
        "  for i = 0, 63 do\n"
        "    local off = (128 + i) * 16\n"
        "    local inten = buffer.readf32(in_buf, off + 8)\n"
        "    local rad = buffer.readf32(in_buf, off + 12)\n"
        "    if i < 4 then inten += phase end\n"
        "    Stage.light.update_light(light_h[i + 1], inten, rad)\n"
        "  end\n"
        "  for i = 0, 63 do\n"
        "    local off = (192 + i) * 16\n"
        "    local lod = buffer.readf32(in_buf, off + 8)\n"
        "    local vis = buffer.readf32(in_buf, off + 12)\n"
        "    if i < 4 then lod += phase end\n"
        "    Stage.mesh.set_lod_bias(mesh_h[i + 1], lod, vis)\n"
        "  end\n"
        "end\n";

    // Arm B (v5.2): zero-alloc 4,096 B buffer.copy + inline buffer.writeu16/writeu32/writef32
    //               dynamic pulse overrides + ONE Stage.render.submit_batch(cmd_buf, 256)
    //               compiled directly to LOP_FASTCALL2K LBF_SAPPHIRE_STAGE_RENDER_BATCH (slot 255)!
    const char* src_v52 =
        "return function(in_buf, cmd_buf, phase)\n"
        "  buffer.copy(cmd_buf, 0, in_buf, 0, 4096)\n"
        "  for i = 0, 7 do\n"
        "    local off = i * 16\n"
        "    buffer.writeu16(cmd_buf, off, 0x8E02)\n"
        "    buffer.writeu32(cmd_buf, off + 4, i)\n"
        "    buffer.writef32(cmd_buf, off + 8, buffer.readf32(in_buf, off + 8) + phase)\n"
        "  end\n"
        "  for i = 0, 3 do\n"
        "    local off = (128 + i) * 16\n"
        "    buffer.writef32(cmd_buf, off + 8, buffer.readf32(in_buf, off + 8) + phase)\n"
        "    local moff = (192 + i) * 16\n"
        "    buffer.writef32(cmd_buf, moff + 8, buffer.readf32(in_buf, moff + 8) + phase)\n"
        "  end\n"
        "  Stage.render.submit_batch(cmd_buf, 256)\n"
        "end\n";

    lua_CompileOptions copts{};
    copts.optimizationLevel = 2;
    copts.debugLevel = 0;
    size_t sz1 = 0, sz2 = 0;
    char* b1 = luau_compile(src_v51, std::strlen(src_v51), &copts, &sz1);
    char* b2 = luau_compile(src_v52, std::strlen(src_v52), &copts, &sz2);
    CHECK(b1 && luau_load(L, "=stage_v51", b1, sz1, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_v51 = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(b2 && luau_load(L, "=stage_v52", b2, sz2, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_v52 = lua_ref(L, -1); lua_pop(L, 1);
    free(b1); free(b2);

    // Verify bit-exact parity + roughness >= 0.045 clamping + ST8 strict clamp + real fastcall hit!
    reset_scene();
    lua_getref(L, ref_v51);
    lua_getref(L, in_buf_ref);
    lua_getref(L, mat_h_ref);
    lua_getref(L, light_h_ref);
    lua_getref(L, mesh_h_ref);
    lua_pushnumber(L, 0.02);
    CHECK(lua_pcall(L, 5, 0, 0) == LUA_OK);
    const uint64_t digest_a = ring.state_digest();
    const uint64_t ffi_a = ring.single_calls;
    CHECK(ffi_a == 256 && ring.mat_params[0][9] == 0.045f && ring.st8.strobe_clamped);

    reset_scene();
    lua_getref(L, ref_v52);
    lua_getref(L, in_buf_ref);
    lua_getref(L, cmd_buf_ref);
    lua_pushnumber(L, 0.02);
    CHECK(lua_pcall(L, 3, 0, 0) == LUA_OK);
    const uint64_t digest_b = ring.state_digest();
    const uint64_t ffi_b = ring.batch_calls;
    const bool strobe_clamped = ring.st8.strobe_clamped;
    CHECK(digest_a == digest_b && ffi_b == 1 && ring.fastcall_hits == 1 && strobe_clamped);

    // A batch with one bad record is refused whole, through the fastcall and the C function: unknown wire
    // command, parameter 28, free material slot, and a record of a domain without its grant.
    bool bad_batch_rejected = true;
    {
        auto* cmd_raw = static_cast<uint8_t*>(nullptr);
        lua_getref(L, cmd_buf_ref);
        cmd_raw = static_cast<uint8_t*>(lua_tobuffer(L, -1, nullptr));
        lua_pop(L, 1);
        const char* src_bad = "return function(b) return Stage.render.submit_batch(b, 256) end";
        size_t szb = 0;
        char* bb = luau_compile(src_bad, std::strlen(src_bad), &copts, &szb);
        CHECK(bb && luau_load(L, "=stage_bad", bb, szb, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bb);
        const int ref_bad = lua_ref(L, -1); lua_pop(L, 1);
        auto refused = [&](RenderCmd16 bad, uint64_t grants, const char* want) {
            reset_scene();
            ring.grant_mask = grants;
            std::memcpy(cmd_raw, in_raw, 256 * sizeof(RenderCmd16));
            std::memcpy(cmd_raw + 200u * sizeof(RenderCmd16), &bad, sizeof(bad));
            const uint64_t before = ring.state_digest();
            lua_getref(L, ref_bad); lua_getref(L, cmd_buf_ref);
            CHECK(lua_pcall(L, 1, 1, 0) == LUA_OK);
            const char* got = lua_tostring(L, -1);
            const bool ok = got && std::strcmp(got, want) == 0 && ring.state_digest() == before &&
                            ring.cmds_rejected == 1u && ring.cmds_processed == 0u && ring.fastcall_hits == 0u;
            lua_pop(L, 1);
            return ok;
        };
        RenderCmd16 mat{};
        mat.wire_cmd_id = StageRenderCmdRing::kWireMatSetScalar;
        mat.sub_arg = 9u;
        RenderCmd16 unknown = mat, param = mat, freed = mat, mesh = mat;
        unknown.wire_cmd_id = 0x1234u;
        param.sub_arg = 0x011Cu;
        freed.target_or_a0 = 200u;
        mesh.wire_cmd_id = StageRenderCmdRing::kWireMeshSetLod;
        bad_batch_rejected &= refused(unknown, ~0ULL, "invalid_arg");
        bad_batch_rejected &= refused(param, ~0ULL, "invalid_arg");
        bad_batch_rejected &= refused(freed, ~0ULL, "stale_handle");
        bad_batch_rejected &= refused(mesh, ~StageRenderCmdRing::kGrantStageMesh, "invalid_arg");
    }
    CHECK(bad_batch_rejected);

    constexpr int Reps = 100;
    size_t hook_onalloc = 0;
    uint64_t total_fc_hits = 0;

    auto run_v51 = [&]() -> double {
        reset_scene();
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
        {
            lua_getref(L, ref_v51);
            lua_getref(L, in_buf_ref);
            lua_getref(L, mat_h_ref);
            lua_getref(L, light_h_ref);
            lua_getref(L, mesh_h_ref);
            lua_pushnumber(L, double(r & 7) * 0.01);
            CHECK(lua_pcall(L, 5, 0, 0) == LUA_OK);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(ring.mat_params[0][9]);
        return double(dt) / (1000.0 * Reps);
    };

    auto run_v52 = [&]() -> double {
        reset_scene();
        slab.begin_hook();
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
        {
            lua_getref(L, ref_v52);
            lua_getref(L, in_buf_ref);
            lua_getref(L, cmd_buf_ref);
            lua_pushnumber(L, double(r & 7) * 0.01);
            CHECK(lua_pcall(L, 3, 0, 0) == LUA_OK);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        slab.end_hook();
        hook_onalloc += slab.hook_onallocate_events;
        total_fc_hits += ring.fastcall_hits;
        do_not_optimize(ring.mat_params[0][9]);
        return double(dt) / (1000.0 * Reps);
    };

    double v51_us = 0, v52_us = 0, pct = 0;
    measure_paired(run_v51, run_v52, v51_us, v52_us, pct);
    CHECK(hook_onalloc == 0 && total_fc_hits >= 1000);
    lua_close(L);

    const double ffi_saved = 100.0 * double(ffi_a - ffi_b) / double(ffi_a);
    return {v51_us, v52_us, pct, ffi_a, ffi_b, ffi_saved, hook_onalloc,
            total_fc_hits, (digest_a == digest_b), digest_b, strobe_clamped, bad_batch_rejected};
}

// ============================================================================
// Gate 10: physics_batch_push_and_query — Real Luau 0.740 v5.3 Physics Fastcalls
//          (LBF 220..221, 232..235 + canonicalized LBF 74..77 float buffers!)
//          256 3D AABB-BVH raycasts + 128 rigidbody commands (64 impulse +
//          32 set_vel + 32 kinematic move driven by ray hit normals) + 16 wheel
//          contacts of one vehicle!
//          Arm A (v5.2 scalar): 400 FFI crossings/tick (0 table allocs, real Handle64s).
//          Arm B (v5.3 batch):    3 FFI crossings/tick (99.25% FFI reduction, 0 allocs).
// ============================================================================
struct PhysicsBatchBenchResult
{
    double v52_us, v53_us, saved_pct;
    uint64_t v52_ffi, v53_ffi;
    double ffi_saved_pct;
    size_t v5_hook_onallocate;
    uint64_t vm_fastcall_hits;
    bool state_digest_equal;
    uint64_t state_digest;
    bool canon_fp_ok;
    bool grant_denial_ok;
    bool bad_input_rejected;
};

struct G10BenchHost
{
    PhysicsBatchHost ph{}; // MUST be first member so luauF_sapphire_phys_* sees PhysicsBatchHost* at userdata!
    int scratch_hit_ref = LUA_NOREF;
    int scratch_wheel_ref = LUA_NOREF;
};
static_assert(offsetof(G10BenchHost, ph) == 0, "PhysicsBatchHost must be at offset 0 of G10BenchHost");

static int g10_phys_raycast_v52(lua_State* L)
{
    auto* gh = static_cast<G10BenchHost*>(lua_callbacks(L)->userdata);
    auto& ph = gh->ph;
    if (!check_grant_branchless(ph.grant_mask, kGrantSimPhysics))
        luaL_error(L, "SAP005: Physics denied");
    const float* orig = luaL_checkvector(L, 1);
    const float* dir = luaL_checkvector(L, 2);
    uint64_t mask = ~0ULL;
    if (!read_bitmask64(L, 3, mask))
        luaL_error(L, "expected CollisionMask BitMask64");
    const int ray_idx = luaL_checkinteger(L, 4);
    ++ph.single_calls;
    const RayHit32 hit = ph.raycast_3d(orig[0], orig[1], orig[2], dir[0], dir[1], dir[2], mask);
    if (ray_idx >= 0 && uint32_t(ray_idx) < PhysicsBatchHost::kNumBodies)
    {
        ph.last_hits[ray_idx] = hit;
        if (uint32_t(ray_idx + 1) > ph.last_hit_count)
            ph.last_hit_count = uint32_t(ray_idx + 1);
    }
    // Zero-alloc v5.2 PodScratch RaycastHit table update (matches D35 §5.1 PodScratch[8] — 0 GC allocs!)
    lua_getref(L, gh->scratch_hit_ref);
    lua_pushnumber(L, canon_f64(double(hit.distance_m)));
    lua_setfield(L, -2, "distance");
    lua_pushvector(L, canon_f32(hit.nx), canon_f32(hit.ny), canon_f32(hit.nz));
    lua_setfield(L, -2, "normal");
    lua_pushunsigned(L, hit.subshape_id);
    lua_setfield(L, -2, "subshape_id");
    return 1;
}

static int g10_phys_body_cmd_scalar(lua_State* L, PhysCmdOp op)
{
    auto* gh = static_cast<G10BenchHost*>(lua_callbacks(L)->userdata);
    auto& ph = gh->ph;
    if (!check_grant_branchless(ph.grant_mask, kGrantSimPhysics))
        luaL_error(L, "SAP005: Physics denied");
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
        lua_tolightuserdatatagged(L, 1, TAG_ENTITY)));
    const float* v = luaL_checkvector(L, 2);
    ++ph.single_calls;
    ph.apply_phys_cmd(op, 1u, 0u, h, v[0], v[1], v[2], 0.0f);
    return 0;
}

static int g10_phys_impulse(lua_State* L)        { return g10_phys_body_cmd_scalar(L, PHYS_CMD_IMPULSE); }
static int g10_phys_set_velocity(lua_State* L)   { return g10_phys_body_cmd_scalar(L, PHYS_CMD_SET_VEL); }
static int g10_phys_move_kinematic(lua_State* L) { return g10_phys_body_cmd_scalar(L, PHYS_CMD_MOVE_KINEMATIC_POS); }

static int g10_veh_wheel_scalar(lua_State* L)
{
    auto* gh = static_cast<G10BenchHost*>(lua_callbacks(L)->userdata);
    auto& ph = gh->ph;
    if (!check_grant_branchless(ph.grant_mask, kGrantSimVehicles))
        luaL_error(L, "SAP005: Vehicles denied");
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
        lua_tolightuserdatatagged(L, 1, TAG_ENTITY)));
    const uint32_t w_local = luaL_checkunsigned(L, 2);
    ++ph.single_calls;
    if (handle64_kind(h) != KIND_VEHICLE || ph.body_index(h) == UINT32_MAX || w_local >= PhysicsBatchHost::kWheelsPerVehicle)
    {
        lua_pushnil(L);
        return 1;
    }
    const WheelContact32& wc = ph.wheels[handle64_index(h) * PhysicsBatchHost::kWheelsPerVehicle + w_local];
    ++ph.wheels_read;
    lua_getref(L, gh->scratch_wheel_ref);
    lua_pushnumber(L, canon_f64(double(wc.compression)));
    lua_setfield(L, -2, "compression");
    lua_pushnumber(L, canon_f64(double(wc.normal_load_n)));
    lua_setfield(L, -2, "normal_load_n");
    lua_pushnumber(L, canon_f64(double(wc.long_slip)));
    lua_setfield(L, -2, "long_slip");
    return 1;
}

static int g10_phys_raycast_batch_fb(lua_State* L)
{
    auto* ph = static_cast<PhysicsBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ph->grant_mask, kGrantSimPhysics))
        luaL_error(L, "SAP005: Physics.raycast_batch denied");
    size_t rlen = 0, olen = 0;
    const auto* req = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int n = whole_i32(luaL_checknumber(L, 3));
    luaL_argcheck(L, n >= 0 && n <= 1024 && size_t(n) * sizeof(RayReq32) <= rlen && size_t(n) * sizeof(RayHit32) <= olen, 3, "bounds");
    lua_pushunsigned(L, ph->raycast_batch_bytes(req, out, uint32_t(n)));
    return 1;
}

static int g10_phys_submit_batch_fb(lua_State* L)
{
    auto* ph = static_cast<PhysicsBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ph->grant_mask, kGrantSimPhysics))
        luaL_error(L, "SAP005: Physics.submit_batch denied");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int n = whole_i32(luaL_checknumber(L, 2));
    if (const char* err = batch_size_error(n, len, sizeof(PhysCmd32), 512))
        lua_pushstring(L, err);
    else if (n > 0 && ph->drain_phys_batch_bytes(raw, uint32_t(n)) == 0u)
        lua_pushliteral(L, "invalid_arg");
    else
        lua_pushnil(L);
    return 1;
}

static int g10_phys_pack_ray_fb(lua_State* L)
{
    auto* ph = static_cast<PhysicsBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ph->grant_mask, kGrantSimPhysics))
        luaL_error(L, "SAP005: Physics.pack_ray denied");
    luaL_error(L, "unexpected fallback in pack_ray");
}

static int g10_phys_unpack_ray_hit_fb(lua_State* L)
{
    auto* ph = static_cast<PhysicsBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ph->grant_mask, kGrantSimPhysics))
        luaL_error(L, "SAP005: Physics.unpack_ray_hit denied");
    luaL_error(L, "unexpected fallback in unpack_ray_hit");
}

static int g10_phys_pack_cmd_fb(lua_State* L)
{
    auto* ph = static_cast<PhysicsBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ph->grant_mask, kGrantSimPhysics))
        luaL_error(L, "SAP005: Physics.pack_cmd denied");
    luaL_error(L, "unexpected fallback in pack_cmd");
}

static int g10_veh_wheel_contacts_fb(lua_State* L)
{
    auto* ph = static_cast<PhysicsBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(ph->grant_mask, kGrantSimVehicles))
        luaL_error(L, "SAP005: Vehicles.wheel_contacts denied");
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(
        lua_tolightuserdatatagged(L, 1, TAG_ENTITY)));
    size_t olen = 0;
    auto* obuf = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int n = whole_i32(luaL_checknumber(L, 3));
    luaL_argcheck(L, n >= 0 && size_t(n) * sizeof(WheelContact32) <= olen, 3, "bounds");
    lua_pushunsigned(L, ph->read_wheel_contacts(h, obuf, uint32_t(n)));
    return 1;
}

static PhysicsBatchBenchResult bench_physics_batch_push_and_query()
{
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    CHECK(L);
    SapphireVmSlab::attach_callbacks(L);
    luaL_openlibs(L);

    G10BenchHost gh{};
    PhysicsBatchHost& ph = gh.ph;
    ph.init_scene();
    lua_callbacks(L)->userdata = &gh;
    register_handle64_tags(L);

    // Pre-allocate reusable zero-alloc PodScratch tables for v5.2 Arm A (0 GC allocations per tick!)
    lua_createtable(L, 0, 4);
    lua_pushnumber(L, -1.0); lua_setfield(L, -2, "distance");
    lua_pushvector(L, 0.0f, 0.0f, 0.0f); lua_setfield(L, -2, "normal");
    lua_pushunsigned(L, 0u); lua_setfield(L, -2, "subshape_id");
    gh.scratch_hit_ref = lua_ref(L, -1); lua_pop(L, 1);

    lua_createtable(L, 0, 4);
    lua_pushnumber(L, 0.0); lua_setfield(L, -2, "compression");
    lua_pushnumber(L, 0.0); lua_setfield(L, -2, "normal_load_n");
    lua_pushnumber(L, 0.0); lua_setfield(L, -2, "long_slip");
    gh.scratch_wheel_ref = lua_ref(L, -1); lua_pop(L, 1);

    // Register Physics & Vehicles tables (matching Builtins.cpp fastcall names!)
    lua_createtable(L, 0, 10);
    lua_pushcfunction(L, g10_phys_raycast_v52, "raycast");           lua_setfield(L, -2, "raycast");
    lua_pushcfunction(L, g10_phys_impulse, "impulse");               lua_setfield(L, -2, "impulse");
    lua_pushcfunction(L, g10_phys_set_velocity, "set_velocity");     lua_setfield(L, -2, "set_velocity");
    lua_pushcfunction(L, g10_phys_move_kinematic, "move_kinematic"); lua_setfield(L, -2, "move_kinematic");
    lua_pushcfunction(L, g10_phys_raycast_batch_fb, "raycast_batch");   lua_setfield(L, -2, "raycast_batch");
    lua_pushcfunction(L, g10_phys_submit_batch_fb, "submit_batch");     lua_setfield(L, -2, "submit_batch");
    lua_pushcfunction(L, g10_phys_pack_ray_fb, "pack_ray");             lua_setfield(L, -2, "pack_ray");
    lua_pushcfunction(L, g10_phys_unpack_ray_hit_fb, "unpack_ray_hit"); lua_setfield(L, -2, "unpack_ray_hit");
    lua_pushcfunction(L, g10_phys_pack_cmd_fb, "pack_cmd");             lua_setfield(L, -2, "pack_cmd");
    lua_setglobal(L, "Physics");

    lua_createtable(L, 0, 4);
    lua_pushcfunction(L, g10_veh_wheel_scalar, "wheel_contact_scalar"); lua_setfield(L, -2, "wheel_contact_scalar");
    lua_pushcfunction(L, g10_veh_wheel_contacts_fb, "wheel_contacts");  lua_setfield(L, -2, "wheel_contacts");
    lua_setglobal(L, "Vehicles");

    // Pre-allocate RayReq32[256], RayHit32[256], PhysCmd32[128] template + staging, WheelContact32[16]
    // plus pre-built ray origin/dir/mask tables for Arm A so Arm A pays zero buffer unpack overhead!
    lua_createtable(L, 256, 0);
    int ray_orig_ref = lua_ref(L, -1); lua_pop(L, 1);
    lua_createtable(L, 256, 0);
    int ray_dir_ref = lua_ref(L, -1); lua_pop(L, 1);
    lua_createtable(L, 256, 0);
    int ray_mask_ref = lua_ref(L, -1); lua_pop(L, 1);

    auto* ray_in_raw = static_cast<uint8_t*>(lua_newbuffer(L, 256 * sizeof(RayReq32)));
    for (uint32_t i = 0; i < 256; ++i)
    {
        const auto& bd = ph.bodies[i];
        RayReq32 r{};
        if ((i % 7u) == 0u)
        {
            r.ox = bd.pos[0]; r.oy = 80.0f; r.oz = bd.pos[2];
            r.dx = 0.0f; r.dy = 10.0f; r.dz = 0.0f;
            r.layer_mask_u64 = 0xFFULL;
        }
        else
        {
            r.ox = bd.pos[0] - 4.0f;
            r.oy = bd.pos[1] + 0.1f * float(int(i & 3u) - 1);
            r.oz = bd.pos[2];
            r.dx = 12.0f;
            r.dy = -0.15f;
            r.dz = 0.05f;
            r.layer_mask_u64 = (1ULL << (i & 7u)) | (1ULL << ((i + 1u) & 7u));
        }
        std::memcpy(ray_in_raw + size_t(i) * sizeof(RayReq32), &r, sizeof(r));
        lua_getref(L, ray_orig_ref); lua_pushvector(L, r.ox, r.oy, r.oz); lua_rawseti(L, -2, int(i + 1)); lua_pop(L, 1);
        lua_getref(L, ray_dir_ref);  lua_pushvector(L, r.dx, r.dy, r.dz); lua_rawseti(L, -2, int(i + 1)); lua_pop(L, 1);
        lua_getref(L, ray_mask_ref); push_bitmask64(L, r.layer_mask_u64); lua_rawseti(L, -2, int(i + 1)); lua_pop(L, 1);
    }
    int ray_in_ref = lua_ref(L, -1); lua_pop(L, 1);

    (void)lua_newbuffer(L, 256 * sizeof(RayHit32));
    int ray_hit_ref = lua_ref(L, -1); lua_pop(L, 1);

    auto* cmd_in_raw = static_cast<uint8_t*>(lua_newbuffer(L, 128 * sizeof(PhysCmd32)));
    for (uint32_t i = 0; i < 128; ++i)
    {
        PhysCmd32 c{};
        c.op = (i < 64u) ? PHYS_CMD_IMPULSE : ((i < 96u) ? PHYS_CMD_SET_VEL : PHYS_CMD_MOVE_KINEMATIC_POS);
        c.flags = 1u;
        c.aux_u32 = 0u;
        c.target = ph.bodies[i].handle;
        c.vx = (i < 96u) ? (1.5f + float(i & 7u) * 0.25f) : ph.bodies[i].pos[0];
        c.vy = (i < 96u) ? (0.5f + float(i & 3u) * 0.25f) : ph.bodies[i].pos[1];
        c.vz = (i < 96u) ? (-0.75f + float(i & 3u) * 0.5f) : ph.bodies[i].pos[2];
        c.s0 = 0.0f;
        std::memcpy(cmd_in_raw + size_t(i) * sizeof(PhysCmd32), &c, sizeof(c));
    }
    int cmd_in_ref = lua_ref(L, -1); lua_pop(L, 1);

    (void)lua_newbuffer(L, 128 * sizeof(PhysCmd32));
    int cmd_buf_ref = lua_ref(L, -1); lua_pop(L, 1);

    (void)lua_newbuffer(L, 16 * sizeof(WheelContact32));
    int wheel_buf_ref = lua_ref(L, -1); lua_pop(L, 1);

    // Pre-built Handle64 tables for Arm A & Arm B (zero per-tick lookup noise)
    lua_createtable(L, 256, 0);
    for (uint32_t i = 0; i < 256; ++i)
    {
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(ph.bodies[i].handle)), TAG_ENTITY);
        lua_rawseti(L, -2, int(i + 1));
    }
    int body_h_ref = lua_ref(L, -1); lua_pop(L, 1);

    // The one vehicle of the scene has 16 wheels.
    push_handle64_kind(L, TAG_ENTITY, 0u, 1u, KIND_VEHICLE);
    const int veh0_ref = lua_ref(L, -1); lua_pop(L, 1);

    luaL_sandbox(L);
    luaL_sandboxthread(L);

    lua_CompileOptions copts{};
    copts.optimizationLevel = 2;
    copts.debugLevel = 0;

    // --- 1. SAP002 / P0-1 Canonical Float Buffer Fastcall Verification (LBF 74..77) ---
    bool canon_fp_ok = false;
    {
        auto* fbuf = static_cast<uint8_t*>(lua_newbuffer(L, 32));
        // Seed raw -0.0f (0x80000000), -qNaN32 (0xFFC01234), -0.0 (0x8000...0), -qNaN64 (0xFFF8...1)
        const uint32_t raw_nz32 = 0x80000000u;
        const uint32_t raw_nnan32 = 0xFFC01234u;
        const uint64_t raw_nz64 = 0x8000000000000000ULL;
        const uint64_t raw_nnan64 = 0xFFF8000000000001ULL;
        std::memcpy(fbuf + 0, &raw_nz32, 4);
        std::memcpy(fbuf + 4, &raw_nnan32, 4);
        std::memcpy(fbuf + 8, &raw_nz64, 8);
        std::memcpy(fbuf + 16, &raw_nnan64, 8);
        int fbuf_ref = lua_ref(L, -1); lua_pop(L, 1);

        const char* src_fp =
            "return function(b)\n"
            "  local z32 = buffer.readf32(b, 0)\n"
            "  local n32 = buffer.readf32(b, 4)\n"
            "  local z64 = buffer.readf64(b, 8)\n"
            "  local n64 = buffer.readf64(b, 16)\n"
            "  assert(z32 == 0 and (1 / z32) > 0, 'readf32 -0.0 not canonicalized')\n"
            "  assert(n32 ~= n32, 'readf32 NaN broken')\n"
            "  assert(z64 == 0 and (1 / z64) > 0, 'readf64 -0.0 not canonicalized')\n"
            "  assert(n64 ~= n64, 'readf64 NaN broken')\n"
            "  buffer.writef32(b, 0, -0.0)\n"
            "  buffer.writef32(b, 4, n32)\n"
            "  buffer.writef64(b, 8, -0.0)\n"
            "  buffer.writef64(b, 16, n64)\n"
            "  return true\n"
            "end\n";
        size_t sfp = 0;
        char* bfp = luau_compile(src_fp, std::strlen(src_fp), &copts, &sfp);
        CHECK(bfp && luau_load(L, "=fp_canon", bfp, sfp, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bfp);
        lua_getref(L, fbuf_ref);
        CHECK(lua_pcall(L, 1, 1, 0) == LUA_OK && lua_toboolean(L, -1) != 0);
        lua_pop(L, 1);

        uint32_t out_z32 = 1, out_nan32 = 0;
        uint64_t out_z64 = 1, out_nan64 = 0;
        std::memcpy(&out_z32, fbuf + 0, 4);
        std::memcpy(&out_nan32, fbuf + 4, 4);
        std::memcpy(&out_z64, fbuf + 8, 8);
        std::memcpy(&out_nan64, fbuf + 16, 8);
        canon_fp_ok = (out_z32 == 0x00000000u) && (out_nan32 == 0x7FC00000u) &&
                      (out_z64 == 0x0000000000000000ULL) && (out_nan64 == 0x7FF8000000000000ULL);
        CHECK(canon_fp_ok);
        lua_unref(L, fbuf_ref);
    }

    // --- 2. Pack/Unpack Fastcall Verification (slots 220, 232, 233) & Grant Denial (SAP005) ---
    bool grant_denial_ok = false;
    {
        const char* src_pack =
            "return function(rb, hb, cb, target, mask)\n"
            "  Physics.pack_ray(rb, 0, vector.create(1, 2, 3), vector.create(1, 0, 0), 10, mask)\n"
            "  Physics.raycast_batch(rb, hb, 1)\n"
            "  local ok, ent, dist, nrm, mat, flg = Physics.unpack_ray_hit(hb, 0)\n"
            "  Physics.pack_cmd(cb, 0, 1, target, vector.create(2, 3, 4), 0.5, 1)\n"
            "  return ok, dist, mat, flg\n"
            "end\n";
        size_t spk = 0;
        char* bpk = luau_compile(src_pack, std::strlen(src_pack), &copts, &spk);
        CHECK(bpk && luau_load(L, "=pack_fc", bpk, spk, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bpk);
        ph.fastcall_hits = 0;
        (void)lua_newbuffer(L, 32);
        (void)lua_newbuffer(L, 32);
        (void)lua_newbuffer(L, 32);
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(ph.bodies[0].handle)), TAG_ENTITY);
        push_bitmask64(L, 0xFFULL);
        CHECK(lua_pcall(L, 5, 4, 0) == LUA_OK);
        lua_pop(L, 4);
        CHECK(ph.fastcall_hits == 4); // pack_ray + raycast_batch + unpack_ray_hit + pack_cmd!

        // Negative control: clear kGrantSimPhysics -> Physics.submit_batch MUST throw SAP005!
        const char* src_deny = "return function(cb) return Physics.submit_batch(cb, 1) end";
        size_t sdn = 0;
        char* bdn = luau_compile(src_deny, std::strlen(src_deny), &copts, &sdn);
        CHECK(bdn && luau_load(L, "=deny_phys", bdn, sdn, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bdn);
        ph.grant_mask = kGrantAll & ~kGrantSimPhysics;
        lua_getref(L, cmd_in_ref);
        const int st = lua_pcall(L, 1, 1, 0);
        if (st != LUA_OK)
        {
            const char* err = lua_tostring(L, -1);
            grant_denial_ok = (err != nullptr && std::strstr(err, "SAP005") != nullptr);
            lua_pop(L, 1);
        }
        ph.grant_mask = kGrantAll;
        CHECK(grant_denial_ok);
    }

    // Negative controls, each through the fastcall and then the C function: a batch with one bad command
    // changes nothing, a wheel read through a body handle or an unknown vehicle returns 0 wheels, and a
    // host with another magic is not read as a PhysicsBatchHost.
    bool bad_input_rejected = true;
    {
        const char* src_neg =
            "return function(cb, h, wb)\n"
            "  return Physics.submit_batch(cb, 128), Vehicles.wheel_contacts(h, wb, 16)\n"
            "end\n";
        size_t sng = 0;
        char* bng = luau_compile(src_neg, std::strlen(src_neg), &copts, &sng);
        CHECK(bng && luau_load(L, "=neg_phys", bng, sng, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bng);
        const int ref_neg = lua_ref(L, -1); lua_pop(L, 1);
        lua_getref(L, cmd_buf_ref);
        auto* cmd_raw = static_cast<uint8_t*>(lua_tobuffer(L, -1, nullptr));
        lua_pop(L, 1);
        auto run_neg = [&](const PhysCmd32& last, uint64_t wheel_h, uint32_t magic, bool want_err, int want_wheels, uint64_t want_hits) {
            ph.init_scene();
            ph.host_magic = magic;
            std::memcpy(cmd_raw, cmd_in_raw, 128 * sizeof(PhysCmd32));
            std::memcpy(cmd_raw + 127 * sizeof(PhysCmd32), &last, sizeof(last));
            const uint64_t before = ph.state_digest();
            lua_getref(L, ref_neg); lua_getref(L, cmd_buf_ref);
            lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(wheel_h)), TAG_ENTITY);
            lua_getref(L, wheel_buf_ref);
            CHECK(lua_pcall(L, 3, 2, 0) == LUA_OK);
            const char* err = lua_tostring(L, -2);
            const bool got_err = err && std::strcmp(err, "invalid_arg") == 0;
            const bool ok = got_err == want_err && (ph.state_digest() == before) == want_err &&
                            lua_tointeger(L, -1) == want_wheels && ph.fastcall_hits == want_hits;
            lua_pop(L, 2);
            ph.host_magic = PhysicsBatchHost::kHostMagic;
            return ok;
        };
        PhysCmd32 good{};
        std::memcpy(&good, cmd_in_raw + 127 * sizeof(PhysCmd32), sizeof(good));
        PhysCmd32 stale = good, unknown_op = good;
        stale.target = pack_handle64(127u, 999u, KIND_RIGID_BODY);
        unknown_op.op = 0x7FFFu;
        const uint64_t veh0 = pack_handle64(0u, 1u, KIND_VEHICLE);
        bad_input_rejected &= run_neg(good, veh0, PhysicsBatchHost::kHostMagic, false, 16, 2u);
        bad_input_rejected &= run_neg(stale, ph.bodies[0].handle, PhysicsBatchHost::kHostMagic, true, 0, 0u);
        bad_input_rejected &= run_neg(unknown_op, pack_handle64(1u, 1u, KIND_VEHICLE), PhysicsBatchHost::kHostMagic, true, 0, 0u);
        bad_input_rejected &= run_neg(good, veh0, 0u, false, 16, 0u);
        // One row above max_rows of the IDL, with buffers that are long enough.
        const char* src_cap =
            "return function(cb)\n"
            "  local rays, hits, cmds = buffer.create(1025 * 32), buffer.create(1025 * 32), buffer.create(513 * 32)\n"
            "  for i = 0, 512 do buffer.copy(cmds, i * 32, cb, 0, 32) end\n"
            "  return Physics.submit_batch(cmds, 513) == 'batch_overflow'\n"
            "    and not pcall(Physics.raycast_batch, rays, hits, 1025)\n"
            "end\n";
        size_t scp = 0;
        char* bcp = luau_compile(src_cap, std::strlen(src_cap), &copts, &scp);
        CHECK(bcp && luau_load(L, "=cap_phys", bcp, scp, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bcp);
        lua_getref(L, cmd_buf_ref);
        CHECK(lua_pcall(L, 1, 1, 0) == LUA_OK);
        bad_input_rejected &= lua_toboolean(L, -1) != 0;
        lua_pop(L, 1);
        ph.init_scene();
    }
    CHECK(bad_input_rejected);

    // --- 3. Arm A (v5.2 canonical API: 400 FFI crossings/tick, 0 GC allocs via PodScratch)
    //        vs Arm B (v5.3 batched fastcalls: 3 FFI crossings/tick = 99.25% FFI reduction!) ---
    // Both arms execute the exact same 256 3D QBVH4 raycasts, 128 rigidbody commands
    // (64 impulse + 32 set_vel + 32 kinematic, with 32 ray-hit-normal-modulated overrides),
    // and all 16 wheels (w = 0..15) of heavy articulated vehicle veh0, with 0 table allocs!
    const char* src_v52_scalar =
        "return function(ray_orig, ray_dir, ray_mask, cmd_in, body_h, veh0, phase)\n"
        "  local nsum = 0\n"
        "  for i = 0, 255 do\n"
        "    local idx = i + 1\n"
        "    local hit = Physics.raycast(ray_orig[idx], ray_dir[idx], ray_mask[idx], i)\n"
        "    if i < 128 then\n"
        "      local coff = i * 32\n"
        "      local vx = buffer.readf32(cmd_in, coff + 16)\n"
        "      local vy = buffer.readf32(cmd_in, coff + 20)\n"
        "      local vz = buffer.readf32(cmd_in, coff + 24)\n"
        "      if i < 16 then\n"
        "        local n = hit.normal\n"
        "        Physics.impulse(body_h[idx], vector.create(vx + n.x * 12.0 + phase, vy + n.y * 12.0, vz + n.z * 12.0))\n"
        "      elseif i < 64 then\n"
        "        Physics.impulse(body_h[idx], vector.create(vx, vy, vz))\n"
        "      elseif i < 72 then\n"
        "        local n = hit.normal\n"
        "        Physics.set_velocity(body_h[idx], vector.create(vx + n.x * 2.0 + phase, vy + n.y * 2.0, vz + n.z * 2.0))\n"
        "      elseif i < 96 then\n"
        "        Physics.set_velocity(body_h[idx], vector.create(vx, vy, vz))\n"
        "      elseif i < 104 then\n"
        "        local n = hit.normal\n"
        "        Physics.move_kinematic(body_h[idx], vector.create(vx + phase, vy + n.y * 0.25, vz))\n"
        "      else\n"
        "        Physics.move_kinematic(body_h[idx], vector.create(vx, vy, vz))\n"
        "      end\n"
        "    end\n"
        "    if i < 32 then nsum += hit.distance end\n"
        "  end\n"
        "  for w = 0, 15 do\n"
        "    local wc = Vehicles.wheel_contact_scalar(veh0, w)\n"
        "    nsum += wc.compression + wc.normal_load_n * 0.001 + wc.long_slip\n"
        "  end\n"
        "  return nsum\n"
        "end\n";

    const char* src_v53_batch =
        "return function(ray_in, ray_hit, cmd_in, cmd_buf, wheel_buf, veh0, phase)\n"
        "  Physics.raycast_batch(ray_in, ray_hit, 256)\n"
        "  buffer.copy(cmd_buf, 0, cmd_in, 0, 4096)\n"
        "  local nsum = 0\n"
        "  for i = 0, 15 do\n"
        "    local off = i * 32\n"
        "    nsum += buffer.readf32(ray_hit, off + 8)\n"
        "    local nx = buffer.readf32(ray_hit, off + 12)\n"
        "    local ny = buffer.readf32(ray_hit, off + 16)\n"
        "    local nz = buffer.readf32(ray_hit, off + 20)\n"
        "    buffer.writef32(cmd_buf, off + 16, buffer.readf32(cmd_in, off + 16) + nx * 12.0 + phase)\n"
        "    buffer.writef32(cmd_buf, off + 20, buffer.readf32(cmd_in, off + 20) + ny * 12.0)\n"
        "    buffer.writef32(cmd_buf, off + 24, buffer.readf32(cmd_in, off + 24) + nz * 12.0)\n"
        "  end\n"
        "  for i = 16, 31 do\n"
        "    nsum += buffer.readf32(ray_hit, i * 32 + 8)\n"
        "  end\n"
        "  for i = 64, 71 do\n"
        "    local off = i * 32\n"
        "    local nx = buffer.readf32(ray_hit, off + 12)\n"
        "    local ny = buffer.readf32(ray_hit, off + 16)\n"
        "    local nz = buffer.readf32(ray_hit, off + 20)\n"
        "    buffer.writef32(cmd_buf, off + 16, buffer.readf32(cmd_in, off + 16) + nx * 2.0 + phase)\n"
        "    buffer.writef32(cmd_buf, off + 20, buffer.readf32(cmd_in, off + 20) + ny * 2.0)\n"
        "    buffer.writef32(cmd_buf, off + 24, buffer.readf32(cmd_in, off + 24) + nz * 2.0)\n"
        "  end\n"
        "  for i = 96, 103 do\n"
        "    local off = i * 32\n"
        "    local ny = buffer.readf32(ray_hit, off + 16)\n"
        "    buffer.writef32(cmd_buf, off + 16, buffer.readf32(cmd_in, off + 16) + phase)\n"
        "    buffer.writef32(cmd_buf, off + 20, buffer.readf32(cmd_in, off + 20) + ny * 0.25)\n"
        "  end\n"
        "  Physics.submit_batch(cmd_buf, 128)\n"
        "  Vehicles.wheel_contacts(veh0, wheel_buf, 16)\n"
        "  for w = 0, 15 do\n"
        "    local woff = w * 32\n"
        "    nsum += buffer.readf32(wheel_buf, woff + 12) + buffer.readf32(wheel_buf, woff + 16) * 0.001 + buffer.readf32(wheel_buf, woff + 20)\n"
        "  end\n"
        "  return nsum\n"
        "end\n";

    size_t sz_a = 0, sz_b = 0;
    char* bc_a = luau_compile(src_v52_scalar, std::strlen(src_v52_scalar), &copts, &sz_a);
    char* bc_b = luau_compile(src_v53_batch, std::strlen(src_v53_batch), &copts, &sz_b);
    CHECK(bc_a && luau_load(L, "=phys_v52", bc_a, sz_a, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_a = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(bc_b && luau_load(L, "=phys_v53", bc_b, sz_b, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_b = lua_ref(L, -1); lua_pop(L, 1);
    free(bc_a); free(bc_b);

    // Pre-timing differential correctness oracle: bit-exact state_digest & return checksum!
    ph.init_scene();
    lua_getref(L, ref_a);
    lua_getref(L, ray_orig_ref);
    lua_getref(L, ray_dir_ref);
    lua_getref(L, ray_mask_ref);
    lua_getref(L, cmd_in_ref);
    lua_getref(L, body_h_ref);
    lua_getref(L, veh0_ref);
    lua_pushnumber(L, 0.25);
    CHECK(lua_pcall(L, 7, 1, 0) == LUA_OK);
    const double sum_a = lua_tonumber(L, -1);
    lua_pop(L, 1);
    const uint64_t digest_a = ph.state_digest();
    const uint64_t ffi_a = ph.single_calls;
    CHECK(ffi_a == 400);

    ph.init_scene();
    lua_getref(L, ref_b);
    lua_getref(L, ray_in_ref);
    lua_getref(L, ray_hit_ref);
    lua_getref(L, cmd_in_ref);
    lua_getref(L, cmd_buf_ref);
    lua_getref(L, wheel_buf_ref);
    lua_getref(L, veh0_ref);
    lua_pushnumber(L, 0.25);
    CHECK(lua_pcall(L, 7, 1, 0) == LUA_OK);
    const double sum_b = lua_tonumber(L, -1);
    lua_pop(L, 1);
    const uint64_t digest_b = ph.state_digest();
    const uint64_t ffi_b = ph.batch_calls;
    CHECK(ffi_b == 3 && ph.fastcall_hits == 3);
    CHECK(digest_a == digest_b);
    CHECK(std::fabs(sum_a - sum_b) < 1e-6);

    constexpr int Reps = 50;
    size_t hook_onalloc = 0;
    uint64_t total_fc_hits = 0;

    auto run_v52 = [&]() -> double {
        ph.init_scene();
        double acc = 0.0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
        {
            lua_getref(L, ref_a);
            lua_getref(L, ray_orig_ref);
            lua_getref(L, ray_dir_ref);
            lua_getref(L, ray_mask_ref);
            lua_getref(L, cmd_in_ref);
            lua_getref(L, body_h_ref);
            lua_getref(L, veh0_ref);
            lua_pushnumber(L, double(r & 7) * 0.05);
            CHECK(lua_pcall(L, 7, 1, 0) == LUA_OK);
            acc += lua_tonumber(L, -1);
            lua_pop(L, 1);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    auto run_v53 = [&]() -> double {
        ph.init_scene();
        double acc = 0.0;
        slab.begin_hook();
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
        {
            lua_getref(L, ref_b);
            lua_getref(L, ray_in_ref);
            lua_getref(L, ray_hit_ref);
            lua_getref(L, cmd_in_ref);
            lua_getref(L, cmd_buf_ref);
            lua_getref(L, wheel_buf_ref);
            lua_getref(L, veh0_ref);
            lua_pushnumber(L, double(r & 7) * 0.05);
            CHECK(lua_pcall(L, 7, 1, 0) == LUA_OK);
            acc += lua_tonumber(L, -1);
            lua_pop(L, 1);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        slab.end_hook();
        hook_onalloc += slab.hook_onallocate_events;
        total_fc_hits += ph.fastcall_hits;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    double v52_us = 0.0, v53_us = 0.0, pct = 0.0;
    measure_paired(run_v52, run_v53, v52_us, v53_us, pct);
    CHECK(hook_onalloc == 0 && total_fc_hits >= 1000);
    lua_close(L);

    const double ffi_saved = 100.0 * double(ffi_a - ffi_b) / double(ffi_a);
    return {v52_us, v53_us, pct, ffi_a, ffi_b, ffi_saved, hook_onalloc,
            total_fc_hits, (digest_a == digest_b), digest_b, canon_fp_ok, grant_denial_ok, bad_input_rejected};
}

// ============================================================================
// Gate 11: sim_jobs_value_structs_and_kernel_dispatch (SapphireHostApi v5.4)
//   Arm A (v5.3 scalar Luau 0.740 entity loop): pre-allocated 512 L4 seeker
//     tables + 512 L5 visual boid tables, 1,026 FFI crossings/tick, 0 GC allocs.
//   Arm B (v5.4 zero-GC StructRef64 + Jobs.enqueue_s2 + Stage.jobs.enqueue):
//     luauF_table[222] (Jobs), [223] (Struct dom==0), [255] (Stage.jobs dom==1),
//     8 fastcall crossings/tick (99.22% FFI reduction), bit-identical digest,
//     0 hook_onallocate, strict L4/L5 dom isolation, mandatory ST8 light clamp!
// ============================================================================
struct JobsBenchResult
{
    double v53_us, v54_us, saved_pct;
    uint64_t v53_ffi, v54_ffi;
    double ffi_saved_pct;
    size_t v5_hook_onallocate;
    uint64_t vm_fastcall_hits;
    bool state_digest_equal;
    uint64_t state_digest;
    bool dom_isolation_ok;
    bool st8_clamped;
    bool grant_denial_ok;
};

static int g11_sim_set_px0_scalar(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, kGrantSimFlow))
        luaL_error(L, "SAP005: SimScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const float v = canon_f32(float(luaL_checknumber(L, 2)));
    ++jh->scalar_calls;
    jh->l4_px[0] = v;
    lua_pushnumber(L, canon_f64(double(v)));
    lua_setfield(L, 1, "px");
    return 0;
}

static int g11_sim_step_seeker_scalar(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, kGrantSimFlow))
        luaL_error(L, "SAP005: SimScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t idx = luaL_checkunsigned(L, 2);
    const float tx = float(luaL_checknumber(L, 3));
    const float ty = float(luaL_checknumber(L, 4));
    const float tz = float(luaL_checknumber(L, 5));
    const float dt = float(luaL_checknumber(L, 6));
    const float r2 = float(luaL_checknumber(L, 7));
    ++jh->scalar_calls;
    if (idx == 0u)
        jh->sim_cmd_count = 0;
    const uint32_t lane = idx & (SimJobsHost::kSimCount - 1u);
    const float nthreat = jh->step_l4_lane(lane, tx, ty, tz, dt, r2);
    lua_pushnumber(L, canon_f64(double(jh->l4_px[lane])));
    lua_setfield(L, 1, "px");
    lua_pushnumber(L, canon_f64(double(nthreat)));
    lua_setfield(L, 1, "threat_acc");
    lua_pushnumber(L, canon_f64(double(nthreat)));
    return 1;
}

static int g11_stage_set_px0_scalar(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, StageRenderCmdRing::kGrantStageRender))
        luaL_error(L, "SAP005: StageScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const float v = canon_f32(float(luaL_checknumber(L, 2)));
    ++jh->scalar_calls;
    jh->l5_px[0] = v;
    lua_pushnumber(L, canon_f64(double(v)));
    lua_setfield(L, 1, "px");
    return 0;
}

static int g11_stage_step_boid_scalar(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, StageRenderCmdRing::kGrantStageRender))
        luaL_error(L, "SAP005: StageScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t idx = luaL_checkunsigned(L, 2);
    const float cx = float(luaL_checknumber(L, 3));
    const float cy = float(luaL_checknumber(L, 4));
    const float cz = float(luaL_checknumber(L, 5));
    const float dt = float(luaL_checknumber(L, 6));
    ++jh->scalar_calls;
    if (idx == 0u)
        jh->stage_cmd_count = 0;
    const uint32_t lane = idx & (SimJobsHost::kStageCount - 1u);
    const float nglow = jh->step_l5_lane(lane, cx, cy, cz, dt);
    lua_pushnumber(L, canon_f64(double(jh->l5_px[lane])));
    lua_setfield(L, 1, "px");
    lua_pushnumber(L, canon_f64(double(nglow)));
    lua_setfield(L, 1, "glow");
    lua_pushnumber(L, canon_f64(double(nglow)));
    return 1;
}

static int g11_jobs_enqueue_s2_fb(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, kGrantSimFlow))
        luaL_error(L, "SAP005: Jobs.enqueue_s2 denied (Flow grant required)");
    uint64_t kh = 0;
    if (!read_kernel_handle64(L, 1, kh) || kernel_handle64_is_stage(kh))
        luaL_error(L, "SAP042: L5 Stage KernelHandle64 rejected in L4 Sim Jobs.enqueue_s2");
    const float e = jh->exec_l4_seeker_job(
        float(luaL_checknumber(L, 2)), float(luaL_checknumber(L, 3)), float(luaL_checknumber(L, 4)),
        float(luaL_checknumber(L, 5)), float(luaL_checknumber(L, 6)));
    lua_pushnumber(L, canon_f64(double(e)));
    return 1;
}

static int g11_struct_read_f32_fb(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, kGrantSimFlow))
        luaL_error(L, "SAP005: Struct.read_f32 denied");
    uint64_t ref = 0;
    if (!read_struct_ref64(L, 1, ref) || struct_ref64_dom(ref) != 0u)
        luaL_error(L, "SAP041: StructRef64 dom=1 (Stage) rejected in L4 Sim Struct.read_f32");
    float out = 0.0f;
    if (!jh->read_field_f32(0u, ref, luaL_checkunsigned(L, 2), out))
        luaL_error(L, "SAP041: StructRef64 stale generation or out-of-range field");
    lua_pushnumber(L, canon_f64(double(out)));
    return 1;
}

static int g11_struct_write_f32_fb(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, kGrantSimFlow))
        luaL_error(L, "SAP005: Struct.write_f32 denied");
    uint64_t ref = 0;
    if (!read_struct_ref64(L, 1, ref) || struct_ref64_dom(ref) != 0u)
        luaL_error(L, "SAP041: StructRef64 dom=1 (Stage) rejected in L4 Sim Struct.write_f32");
    if (!jh->write_field_f32(0u, ref, luaL_checkunsigned(L, 2), float(luaL_checknumber(L, 3))))
        luaL_error(L, "SAP041: StructRef64 write rejected");
    return 0;
}

static int g11_stage_jobs_enqueue_fb(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, StageRenderCmdRing::kGrantStageRender))
        luaL_error(L, "SAP005: Stage.jobs.enqueue denied");
    uint64_t kh = 0;
    if (!read_kernel_handle64(L, 1, kh) || !kernel_handle64_is_stage(kh))
        luaL_error(L, "SAP042: L4 Sim KernelHandle64 rejected in L5 Stage.jobs.enqueue");
    const uint32_t n = jh->exec_l5_flock_job(
        float(luaL_checknumber(L, 2)), float(luaL_checknumber(L, 3)),
        float(luaL_checknumber(L, 4)), float(luaL_checknumber(L, 5)));
    lua_pushunsigned(L, n);
    return 1;
}

static int g11_stage_struct_read_f32_fb(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, StageRenderCmdRing::kGrantStageRender))
        luaL_error(L, "SAP005: Stage.jobs.struct_read_f32 denied");
    uint64_t ref = 0;
    if (!read_struct_ref64(L, 1, ref) || struct_ref64_dom(ref) != 1u)
        luaL_error(L, "SAP041: StructRef64 dom=0 (Sim) rejected in L5 Stage.jobs.struct_read_f32");
    float out = 0.0f;
    if (!jh->read_field_f32(1u, ref, luaL_checkunsigned(L, 2), out))
        luaL_error(L, "SAP041: Stage StructRef64 read rejected");
    lua_pushnumber(L, canon_f64(double(out)));
    return 1;
}

static int g11_stage_struct_write_f32_fb(lua_State* L)
{
    auto* jh = static_cast<SimJobsHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(jh->grant_mask, StageRenderCmdRing::kGrantStageRender))
        luaL_error(L, "SAP005: Stage.jobs.struct_write_f32 denied");
    uint64_t ref = 0;
    if (!read_struct_ref64(L, 1, ref) || struct_ref64_dom(ref) != 1u)
        luaL_error(L, "SAP041: StructRef64 dom=0 (Sim) mutable write rejected in L5 Stage.jobs");
    if (!jh->write_field_f32(1u, ref, luaL_checkunsigned(L, 2), float(luaL_checknumber(L, 3))))
        luaL_error(L, "SAP041: Stage StructRef64 write rejected");
    return 0;
}

static JobsBenchResult bench_sim_jobs_value_structs_and_kernel_dispatch()
{
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    CHECK(L);
    SapphireVmSlab::attach_callbacks(L);
    luaL_openlibs(L);

    SimJobsHost jh{};
    jh.init_scene();
    lua_callbacks(L)->userdata = &jh;
    register_handle64_tags(L);

    // Register Arm A scalar APIs (zero-alloc pre-allocated entity tables)
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g11_sim_set_px0_scalar, "set_px0");         lua_setfield(L, -2, "set_px0");
    lua_pushcfunction(L, g11_sim_step_seeker_scalar, "step_seeker"); lua_setfield(L, -2, "step_seeker");
    lua_setglobal(L, "SimScalar");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g11_stage_set_px0_scalar, "set_px0");     lua_setfield(L, -2, "set_px0");
    lua_pushcfunction(L, g11_stage_step_boid_scalar, "step_boid"); lua_setfield(L, -2, "step_boid");
    lua_setglobal(L, "StageScalar");

    // Register Arm B fastcall tables (matching Builtins.cpp: canonical Jobs.*, Struct.{get_f32,set_f32}, Stage.jobs.{get_f32,set_f32})
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g11_jobs_enqueue_s2_fb, "enqueue_s2"); lua_setfield(L, -2, "enqueue_s2");
    lua_pushcfunction(L, g11_jobs_enqueue_s2_fb, "dispatch");   lua_setfield(L, -2, "dispatch");
    lua_setglobal(L, "Jobs");

    lua_createtable(L, 0, 4);
    lua_pushcfunction(L, g11_struct_read_f32_fb, "get_f32");    lua_setfield(L, -2, "get_f32");
    lua_pushcfunction(L, g11_struct_write_f32_fb, "set_f32");   lua_setfield(L, -2, "set_f32");
    lua_pushcfunction(L, g11_struct_read_f32_fb, "read_f32");   lua_setfield(L, -2, "read_f32");
    lua_pushcfunction(L, g11_struct_write_f32_fb, "write_f32"); lua_setfield(L, -2, "write_f32");
    lua_setglobal(L, "Struct");

    lua_createtable(L, 0, 1);
    lua_createtable(L, 0, 6);
    lua_pushcfunction(L, g11_stage_jobs_enqueue_fb, "enqueue");            lua_setfield(L, -2, "enqueue");
    lua_pushcfunction(L, g11_stage_jobs_enqueue_fb, "dispatch");           lua_setfield(L, -2, "dispatch");
    lua_pushcfunction(L, g11_stage_struct_read_f32_fb, "get_f32");         lua_setfield(L, -2, "get_f32");
    lua_pushcfunction(L, g11_stage_struct_write_f32_fb, "set_f32");        lua_setfield(L, -2, "set_f32");
    lua_pushcfunction(L, g11_stage_struct_read_f32_fb, "struct_read_f32"); lua_setfield(L, -2, "struct_read_f32");
    lua_pushcfunction(L, g11_stage_struct_write_f32_fb, "struct_write_f32"); lua_setfield(L, -2, "struct_write_f32");
    lua_setfield(L, -2, "jobs");
    lua_setglobal(L, "Stage");

    // Pre-allocate 512 L4 seeker tables and 512 L5 boid tables for Arm A (0 steady GC allocs!)
    lua_createtable(L, SimJobsHost::kSimCount, 0);
    for (uint32_t i = 0; i < SimJobsHost::kSimCount; ++i)
    {
        lua_createtable(L, 0, 2);
        lua_pushnumber(L, double(jh.l4_px[i]));     lua_setfield(L, -2, "px");
        lua_pushnumber(L, double(jh.l4_threat_acc[i])); lua_setfield(L, -2, "threat_acc");
        lua_rawseti(L, -2, int(i + 1));
    }
    int seekers_ref = lua_ref(L, -1); lua_pop(L, 1);

    lua_createtable(L, SimJobsHost::kStageCount, 0);
    for (uint32_t i = 0; i < SimJobsHost::kStageCount; ++i)
    {
        lua_createtable(L, 0, 2);
        lua_pushnumber(L, double(jh.l5_px[i]));   lua_setfield(L, -2, "px");
        lua_pushnumber(L, double(jh.l5_glow[i])); lua_setfield(L, -2, "glow");
        lua_rawseti(L, -2, int(i + 1));
    }
    int boids_ref = lua_ref(L, -1); lua_pop(L, 1);

    auto sync_arm_a_tables = [&]() {
        lua_getref(L, seekers_ref);
        lua_rawgeti(L, -1, 1);
        lua_pushnumber(L, double(jh.l4_px[0]));     lua_setfield(L, -2, "px");
        lua_pushnumber(L, double(jh.l4_threat_acc[0])); lua_setfield(L, -2, "threat_acc");
        lua_pop(L, 2);
        lua_getref(L, boids_ref);
        lua_rawgeti(L, -1, 1);
        lua_pushnumber(L, double(jh.l5_px[0]));   lua_setfield(L, -2, "px");
        lua_pushnumber(L, double(jh.l5_glow[0])); lua_setfield(L, -2, "glow");
        lua_pop(L, 2);
    };

    // Tagged opaque StructRef64 (dom=0 vs dom=1) & KernelHandle64 (L4 vs L5)
    push_struct_ref64(L, pack_struct_ref64(0u, 1u, 1u, jh.l4_gen, 0u));
    int ref_l4_0 = lua_ref(L, -1); lua_pop(L, 1);
    push_struct_ref64(L, pack_struct_ref64(1u, 2u, 2u, jh.l5_gen, 0u));
    int ref_l5_0 = lua_ref(L, -1); lua_pop(L, 1);
    push_kernel_handle64(L, pack_kernel_handle64(false, 0x5404u, 1u));
    int k_l4_ref = lua_ref(L, -1); lua_pop(L, 1);
    push_kernel_handle64(L, pack_kernel_handle64(true, 0x5405u, 1u));
    int k_l5_ref = lua_ref(L, -1); lua_pop(L, 1);

    luaL_sandbox(L);
    luaL_sandboxthread(L);

    lua_CompileOptions copts{};
    copts.optimizationLevel = 2;
    copts.debugLevel = 0;

    // --- 1. L4/L5 Domain & Kernel Isolation Negative Controls (SAP041 / SAP042) ---
    bool dom_iso_ok = true;
    auto check_must_err = [&](const char* src, int arg_ref, const char* expect_sub, int nargs_extra) -> bool {
        size_t sz = 0;
        char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
        CHECK(bc && luau_load(L, "=neg", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        lua_getref(L, arg_ref);
        for (int k = 0; k < nargs_extra; ++k) lua_pushnumber(L, 0.016);
        const int st = lua_pcall(L, 1 + nargs_extra, 1, 0);
        if (st == LUA_OK)
        {
            lua_pop(L, 1);
            return false;
        }
        const char* err = lua_tostring(L, -1);
        const bool ok = (err != nullptr && std::strstr(err, expect_sub) != nullptr);
        lua_pop(L, 1);
        return ok;
    };
    dom_iso_ok &= check_must_err("return function(r) return Struct.get_f32(r, 0) end", ref_l5_0, "SAP041", 0);
    dom_iso_ok &= check_must_err("return function(r) return Stage.jobs.set_f32(r, 0, 1.0) end", ref_l4_0, "SAP041", 0);
    dom_iso_ok &= check_must_err("return function(k, a, b, c, d, e) return Jobs.enqueue_s2(k, a, b, c, d, e) end", k_l5_ref, "SAP042", 5);
    dom_iso_ok &= check_must_err("return function(k, a, b, c, d) return Stage.jobs.enqueue(k, a, b, c, d) end", k_l4_ref, "SAP042", 4);
    CHECK(dom_iso_ok);

    // --- 1b. Arity-Safety Negative Control: get_f32(ref, fid, extra) MUST NEVER mutate state! ---
    {
        const float orig_l4_px0 = jh.l4_px[0];
        const float orig_l5_px0 = jh.l5_px[0];
        const char* src_arity =
            "return function(r4, r5)\n"
            "  local a = Struct.get_f32(r4, 0, 9999.0)\n"
            "  local b = Stage.jobs.get_f32(r5, 0, 9999.0)\n"
            "  return a, b\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src_arity, std::strlen(src_arity), &copts, &sz);
        CHECK(bc && luau_load(L, "=arity_safe", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        lua_getref(L, ref_l4_0);
        lua_getref(L, ref_l5_0);
        CHECK(lua_pcall(L, 2, 2, 0) == LUA_OK);
        const double ra = lua_tonumber(L, -2);
        const double rb = lua_tonumber(L, -1);
        lua_pop(L, 2);
        CHECK(jh.l4_px[0] == orig_l4_px0 && jh.l5_px[0] == orig_l5_px0);
        CHECK(std::fabs(ra - double(orig_l4_px0)) < 1e-6 && std::fabs(rb - double(orig_l5_px0)) < 1e-6);
    }

    // --- 2. Grant Denial Negative Controls (SAP005) ---
    bool grant_denial_ok = true;
    jh.grant_mask = kGrantAll & ~kGrantSimFlow;
    grant_denial_ok &= check_must_err("return function(k, a, b, c, d, e) return Jobs.enqueue_s2(k, a, b, c, d, e) end", k_l4_ref, "SAP005", 5);
    jh.grant_mask = kGrantAll & ~StageRenderCmdRing::kGrantStageRender;
    grant_denial_ok &= check_must_err("return function(k, a, b, c, d) return Stage.jobs.enqueue(k, a, b, c, d) end", k_l5_ref, "SAP005", 4);
    jh.grant_mask = kGrantAll;
    CHECK(grant_denial_ok);

    // --- 3. Arm A (v5.3 scalar 512 L4 + 512 L5 loop = 1,026 FFI crossings/tick)
    //        vs Arm B (v5.4 StructRef64 + Jobs.enqueue_s2 + Stage.jobs.enqueue = 8 fastcalls/tick) ---
    const char* src_v53_scalar =
        "return function(seekers, boids, phase)\n"
        "  SimScalar.set_px0(seekers[1], seekers[1].px + phase)\n"
        "  local esum = 0\n"
        "  for i = 0, 511 do\n"
        "    esum += SimScalar.step_seeker(seekers[i + 1], i, 1.0, 2.0, -1.0, 0.016, 36.0)\n"
        "  end\n"
        "  StageScalar.set_px0(boids[1], boids[1].px + phase)\n"
        "  local gsum = 0\n"
        "  for i = 0, 511 do\n"
        "    gsum += StageScalar.step_boid(boids[i + 1], i, 0.0, 4.0, 0.0, 0.016)\n"
        "  end\n"
        "  return seekers[1].threat_acc + boids[1].glow + (esum + gsum) * 0.0\n"
        "end\n";

    const char* src_v54_jobs =
        "return function(ref_l4, k_l4, ref_l5, k_l5, phase)\n"
        "  local px0 = Struct.get_f32(ref_l4, 0)\n"
        "  Struct.set_f32(ref_l4, 0, px0 + phase)\n"
        "  local esum = Jobs.enqueue_s2(k_l4, 1.0, 2.0, -1.0, 0.016, 36.0)\n"
        "  local threat0 = Struct.get_f32(ref_l4, 10)\n"
        "  local bpx0 = Stage.jobs.get_f32(ref_l5, 0)\n"
        "  Stage.jobs.set_f32(ref_l5, 0, bpx0 + phase)\n"
        "  local emitted = Stage.jobs.enqueue(k_l5, 0.0, 4.0, 0.0, 0.016)\n"
        "  local glow0 = Stage.jobs.get_f32(ref_l5, 6)\n"
        "  return threat0 + glow0 + (esum + emitted) * 0.0\n"
        "end\n";

    size_t sz_a = 0, sz_b = 0;
    char* bc_a = luau_compile(src_v53_scalar, std::strlen(src_v53_scalar), &copts, &sz_a);
    char* bc_b = luau_compile(src_v54_jobs, std::strlen(src_v54_jobs), &copts, &sz_b);
    CHECK(bc_a && luau_load(L, "=jobs_v53", bc_a, sz_a, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_a = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(bc_b && luau_load(L, "=jobs_v54", bc_b, sz_b, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    int ref_b = lua_ref(L, -1); lua_pop(L, 1);
    free(bc_a); free(bc_b);

    // Pre-timing differential correctness oracle: bit-exact state_digest & return checksum!
    jh.init_scene();
    sync_arm_a_tables();
    lua_getref(L, ref_a);
    lua_getref(L, seekers_ref);
    lua_getref(L, boids_ref);
    lua_pushnumber(L, 0.125);
    CHECK(lua_pcall(L, 3, 1, 0) == LUA_OK);
    const double sum_a = lua_tonumber(L, -1);
    lua_pop(L, 1);
    const uint64_t digest_a = jh.state_digest();
    const uint64_t ffi_a = jh.scalar_calls;
    CHECK(ffi_a == 1026);

    jh.init_scene();
    lua_getref(L, ref_b);
    lua_getref(L, ref_l4_0);
    lua_getref(L, k_l4_ref);
    lua_getref(L, ref_l5_0);
    lua_getref(L, k_l5_ref);
    lua_pushnumber(L, 0.125);
    CHECK(lua_pcall(L, 5, 1, 0) == LUA_OK);
    const double sum_b = lua_tonumber(L, -1);
    lua_pop(L, 1);
    const uint64_t digest_b = jh.state_digest();
    const uint64_t ffi_b = jh.fastcall_hits;
    const bool st8_clamped = jh.st8.strobe_clamped;
    CHECK(ffi_b == 8);
    CHECK(digest_a == digest_b);
    CHECK(std::fabs(sum_a - sum_b) < 1e-6);
    CHECK(st8_clamped);

    constexpr int Reps = 50;
    size_t hook_onalloc = 0;
    uint64_t total_fc_hits = 0;

    auto run_v53 = [&]() -> double {
        jh.init_scene();
        sync_arm_a_tables();
        double acc = 0.0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
        {
            lua_getref(L, ref_a);
            lua_getref(L, seekers_ref);
            lua_getref(L, boids_ref);
            lua_pushnumber(L, double(r & 7) * 0.025);
            CHECK(lua_pcall(L, 3, 1, 0) == LUA_OK);
            acc += lua_tonumber(L, -1);
            lua_pop(L, 1);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    auto run_v54 = [&]() -> double {
        jh.init_scene();
        double acc = 0.0;
        slab.begin_hook();
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
        {
            lua_getref(L, ref_b);
            lua_getref(L, ref_l4_0);
            lua_getref(L, k_l4_ref);
            lua_getref(L, ref_l5_0);
            lua_getref(L, k_l5_ref);
            lua_pushnumber(L, double(r & 7) * 0.025);
            CHECK(lua_pcall(L, 5, 1, 0) == LUA_OK);
            acc += lua_tonumber(L, -1);
            lua_pop(L, 1);
        }
        const uint64_t dt = thread_cpu_ns() - t0;
        slab.end_hook();
        hook_onalloc += slab.hook_onallocate_events;
        total_fc_hits += jh.fastcall_hits;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    double v53_us = 0.0, v54_us = 0.0, pct = 0.0;
    measure_paired(run_v53, run_v54, v53_us, v54_us, pct);
    CHECK(hook_onalloc == 0 && total_fc_hits >= 1000);
    lua_close(L);

    const double ffi_saved = 100.0 * double(ffi_a - ffi_b) / double(ffi_a);
    return {v53_us, v54_us, pct, ffi_a, ffi_b, ffi_saved, hook_onalloc,
            total_fc_hits, (digest_a == digest_b), digest_b, dom_iso_ok, st8_clamped, grant_denial_ok};
}

// ============================================================================
// Gate 12: living_world_batch_sim_and_query (SapphireHostApi v5.5)
//   Workload: 256 citizens + 256 social edges + 64 Q16 markets + 32 polities
//             + 64 trophic habitats + 64 4-channel ambient fields.
//   Arm A (v5.4 scalar Luau 0.740 entity loop): 896 FFI crossings/tick, 0 GC allocs.
//   Arm B (v5.5 zero-alloc batch wire buffers + LBF 202..213 fastcalls):
//     7 fastcall crossings/tick (99.22% FFI reduction), bit-exact FNV-1a digest,
//     every batch row equal to the row its id names (ids are a fixed permutation, not 0..n),
//     0 hook_onallocate, 0 FMA, plus 6 mandatory negative controls:
//     (1) so6_batch_rejected, (2) disclosure_isolated, (3) grant_denial_ok, (4) barrier_enforced,
//     (5) short_buffer_rejected, (6) zero_max_cmds_rejected.
// ============================================================================
struct LivingWorldBenchResult
{
    double v54_us, v55_us, saved_pct;
    uint64_t v54_ffi, v55_ffi;
    double ffi_saved_pct;
    size_t v5_hook_onallocate;
    uint64_t vm_fastcall_hits;
    bool state_digest_equal;
    uint64_t state_digest;
    bool so6_batch_rejected;
    bool disclosure_isolated;
    bool grant_denial_ok;
    bool barrier_enforced;
    bool rows_match_ids;
    bool short_buffer_rejected;
    bool zero_max_cmds_rejected;
    uint64_t district_digest;
    double snapshot_us, kernel_us, district_pct;
};

static int g12_soc_step_citizen_scalar(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimSocial))
        luaL_error(L, "SAP005: SocialScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t i = luaL_checkunsigned(L, 2);
    const int32_t phase = luaL_checkinteger(L, 3);
    ++lh->scalar_calls;
    const int32_t nd = ((i & 3u) == 0u) ? (2 + phase) : -1;
    const uint32_t sum = lh->step_citizen_lane(i, nd);
    lua_pushunsigned(L, sum);
    lua_setfield(L, 1, "needs");
    lua_pushunsigned(L, sum);
    return 1;
}

static int g12_soc_step_edge_scalar(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimSocial))
        luaL_error(L, "SAP005: SocialScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t i = luaL_checkunsigned(L, 2);
    const int32_t phase = luaL_checkinteger(L, 3);
    ++lh->scalar_calls;
    const int32_t sum = lh->step_edge_lane(i, static_cast<int16_t>(32 + phase * 8), 16);
    lua_pushinteger(L, sum);
    lua_setfield(L, 1, "aff");
    lua_pushinteger(L, sum);
    return 1;
}

static int g12_econ_read_market_scalar(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimEconomy))
        luaL_error(L, "SAP005: EconScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t i = luaL_checkunsigned(L, 2) & (LivingWorldBatchHost::kNumMarkets - 1u);
    ++lh->scalar_calls;
    const int32_t p = lh->markets[i].price_q16;
    lua_pushinteger(L, p);
    lua_setfield(L, 1, "price");
    lua_pushinteger(L, p);
    return 1;
}

static int g12_econ_submit_order_scalar(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimEconomy))
        luaL_error(L, "SAP005: EconScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t i = luaL_checkunsigned(L, 2);
    ++lh->scalar_calls;
    const uint16_t side = static_cast<uint16_t>(i & 1u);
    const uint16_t qty = static_cast<uint16_t>(4u + (i & 3u));
    const int32_t lim = side == 0u ? (256 << 16) : (32 << 16);
    const int32_t np = lh->step_market_order(i, side, qty, lim);
    lua_pushinteger(L, np);
    lua_setfield(L, 1, "price");
    lua_pushinteger(L, np);
    return 1;
}

static int g12_pol_read_scalar(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimPolitics))
        luaL_error(L, "SAP005: PolityScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t i = luaL_checkunsigned(L, 2) & (LivingWorldBatchHost::kNumPolities - 1u);
    ++lh->scalar_calls;
    const int32_t st = lh->polities[i].strain_i16;
    lua_pushinteger(L, st);
    lua_setfield(L, 1, "strain");
    lua_pushinteger(L, st);
    return 1;
}

static int g12_pol_step_scalar(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimPolitics))
        luaL_error(L, "SAP005: PolityScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t i = luaL_checkunsigned(L, 2);
    const int32_t phase = luaL_checkinteger(L, 3);
    ++lh->scalar_calls;
    const int32_t st = lh->step_polity_lane(i, 4 + phase, (i & 1u) ? 5 : -5);
    lua_pushinteger(L, st);
    lua_setfield(L, 1, "strain");
    lua_pushinteger(L, st);
    return 1;
}

static int g12_liv_read_hab_scalar(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimLiving))
        luaL_error(L, "SAP005: LivingScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t i = luaL_checkunsigned(L, 2) & (LivingWorldBatchHost::kNumHabitats - 1u);
    ++lh->scalar_calls;
    const int32_t bio = lh->habitats[i].biomass_q16;
    lua_pushinteger(L, bio);
    lua_setfield(L, 1, "bio");
    lua_pushinteger(L, bio);
    return 1;
}

static int g12_liv_step_hab_scalar(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimLiving))
        luaL_error(L, "SAP005: LivingScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t i = luaL_checkunsigned(L, 2);
    const int32_t phase = luaL_checkinteger(L, 3);
    ++lh->scalar_calls;
    const int32_t bio = lh->step_habitat_lane(i, 1024 * (1 + phase));
    lua_pushinteger(L, bio);
    lua_setfield(L, 1, "bio");
    lua_pushinteger(L, bio);
    return 1;
}

static int g12_fld_step_scalar(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimFields))
        luaL_error(L, "SAP005: FieldScalar denied");
    luaL_checktype(L, 1, LUA_TTABLE);
    const uint32_t i = luaL_checkunsigned(L, 2);
    const int32_t phase = luaL_checkinteger(L, 3);
    ++lh->scalar_calls;
    const float td = canon_f32(0.0625f * float(1 + phase));
    const float md = canon_f32(-0.00390625f);
    const float s = lh->step_field_lane(i, td, md);
    lua_pushnumber(L, canon_f64(double(s)));
    lua_setfield(L, 1, "val");
    lua_pushnumber(L, canon_f64(double(s)));
    return 1;
}

// Arm B C fallbacks (also enforce grants & negative controls when fastcall declines!)
// A batch of `count` rows that is negative, above `cap` or longer than a buffer, or that reads and writes one buffer. A
// read (a call with output rows) returns a number, so it raises the script argument error. A submit call gets false and
// "invalid_arg" pushed. `cap` is the max_rows of a read. A submit call has no cap here: above max_rows it gives
// "batch_overflow".
static bool g12_check_count(lua_State* L, int count, size_t in_len, size_t in_stride, size_t out_len, size_t out_stride,
                            int cap = 0x7FFFFFFF)
{
    if (count >= 0 && count <= cap && size_t(count) * in_stride <= in_len && size_t(count) * out_stride <= out_len &&
        (count == 0 || !lua_rawequal(L, 1, 2)))
        return true;
    ++static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata)->cmds_rejected;
    if (out_stride != 0)
        luaL_error(L, "batch bounds");
    lua_pushliteral(L, "invalid_arg");
    return false;
}

static int g12_social_read_citizens_fb(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimSocial))
        luaL_error(L, "SAP005: Social.read_citizens_batch denied");
    size_t ilen = 0, olen = 0;
    const auto* ids = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &ilen));
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int count = whole_i32(luaL_checknumber(L, 3));
    if (!g12_check_count(L, count, ilen, 8, olen, sizeof(CitizenState48), 1024))
        return 1;
    lua_pushunsigned(L, lh->read_citizens_batch_bytes(ids, out, uint32_t(count)));
    return 1;
}

static int g12_social_read_edges_fb(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimSocial))
        luaL_error(L, "SAP005: Social.read_edges_batch denied");
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const uint64_t owner = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    size_t olen = 0;
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int count = whole_i32(luaL_checknumber(L, 3));
    if (!g12_check_count(L, count, 0, 0, olen, sizeof(SocialEdge32)))
        return 1;
    lua_pushunsigned(L, lh->read_edges_batch_bytes(owner, out, uint32_t(count)));
    return 1;
}

static int g12_social_submit_batch_fb(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimSocial))
        luaL_error(L, "SAP005: Social.submit_batch denied");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int count = whole_i32(luaL_checknumber(L, 2));
    if (!g12_check_count(L, count, len, sizeof(LivingCmd32), 0, 0))
        return 1;
    const char* err = count > 512 ? "batch_overflow" : lh->living_cmds_error(raw, uint32_t(count), LivingWorldBatchHost::kOpsSocial);
    if (count <= 512)
        (void)lh->drain_living_cmds_bytes(raw, uint32_t(count), LivingWorldBatchHost::kOpsSocial);
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g12_social_lookup_disclosure_ct(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const uint64_t tok = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    uint32_t probes = 0;
    const uint32_t v = lh->lookup_disclosure_ct(tok, probes);
    if (v == 0u) lua_pushnil(L);
    else lua_pushunsigned(L, v);
    lua_pushunsigned(L, probes);
    return 2;
}

static int g12_econ_read_markets_fb(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimEconomy))
        luaL_error(L, "SAP005: Economy.read_markets_batch denied");
    size_t klen = 0, olen = 0;
    const auto* ids = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &klen));
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int count = whole_i32(luaL_checknumber(L, 3));
    if (!g12_check_count(L, count, klen, 4, olen, sizeof(MarketRow32), 1024))
        return 1;
    lua_pushunsigned(L, lh->read_markets_batch_bytes(ids, out, uint32_t(count)));
    return 1;
}

static int g12_econ_submit_orders_fb(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimEconomy))
        luaL_error(L, "SAP005: Economy.submit_orders_batch denied");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int count = whole_i32(luaL_checknumber(L, 2));
    if (!g12_check_count(L, count, len, sizeof(TradeOrder32), 0, 0))
        return 1;
    const char* err = count > 512 ? "batch_overflow" : lh->trade_orders_error(raw, uint32_t(count));
    if (count <= 512)
        (void)lh->drain_trade_orders_bytes(raw, uint32_t(count));
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g12_pol_read_batch_fb(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimPolitics))
        luaL_error(L, "SAP005: Politics.read_polities_batch denied");
    size_t ilen = 0, olen = 0;
    const auto* ids = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &ilen));
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int count = whole_i32(luaL_checknumber(L, 3));
    if (!g12_check_count(L, count, ilen, 8, olen, sizeof(PolityState48), 1024))
        return 1;
    lua_pushunsigned(L, lh->read_polities_batch_bytes(ids, out, uint32_t(count)));
    return 1;
}

static int g12_liv_read_habitats_fb(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimLiving))
        luaL_error(L, "SAP005: Living.read_habitats_batch denied");
    size_t ilen = 0, olen = 0;
    const auto* ids = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &ilen));
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int count = whole_i32(luaL_checknumber(L, 3));
    if (!g12_check_count(L, count, ilen, 8, olen, sizeof(HabitatRow32), 1024))
        return 1;
    lua_pushunsigned(L, lh->read_habitats_batch_bytes(ids, out, uint32_t(count)));
    return 1;
}

static int g12_fld_sample_batch_fb(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimFields))
        luaL_error(L, "SAP005: Fields.sample_batch denied");
    size_t len = 0;
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int count = whole_i32(luaL_checknumber(L, 2));
    if (!g12_check_count(L, count, 0, 0, len, sizeof(FieldSample32), 1024))
        return 1;
    if (!LivingWorldBatchHost::field_samples_ok(out, uint32_t(count)))
    {
        ++lh->cmds_rejected;
        luaL_error(L, "FieldSample32 channel_mask needs 1 to 4 of the bits 0..7");
    }
    lua_pushunsigned(L, lh->sample_fields_batch_bytes(out, uint32_t(count)));
    return 1;
}

static int g12_jobs_dispatch_living_fb(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, LivingWorldBatchHost::kDistrictGrants))
        luaL_error(L, "SAP005: Jobs.dispatch_living_batch denied");
    uint64_t kh = 0;
    if (!read_kernel_handle64(L, 1, kh) || kernel_handle64_is_stage(kh))
        luaL_error(L, "SAP042: L5 kernel rejected in Jobs.dispatch_living_batch");
    size_t ulen = 0, olen = 0;
    const auto* ubuf = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &ulen));
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &olen));
    const auto result = lh->district_commands(kh, ubuf, ulen, out, olen, luaL_checknumber(L, 4));
    if (result.error) ++lh->cmds_rejected;
    lua_pushunsigned(L, result.rows);
    if (result.error) lua_pushstring(L, result.error);
    else lua_pushnil(L);
    return 2;
}

// Private paired workload, never installed by the script runner. Both arms
// mutate the same six tables. Test the public read-only district job separately.
static int g12_step_all_tables(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    const double phase = luaL_checknumber(L, 1);
    if (!check_grant_branchless(lh->grant_mask, kGrantAll) ||
        !(phase >= 0 && phase <= 255 && phase == int(phase)))
        luaL_error(L, "Gate12 fixture requires all grants and a phase byte");
    lua_pushunsigned(L, lh->benchmark_step_all_tables(int32_t(phase)));
    return 1;
}

static int g12_world_time_skip_checked(lua_State* L)
{
    auto* lh = static_cast<LivingWorldBatchHost*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(lh->grant_mask, kGrantSimWorld))
        luaL_error(L, "SAP005: World.time_skip_checked denied");
    const int days = luaL_checkinteger(L, 1);
    if (!lh->confirmed_tick)
    {
        lua_pushliteral(L, "unconfirmed_tick");
        return 1;
    }
    if (days <= 0 || !lh->try_time_skip(uint32_t(days)))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    lua_pushnil(L);
    return 1;
}

static LivingWorldBenchResult bench_living_world_batch_sim_and_query()
{
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    CHECK(L);
    SapphireVmSlab::attach_callbacks(L);
    luaL_openlibs(L);

    LivingWorldBatchHost lh{};
    lh.init_scene();
    lua_callbacks(L)->userdata = &lh;
    register_handle64_tags(L);

    // Arm A scalar tables (pre-allocated zero-GC per-entity tables)
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g12_soc_step_citizen_scalar, "step_citizen"); lua_setfield(L, -2, "step_citizen");
    lua_pushcfunction(L, g12_soc_step_edge_scalar, "step_edge");       lua_setfield(L, -2, "step_edge");
    lua_setglobal(L, "SocialScalar");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g12_econ_read_market_scalar, "read_market");   lua_setfield(L, -2, "read_market");
    lua_pushcfunction(L, g12_econ_submit_order_scalar, "submit_order"); lua_setfield(L, -2, "submit_order");
    lua_setglobal(L, "EconScalar");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g12_pol_read_scalar, "read_polity"); lua_setfield(L, -2, "read_polity");
    lua_pushcfunction(L, g12_pol_step_scalar, "step_polity"); lua_setfield(L, -2, "step_polity");
    lua_setglobal(L, "PolityScalar");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g12_liv_read_hab_scalar, "read_habitat"); lua_setfield(L, -2, "read_habitat");
    lua_pushcfunction(L, g12_liv_step_hab_scalar, "step_habitat"); lua_setfield(L, -2, "step_habitat");
    lua_setglobal(L, "LivingScalar");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g12_fld_step_scalar, "sample_and_inject"); lua_setfield(L, -2, "sample_and_inject");
    lua_setglobal(L, "FieldScalar");

    // Arm B v5.5 fastcall/batch tables (matching Builtins.cpp slots 202..213!)
    lua_createtable(L, 0, 4);
    lua_pushcfunction(L, g12_social_read_citizens_fb, "read_citizens_batch"); lua_setfield(L, -2, "read_citizens_batch");
    lua_pushcfunction(L, g12_social_read_edges_fb, "read_edges_batch");       lua_setfield(L, -2, "read_edges_batch");
    lua_pushcfunction(L, g12_social_submit_batch_fb, "submit_batch");         lua_setfield(L, -2, "submit_batch");
    lua_pushcfunction(L, g12_social_lookup_disclosure_ct, "lookup_disclosure_ct"); lua_setfield(L, -2, "lookup_disclosure_ct");
    lua_setglobal(L, "Social");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g12_econ_read_markets_fb, "read_markets_batch");    lua_setfield(L, -2, "read_markets_batch");
    lua_pushcfunction(L, g12_econ_submit_orders_fb, "submit_orders_batch");  lua_setfield(L, -2, "submit_orders_batch");
    lua_setglobal(L, "Economy");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g12_pol_read_batch_fb, "read_polities_batch"); lua_setfield(L, -2, "read_polities_batch");
    lua_setglobal(L, "Politics");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g12_liv_read_habitats_fb, "read_habitats_batch"); lua_setfield(L, -2, "read_habitats_batch");
    lua_setglobal(L, "Living");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g12_fld_sample_batch_fb, "sample_batch"); lua_setfield(L, -2, "sample_batch");
    lua_setglobal(L, "Fields");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g12_jobs_dispatch_living_fb, "dispatch_living_batch"); lua_setfield(L, -2, "dispatch_living_batch");
    lua_setglobal(L, "Jobs");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g12_step_all_tables, "step_all_tables"); lua_setfield(L, -2, "step_all_tables");
    lua_setglobal(L, "Gate12");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g12_world_time_skip_checked, "time_skip_checked"); lua_setfield(L, -2, "time_skip_checked");
    lua_setglobal(L, "World");

    // Pre-allocate Arm A entity table arrays (0 steady GC allocs)
    auto make_tbl_arr = [&](uint32_t n, const char* key) -> int {
        lua_createtable(L, int(n), 0);
        for (uint32_t i = 0; i < n; ++i)
        {
            lua_createtable(L, 0, 1);
            lua_pushnumber(L, 0.0);
            lua_setfield(L, -2, key);
            lua_rawseti(L, -2, int(i + 1));
        }
        int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };
    const int cits_ref  = make_tbl_arr(LivingWorldBatchHost::kNumCitizens, "needs");
    const int edges_ref = make_tbl_arr(LivingWorldBatchHost::kNumCitizens, "aff");
    const int mkts_ref  = make_tbl_arr(LivingWorldBatchHost::kNumMarkets,  "price");
    const int pols_ref  = make_tbl_arr(LivingWorldBatchHost::kNumPolities, "strain");
    const int habs_ref  = make_tbl_arr(LivingWorldBatchHost::kNumHabitats, "bio");
    const int flds_ref  = make_tbl_arr(LivingWorldBatchHost::kNumFields,   "val");

    // Pre-allocate Arm B zero-alloc wire buffers
    auto make_buf = [&](size_t bytes, uint8_t** raw = nullptr) -> int {
        void* p = lua_newbuffer(L, bytes);
        std::memset(p, 0, bytes);
        if (raw)
            *raw = static_cast<uint8_t*>(p);
        int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };
    uint8_t *ids_raw = nullptr, *cit_raw = nullptr, *edge_raw = nullptr, *mkey_raw = nullptr, *mkt_raw = nullptr, *pid_raw = nullptr;
    uint8_t *pol_raw = nullptr, *hzn_raw = nullptr, *hab_raw = nullptr, *fld_raw = nullptr;
    const int ids_buf_ref  = make_buf(LivingWorldBatchHost::kNumCitizens * 8, &ids_raw);
    const int cit_buf_ref  = make_buf(LivingWorldBatchHost::kNumCitizens * sizeof(CitizenState48), &cit_raw);
    const int edge_buf_ref = make_buf(LivingWorldBatchHost::kNumCitizens * sizeof(SocialEdge32), &edge_raw);
    const int mkey_buf_ref = make_buf(LivingWorldBatchHost::kNumMarkets  * 4, &mkey_raw);
    const int mkt_buf_ref  = make_buf(LivingWorldBatchHost::kNumMarkets  * sizeof(MarketRow32), &mkt_raw);
    const int pid_buf_ref  = make_buf(LivingWorldBatchHost::kNumPolities * 8, &pid_raw);
    const int pol_buf_ref  = make_buf(LivingWorldBatchHost::kNumPolities * sizeof(PolityState48), &pol_raw);
    const int hzn_buf_ref  = make_buf(LivingWorldBatchHost::kNumHabitats * 8, &hzn_raw);
    const int hab_buf_ref  = make_buf(LivingWorldBatchHost::kNumHabitats * sizeof(HabitatRow32), &hab_raw);
    const int fld_buf_ref  = make_buf(LivingWorldBatchHost::kNumFields   * sizeof(FieldSample32), &fld_raw);
    uint8_t *unif_raw = nullptr, *outc_raw = nullptr;
    const int unif_buf_ref = make_buf(16, &unif_raw);
    const int outc_buf_ref = make_buf(736 * sizeof(LivingCmd32), &outc_raw);

    // Row i asks for entry perm(i, n): a fixed permutation, so a read that ignores its ids gives wrong rows.
    constexpr uint32_t kEdgeOwner = 5u;
    auto perm = [](uint32_t i, uint32_t n) noexcept { return (i * 37u + 11u) & (n - 1u); };
    auto fill_ids = [&](uint8_t* dst, uint32_t n, uint8_t kind) {
        for (uint32_t i = 0; i < n; ++i)
        {
            const uint64_t h = pack_handle64(perm(i, n), 1u, kind);
            std::memcpy(dst + size_t(i) * 8u, &h, sizeof(h));
        }
    };
    fill_ids(ids_raw, LivingWorldBatchHost::kNumCitizens, KIND_CITIZEN);
    fill_ids(pid_raw, LivingWorldBatchHost::kNumPolities, KIND_POLITY);
    fill_ids(hzn_raw, LivingWorldBatchHost::kNumHabitats, KIND_ZONE);
    for (uint32_t i = 0; i < LivingWorldBatchHost::kNumMarkets; ++i)
    {
        const uint32_t m = perm(i, LivingWorldBatchHost::kNumMarkets);
        const uint16_t key[2] = {uint16_t(m >> 3), uint16_t(m & 7u)};
        std::memcpy(mkey_raw + size_t(i) * sizeof(key), key, sizeof(key));
    }
    // 1 m off the cell centre, so the nearest-cell lookup is used as well.
    for (uint32_t i = 0; i < LivingWorldBatchHost::kNumFields; ++i)
    {
        const uint32_t f = perm(i, LivingWorldBatchHost::kNumFields);
        FieldSample32 req{};
        req.px = lh.fields[f].px + 1.0f; req.py = lh.fields[f].py; req.pz = lh.fields[f].pz - 1.0f;
        req.channel_mask = 0x0Fu;
        std::memcpy(fld_raw + size_t(i) * sizeof(req), &req, sizeof(req));
    }

    push_handle64_kind(L, TAG_ENTITY, kEdgeOwner, 1u, KIND_CITIZEN);
    const int owner0_ref = lua_ref(L, -1); lua_pop(L, 1);
    push_kernel_handle64(L, pack_kernel_handle64(false, LivingWorldBatchHost::kDistrictSchema, 1u));
    const int k_lw_ref = lua_ref(L, -1); lua_pop(L, 1);

    luaL_sandbox(L);
    luaL_sandboxthread(L);

    lua_CompileOptions copts{};
    copts.optimizationLevel = 2;
    copts.debugLevel = 0;

    // --- 6 Mandatory Negative Controls ---
    // (1) Atomic SO6 batch rejection: mixed 2-command batch [LW_OP_NEED_DELTA, 0x8001] (count=2)
    //     MUST reject the entire batch with ZERO mutations and ZERO fastcall-fallback double-apply!
    bool so6_batch_rejected = false;
    {
        lh.init_scene();
        const uint64_t digest_before = lh.full_state_digest();
        const uint64_t rej_before = lh.cmds_rejected;
        const char* src_so6 =
            "return function()\n"
            "  local b = buffer.create(64)\n"
            "  -- cmd 0: valid LW_OP_NEED_DELTA (+25) on citizen 0\n"
            "  buffer.writeu16(b, 0, 1)\n"
            "  buffer.writeu32(b, 12, 0xC0000001)\n"
            "  buffer.writei32(b, 24, 25)\n"
            "  -- cmd 1: SO6-sealed op = 0x8001\n"
            "  buffer.writeu16(b, 32, 0x8001)\n"
            "  return Social.submit_batch(b, 2)\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src_so6, std::strlen(src_so6), &copts, &sz);
        CHECK(bc && luau_load(L, "=neg_so6", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
        const char* err = lua_tostring(L, -1);
        so6_batch_rejected = (err != nullptr && std::strcmp(err, "so6_denied") == 0 &&
                              lh.cmds_rejected == rej_before + 1 && lh.full_state_digest() == digest_before);
        lua_pop(L, 1);
    }
    CHECK(so6_batch_rejected);

    // (1b) A damaged request that a fastcall declines gets its code from the C function and changes nothing.
    {
        lh.init_scene();
        const uint64_t digest_before = lh.full_state_digest();
        const uint64_t rej_before = lh.cmds_rejected;
        const char* src_bad =
            "return function(k)\n"
            "  local b = buffer.create(64)\n"
            "  local e1 = Economy.submit_orders_batch(b, 2)\n" // no trader
            "  local r2, e2 = Jobs.dispatch_living_batch(k, buffer.create(11), buffer.create(32), 1)\n"
            "  local r3, e3 = Jobs.dispatch_living_batch(k, buffer.create(12), buffer.create(31), 1)\n"
            "  local r4 = not pcall(function() return Fields.sample_batch(b, 2) end)\n" // channel mask 0
            "  local r5 = not pcall(function() return Economy.read_markets_batch(b, b, 2) end)\n"
            "  return e1 == 'invalid_arg' and r2 == 0 and e2 == 'invalid_arg' and r3 == 0 and e3 == 'invalid_arg'\n"
            "    and r4 and r5\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src_bad, std::strlen(src_bad), &copts, &sz);
        CHECK(bc && luau_load(L, "=neg_bad", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        lua_getref(L, k_lw_ref);
        CHECK(lua_pcall(L, 1, 1, 0) == LUA_OK && lua_toboolean(L, -1));
        lua_pop(L, 1);
        CHECK(lh.cmds_rejected == rej_before + 5 && lh.full_state_digest() == digest_before);
    }

    // (2) DisclosureMapV2 constant-time isolation (undisclosed -> nil with exact 4 probes, disclosed -> val with exact 4 probes)
    bool disclosure_isolated = false;
    {
        const uint64_t good_tok = pack_fact_token64(100u, 1u, KIND_FACT);
        const uint64_t bad_tok  = pack_fact_token64(999u, 7u, KIND_FACT);
        const char* src_disc =
            "return function(good_f, bad_f)\n"
            "  local gv, gp = Social.lookup_disclosure_ct(good_f)\n"
            "  local bv, bp = Social.lookup_disclosure_ct(bad_f)\n"
            "  return gv == 0xD15C0001 and bv == nil and gp == 4 and bp == 4\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src_disc, std::strlen(src_disc), &copts, &sz);
        CHECK(bc && luau_load(L, "=neg_disc", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(good_tok)), TAG_FACT);
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(bad_tok)), TAG_FACT);
        CHECK(lua_pcall(L, 2, 1, 0) == LUA_OK);
        disclosure_isolated = (lua_toboolean(L, -1) != 0);
        lua_pop(L, 1);
    }
    CHECK(disclosure_isolated);

    // (3) Missing grant raises SAP005 on Politics.read_polities_batch & Economy.submit_orders_batch
    bool grant_denial_ok = true;
    {
        auto check_grant_err = [&](const char* src, int buf1, int buf2, int nargs) -> bool {
            size_t sz = 0;
            char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
            CHECK(bc && luau_load(L, "=neg_grant", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
            free(bc);
            lua_getref(L, buf1);
            if (nargs >= 2) lua_getref(L, buf2);
            const int st = lua_pcall(L, nargs, 1, 0);
            if (st == LUA_OK) { lua_pop(L, 1); return false; }
            const char* err = lua_tostring(L, -1);
            const bool ok = (err != nullptr && std::strstr(err, "SAP005") != nullptr);
            lua_pop(L, 1);
            return ok;
        };
        lh.grant_mask = kGrantAll & ~kGrantSimPolitics;
        grant_denial_ok &= check_grant_err("return function(a, b) return Politics.read_polities_batch(a, b, 32) end", pid_buf_ref, pol_buf_ref, 2);
        lh.grant_mask = kGrantAll & ~kGrantSimEconomy;
        grant_denial_ok &= check_grant_err("return function(a) return Economy.submit_orders_batch(a, 1) end", outc_buf_ref, 0, 1);
        for (uint64_t missing : {kGrantSimSocial, kGrantSimFlow})
        {
            lh.grant_mask = kGrantAll & ~missing;
            grant_denial_ok &= check_grant_err("return function(k, o) return Jobs.dispatch_living_batch(k, buffer.create(12), o, 1) end", k_lw_ref, outc_buf_ref, 2);
        }
        lh.grant_mask = kGrantAll;
    }
    CHECK(grant_denial_ok);

    // (4) complete_input_barrier enforced on World.time_skip_checked when confirmed_tick == false
    bool barrier_enforced = false;
    {
        lh.init_scene();
        lh.confirmed_tick = false;
        const uint32_t day_before = lh.cal_day;
        const char* src_bar = "return function() return World.time_skip_checked(7, 'analytical_exact') end";
        size_t sz = 0;
        char* bc = luau_compile(src_bar, std::strlen(src_bar), &copts, &sz);
        CHECK(bc && luau_load(L, "=neg_bar", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        lua_pushvalue(L, -1);
        CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
        const char* err = lua_tostring(L, -1);
        const bool denied_ok = (err != nullptr && std::strcmp(err, "unconfirmed_tick") == 0 && lh.cal_day == day_before);
        lua_pop(L, 1);
        lh.confirmed_tick = true;
        CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
        const bool confirmed_ok = (lua_isnil(L, -1) && lh.cal_day == day_before + 7u);
        lua_pop(L, 1);
        barrier_enforced = denied_ok && confirmed_ok;
    }
    CHECK(barrier_enforced);

    // (5) A buffer that is too short for `count` rows: the fastcall declines, and the C function that then runs
    // refuses the call without a write past the end.
    bool short_buffer_rejected = true;
    {
        const char* src =
            "return function(owner)\n"
            "  local ids, keys, out = buffer.create(32), buffer.create(16), buffer.create(100)\n"
            "  buffer.fill(out, 0, 0xEE)\n"
            // A read returns a number, so a bad count raises the script argument error.
            "  local ok = not pcall(function() return Social.read_citizens_batch(ids, out, 4) end)\n"
            "    and not pcall(function() return Social.read_citizens_batch(ids, out, 5) end)\n"
            "    and not pcall(function() return Social.read_citizens_batch(ids, out, -1) end)\n"
            "    and not pcall(function() return Social.read_edges_batch(owner, out, 4) end)\n"
            "    and not pcall(function() return Economy.read_markets_batch(keys, out, 4) end)\n"
            "    and not pcall(function() return Politics.read_polities_batch(ids, out, 4) end)\n"
            "  for i = 0, 99 do ok = ok and buffer.readu8(out, i) == 0xEE end\n"
            // One row above max_rows of the IDL, with buffers that are long enough. The two submit calls name the cap,
            // and read_edges_batch takes a max_edges argument, which has no cap.
            "  local bids, bkeys, bout = buffer.create(1025 * 8), buffer.create(1025 * 4), buffer.create(1025 * 48)\n"
            "  for i = 0, 1024 do buffer.writeu32(bout, i * 32 + 12, 1) end\n"
            "  ok = ok and not pcall(function() return Fields.sample_batch(bout, 1025) end)\n"
            "    and not pcall(function() return Social.read_citizens_batch(bids, bout, 1025) end)\n"
            "    and not pcall(function() return Economy.read_markets_batch(bkeys, bout, 1025) end)\n"
            "    and not pcall(function() return Politics.read_polities_batch(bids, bout, 1025) end)\n"
            "    and not pcall(function() return Living.read_habitats_batch(bids, bout, 1025) end)\n"
            "    and type(Social.read_edges_batch(owner, bout, 1025)) == 'number'\n"
            "  for i = 0, 512 do\n" // valid LW_OP_NEED_DELTA rows of citizen 0
            "    buffer.fill(bout, i * 32, 0, 32)\n"
            "    buffer.writeu16(bout, i * 32, 1)\n"
            "    buffer.writeu32(bout, i * 32 + 12, 0xC0000001)\n"
            "  end\n"
            "  ok = ok and Social.submit_batch(bout, 512) == nil\n"
            "    and Social.submit_batch(bout, 513) == 'batch_overflow'\n"
            "    and Economy.submit_orders_batch(bout, 513) == 'batch_overflow'\n"
            "  return ok\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
        CHECK(bc && luau_load(L, "=neg_short", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        push_handle64_kind(L, TAG_ENTITY, 5u, 1u, KIND_CITIZEN);
        CHECK(lua_pcall(L, 1, 1, 0) == LUA_OK);
        short_buffer_rejected = lua_toboolean(L, -1) != 0;
        lua_pop(L, 1);
    }
    CHECK(short_buffer_rejected);

    // (6) A dispatch with max_cmds <= 0 gives (0, "invalid_arg") and changes nothing, for every number of results
    // that the caller reads. An accepted one gives (rows, nil) through the fastcall, also with two results.
    bool zero_max_cmds_rejected = true;
    {
        lh.init_scene();
        lh.step_citizen_lane(0, 25);
        lh.step_citizen_lane(1, 25);
        const uint64_t digest_before = lh.full_state_digest();
        const uint64_t rej_before = lh.cmds_rejected;
        const char* src_zero =
            "return function(k, u, o)\n"
            "  local ok = true\n"
            "  for _, n in {0, -1} do\n"
            "    local one = Jobs.dispatch_living_batch(k, u, o, n)\n"
            "    local rows, code = Jobs.dispatch_living_batch(k, u, o, n)\n"
            "    local all = {Jobs.dispatch_living_batch(k, u, o, n)}\n"
            "    ok = ok and one == 0 and rows == 0 and code == 'invalid_arg' and #all == 2 and all[2] == code\n"
            "    Jobs.dispatch_living_batch(k, u, o, n)\n"
            "  end\n"
            "  return ok\n"
            "end\n";
        const char* src_two =
            "return function(k, u, o)\n"
            "  buffer.fill(o, 0, 0xAB)\n"
            "  buffer.writef32(u, 0, 1/60)\n"
            "  buffer.writei32(u, 4, 1000)\n"
            "  if pcall(function() return Gate12.step_all_tables(k, u, o, 2) end) then return false end\n"
            "  if pcall(function() local n = Jobs.dispatch_living_batch(1) return n end) then return false end\n"
            "  if buffer.readu32(o, 0) ~= 0xABABABAB then return false end\n"
            "  local n, err = Jobs.dispatch_living_batch(k, u, o, 1)\n"
            "  if n ~= 0 or err ~= 'batch_overflow' or buffer.readu32(o, 0) ~= 0xABABABAB then return false end\n"
            "  local rows, code = Jobs.dispatch_living_batch(k, u, o, 2)\n"
            "  return rows == 2 and code == nil and select('#', Jobs.dispatch_living_batch(k, u, o, 2)) == 2\n"
            "    and buffer.readu32(o, 8) == 0 and buffer.readu32(o, 40) == 1\n"
            "    and buffer.readu32(o, 44) == 0xC0000001 and buffer.readi32(o, 56) == -48\n"
            "    and buffer.readi32(o, 60) == 1000 and buffer.readu32(o, 64) == 0xABABABAB\n"
            "end\n";
        auto run = [&](const char* src) -> bool {
            size_t sz = 0;
            char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
            CHECK(bc && luau_load(L, "=neg_zero", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
            free(bc);
            lua_getref(L, k_lw_ref); lua_getref(L, unif_buf_ref); lua_getref(L, outc_buf_ref);
            CHECK(lua_pcall(L, 3, 1, 0) == LUA_OK);
            const bool ok = lua_toboolean(L, -1) != 0;
            lua_pop(L, 1);
            return ok;
        };
        zero_max_cmds_rejected = run(src_zero) && lh.fastcall_hits == 0u && lh.cmds_rejected == rej_before + 8u &&
                                 lh.full_state_digest() == digest_before;
        zero_max_cmds_rejected &= run(src_two) && lh.fastcall_hits == 2u && lh.full_state_digest() == digest_before;
        lh.init_scene();
    }
    CHECK(zero_max_cmds_rejected);

    // --- Arm A (896 scalar FFI/tick) vs Arm B (7 fastcall FFI/tick = 99.22% FFI reduction!) ---
    const char* src_v54_scalar =
        "return function(cits, edges, mkts, pols, habs, flds, phase)\n"
        "  local acc = 0\n"
        "  for i = 0, 255 do\n"
        "    acc += SocialScalar.step_citizen(cits[i + 1], i, phase)\n"
        "    acc += SocialScalar.step_edge(edges[i + 1], i, phase)\n"
        "  end\n"
        "  for i = 0, 63 do\n"
        "    acc += EconScalar.read_market(mkts[i + 1], i) * 0.0001\n"
        "    acc += EconScalar.submit_order(mkts[i + 1], i) * 0.0001\n"
        "  end\n"
        "  for i = 0, 31 do\n"
        "    acc += PolityScalar.read_polity(pols[i + 1], i)\n"
        "    acc += PolityScalar.step_polity(pols[i + 1], i, phase)\n"
        "  end\n"
        "  for i = 0, 63 do\n"
        "    acc += LivingScalar.read_habitat(habs[i + 1], i) * 0.0001\n"
        "    acc += LivingScalar.step_habitat(habs[i + 1], i, phase) * 0.0001\n"
        "    acc += FieldScalar.sample_and_inject(flds[i + 1], i, phase)\n"
        "  end\n"
        "  return acc\n"
        "end\n";

    const char* src_v55_batch =
        "return function(ids_b, cit_b, owner0, edge_b, mkey_b, mkt_b, pid_b, pol_b, hzn_b, hab_b, fld_b, phase)\n"
        "  local nc = Social.read_citizens_batch(ids_b, cit_b, 256)\n"
        "  local ne = Social.read_edges_batch(owner0, edge_b, 256)\n"
        "  local nm = Economy.read_markets_batch(mkey_b, mkt_b, 64)\n"
        "  local np = Politics.read_polities_batch(pid_b, pol_b, 32)\n"
        "  local nh = Living.read_habitats_batch(hzn_b, hab_b, 64)\n"
        "  local nf = Fields.sample_batch(fld_b, 64)\n"
        "  local ops = Gate12.step_all_tables(phase)\n"
        "  return nc + ne + nm + np + nh + nf + ops + buffer.readi32(mkt_b, 0) * 0.0001\n"
        "end\n";

    size_t sz_a = 0, sz_b = 0;
    char* bc_a = luau_compile(src_v54_scalar, std::strlen(src_v54_scalar), &copts, &sz_a);
    char* bc_b = luau_compile(src_v55_batch, std::strlen(src_v55_batch), &copts, &sz_b);
    CHECK(bc_a && luau_load(L, "=lw_v54", bc_a, sz_a, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    const int ref_a = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(bc_b && luau_load(L, "=lw_v55", bc_b, sz_b, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    const int ref_b = lua_ref(L, -1); lua_pop(L, 1);
    free(bc_a); free(bc_b);

    auto invoke_arm_a = [&](int32_t phase) -> double {
        lua_getref(L, ref_a);
        lua_getref(L, cits_ref);
        lua_getref(L, edges_ref);
        lua_getref(L, mkts_ref);
        lua_getref(L, pols_ref);
        lua_getref(L, habs_ref);
        lua_getref(L, flds_ref);
        lua_pushinteger(L, phase);
        CHECK(lua_pcall(L, 7, 1, 0) == LUA_OK);
        const double v = lua_tonumber(L, -1);
        lua_pop(L, 1);
        return v;
    };

    auto invoke_arm_b = [&](int32_t phase) -> double {
        lua_getref(L, ref_b);
        lua_getref(L, ids_buf_ref);
        lua_getref(L, cit_buf_ref);
        lua_getref(L, owner0_ref);
        lua_getref(L, edge_buf_ref);
        lua_getref(L, mkey_buf_ref);
        lua_getref(L, mkt_buf_ref);
        lua_getref(L, pid_buf_ref);
        lua_getref(L, pol_buf_ref);
        lua_getref(L, hzn_buf_ref);
        lua_getref(L, hab_buf_ref);
        lua_getref(L, fld_buf_ref);
        lua_pushinteger(L, phase);
        CHECK(lua_pcall(L, 12, 1, 0) == LUA_OK);
        const double v = lua_tonumber(L, -1);
        lua_pop(L, 1);
        return v;
    };

    // Pre-timing bit-exact differential oracle!
    lh.init_scene();
    (void)invoke_arm_a(2);
    const uint64_t digest_a = lh.state_digest();
    const uint64_t full_a = lh.full_state_digest();
    const uint64_t ffi_a = lh.scalar_calls;
    CHECK(ffi_a == 896);

    // Arm A: every table holds the value of its own row.
    bool rows_match_ids = true;
    auto table_matches = [&](int ref, const char* key, uint32_t n, auto&& want) {
        lua_getref(L, ref);
        for (uint32_t i = 0; i < n; ++i)
        {
            lua_rawgeti(L, -1, int(i + 1));
            lua_getfield(L, -1, key);
            rows_match_ids &= lua_tonumber(L, -1) == double(want(i));
            lua_pop(L, 2);
        }
        lua_pop(L, 1);
    };
    table_matches(mkts_ref, "price", LivingWorldBatchHost::kNumMarkets, [&](uint32_t i) { return lh.markets[i].price_q16; });
    table_matches(pols_ref, "strain", LivingWorldBatchHost::kNumPolities, [&](uint32_t i) { return lh.polities[i].strain_i16; });
    table_matches(habs_ref, "bio", LivingWorldBatchHost::kNumHabitats, [&](uint32_t i) { return lh.habitats[i].biomass_q16; });

    // Arm B: the reads come before the kernel, so row i is the start state of the entry that id i names.
    lh.init_scene();
    const auto start = std::make_unique<LivingWorldBatchHost>(lh);
    (void)invoke_arm_b(2);
    const uint64_t digest_b = lh.state_digest();
    const uint64_t full_b = lh.full_state_digest();
    const uint64_t ffi_b = lh.fastcall_hits;
    CHECK(ffi_b == 7);
    CHECK(digest_a == digest_b && full_a == full_b);
    auto row_is = [&](const uint8_t* rows, uint32_t i, const auto& want) {
        rows_match_ids &= std::memcmp(rows + size_t(i) * sizeof(want), &want, sizeof(want)) == 0;
    };
    for (uint32_t i = 0; i < LivingWorldBatchHost::kNumCitizens; ++i)
    {
        row_is(cit_raw, i, start->citizens[perm(i, LivingWorldBatchHost::kNumCitizens)]);
        row_is(edge_raw, i, start->edges[(kEdgeOwner + i) & (LivingWorldBatchHost::kNumCitizens - 1u)]);
    }
    for (uint32_t i = 0; i < LivingWorldBatchHost::kNumMarkets; ++i)
        row_is(mkt_raw, i, start->markets[perm(i, LivingWorldBatchHost::kNumMarkets)]);
    for (uint32_t i = 0; i < LivingWorldBatchHost::kNumPolities; ++i)
        row_is(pol_raw, i, start->polities[perm(i, LivingWorldBatchHost::kNumPolities)]);
    for (uint32_t i = 0; i < LivingWorldBatchHost::kNumHabitats; ++i)
        row_is(hab_raw, i, start->habitats[perm(i, LivingWorldBatchHost::kNumHabitats)]);
    for (uint32_t i = 0; i < LivingWorldBatchHost::kNumFields; ++i)
    {
        FieldSample32 row{};
        std::memcpy(&row, fld_raw + size_t(i) * sizeof(row), sizeof(row));
        const FieldSample32& cell = start->fields[perm(i, LivingWorldBatchHost::kNumFields)];
        rows_match_ids &= row.channel_mask == cell.channel_mask && std::memcmp(row.vals, cell.vals, sizeof(row.vals)) == 0;
    }
    CHECK(rows_match_ids);

    constexpr int Reps = 50;
    size_t hook_onalloc = 0;
    uint64_t total_fc_hits = 0;

    auto run_v54 = [&]() -> double {
        lh.init_scene();
        double acc = 0.0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            acc += invoke_arm_a(r & 3);
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    auto run_v55 = [&]() -> double {
        lh.init_scene();
        double acc = 0.0;
        slab.begin_hook();
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            acc += invoke_arm_b(r & 3);
        const uint64_t dt = thread_cpu_ns() - t0;
        slab.end_hook();
        hook_onalloc += slab.hook_onallocate_events;
        total_fc_hits += lh.fastcall_hits;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    double v54_us = 0.0, v55_us = 0.0, pct = 0.0;
    measure_paired(run_v54, run_v55, v54_us, v55_us, pct);
    CHECK(hook_onalloc == 0 && total_fc_hits >= 350);

    // Independent public API comparison, one fastcall on each arm. Given the same
    // citizens in slot order, project exactly the same ordered LivingCmd32 records.
    // The Luau reference reads a complete snapshot, counts before publishing, then
    // copies each live Handle64. The native kernel uses four selection words.
    lh.init_scene();
    for (uint32_t i = 0; i < LivingWorldBatchHost::kNumCitizens; ++i)
    {
        if (i % 4u == 0u) lh.step_citizen_lane(i, 60);
        std::memcpy(ids_raw + i * 8u, &lh.citizens[i].citizen, 8u);
    }
    const uint64_t opening = lh.full_state_digest();
    const auto compile_district = [&](const char* src) {
        size_t size = 0;
        char* bc = luau_compile(src, std::strlen(src), &copts, &size);
        CHECK(bc && luau_load(L, "=district", bc, size, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        std::free(bc);
        const int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };
    const int snapshot = compile_district(R"(
        return function(ids, citizens, kernel, uniforms, out, limit)
            local n = Social.read_citizens_batch(ids, citizens, 256)
            local price = buffer.readi32(uniforms, 4)
            local count = 0
            for i = 0, n - 1 do
                local off = i * 48
                if buffer.readu8(citizens, off + 8) > 200 and buffer.readi32(citizens, off + 12) >= price then
                    count += 1
                end
            end
            if count > limit then return 0, "batch_overflow" end
            local dst = 0
            for i = 0, n - 1 do
                local off = i * 48
                if buffer.readu8(citizens, off + 8) > 200 and buffer.readi32(citizens, off + 12) >= price then
                    buffer.writeu32(out, dst, 1)
                    buffer.writeu32(out, dst + 4, 0)
                    buffer.copy(out, dst + 8, citizens, off, 8)
                    buffer.writeu32(out, dst + 16, 0)
                    buffer.writeu32(out, dst + 20, 0)
                    buffer.writei32(out, dst + 24, -48)
                    buffer.writei32(out, dst + 28, price)
                    dst += 32
                end
            end
            return count, nil
        end
    )");
    const int select = compile_district(R"(
        return function(ids, citizens, kernel, uniforms, out, limit)
            return Jobs.dispatch_living_batch(kernel, uniforms, out, limit)
        end
    )");
    const auto district = [&](int ref, int limit, bool overflow) {
        lua_getref(L, ref);
        lua_getref(L, ids_buf_ref);
        lua_getref(L, cit_buf_ref);
        lua_getref(L, k_lw_ref);
        lua_getref(L, unif_buf_ref);
        lua_getref(L, outc_buf_ref);
        lua_pushinteger(L, limit);
        CHECK(lua_pcall(L, 6, 2, 0) == LUA_OK);
        const int rows = lua_tointeger(L, -2);
        CHECK(overflow ? lua_isstring(L, -1) && std::strcmp(lua_tostring(L, -1), "batch_overflow") == 0 : lua_isnil(L, -1));
        lua_pop(L, 2);
        return rows;
    };
    std::array<uint8_t, 65 * sizeof(LivingCmd32)> oracle{};
    uint64_t district_digest = 14695981039346656037ULL;
    const auto compare = [&](int32_t price, int limit, int rows, bool overflow) {
        std::memcpy(unif_raw + 4, &price, sizeof(price));
        std::memset(outc_raw, 0xBC, oracle.size());
        CHECK(district(snapshot, limit, overflow) == rows);
        std::memcpy(oracle.data(), outc_raw, oracle.size());
        std::memset(outc_raw, 0xBC, oracle.size());
        CHECK(district(select, limit, overflow) == rows);
        CHECK(std::memcmp(oracle.data(), outc_raw, oracle.size()) == 0);
        for (size_t i = 0; i < oracle.size(); ++i)
        {
            if (i >= size_t(rows) * sizeof(LivingCmd32)) CHECK(oracle[i] == 0xBC);
            district_digest = (district_digest ^ oracle[i]) * 1099511628211ULL;
        }
    };
    compare(INT32_MAX, 64, 0, false);
    compare(0, 64, 64, false);
    compare(4200, 31, 0, true);
    compare(4200, 32, 32, false); // wealth is 1000 + 25*i, so the first winner is slot 128
    const auto time_district = [&](int ref) {
        constexpr int calls = 128;
        const auto hits = lh.fastcall_hits;
        slab.begin_hook();
        const auto t0 = thread_cpu_ns();
        for (int i = 0; i < calls; ++i) CHECK(district(ref, 32, false) == 32);
        const auto elapsed = thread_cpu_ns() - t0;
        slab.end_hook();
        CHECK(slab.hook_onallocate_events == 0 && lh.fastcall_hits == hits + calls);
        CHECK(lh.full_state_digest() == opening && std::memcmp(oracle.data(), outc_raw, oracle.size()) == 0);
        return double(elapsed) / (1000.0 * calls);
    };
    double snapshot_us, kernel_us, district_pct;
    measure_paired([&] { return time_district(snapshot); }, [&] { return time_district(select); },
                   snapshot_us, kernel_us, district_pct);
    lua_close(L);

    const double ffi_saved = 100.0 * double(ffi_a - ffi_b) / double(ffi_a);
    return {v54_us, v55_us, pct, ffi_a, ffi_b, ffi_saved, hook_onalloc, total_fc_hits,
            (digest_a == digest_b), digest_b, so6_batch_rejected, disclosure_isolated,
            grant_denial_ok, barrier_enforced, rows_match_ids, short_buffer_rejected, zero_max_cmds_rejected,
            district_digest, snapshot_us, kernel_us, district_pct};
}

// ============================================================================
// Gate 13: SapphireHostApi v5.6 Pillar 05 (UI Springs + Audio Voices +
//          .sloc v3.1 Format + AccessKit A11y + Debug Traces + Co-op Peers)
//   - Arm A (v5.5 scalar): 128 UI + 64 Audio + 64 Loc + 64 A11y + 64 Debug +
//     16 Coop = 400 scalar FFI calls/tick (pre-allocated tables, 0 steady GC)
//   - Arm B (v5.6 fastcall batch): 6 LBF fastcalls (238, 240, 242, 243, 244, 214)
//     = 98.50% FFI cut, 0 GC allocs, 0 FMA, bit-exact FNV-1a!
//   - 4/4 Mandatory Negative Controls:
//     (1) a11y_st8_and_consent_enforced (atomic 0x8000 reject + one-way ST8 ratchet)
//     (2) is_dev_studio_stripped (is_dev=false -> SAP007, missing grant -> SAP005)
//     (3) grant_and_g2_isolation_ok (4 missing grants -> SAP005; RTT/loss -> 0 Coop drift)
//     (4) coop_save_barrier_enforced (3 mutators refuse with "unconfirmed_tick" until the tick is confirmed)
// ============================================================================
struct Pillar5GateResult
{
    double v55_us;
    double v56_us;
    double saved_pct;
    uint64_t v55_ffi;
    uint64_t v56_ffi;
    double ffi_saved_pct;
    size_t v5_hook_onallocate;
    uint64_t vm_fastcall_hits;
    bool state_digest_equal;
    uint64_t state_digest;
    bool a11y_st8_and_consent_enforced;
    bool is_dev_studio_stripped;
    bool grant_and_g2_isolation_ok;
    bool coop_save_barrier_enforced;
};

static inline Pillar5BatchHost& g13_host(lua_State* L) noexcept
{
    return *static_cast<Pillar5BatchHost*>(lua_callbacks(L)->userdata);
}

static inline void g13_require_grant(lua_State* L, uint64_t req, const char* dom)
{
    if (!check_grant_branchless(g13_host(L).grant_mask, req))
        luaL_error(L, "SAP005: missing capability grant for %s", dom);
}

// --- Arm A scalar C functions (400 FFI/tick, honest per-call parameter marshalling) ---
static int g13_ui_step_scalar(lua_State* L)
{
    g13_require_grant(L, kGrantStageUi, "Stage.ui");
    auto& ph = g13_host(L);
    ++ph.scalar_calls;
    UiSpringCmd32 cmd{};
    cmd.widget_id = luaL_checkunsigned(L, 2);
    cmd.prop_id = static_cast<uint16_t>(cmd.widget_id & 3u);
    cmd.flags = 2u;
    cmd.target = canon_f32(static_cast<float>(luaL_checknumber(L, 3)));
    cmd.vel_impulse = canon_f32(static_cast<float>(luaL_checknumber(L, 4)));
    cmd.stiffness = canon_f32(static_cast<float>(luaL_checknumber(L, 5)));
    cmd.damping = canon_f32(static_cast<float>(luaL_checknumber(L, 6)));
    cmd.mass = 1.0f;
    cmd.preset_id = 0u;
    const float pos = ph.step_ui_spring_lane(cmd);
    lua_pushnumber(L, canon_f64(double(pos)));
    lua_setfield(L, 1, "pos");
    lua_pushnumber(L, canon_f64(double(pos)));
    return 1;
}

static int g13_audio_update_scalar(lua_State* L)
{
    g13_require_grant(L, kGrantStageAudio, "Stage.audio");
    auto& ph = g13_host(L);
    ++ph.scalar_calls;
    const uint32_t i = luaL_checkunsigned(L, 2);
    AudioCmd32 cmd{};
    cmd.op = (i & 3u) == 0u ? AUD_OP_PORTAL_OCCL : AUD_OP_POS_VEL;
    cmd.asset_or_bus_id = i & 7u;
    cmd.handle_or_ent_h64 = pack_handle64(i, 1u, KIND_AUDIO);
    cmd.px = canon_f32(static_cast<float>(luaL_checknumber(L, 3)));
    cmd.py = canon_f32(static_cast<float>(luaL_checknumber(L, 4)));
    cmd.pz = canon_f32(static_cast<float>(luaL_checknumber(L, 5)));
    cmd.param_f32 = canon_f32(static_cast<float>(luaL_checknumber(L, 6)));
    const float g = ph.step_audio_lane(cmd);
    lua_pushnumber(L, canon_f64(double(g)));
    lua_setfield(L, 1, "gain");
    lua_pushnumber(L, canon_f64(double(g)));
    return 1;
}

static int g13_loc_format_scalar(lua_State* L)
{
    g13_require_grant(L, kGrantStageLoc, "Stage.loc");
    auto& ph = g13_host(L);
    ++ph.scalar_calls;
    const uint32_t i = luaL_checkunsigned(L, 2);
    const uint32_t loc_id = luaL_checkunsigned(L, 3);
    const int32_t a0 = luaL_checkinteger(L, 4);
    const uint32_t w = ph.step_loc_format_lane(i, loc_id, a0, nullptr, 0u, 32u, 0u);
    lua_pushunsigned(L, w);
    lua_setfield(L, 1, "len");
    lua_pushunsigned(L, w);
    return 1;
}

static int g13_a11y_update_scalar(lua_State* L)
{
    g13_require_grant(L, kGrantStagePlatform, "Stage.platform");
    auto& ph = g13_host(L);
    ++ph.scalar_calls;
    const uint32_t i = luaL_checkunsigned(L, 2);
    A11yNodeCmd32 cmd{};
    cmd.node_id = i;
    cmd.parent_id = i > 0 ? (i - 1u) : 0u;
    cmd.name_loc_id = luaL_checkunsigned(L, 3);
    cmd.role_u16 = static_cast<uint16_t>(i % 13u);
    cmd.state_flags = 1u;
    cmd.x_q13_2 = static_cast<int16_t>(i * 8u);
    cmd.y_q13_2 = static_cast<int16_t>((i & 7u) * 16u);
    cmd.w_q13_2 = 160;
    cmd.h_q13_2 = 40;
    cmd.value_f32 = canon_f32(static_cast<float>(luaL_checknumber(L, 4)));
    cmd.action_mask = 3u;
    const uint32_t lid = ph.step_a11y_node_lane(cmd);
    lua_pushunsigned(L, lid);
    lua_setfield(L, 1, "loc");
    lua_pushunsigned(L, lid);
    return 1;
}

static int g13_debug_push_scalar(lua_State* L)
{
    g13_require_grant(L, kGrantStageDebug, "Stage.debug");
    auto& ph = g13_host(L);
    if (!ph.is_dev)
        luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
    ++ph.scalar_calls;
    const uint32_t i = luaL_checkunsigned(L, 2);
    DebugTraceCmd32 cmd{};
    cmd.op = (i < 16u) ? 4u : 5u;
    cmd.flags = 0u;
    cmd.id_or_fmt = i;
    cmd.x = canon_f32(static_cast<float>(luaL_checknumber(L, 3)));
    cmd.y = canon_f32(static_cast<float>(luaL_checknumber(L, 4)));
    cmd.z = 0.0f;
    float fv = canon_f32(static_cast<float>(luaL_checknumber(L, 5)));
    std::memcpy(&cmd.a0_bits, &fv, sizeof(fv));
    cmd.a1_bits = i;
    cmd.rgba32 = 0xFF00AAFFu;
    const uint32_t hd = ph.step_debug_trace_lane(cmd);
    lua_pushunsigned(L, hd);
    lua_setfield(L, 1, "seq");
    lua_pushunsigned(L, hd);
    return 1;
}

static int g13_coop_read_scalar(lua_State* L)
{
    g13_require_grant(L, kGrantSimCoop, "Coop");
    auto& ph = g13_host(L);
    ++ph.scalar_calls;
    const uint32_t i = luaL_checkunsigned(L, 2) & (Pillar5BatchHost::kNumPeers - 1u);
    const CoopPeerRow32& r = ph.peers[i];
    lua_pushunsigned(L, r.slot_id);
    lua_setfield(L, 1, "slot");
    lua_pushunsigned(L, r.flags);
    lua_setfield(L, 1, "flags");
    lua_pushunsigned(L, r.focal_anchor_id);
    lua_setfield(L, 1, "anchor");
    lua_pushunsigned(L, r.focal_anchor_id);
    return 1;
}

// --- Arm B C fallbacks (handles error/SAP005/SAP007/ST8/SO6 when fastcall returns -1!) ---
static int g13_stage_ui_submit_fb(lua_State* L)
{
    g13_require_grant(L, kGrantStageUi, "Stage.ui");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int count = whole_i32(luaL_checknumber(L, 2));
    if (const char* err = batch_size_error(count, len, sizeof(UiSpringCmd32), 1024))
    {
        lua_pushstring(L, err);
        return 1;
    }
    const char* err = g13_host(L).drain_ui_spring_batch_bytes(raw, uint32_t(count));
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g13_stage_audio_submit_fb(lua_State* L)
{
    g13_require_grant(L, kGrantStageAudio, "Stage.audio");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int count = whole_i32(luaL_checknumber(L, 2));
    if (const char* err = batch_size_error(count, len, sizeof(AudioCmd32), 1024))
    {
        lua_pushstring(L, err);
        return 1;
    }
    const char* err = g13_host(L).drain_audio_batch_bytes(raw, uint32_t(count));
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g13_stage_loc_format_fb(lua_State* L)
{
    g13_require_grant(L, kGrantStageLoc, "Stage.loc");
    size_t rlen = 0, olen = 0;
    auto* reqs = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
    int count = whole_i32(luaL_checknumber(L, 2));
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &olen));
    if (count < 0 || count > 1024 || size_t(count) * sizeof(LocFormatReq32) > rlen)
        luaL_error(L, "Stage.loc.format_batch_buf buffer too small");
    luaL_argcheck(L, Pillar5BatchHost::loc_ranges_ok(reqs, uint32_t(count), olen), 1, "text range outside the buffer or before the end of the last one");
    lua_pushunsigned(L, g13_host(L).format_loc_batch_bytes(reqs, uint32_t(count), out, olen));
    return 1;
}

static int g13_stage_a11y_submit_fb(lua_State* L)
{
    g13_require_grant(L, kGrantStagePlatform, "Stage.platform");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int count = whole_i32(luaL_checknumber(L, 2));
    if (const char* err = batch_size_error(count, len, sizeof(A11yNodeCmd32), 1024))
    {
        lua_pushstring(L, err);
        return 1;
    }
    const char* err = g13_host(L).drain_a11y_nodes_batch_bytes(raw, uint32_t(count));
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g13_stage_debug_submit_fb(lua_State* L)
{
    g13_require_grant(L, kGrantStageDebug, "Stage.debug");
    auto& ph = g13_host(L);
    if (!ph.is_dev)
        luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int count = whole_i32(luaL_checknumber(L, 2));
    if (const char* err = batch_size_error(count, len, sizeof(DebugTraceCmd32), 1024))
    {
        lua_pushstring(L, err);
        return 1;
    }
    const char* err = ph.drain_debug_trace_batch_bytes(raw, uint32_t(count));
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g13_stage_studio_submit_fb(lua_State* L)
{
    g13_require_grant(L, kGrantStageDebug, "Stage.studio");
    auto& ph = g13_host(L);
    if (!ph.is_dev)
        luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &len));
    int count = whole_i32(luaL_checknumber(L, 3));
    if (const char* err = batch_size_error(count, len, sizeof(StudioPatchCmd32), 1024))
    {
        lua_pushstring(L, err);
        return 1;
    }
    const char* err = ph.drain_studio_patch_batch_bytes(raw, uint32_t(count));
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g13_stage_telemetry_fb(lua_State* L)
{
    g13_require_grant(L, kGrantStageSimRead, "Stage.sim_read");
    auto& ph = g13_host(L);
    lua_pushnumber(L, double(ph.local_rtt_ms));
    lua_pushnumber(L, 4.0);
    lua_pushunsigned(L, ph.local_loss_bps);
    lua_pushunsigned(L, 0u);
    lua_pushunsigned(L, 100u);
    lua_pushunsigned(L, Pillar5BatchHost::kNumPeers);
    return 6;
}

static int g13_coop_read_peers_fb(lua_State* L)
{
    g13_require_grant(L, kGrantSimCoop, "Coop");
    size_t len = 0;
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int max_p = luaL_checkinteger(L, 2);
    if (max_p < 0 || size_t(max_p) * sizeof(CoopPeerRow32) > len)
        luaL_error(L, "Coop.read_peers_batch buffer too small");
    lua_pushunsigned(L, g13_host(L).read_peers_batch_bytes(out, uint32_t(max_p)));
    return 1;
}

static int g13_coop_is_confirmed(lua_State* L)
{
    g13_require_grant(L, kGrantSimCoop, "Coop");
    lua_pushboolean(L, g13_host(L).confirmed_tick ? 1 : 0);
    return 1;
}

static int g13_coop_request_vote(lua_State* L)
{
    g13_require_grant(L, kGrantSimCoop, "Coop");
    uint32_t days = luaL_checkunsigned(L, 1);
    const char* err = g13_host(L).try_calendar_vote(days);
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g13_save_checkpoint(lua_State* L)
{
    g13_require_grant(L, kGrantSimSave, "Save");
    const char* err = g13_host(L).try_save_checkpoint();
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g13_ugc_import(lua_State* L)
{
    g13_require_grant(L, kGrantSimUgc, "Ugc");
    const char* err = g13_host(L).try_ugc_import();
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static Pillar5GateResult bench_ui_audio_debug_coop_batch()
{
    SapphireVmSlab slab;
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    CHECK(L);
    SapphireVmSlab::attach_callbacks(L);
    luaL_openlibs(L);
    register_handle64_tags(L);

    Pillar5BatchHost ph;
    ph.init_scene();
    lua_callbacks(L)->userdata = &ph;

    // Arm A scalar tables (400 FFI/tick)
    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_ui_step_scalar, "step_spring"); lua_setfield(L, -2, "step_spring");
    lua_setglobal(L, "UiScalar");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_audio_update_scalar, "update_voice"); lua_setfield(L, -2, "update_voice");
    lua_setglobal(L, "AudioScalar");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_loc_format_scalar, "format_one"); lua_setfield(L, -2, "format_one");
    lua_setglobal(L, "LocScalar");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_a11y_update_scalar, "update_node"); lua_setfield(L, -2, "update_node");
    lua_setglobal(L, "A11yScalar");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_debug_push_scalar, "push_trace"); lua_setfield(L, -2, "push_trace");
    lua_setglobal(L, "DebugScalar");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_coop_read_scalar, "read_peer"); lua_setfield(L, -2, "read_peer");
    lua_setglobal(L, "CoopScalar");

    // Arm B v5.6 fastcall/batch tables (Stage.{ui,audio,loc,a11y,debug,studio,sim_read} + Coop + Save + Ugc)
    lua_createtable(L, 0, 8);
    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_stage_ui_submit_fb, "submit_spring_batch"); lua_setfield(L, -2, "submit_spring_batch");
    lua_setfield(L, -2, "ui");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_stage_audio_submit_fb, "submit_batch"); lua_setfield(L, -2, "submit_batch");
    lua_setfield(L, -2, "audio");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_stage_loc_format_fb, "format_batch_buf"); lua_setfield(L, -2, "format_batch_buf");
    lua_setfield(L, -2, "loc");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_stage_a11y_submit_fb, "submit_nodes_batch"); lua_setfield(L, -2, "submit_nodes_batch");
    lua_setfield(L, -2, "a11y");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_stage_debug_submit_fb, "submit_trace_batch"); lua_setfield(L, -2, "submit_trace_batch");
    lua_setfield(L, -2, "debug");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_stage_studio_submit_fb, "submit_field_patch_batch"); lua_setfield(L, -2, "submit_field_patch_batch");
    lua_setfield(L, -2, "studio");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_stage_telemetry_fb, "coop_net_telemetry_fast"); lua_setfield(L, -2, "coop_net_telemetry_fast");
    lua_setfield(L, -2, "sim_read");
    lua_setglobal(L, "Stage");

    lua_createtable(L, 0, 3);
    lua_pushcfunction(L, g13_coop_read_peers_fb, "read_peers_batch"); lua_setfield(L, -2, "read_peers_batch");
    lua_pushcfunction(L, g13_coop_is_confirmed, "is_confirmed_tick"); lua_setfield(L, -2, "is_confirmed_tick");
    lua_pushcfunction(L, g13_coop_request_vote, "request_calendar_vote"); lua_setfield(L, -2, "request_calendar_vote");
    lua_setglobal(L, "Coop");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_save_checkpoint, "request_checkpoint"); lua_setfield(L, -2, "request_checkpoint");
    lua_setglobal(L, "Save");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g13_ugc_import, "import_blueprint"); lua_setfield(L, -2, "import_blueprint");
    lua_setglobal(L, "Ugc");

    // Pre-allocate Arm A table arrays (0 steady GC allocs)
    auto make_tbl_arr = [&](uint32_t n, const char* key) -> int {
        lua_createtable(L, int(n), 0);
        for (uint32_t i = 0; i < n; ++i)
        {
            lua_createtable(L, 0, 1);
            lua_pushnumber(L, 0.0);
            lua_setfield(L, -2, key);
            lua_rawseti(L, -2, int(i + 1));
        }
        int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };
    const int ui_tbls_ref   = make_tbl_arr(Pillar5BatchHost::kNumUi,    "pos");
    const int aud_tbls_ref  = make_tbl_arr(Pillar5BatchHost::kNumAudio, "gain");
    const int loc_tbls_ref  = make_tbl_arr(Pillar5BatchHost::kNumLoc,   "len");
    const int a11y_tbls_ref = make_tbl_arr(Pillar5BatchHost::kNumA11y,  "loc");
    const int dbg_tbls_ref  = make_tbl_arr(Pillar5BatchHost::kNumDebug, "seq");
    const int peer_tbls_ref = make_tbl_arr(Pillar5BatchHost::kNumPeers, "anchor");

    // Pre-allocate template + working zero-alloc wire buffers (same honest pattern as Gate 9:
    // immutable template buffers + per-frame buffer.copy + dirty-subset overrides -> 6 LBF fastcalls!)
    auto make_buf = [&](size_t bytes, void** out_ptr = nullptr) -> int {
        void* p = lua_newbuffer(L, bytes);
        std::memset(p, 0, bytes);
        if (out_ptr) *out_ptr = p;
        int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };
    void* ui_in_raw = nullptr;   const int ui_in_ref    = make_buf(Pillar5BatchHost::kNumUi    * sizeof(UiSpringCmd32),   &ui_in_raw);
    void* aud_in_raw = nullptr;  const int aud_in_ref   = make_buf(Pillar5BatchHost::kNumAudio * sizeof(AudioCmd32),      &aud_in_raw);
    void* loc_in_raw = nullptr;  const int loc_in_ref   = make_buf(Pillar5BatchHost::kNumLoc   * sizeof(LocFormatReq32),  &loc_in_raw);
    void* a11y_in_raw = nullptr; const int a11y_in_ref  = make_buf(Pillar5BatchHost::kNumA11y  * sizeof(A11yNodeCmd32),   &a11y_in_raw);
    void* dbg_in_raw = nullptr;  const int dbg_in_ref   = make_buf(Pillar5BatchHost::kNumDebug * sizeof(DebugTraceCmd32), &dbg_in_raw);

    const int ui_buf_ref   = make_buf(Pillar5BatchHost::kNumUi    * sizeof(UiSpringCmd32));
    const int aud_buf_ref  = make_buf(Pillar5BatchHost::kNumAudio * sizeof(AudioCmd32));
    const int loc_req_ref  = make_buf(Pillar5BatchHost::kNumLoc   * sizeof(LocFormatReq32));
    const int loc_out_ref  = make_buf(Pillar5BatchHost::kNumLoc   * Pillar5BatchHost::kLocSlotBytes);
    const int a11y_buf_ref = make_buf(Pillar5BatchHost::kNumA11y  * sizeof(A11yNodeCmd32));
    const int dbg_buf_ref  = make_buf(Pillar5BatchHost::kNumDebug * sizeof(DebugTraceCmd32));
    const int peer_buf_ref = make_buf(Pillar5BatchHost::kNumPeers * sizeof(CoopPeerRow32));
    void* st_raw = nullptr; const int st_buf_ref = make_buf(4 * sizeof(StudioPatchCmd32), &st_raw);

    for (uint32_t i = 0; i < Pillar5BatchHost::kNumUi; ++i)
    {
        UiSpringCmd32 cmd{};
        cmd.widget_id = i;
        cmd.prop_id = static_cast<uint16_t>(i & 3u);
        cmd.flags = 2u;
        cmd.target = canon_f32(10.0f + float(i & 15u));
        cmd.vel_impulse = 0.25f;
        cmd.stiffness = 120.0f;
        cmd.damping = 14.0f;
        cmd.mass = 1.0f;
        cmd.preset_id = 0u;
        std::memcpy(static_cast<uint8_t*>(ui_in_raw) + size_t(i) * sizeof(cmd), &cmd, sizeof(cmd));
    }
    for (uint32_t i = 0; i < Pillar5BatchHost::kNumAudio; ++i)
    {
        AudioCmd32 cmd{};
        cmd.op = (i & 3u) == 0u ? AUD_OP_PORTAL_OCCL : AUD_OP_POS_VEL;
        cmd.asset_or_bus_id = i & 7u;
        cmd.handle_or_ent_h64 = pack_handle64(i, 1u, KIND_AUDIO);
        cmd.px = canon_f32(float(i & 7u) * 2.0f);
        cmd.py = 1.5f;
        cmd.pz = canon_f32(float(i >> 3) * 2.0f);
        cmd.param_f32 = (cmd.op == AUD_OP_PORTAL_OCCL) ? 4000.0f : 0.5f;
        std::memcpy(static_cast<uint8_t*>(aud_in_raw) + size_t(i) * sizeof(cmd), &cmd, sizeof(cmd));
    }
    for (uint32_t i = 0; i < Pillar5BatchHost::kNumLoc; ++i)
    {
        LocFormatReq32 req{};
        req.loc_id = 100u + i;
        req.arg_mask = 1u;
        req.out_cap_bytes = 32u;
        req.out_offset = i * 32u;
        req.a0_bits = i;
        std::memcpy(static_cast<uint8_t*>(loc_in_raw) + size_t(i) * sizeof(req), &req, sizeof(req));
    }
    for (uint32_t i = 0; i < Pillar5BatchHost::kNumA11y; ++i)
    {
        A11yNodeCmd32 cmd{};
        cmd.node_id = i;
        cmd.parent_id = i > 0 ? (i - 1u) : 0u;
        cmd.name_loc_id = 100u + i;
        cmd.role_u16 = static_cast<uint16_t>(i % 13u);
        cmd.state_flags = 1u;
        cmd.x_q13_2 = static_cast<int16_t>(i * 8u);
        cmd.y_q13_2 = static_cast<int16_t>((i & 7u) * 16u);
        cmd.w_q13_2 = 160;
        cmd.h_q13_2 = 40;
        cmd.value_f32 = canon_f32(float(i) * 0.125f);
        cmd.action_mask = 3u;
        std::memcpy(static_cast<uint8_t*>(a11y_in_raw) + size_t(i) * sizeof(cmd), &cmd, sizeof(cmd));
    }
    for (uint32_t i = 0; i < Pillar5BatchHost::kNumDebug; ++i)
    {
        DebugTraceCmd32 cmd{};
        cmd.op = (i < 16u) ? 4u : 5u;
        cmd.flags = 0u;
        cmd.id_or_fmt = i;
        cmd.x = canon_f32(float(i));
        cmd.y = 0.0f;
        cmd.z = 0.0f;
        float fv = canon_f32(float(i));
        std::memcpy(&cmd.a0_bits, &fv, sizeof(fv));
        cmd.a1_bits = i;
        cmd.rgba32 = 0xFF00AAFFu;
        std::memcpy(static_cast<uint8_t*>(dbg_in_raw) + size_t(i) * sizeof(cmd), &cmd, sizeof(cmd));
    }
    {
        StudioPatchCmd32 sp{};
        sp.prefab_node_id = 42ULL;
        sp.field_hash_u32 = 0x12345678u;
        sp.patch_op = 1u;
        sp.p0_f32 = 1.0f;
        std::memcpy(st_raw, &sp, sizeof(sp));
    }

    push_handle64_kind(L, TAG_RESOURCE, 1u, 1u, KIND_STUDIO_TX);
    const int tx_ref = lua_ref(L, -1); lua_pop(L, 1);

    luaL_sandbox(L);
    luaL_sandboxthread(L);

    lua_CompileOptions copts{};
    copts.optimizationLevel = 2;
    copts.debugLevel = 0;

    // --- 4/4 Mandatory Negative Controls ---
    // (1) a11y_st8_and_consent_enforced: atomic 0x8000 reject on A11yNodeCmd32 & UiSpringCmd32 + one-way ST8 ratchet
    bool a11y_st8_and_consent_enforced = false;
    {
        ph.init_scene();
        const uint64_t dig0 = ph.state_digest();
        const uint64_t rej0 = ph.cmds_rejected;
        const char* src_neg1 =
            "return function()\n"
            "  local ab = buffer.create(64)\n"
            "  buffer.writeu32(ab, 0, 0); buffer.writeu32(ab, 8, 999); buffer.writeu16(ab, 14, 1)\n"
            "  buffer.writeu32(ab, 32, 1); buffer.writeu32(ab, 40, 1000); buffer.writeu16(ab, 46, 0x8000)\n"
            "  local e1 = Stage.a11y.submit_nodes_batch(ab, 2)\n"
            "  local sb = buffer.create(64)\n"
            "  buffer.writeu32(sb, 0, 0); buffer.writeu16(sb, 6, 2); buffer.writef32(sb, 8, 50.0); buffer.writef32(sb, 16, 120.0); buffer.writef32(sb, 20, 14.0); buffer.writef32(sb, 24, 1.0)\n"
            "  buffer.writeu32(sb, 32, 1); buffer.writeu16(sb, 38, 0x8000); buffer.writef32(sb, 40, 50.0); buffer.writef32(sb, 48, 120.0); buffer.writef32(sb, 52, 14.0); buffer.writef32(sb, 56, 1.0)\n"
            "  local e2 = Stage.ui.submit_spring_batch(sb, 2)\n"
            "  return e1, e2\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src_neg1, std::strlen(src_neg1), &copts, &sz);
        CHECK(bc && luau_load(L, "=neg1", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        CHECK(lua_pcall(L, 0, 2, 0) == LUA_OK);
        const char* e1 = lua_tostring(L, -2);
        const char* e2 = lua_tostring(L, -1);
        const bool ok1 = (e1 && std::strcmp(e1, "so6_denied") == 0);
        const bool ok2 = (e2 && std::strcmp(e2, "strobe_clamped") == 0);
        const bool ratchet_before = ph.st8_strobe_ratchet;
        ph.ratchet_st8_strobe(false); // one-way: MUST stay true!
        const bool ratchet_after = ph.st8_strobe_ratchet;
        // The refused bypass latches the ratchet and changes nothing else.
        const bool latched = ph.state_digest() != dig0;
        ph.st8_strobe_ratchet = false;
        a11y_st8_and_consent_enforced = ok1 && ok2 && ratchet_before && ratchet_after && latched &&
            (ph.cmds_rejected == rej0 + 2u) && (ph.state_digest() == dig0);
        lua_pop(L, 2);
    }
    CHECK(a11y_st8_and_consent_enforced);

    // (2) is_dev_studio_stripped: is_dev=false -> SAP007 + 0 mutations; missing kGrantStageDebug -> SAP005
    bool is_dev_studio_stripped = true;
    {
        auto expect_err_substr = [&](const char* src, int r1, int r2, int nargs, const char* needle) -> bool {
            size_t sz = 0;
            char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
            CHECK(bc && luau_load(L, "=neg2", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
            free(bc);
            if (nargs >= 1) lua_getref(L, r1);
            if (nargs >= 2) lua_getref(L, r2);
            const int st = lua_pcall(L, nargs, 1, 0);
            if (st == LUA_OK) { lua_pop(L, 1); return false; }
            const char* err = lua_tostring(L, -1);
            const bool ok = (err != nullptr && std::strstr(err, needle) != nullptr);
            lua_pop(L, 1);
            return ok;
        };
        ph.init_scene();
        const uint64_t dig0 = ph.state_digest();
        ph.is_dev = false;
        is_dev_studio_stripped &= expect_err_substr("return function(tx, b) return Stage.studio.submit_field_patch_batch(tx, b, 1) end", tx_ref, st_buf_ref, 2, "SAP007");
        is_dev_studio_stripped &= expect_err_substr("return function(b) return Stage.debug.submit_trace_batch(b, 1) end", dbg_buf_ref, 0, 1, "SAP007");
        is_dev_studio_stripped &= (ph.state_digest() == dig0 && ph.studio_patch_count == 0u && ph.trace_head == 0u);
        ph.is_dev = true;
        ph.grant_mask = kGrantAll & ~kGrantStageDebug;
        is_dev_studio_stripped &= expect_err_substr("return function(tx, b) return Stage.studio.submit_field_patch_batch(tx, b, 1) end", tx_ref, st_buf_ref, 2, "SAP005");
        is_dev_studio_stripped &= expect_err_substr("return function(b) return Stage.debug.submit_trace_batch(b, 1) end", dbg_buf_ref, 0, 1, "SAP005");
        ph.grant_mask = kGrantAll;
    }
    CHECK(is_dev_studio_stripped);

    // (3) grant_and_g2_isolation_ok: 4 missing Stage grants raise SAP005; RTT/loss drift -> bit-identical Coop peers & digest!
    bool grant_and_g2_isolation_ok = true;
    {
        auto expect_sap005 = [&](const char* src, int r1, int nargs) -> bool {
            size_t sz = 0;
            char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
            CHECK(bc && luau_load(L, "=neg3", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
            free(bc);
            if (nargs >= 1) lua_getref(L, r1);
            const int st = lua_pcall(L, nargs, 1, 0);
            if (st == LUA_OK) { lua_pop(L, 1); return false; }
            const char* err = lua_tostring(L, -1);
            const bool ok = (err != nullptr && std::strstr(err, "SAP005") != nullptr);
            lua_pop(L, 1);
            return ok;
        };
        ph.init_scene();
        ph.grant_mask = kGrantAll & ~kGrantStageUi;
        grant_and_g2_isolation_ok &= expect_sap005("return function(b) return Stage.ui.submit_spring_batch(b, 1) end", ui_buf_ref, 1);
        ph.grant_mask = kGrantAll & ~kGrantStageAudio;
        grant_and_g2_isolation_ok &= expect_sap005("return function(b) return Stage.audio.submit_batch(b, 1) end", aud_buf_ref, 1);
        ph.grant_mask = kGrantAll & ~kGrantStagePlatform;
        grant_and_g2_isolation_ok &= expect_sap005("return function(b) return Stage.a11y.submit_nodes_batch(b, 1) end", a11y_buf_ref, 1);
        ph.grant_mask = kGrantAll & ~kGrantStageSimRead;
        grant_and_g2_isolation_ok &= expect_sap005("return function() return Stage.sim_read.coop_net_telemetry_fast() end", 0, 0);
        ph.grant_mask = kGrantAll;

        // G2 determinism isolation: mutating local_rtt_ms/local_loss_bps must NOT alter Coop.read_peers_batch or state_digest!
        ph.local_rtt_ms = 28;
        ph.local_loss_bps = 15;
        std::array<uint8_t, Pillar5BatchHost::kNumPeers * sizeof(CoopPeerRow32)> peers_a{};
        std::array<uint8_t, Pillar5BatchHost::kNumPeers * sizeof(CoopPeerRow32)> peers_b{};
        const uint64_t dig_rtt28 = ph.state_digest();
        CHECK(ph.read_peers_batch_bytes(peers_a.data(), Pillar5BatchHost::kNumPeers) == Pillar5BatchHost::kNumPeers);
        ph.local_rtt_ms = 195;
        ph.local_loss_bps = 450;
        const uint64_t dig_rtt195 = ph.state_digest();
        CHECK(ph.read_peers_batch_bytes(peers_b.data(), Pillar5BatchHost::kNumPeers) == Pillar5BatchHost::kNumPeers);
        grant_and_g2_isolation_ok &= (dig_rtt28 == dig_rtt195) && (peers_a == peers_b);
    }
    CHECK(grant_and_g2_isolation_ok);

    // (4) coop_save_barrier_enforced: 3 confirmed_tick mutators. Coop.is_confirmed_tick is itself behind the
    // input barrier (a predicted attempt is undone and retried), so no script sees it return false here.
    bool coop_save_barrier_enforced = false;
    {
        ph.init_scene();
        ph.confirmed_tick = false;
        const uint32_t cg0 = ph.checkpoint_gen, cv0 = ph.calendar_votes, ui0 = ph.ugc_imports;
        const char* src_neg4 =
            "return function()\n"
            "  local e1 = Save.request_checkpoint()\n"
            "  local e2 = Coop.request_calendar_vote(7, 'analytical_exact')\n"
            "  local e3 = Ugc.import_blueprint()\n"
            "  return e1, e2, e3\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src_neg4, std::strlen(src_neg4), &copts, &sz);
        CHECK(bc && luau_load(L, "=neg4", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        lua_pushvalue(L, -1);
        CHECK(lua_pcall(L, 0, 3, 0) == LUA_OK);
        const char* e1 = lua_tostring(L, -3);
        const char* e2 = lua_tostring(L, -2);
        const char* e3 = lua_tostring(L, -1);
        const bool unconf_ok =
            (e1 && std::strcmp(e1, "unconfirmed_tick") == 0) &&
            (e2 && std::strcmp(e2, "unconfirmed_tick") == 0) &&
            (e3 && std::strcmp(e3, "unconfirmed_tick") == 0) &&
            (ph.checkpoint_gen == cg0 && ph.calendar_votes == cv0 && ph.ugc_imports == ui0);
        lua_pop(L, 3);

        ph.confirmed_tick = true;
        CHECK(lua_pcall(L, 0, 3, 0) == LUA_OK);
        const bool conf_ok =
            lua_isnil(L, -3) && lua_isnil(L, -2) && lua_isnil(L, -1) &&
            (ph.checkpoint_gen == cg0 + 1u && ph.calendar_votes == cv0 + 1u && ph.ugc_imports == ui0 + 1u);
        lua_pop(L, 3);
        coop_save_barrier_enforced = unconf_ok && conf_ok;
    }
    CHECK(coop_save_barrier_enforced);

    // --- Arm A (400 scalar FFI/tick) vs Arm B (6 fastcall batch FFI/tick = 98.50% FFI reduction!) ---
    // Both arms read the exact same template buffers and apply the exact same dynamic phase deltas
    // (16 active UI springs + 8 active audio voices + 8 active loc args + 8 active a11y nodes +
    //  8 active debug traces), verified bit-exact via FNV-1a state_digest!
    const char* src_v55_scalar =
        "return function(ui_in, aud_in, loc_in, a11y_in, dbg_in, ui_t, aud_t, loc_t, a11y_t, dbg_t, peer_t, phase)\n"
        "  local acc = 0\n"
        "  local p4 = phase * 4\n"
        "  local p500 = phase * 500\n"
        "  local pg = phase * 0.125\n"
        "  local p10 = phase * 10\n"
        "  local p025 = phase * 0.25\n"
        "  local p15 = phase * 1.5\n"
        "  for i = 0, 127 do\n"
        "    local off = i * 32\n"
        "    local tgt = buffer.readf32(ui_in, off + 8)\n"
        "    if i < 16 then tgt += p4 end\n"
        "    acc += UiScalar.step_spring(ui_t[i + 1], i, tgt, buffer.readf32(ui_in, off + 12), buffer.readf32(ui_in, off + 16), buffer.readf32(ui_in, off + 20))\n"
        "  end\n"
        "  for i = 0, 63 do\n"
        "    local off = i * 32\n"
        "    local px = buffer.readf32(aud_in, off + 16)\n"
        "    local pm = buffer.readf32(aud_in, off + 28)\n"
        "    if i < 8 then px += phase; pm += (if bit32.band(i, 3) == 0 then p500 else pg) end\n"
        "    acc += AudioScalar.update_voice(aud_t[i + 1], i, px, buffer.readf32(aud_in, off + 20), buffer.readf32(aud_in, off + 24), pm)\n"
        "    local a0 = buffer.readi32(loc_in, off + 12)\n"
        "    if i < 8 then a0 += p10 end\n"
        "    acc += LocScalar.format_one(loc_t[i + 1], i, buffer.readu32(loc_in, off), a0)\n"
        "    local av = buffer.readf32(a11y_in, off + 24)\n"
        "    if i < 8 then av += p025 end\n"
        "    acc += A11yScalar.update_node(a11y_t[i + 1], i, buffer.readu32(a11y_in, off + 8), av)\n"
        "    local dy = buffer.readf32(dbg_in, off + 12)\n"
        "    local dv = buffer.readf32(dbg_in, off + 20)\n"
        "    if i < 8 then dy += phase; dv += p15 end\n"
        "    acc += DebugScalar.push_trace(dbg_t[i + 1], i, buffer.readf32(dbg_in, off + 8), dy, dv)\n"
        "  end\n"
        "  for i = 0, 15 do\n"
        "    acc += CoopScalar.read_peer(peer_t[i + 1], i)\n"
        "  end\n"
        "  return acc\n"
        "end\n";

    const char* src_v56_batch =
        "return function(ui_in, aud_in, loc_in, a11y_in, dbg_in, ui_b, aud_b, loc_r, loc_o, a11y_b, dbg_b, peer_b, phase)\n"
        "  buffer.copy(ui_b, 0, ui_in, 0, 4096)\n"
        "  buffer.copy(aud_b, 0, aud_in, 0, 2048)\n"
        "  buffer.copy(loc_r, 0, loc_in, 0, 2048)\n"
        "  buffer.copy(a11y_b, 0, a11y_in, 0, 2048)\n"
        "  buffer.copy(dbg_b, 0, dbg_in, 0, 2048)\n"
        "  local p4 = phase * 4\n"
        "  local p500 = phase * 500\n"
        "  local pg = phase * 0.125\n"
        "  local p10 = phase * 10\n"
        "  local p025 = phase * 0.25\n"
        "  local p15 = phase * 1.5\n"
        "  for i = 0, 15 do\n"
        "    local off = i * 32\n"
        "    buffer.writef32(ui_b, off + 8, buffer.readf32(ui_in, off + 8) + p4)\n"
        "  end\n"
        "  for i = 0, 7 do\n"
        "    local off = i * 32\n"
        "    buffer.writef32(aud_b, off + 16, buffer.readf32(aud_in, off + 16) + phase)\n"
        "    buffer.writef32(aud_b, off + 28, buffer.readf32(aud_in, off + 28) + (if bit32.band(i, 3) == 0 then p500 else pg))\n"
        "    buffer.writei32(loc_r, off + 12, buffer.readi32(loc_in, off + 12) + p10)\n"
        "    buffer.writef32(a11y_b, off + 24, buffer.readf32(a11y_in, off + 24) + p025)\n"
        "    buffer.writef32(dbg_b, off + 12, buffer.readf32(dbg_in, off + 12) + phase)\n"
        "    buffer.writef32(dbg_b, off + 20, buffer.readf32(dbg_in, off + 20) + p15)\n"
        "  end\n"
        "  local _e1 = Stage.ui.submit_spring_batch(ui_b, 128)\n"
        "  local _e2 = Stage.audio.submit_batch(aud_b, 64)\n"
        "  local lw = Stage.loc.format_batch_buf(loc_r, 64, loc_o)\n"
        "  local _e3 = Stage.a11y.submit_nodes_batch(a11y_b, 64)\n"
        "  local _e4 = Stage.debug.submit_trace_batch(dbg_b, 64)\n"
        "  local np = Coop.read_peers_batch(peer_b, 16)\n"
        "  return lw + np + buffer.readu32(peer_b, 28)\n"
        "end\n";

    size_t sz_a = 0, sz_b = 0;
    char* bc_a = luau_compile(src_v55_scalar, std::strlen(src_v55_scalar), &copts, &sz_a);
    char* bc_b = luau_compile(src_v56_batch,  std::strlen(src_v56_batch),  &copts, &sz_b);
    CHECK(bc_a && luau_load(L, "=p5_v55", bc_a, sz_a, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    const int ref_a = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(bc_b && luau_load(L, "=p5_v56", bc_b, sz_b, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    const int ref_b = lua_ref(L, -1); lua_pop(L, 1);
    free(bc_a); free(bc_b);

    auto invoke_arm_a = [&](int32_t phase) -> double {
        lua_getref(L, ref_a);
        lua_getref(L, ui_in_ref);
        lua_getref(L, aud_in_ref);
        lua_getref(L, loc_in_ref);
        lua_getref(L, a11y_in_ref);
        lua_getref(L, dbg_in_ref);
        lua_getref(L, ui_tbls_ref);
        lua_getref(L, aud_tbls_ref);
        lua_getref(L, loc_tbls_ref);
        lua_getref(L, a11y_tbls_ref);
        lua_getref(L, dbg_tbls_ref);
        lua_getref(L, peer_tbls_ref);
        lua_pushinteger(L, phase);
        CHECK(lua_pcall(L, 12, 1, 0) == LUA_OK);
        const double v = lua_tonumber(L, -1);
        lua_pop(L, 1);
        return v;
    };

    auto invoke_arm_b = [&](int32_t phase) -> double {
        lua_getref(L, ref_b);
        lua_getref(L, ui_in_ref);
        lua_getref(L, aud_in_ref);
        lua_getref(L, loc_in_ref);
        lua_getref(L, a11y_in_ref);
        lua_getref(L, dbg_in_ref);
        lua_getref(L, ui_buf_ref);
        lua_getref(L, aud_buf_ref);
        lua_getref(L, loc_req_ref);
        lua_getref(L, loc_out_ref);
        lua_getref(L, a11y_buf_ref);
        lua_getref(L, dbg_buf_ref);
        lua_getref(L, peer_buf_ref);
        lua_pushinteger(L, phase);
        CHECK(lua_pcall(L, 13, 1, 0) == LUA_OK);
        const double v = lua_tonumber(L, -1);
        lua_pop(L, 1);
        return v;
    };

    // Pre-timing bit-exact differential oracle!
    ph.init_scene();
    (void)invoke_arm_a(2);
    const uint64_t digest_a = ph.state_digest();
    const uint64_t ffi_a = ph.scalar_calls;
    CHECK(ffi_a == 400);

    ph.init_scene();
    (void)invoke_arm_b(2);
    const uint64_t digest_b = ph.state_digest();
    const uint64_t ffi_b = ph.fastcall_hits;
    CHECK(ffi_b == 6);
    CHECK(digest_a == digest_b);

    constexpr int Reps = 50;
    size_t hook_onalloc = 0;
    uint64_t total_fc_hits = 0;

    auto run_v55 = [&]() -> double {
        ph.init_scene();
        double acc = 0.0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            acc += invoke_arm_a(r & 3);
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    auto run_v56 = [&]() -> double {
        ph.init_scene();
        double acc = 0.0;
        slab.begin_hook();
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            acc += invoke_arm_b(r & 3);
        const uint64_t dt = thread_cpu_ns() - t0;
        slab.end_hook();
        hook_onalloc += slab.hook_onallocate_events;
        total_fc_hits += ph.fastcall_hits;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    double v55_us = 0.0, v56_us = 0.0, pct = 0.0;
    measure_paired(run_v55, run_v56, v55_us, v56_us, pct);
    CHECK(hook_onalloc == 0 && total_fc_hits >= 300);
    lua_close(L);

    const double ffi_saved = 100.0 * double(ffi_a - ffi_b) / double(ffi_a);
    return {v55_us, v56_us, pct, ffi_a, ffi_b, ffi_saved, hook_onalloc, total_fc_hits,
            (digest_a == digest_b), digest_b, a11y_st8_and_consent_enforced,
            is_dev_studio_stripped, grant_and_g2_isolation_ok, coop_save_barrier_enforced};
}

// ============================================================================
// 14. Real Luau 0.740 Gate 14 (SapphireHostApi v5.7 Procedural Graphics & PCG):
//     Arm A: 512 unbatched scalar C-closure FFI calls/frame (128 mesh verts +
//            256 16x16 pure-int noise texels & delta mips + 64 compute lanes +
//            64 committed WFC cell reads)
//     Arm B: 6 VM fastcalls via LBF 249, 248, 218, 250, 251, 219 (98.83% FFI
//            saved!), 0 GC allocs, 0 FMA, bit-exact FNV-1a digest, 5 hostile
//            negative controls (SAP024 raw WGSL, ML/MH compute fallback, ML
//            pool/rect bounds, G8 L5->L4 readback & grant isolation)!
// ============================================================================
struct ProcGenGateResult
{
    double v56_us;
    double v57_us;
    double saved_pct;
    uint64_t v56_ffi;
    uint64_t v57_ffi;
    double ffi_saved_pct;
    size_t v5_hook_onallocate;
    uint64_t vm_fastcall_hits;
    bool state_digest_equal;
    uint64_t state_digest;
    bool sap024_runtime_wgsl_rejected;
    bool mobile_compute_fallback_enforced;
    bool dynamic_pool_bounds_enforced;
    bool l5_to_l4_readback_blocked;
    bool texture_override_checked;
};

static inline ProcGenBatchHost& g14_host(lua_State* L) noexcept
{
    return *static_cast<ProcGenBatchHost*>(lua_callbacks(L)->userdata);
}

static inline void g14_require_grant(lua_State* L, uint64_t grant, const char* dom)
{
    if (!check_grant_branchless(g14_host(L).grant_mask, grant))
        luaL_error(L, "SAP005: missing capability grant for %s", dom);
}

// --- Arm A scalar C-closures (512 FFI/frame) ---
static int g14_push_vertex_scalar(lua_State* L)
{
    auto& ph = g14_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 2)) & (ProcGenBatchHost::kNumVerts - 1u);
    CoreVertexMl16 v{};
    if (idx == 0u)
    {
        const float px = float(luaL_checknumber(L, 3));
        const float py = float(luaL_checknumber(L, 4));
        const float pz = float(luaL_checknumber(L, 5));
        const uint16_t oct = static_cast<uint16_t>(luaL_checkunsigned(L, 6) & 0xFFFFu);
        const uint32_t uv = luaL_checkunsigned(L, 7);
        const uint32_t rgba = luaL_checkunsigned(L, 8);
        ProcGenBatchHost::pack_vertex_lane(v, px, py, pz, oct, uv, rgba);
    }
    else
    {
        v.pos[0] = static_cast<uint16_t>(luaL_checkinteger(L, 3));
        v.pos[1] = static_cast<uint16_t>(luaL_checkinteger(L, 4));
        v.pos[2] = static_cast<uint16_t>(luaL_checkinteger(L, 5));
        const uint16_t oct = static_cast<uint16_t>(luaL_checkunsigned(L, 6) & 0xFFFFu);
        const uint32_t uv = luaL_checkunsigned(L, 7);
        std::memcpy(v.oct, &oct, sizeof(v.oct));
        std::memcpy(v.uv, &uv, sizeof(v.uv));
        v.rgba8 = luaL_checkunsigned(L, 8);
    }
    ph.verts[idx] = v;
    if (idx == ProcGenBatchHost::kNumVerts - 1u)
    {
        // The last vertex ends the upload, so the bounds of Arm B's upload_dynamic_mesh are set here.
        static const float kUploadBounds[6] = {0.0f, 0.0f, 0.0f, 4.0f, 2.0f, 4.0f};
        std::memcpy(ph.mesh_bounds[0], kUploadBounds, sizeof(kUploadBounds));
        ph.commit_mesh_bounds(ProcGenBatchHost::kNumVerts);
    }
    lua_pushinteger(L, v.pos[1]);
    lua_setfield(L, 1, "py");
    lua_pushinteger(L, v.pos[1]);
    return 1;
}

static int g14_eval_noise_texel_scalar(lua_State* L)
{
    auto& ph = g14_host(L);
    ++ph.scalar_calls;
    const uint32_t tx = uint32_t(luaL_checkinteger(L, 2)) & 15u;
    const uint32_t ty = uint32_t(luaL_checkinteger(L, 3)) & 15u;
    const uint32_t seed = luaL_checkunsigned(L, 4);
    const int32_t ox = luaL_checkinteger(L, 5);
    const int32_t oy = luaL_checkinteger(L, 6);
    const int32_t step = luaL_checkinteger(L, 7);
    const uint8_t kind = static_cast<uint8_t>(luaL_checkinteger(L, 8) & 7);
    const uint8_t oct = static_cast<uint8_t>(luaL_checkinteger(L, 9));
    const uint32_t rgba = ph.eval_noise_texel_lane(seed, ox, oy, step, tx, ty, kind, oct);
    if (tx == 15u && ty == 15u)
        ph.rebuild_all_mips();
    lua_pushunsigned(L, rgba & 0xFFu);
    lua_setfield(L, 1, "r");
    lua_pushunsigned(L, rgba & 0xFFu);
    return 1;
}

static int g14_step_compute_scalar(lua_State* L)
{
    auto& ph = g14_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 2)) & (ProcGenBatchHost::kComputeLanes - 1u);
    const uint32_t param = luaL_checkunsigned(L, 3);
    if (idx == 0u) // Arm B's dispatch binds its kernel slot once a frame; so does this arm
        (void)ph.bind_custom_slot("proc:erosion_normal_dt", std::strlen("proc:erosion_normal_dt"), true);
    const uint32_t v = ph.step_compute_lane(idx, param);
    lua_pushunsigned(L, v & 0xFFu);
    lua_setfield(L, 1, "out");
    lua_pushunsigned(L, v & 0xFFu);
    return 1;
}

static int g14_read_wfc_cell_scalar(lua_State* L)
{
    auto& ph = g14_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 2)) & (ProcGenBatchHost::kWfcCells - 1u);
    const WfcCellOut16& c = ph.read_wfc_cell_lane(idx);
    lua_pushunsigned(L, c.tile_id);
    lua_setfield(L, 1, "tile");
    lua_pushunsigned(L, c.tile_id);
    return 1;
}

// --- Arm B fallback C closures (invoked on hostile negative controls / missing grants) ---
static int g14_stage_mesh_create_fb(lua_State* L)
{
    g14_require_grant(L, kGrantStageMesh, "Stage.mesh");
    const int mv = luaL_checkinteger(L, 1);
    const int mi = luaL_checkinteger(L, 2);
    if (mv <= 0 || mi < 0)
    {
        lua_pushnil(L);
        lua_pushliteral(L, "invalid_arg");
        return 2;
    }
    uint64_t h64 = 0;
    const char* err = g14_host(L).create_dynamic_mesh(uint32_t(mv), uint32_t(mi), h64);
    if (err)
    {
        lua_pushnil(L);
        lua_pushstring(L, err);
        return 2;
    }
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(h64)), TAG_RESOURCE);
    lua_pushnil(L);
    return 2;
}

static int g14_stage_mesh_pack_vtx16_fb(lua_State* L)
{
    g14_require_grant(L, kGrantStageMesh, "Stage.mesh");
    size_t len = 0;
    auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int idx = luaL_checkinteger(L, 2);
    luaL_argcheck(L, idx >= 0 && (size_t(idx) + 1u) * sizeof(CoreVertexMl16) <= len, 2, "vertex index OOB");
    const float* p = luaL_checkvector(L, 3);
    const uint16_t oct = static_cast<uint16_t>(luaL_checkunsigned(L, 4) & 0xFFFFu);
    const uint32_t uv = luaL_checkunsigned(L, 5);
    const uint32_t rgba = luaL_checkunsigned(L, 6);
    CoreVertexMl16 v{};
    ProcGenBatchHost::pack_vertex_lane(v, p[0], p[1], p[2], oct, uv, rgba);
    std::memcpy(raw + size_t(idx) * sizeof(v), &v, sizeof(v));
    return 0;
}

static int g14_stage_mesh_upload_fb(lua_State* L)
{
    g14_require_grant(L, kGrantStageMesh, "Stage.mesh");
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    if (!is_valid_handle64_tag(lua_lightuserdatatag(L, 1)))
        luaL_error(L, "invalid Handle64 tag");
    const uint64_t h64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    size_t vlen = 0, ilen = 0;
    const auto* vraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &vlen));
    const int vc = luaL_checkinteger(L, 3);
    const auto* iraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 4, &ilen));
    const int ic = luaL_checkinteger(L, 5);
    const float* bmin = luaL_checkvector(L, 6);
    const float* bmax = luaL_checkvector(L, 7);
    const char* err = (vc > 0 && ic >= 0)
        ? g14_host(L).upload_dynamic_mesh_bytes(h64, vraw, vlen, uint32_t(vc), iraw, ilen, uint32_t(ic), bmin, bmax)
        : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g14_stage_render_create_tex_fb(lua_State* L)
{
    g14_require_grant(L, kGrantStageRender, "Stage.render");
    const int w = luaL_checkinteger(L, 1);
    const int h = luaL_checkinteger(L, 2);
    const char* fmt_s = luaL_checkstring(L, 3);
    uint16_t fmt = 0xFFFFu;
    if (std::strcmp(fmt_s, "r8_unorm") == 0) fmt = 0u;
    else if (std::strcmp(fmt_s, "rgba8_unorm") == 0) fmt = 1u;
    else if (std::strcmp(fmt_s, "rgba16_float") == 0) fmt = 2u;
    if (w <= 0 || h <= 0 || fmt > 2u)
    {
        lua_pushnil(L);
        lua_pushliteral(L, "invalid_arg");
        return 2;
    }
    uint64_t h64 = 0;
    const char* err = g14_host(L).create_dynamic_texture(uint32_t(w), uint32_t(h), fmt, h64);
    if (err)
    {
        lua_pushnil(L);
        lua_pushstring(L, err);
        return 2;
    }
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(h64)), TAG_RESOURCE);
    lua_pushnil(L);
    return 2;
}

static int g14_stage_render_upload_tex_fb(lua_State* L)
{
    g14_require_grant(L, kGrantStageRender, "Stage.render");
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    if (!is_valid_handle64_tag(lua_lightuserdatatag(L, 1)))
        luaL_error(L, "invalid Handle64 tag");
    const uint64_t h64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    const int x = whole_i32(luaL_checknumber(L, 2));
    const int y = whole_i32(luaL_checknumber(L, 3));
    const int w = whole_i32(luaL_checknumber(L, 4));
    const int h = whole_i32(luaL_checknumber(L, 5));
    size_t plen = 0;
    const auto* praw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 6, &plen));
    const char* err = (x >= 0 && y >= 0 && w > 0 && h > 0)
        ? g14_host(L).upload_texture_rect_bytes(h64, uint32_t(x), uint32_t(y), uint32_t(w), uint32_t(h), praw, plen)
        : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g14_stage_render_dispatch_compute_fb(lua_State* L)
{
    g14_require_grant(L, kGrantStageRender, "Stage.render");
    size_t klen = 0, blen = 0, plen = 0;
    const char* key = luaL_checklstring(L, 1, &klen);
    const int gx = whole_i32(luaL_checknumber(L, 2));
    const int gy = whole_i32(luaL_checknumber(L, 3));
    const int gz = whole_i32(luaL_checknumber(L, 4));
    const auto* braw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 5, &blen));
    const auto* praw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 6, &plen));
    const char* err = (gx > 0 && gy > 0 && gz > 0)
        ? g14_host(L).dispatch_compute_bytes(key, klen, uint32_t(gx), uint32_t(gy), uint32_t(gz), braw, blen, praw, plen)
        : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g14_stage_render_submit_custom_pass_fb(lua_State* L)
{
    g14_require_grant(L, kGrantStageRender, "Stage.render");
    size_t klen = 0, blen = 0, plen = 0;
    const char* key = luaL_checklstring(L, 1, &klen);
    luaL_checktype(L, 2, LUA_TLIGHTUSERDATA);
    if (!is_valid_handle64_tag(lua_lightuserdatatag(L, 2)))
        luaL_error(L, "invalid Handle64 tag");
    const uint64_t mh = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 2)));
    const auto* braw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 3, &blen));
    const auto* praw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 4, &plen));
    const char* err = g14_host(L).submit_custom_pass_bytes(key, klen, mh, braw, blen, praw, plen);
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g14_stage_mat_tex_ovr_fb(lua_State* L)
{
    g14_require_grant(L, kGrantStageMaterial, "Stage.material");
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    luaL_checktype(L, 3, LUA_TLIGHTUSERDATA);
    const uint64_t inst = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    const uint64_t tex = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 3)));
    const char* err = g14_host(L).set_texture_override(inst, luaL_checkinteger(L, 2), tex);
    if (err) { ++g14_host(L).cmds_rejected; lua_pushstring(L, err); } else lua_pushnil(L);
    return 1;
}

static int g14_km_noise_fill_tile_fb(lua_State* L)
{
    g14_require_grant(L, kGrantSimFlow, "KernelMath");
    size_t rlen = 0, olen = 0;
    const auto* rraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
    auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int tc = whole_i32(luaL_checknumber(L, 3));
    luaL_argcheck(L, tc >= 0 && tc <= 64 && size_t(tc) * sizeof(NoiseTileReq32) <= rlen, 3, "tile count out of range");
    lua_pushunsigned(L, noise_fill_tile_buf_bytes(rraw, rlen, oraw, olen, uint32_t(tc)));
    return 1;
}

static int g14_craft_wfc_result_fb(lua_State* L)
{
    g14_require_grant(L, kGrantSimCraft, "Craft");
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    if (!is_valid_handle64_tag(lua_lightuserdatatag(L, 1)))
        luaL_error(L, "invalid Handle64 tag");
    const uint64_t h64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    size_t olen = 0;
    auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int mc = luaL_checkinteger(L, 3);
    lua_pushunsigned(L, mc >= 0 ? g14_host(L).read_wfc_result_buf_bytes(h64, oraw, olen, uint32_t(mc)) : 0u);
    return 1;
}

static ProcGenGateResult bench_procgen_mesh_tex_noise_wfc_batch()
{
    SapphireVmSlab slab;
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    CHECK(L);
    SapphireVmSlab::attach_callbacks(L);
    luaL_openlibs(L);
    register_handle64_tags(L);

    ProcGenBatchHost ph;
    ph.init_scene();
    lua_callbacks(L)->userdata = &ph;

    // Arm A scalar table (512 FFI/frame)
    lua_createtable(L, 0, 4);
    lua_pushcfunction(L, g14_push_vertex_scalar, "push_vertex");           lua_setfield(L, -2, "push_vertex");
    lua_pushcfunction(L, g14_eval_noise_texel_scalar, "eval_noise_texel"); lua_setfield(L, -2, "eval_noise_texel");
    lua_pushcfunction(L, g14_step_compute_scalar, "step_compute_cell");    lua_setfield(L, -2, "step_compute_cell");
    lua_pushcfunction(L, g14_read_wfc_cell_scalar, "read_wfc_cell");       lua_setfield(L, -2, "read_wfc_cell");
    lua_setglobal(L, "ProcScalar");

    // Arm B v5.7 fastcall/batch tables (Stage.{mesh,render} + KernelMath + Craft)
    lua_createtable(L, 0, 2);
    lua_createtable(L, 0, 3);
    lua_pushcfunction(L, g14_stage_mesh_create_fb, "create_dynamic_mesh");     lua_setfield(L, -2, "create_dynamic_mesh");
    lua_pushcfunction(L, g14_stage_mesh_pack_vtx16_fb, "pack_vertex_ml16");    lua_setfield(L, -2, "pack_vertex_ml16");
    lua_pushcfunction(L, g14_stage_mesh_upload_fb, "upload_dynamic_mesh");     lua_setfield(L, -2, "upload_dynamic_mesh");
    lua_setfield(L, -2, "mesh");

    lua_createtable(L, 0, 4);
    lua_pushcfunction(L, g14_stage_render_create_tex_fb, "create_dynamic_texture");       lua_setfield(L, -2, "create_dynamic_texture");
    lua_pushcfunction(L, g14_stage_render_upload_tex_fb, "upload_texture_rect");          lua_setfield(L, -2, "upload_texture_rect");
    lua_pushcfunction(L, g14_stage_render_dispatch_compute_fb, "dispatch_compute");       lua_setfield(L, -2, "dispatch_compute");
    lua_pushcfunction(L, g14_stage_render_submit_custom_pass_fb, "submit_custom_pass");   lua_setfield(L, -2, "submit_custom_pass");
    lua_setfield(L, -2, "render");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g14_stage_mat_tex_ovr_fb, "set_texture_override"); lua_setfield(L, -2, "set_texture_override");
    lua_setfield(L, -2, "material");
    lua_setglobal(L, "Stage");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g14_km_noise_fill_tile_fb, "noise_fill_tile_buf"); lua_setfield(L, -2, "noise_fill_tile_buf");
    lua_setglobal(L, "KernelMath");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, g14_craft_wfc_result_fb, "wfc_result_buf"); lua_setfield(L, -2, "wfc_result_buf");
    lua_setglobal(L, "Craft");

    auto make_tbl_arr = [&](uint32_t n, const char* key) -> int {
        lua_createtable(L, int(n), 0);
        for (uint32_t i = 0; i < n; ++i)
        {
            lua_createtable(L, 0, 1);
            lua_pushnumber(L, 0.0);
            lua_setfield(L, -2, key);
            lua_rawseti(L, -2, int(i + 1));
        }
        int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };
    const int mesh_tbls_ref = make_tbl_arr(ProcGenBatchHost::kNumVerts,     "py");
    const int tex_tbls_ref  = make_tbl_arr(ProcGenBatchHost::kTexW * ProcGenBatchHost::kTexH, "r");
    const int comp_tbls_ref = make_tbl_arr(ProcGenBatchHost::kComputeLanes, "out");
    const int wfc_tbls_ref  = make_tbl_arr(ProcGenBatchHost::kWfcCells,     "tile");

    auto make_buf = [&](size_t bytes, void** out_ptr = nullptr) -> int {
        void* p = lua_newbuffer(L, bytes);
        std::memset(p, 0, bytes);
        if (out_ptr) *out_ptr = p;
        int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };
    void* vtx_in_raw = nullptr; const int vtx_in_ref = make_buf(ProcGenBatchHost::kNumVerts * sizeof(CoreVertexMl16), &vtx_in_raw);
    const int vtx_b_ref = make_buf(ProcGenBatchHost::kNumVerts * sizeof(CoreVertexMl16));
    void* idx_raw = nullptr;    const int idx_b_ref  = make_buf(ProcGenBatchHost::kNumIndices * sizeof(uint16_t), &idx_raw);
    void* nreq_raw = nullptr;   const int nreq_b_ref = make_buf(sizeof(NoiseTileReq32), &nreq_raw);
    const int px_b_ref  = make_buf(ProcGenBatchHost::kTexW * ProcGenBatchHost::kTexH * sizeof(uint32_t));
    void* bind_ok_raw = nullptr;   const int bind_ok_ref   = make_buf(sizeof(CustomDispatchCmd32), &bind_ok_raw);
    void* bind_pass_raw = nullptr; const int bind_pass_ref = make_buf(sizeof(CustomDispatchCmd32), &bind_pass_raw);
    void* bind_wgsl_raw = nullptr; const int bind_wgsl_ref = make_buf(sizeof(CustomDispatchCmd32), &bind_wgsl_raw);
    void* bind_rb_raw = nullptr;   const int bind_rb_ref   = make_buf(sizeof(CustomDispatchCmd32), &bind_rb_raw);
    void* param_raw = nullptr;     const int param_b_ref   = make_buf(16, &param_raw);
    const int wfc_out_ref = make_buf(ProcGenBatchHost::kWfcCells * sizeof(WfcCellOut16));

    std::memcpy(vtx_in_raw, ph.verts, sizeof(ph.verts));
    std::memcpy(idx_raw, ph.indices, sizeof(ph.indices));
    {
        NoiseTileReq32 req{};
        req.seed = 1337u;
        req.origin_x_q16 = 0;
        req.origin_y_q16 = 0;
        req.step_q16 = 16384; // 0.25 per texel
        req.tile_w = ProcGenBatchHost::kTexW;
        req.tile_h = ProcGenBatchHost::kTexH;
        req.noise_kind = 1u; // grad2
        req.octaves = 1u;
        req.gain_q15 = 16384u;
        req.lacunarity_q16 = 131072u;
        req.out_offset_bytes = 0u;
        std::memcpy(nreq_raw, &req, sizeof(req));
    }
    {
        CustomDispatchCmd32 c{};
        c.target_h64 = pack_handle64(0u, 1u, KIND_COMPUTE_KERNEL);
        c.groups_x_or_mesh_slot = 1u; c.groups_y = 1u; c.groups_z = 1u;
        c.pass_kind = 0u; c.flags = 0x0003u; c.param_bytes = 16u;
        std::memcpy(bind_ok_raw, &c, sizeof(c));
        c.pass_kind = 1u; // surface pass of the mesh in slot 0
        c.target_h64 = pack_handle64(0u, 1u, KIND_CUSTOM_PASS);
        c.groups_x_or_mesh_slot = 0u; c.groups_y = 0u; c.groups_z = 0u;
        std::memcpy(bind_pass_raw, &c, sizeof(c));
        c.pass_kind = 0u;
        c.flags = 0x8000u; // forbidden raw WGSL override
        std::memcpy(bind_wgsl_raw, &c, sizeof(c));
        c.flags = 0x4000u; // forbidden GPU->Sim readback
        std::memcpy(bind_rb_raw, &c, sizeof(c));
    }

    push_handle64_kind(L, TAG_RESOURCE, 0u, 1u, KIND_DYNAMIC_MESH); const int mesh_h_ref = lua_ref(L, -1); lua_pop(L, 1);
    push_handle64_kind(L, TAG_RESOURCE, 0u, 1u, KIND_DYNAMIC_TEX);  const int tex_h_ref  = lua_ref(L, -1); lua_pop(L, 1);
    push_handle64_kind(L, TAG_RESOURCE, 0u, 1u, KIND_WFC_SESSION);  const int wfc_h_ref  = lua_ref(L, -1); lua_pop(L, 1);

    luaL_sandbox(L);
    luaL_sandboxthread(L);

    lua_CompileOptions copts{};
    copts.optimizationLevel = 2;
    copts.debugLevel = 0;

    // --- 5 Mandatory Hostile Negative Controls ---
    // (1) sap024_runtime_wgsl_rejected
    bool sap024_runtime_wgsl_rejected = false;
    {
        ph.init_scene();
        const uint64_t dig0 = ph.state_digest();
        const uint64_t rej0 = ph.cmds_rejected;
        const char* src =
            "return function(bok, bwgsl, pb)\n"
            "  local e1 = Stage.render.dispatch_compute('@compute @workgroup_size(8) fn main() {}', 1, 1, 1, bok, pb)\n"
            "  local e2 = Stage.render.dispatch_compute('proc:erosion_normal_dt', 1, 1, 1, bwgsl, pb)\n"
            "  return e1, e2\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
        CHECK(bc && luau_load(L, "=g14_neg1", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        lua_getref(L, bind_ok_ref); lua_getref(L, bind_wgsl_ref); lua_getref(L, param_b_ref);
        CHECK(lua_pcall(L, 3, 2, 0) == LUA_OK);
        const char* e1 = lua_tostring(L, -2);
        const char* e2 = lua_tostring(L, -1);
        sap024_runtime_wgsl_rejected =
            (e1 && std::strcmp(e1, "so6_denied") == 0) &&
            (e2 && std::strcmp(e2, "so6_denied") == 0) &&
            (ph.cmds_rejected == rej0 + 2u) &&
            (ph.state_digest() == dig0);
        lua_pop(L, 2);
    }
    CHECK(sap024_runtime_wgsl_rejected);

    // (2) mobile_compute_fallback_enforced (ML & MH return "tier_fallback_required", CPU tile fallback succeeds with 0 GC!)
    bool mobile_compute_fallback_enforced = true;
    {
        const char* src =
            "return function(mh, bok, bpass, pb)\n"
            "  local e1 = Stage.render.dispatch_compute('proc:erosion_normal_dt', 1, 1, 1, bok, pb)\n"
            "  local e2 = Stage.render.submit_custom_pass('proc:stylized_rim_dt', mh, bpass, pb)\n"
            "  return e1, e2\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
        CHECK(bc && luau_load(L, "=g14_neg2", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        const int fn_ref = lua_ref(L, -1); lua_pop(L, 1);
        free(bc);

        for (uint32_t tier = 0u; tier <= 1u; ++tier)
        {
            ph.init_scene();
            ph.active_tier = tier;
            const uint64_t dig0 = ph.state_digest();
            lua_getref(L, fn_ref);
            lua_getref(L, mesh_h_ref); lua_getref(L, bind_ok_ref); lua_getref(L, bind_pass_ref); lua_getref(L, param_b_ref);
            CHECK(lua_pcall(L, 4, 2, 0) == LUA_OK);
            const char* e1 = lua_tostring(L, -2);
            const char* e2 = lua_tostring(L, -1);
            mobile_compute_fallback_enforced &=
                (e1 && std::strcmp(e1, "tier_fallback_required") == 0) &&
                (e2 && std::strcmp(e2, "tier_fallback_required") == 0) &&
                (ph.custom_passes_active == 0u && ph.compute_kernels_active == 0u) &&
                (ph.state_digest() == dig0);
            lua_pop(L, 2);
        }
        // Verify CPU tile fallback succeeds on ML with 0 GC allocs
        const char* src_fb =
            "return function(th, nr, px)\n"
            "  local n = KernelMath.noise_fill_tile_buf(nr, px, 1)\n"
            "  local e = Stage.render.upload_texture_rect(th, 0, 0, 16, 16, px)\n"
            "  return n, e\n"
            "end\n";
        char* bc_fb = luau_compile(src_fb, std::strlen(src_fb), &copts, &sz);
        CHECK(bc_fb && luau_load(L, "=g14_neg2_fb", bc_fb, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        const int fb_ref = lua_ref(L, -1); lua_pop(L, 1);
        free(bc_fb);
        ph.active_tier = 0u;
        slab.begin_hook();
        lua_getref(L, fb_ref); lua_getref(L, tex_h_ref); lua_getref(L, nreq_b_ref); lua_getref(L, px_b_ref);
        CHECK(lua_pcall(L, 3, 2, 0) == LUA_OK);
        slab.end_hook();
        mobile_compute_fallback_enforced &=
            (lua_tointeger(L, -2) == 256) && lua_isnil(L, -1) && (slab.hook_onallocate_events == 0);
        lua_pop(L, 2);
    }
    CHECK(mobile_compute_fallback_enforced);

    // (3) dynamic_pool_bounds_enforced (ML 256 KiB mesh / 1 MiB tex caps + rect OOB rejected with 0 partial alloc!)
    bool dynamic_pool_bounds_enforced = false;
    {
        ph.init_scene();
        ph.active_tier = 0u;
        const uint64_t dig0 = ph.state_digest();
        const uint32_t m_used0 = ph.mesh_pool_used_bytes;
        const uint32_t t_used0 = ph.tex_pool_used_bytes;
        const char* src =
            "return function(th, px)\n"
            "  local mh, e1 = Stage.mesh.create_dynamic_mesh(20000, 60000)\n"
            "  local th2, e2 = Stage.render.create_dynamic_texture(512, 512, 'rgba16_float')\n"
            "  local e3 = Stage.render.upload_texture_rect(th, 12, 0, 16, 16, px)\n"
            "  return mh == nil and e1 == 'pool_exhausted', th2 == nil and e2 == 'pool_exhausted', e3 == 'invalid_arg'\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
        CHECK(bc && luau_load(L, "=g14_neg3", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        lua_getref(L, tex_h_ref); lua_getref(L, px_b_ref);
        CHECK(lua_pcall(L, 2, 3, 0) == LUA_OK);
        dynamic_pool_bounds_enforced =
            (lua_toboolean(L, -3) != 0) && (lua_toboolean(L, -2) != 0) && (lua_toboolean(L, -1) != 0) &&
            (ph.mesh_pool_used_bytes == m_used0) && (ph.tex_pool_used_bytes == t_used0) &&
            (ph.state_digest() == dig0);
        lua_pop(L, 3);
    }
    CHECK(dynamic_pool_bounds_enforced);

    // (4) l5_to_l4_readback_blocked (0x4000 readback flag -> so6_denied, missing grants -> SAP005, L5 tier/upload leaves L4 WFC bit-identical!)
    bool l5_to_l4_readback_blocked = true;
    {
        ph.init_scene();
        const uint64_t dig0 = ph.state_digest();
        const uint64_t wfc_dig0 = ph.l4_wfc_digest();
        const char* src_rb =
            "return function(brb, pb)\n"
            "  return Stage.render.dispatch_compute('proc:erosion_normal_dt', 1, 1, 1, brb, pb)\n"
            "end\n";
        size_t sz = 0;
        char* bc = luau_compile(src_rb, std::strlen(src_rb), &copts, &sz);
        CHECK(bc && luau_load(L, "=g14_neg4_rb", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        lua_getref(L, bind_rb_ref); lua_getref(L, param_b_ref);
        CHECK(lua_pcall(L, 2, 1, 0) == LUA_OK);
        const char* erb = lua_tostring(L, -1);
        l5_to_l4_readback_blocked &= (erb && std::strcmp(erb, "so6_denied") == 0) && (ph.state_digest() == dig0);
        lua_pop(L, 1);

        auto expect_sap005 = [&](const char* src, int r1, int r2, int r3, int nargs) -> bool {
            size_t bsz = 0;
            char* b = luau_compile(src, std::strlen(src), &copts, &bsz);
            CHECK(b && luau_load(L, "=g14_neg4_g", b, bsz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
            free(b);
            if (nargs >= 1) lua_getref(L, r1);
            if (nargs >= 2) lua_getref(L, r2);
            if (nargs >= 3) lua_getref(L, r3);
            const int st = lua_pcall(L, nargs, 1, 0);
            if (st == LUA_OK) { lua_pop(L, 1); return false; }
            const char* err = lua_tostring(L, -1);
            const bool ok = (err != nullptr && std::strstr(err, "SAP005") != nullptr);
            lua_pop(L, 1);
            return ok;
        };
        ph.grant_mask = kGrantAll & ~kGrantStageMesh;
        l5_to_l4_readback_blocked &= expect_sap005("return function(mh, vb, ib) return Stage.mesh.upload_dynamic_mesh(mh, vb, 128, ib, 192, vector.create(0,0,0), vector.create(1,1,1)) end", mesh_h_ref, vtx_in_ref, idx_b_ref, 3);
        ph.grant_mask = kGrantAll & ~kGrantStageRender;
        l5_to_l4_readback_blocked &= expect_sap005("return function(th, px) return Stage.render.upload_texture_rect(th, 0, 0, 16, 16, px) end", tex_h_ref, px_b_ref, 0, 2);
        ph.grant_mask = kGrantAll & ~kGrantSimCraft;
        l5_to_l4_readback_blocked &= expect_sap005("return function(wh, ob) return Craft.wfc_result_buf(wh, ob, 64) end", wfc_h_ref, wfc_out_ref, 0, 2);
        ph.grant_mask = kGrantAll;

        // Mutate L5 tier (DH -> ML) and run L5 uploads -> L4 WFC bytes & digest MUST remain bit-identical!
        std::array<uint8_t, ProcGenBatchHost::kWfcCells * sizeof(WfcCellOut16)> wfc_a{};
        std::array<uint8_t, ProcGenBatchHost::kWfcCells * sizeof(WfcCellOut16)> wfc_b{};
        const uint64_t wh = pack_handle64(0u, 1u, KIND_WFC_SESSION);
        CHECK(ph.read_wfc_result_buf_bytes(wh, wfc_a.data(), wfc_a.size(), ProcGenBatchHost::kWfcCells) == ProcGenBatchHost::kWfcCells);
        ph.active_tier = 0u;
        CHECK(ph.upload_dynamic_mesh_bytes(pack_handle64(0u, 1u, KIND_DYNAMIC_MESH),
                                           static_cast<const uint8_t*>(vtx_in_raw), sizeof(ph.verts), ProcGenBatchHost::kNumVerts,
                                           static_cast<const uint8_t*>(idx_raw), sizeof(ph.indices), ProcGenBatchHost::kNumIndices,
                                           &ph.mesh_bounds[0][0], &ph.mesh_bounds[0][3]) == nullptr);
        CHECK(ph.read_wfc_result_buf_bytes(wh, wfc_b.data(), wfc_b.size(), ProcGenBatchHost::kWfcCells) == ProcGenBatchHost::kWfcCells);
        l5_to_l4_readback_blocked &= (wfc_a == wfc_b) && (ph.l4_wfc_digest() == wfc_dig0);
    }
    CHECK(l5_to_l4_readback_blocked);

    // (5) texture_override_checked: a texture override reaches the row of its own material only (all 256 slots),
    // and a handle that is not a live material gives stale_handle with no write.
    bool texture_override_checked = true;
    {
        ph.init_scene();
        StageRenderCmdRing materials;
        materials.clear_state();
        uint64_t mats[StageRenderCmdRing::kMaterialSlots]{};
        for (uint64_t& m : mats)
            CHECK(materials.alloc_material(m));
        ph.materials = &materials;
        const uint64_t tex = pack_handle64(0u, 1u, KIND_DYNAMIC_TEX);
        const char* src =
            "return function(inst, slot, tex) return Stage.material.set_texture_override(inst, slot, tex) end";
        size_t sz = 0;
        char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
        CHECK(bc && luau_load(L, "=g14_tex_ovr", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        const int fn_ref = lua_ref(L, -1); lua_pop(L, 1);
        // The error that the call returns, or "" for nil.
        auto call = [&](uint64_t inst, int slot) -> std::string {
            lua_getref(L, fn_ref);
            lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(inst)), TAG_RESOURCE);
            lua_pushinteger(L, slot);
            lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(tex)), TAG_RESOURCE);
            CHECK(lua_pcall(L, 3, 1, 0) == LUA_OK);
            const std::string err = lua_isnil(L, -1) ? "" : lua_tostring(L, -1);
            lua_pop(L, 1);
            return err;
        };
        const uint64_t dig0 = ph.state_digest();
        texture_override_checked &= call(pack_handle64(70u, 9u, KIND_CITIZEN), 0) == "stale_handle";
        texture_override_checked &= call(pack_handle64(5000u, 1u, KIND_STAGE_MATERIAL_INST), 0) == "stale_handle";
        texture_override_checked &= call(mats[70], 4) == "invalid_arg" && call(mats[70], -1) == "invalid_arg";
        CHECK(materials.free_material(mats[6]));
        texture_override_checked &= call(mats[6], 0) == "stale_handle";
        texture_override_checked &= ph.fastcall_hits == 0u && ph.state_digest() == dig0;
        texture_override_checked &= call(mats[70], 1).empty() && call(mats[255], 3).empty() && ph.fastcall_hits == 2u;
        for (uint32_t m = 0; m < ProcGenBatchHost::kMatOverrideRows; ++m)
            for (uint32_t s = 0; s < ProcGenBatchHost::kMatOverrideSlots; ++s)
                texture_override_checked &=
                    ph.mat_tex_overrides[m][s] == (((m == 70u && s == 1u) || (m == 255u && s == 3u)) ? tex : 0u);
        ph.materials = nullptr;
        lua_unref(L, fn_ref);
        ph.init_scene();
    }
    CHECK(texture_override_checked);

    // --- Arm A (512 scalar FFI/frame) vs Arm B (6 VM fastcalls via LBF 249, 248, 218, 250, 251, 219 = 98.83% FFI saved!) ---
    const char* src_v56_scalar =
        "return function(vtx_in, mesh_t, tex_t, comp_t, wfc_t, phase)\n"
        "  local acc = 0\n"
        "  local p16 = phase * 16\n"
        "  acc += ProcScalar.push_vertex(mesh_t[1], 0, 0.0, phase * 0.25, 0.0, 0x7F00, 0, 0xFF204080)\n"
        "  for i = 1, 127 do\n"
        "    local off = i * 16\n"
        "    local py = buffer.readu16(vtx_in, off + 2)\n"
        "    if i <= 7 then py -= p16 end\n"
        "    acc += ProcScalar.push_vertex(mesh_t[i + 1], i,\n"
        "      buffer.readu16(vtx_in, off + 0), py, buffer.readu16(vtx_in, off + 4),\n"
        "      buffer.readu16(vtx_in, off + 6), buffer.readu32(vtx_in, off + 8), buffer.readu32(vtx_in, off + 12))\n"
        "  end\n"
        "  local seed = 1337 + phase\n"
        "  for ty = 0, 15 do\n"
        "    local row = ty * 16\n"
        "    for tx = 0, 15 do\n"
        "      acc += ProcScalar.eval_noise_texel(tex_t[row + tx + 1], tx, ty, seed, 0, 0, 16384, 1, 1)\n"
        "    end\n"
        "  end\n"
        "  local pval = 256 + phase\n"
        "  for i = 0, 63 do\n"
        "    acc += ProcScalar.step_compute_cell(comp_t[i + 1], i, pval)\n"
        "  end\n"
        "  for i = 0, 63 do\n"
        "    acc += ProcScalar.read_wfc_cell(wfc_t[i + 1], i)\n"
        "  end\n"
        "  return acc\n"
        "end\n";

    const char* src_v57_batch =
        "local BMIN = vector.create(0, 0, 0)\n"
        "local BMAX = vector.create(4, 2, 4)\n"
        "return function(vtx_in, vtx_b, idx_b, nreq_b, px_b, bind_b, param_b, wfc_out, mh, th, wh, phase)\n"
        "  buffer.copy(vtx_b, 0, vtx_in, 0, 2048)\n"
        "  Stage.mesh.pack_vertex_ml16(vtx_b, 0, vector.create(0.0, phase * 0.25, 0.0), 0x7F00, 0, 0xFF204080)\n"
        "  local p16 = phase * 16\n"
        "  for i = 1, 7 do\n"
        "    local off = i * 16 + 2\n"
        "    buffer.writeu16(vtx_b, off, buffer.readu16(vtx_in, off) - p16)\n"
        "  end\n"
        "  local _e1 = Stage.mesh.upload_dynamic_mesh(mh, vtx_b, 128, idx_b, 192, BMIN, BMAX)\n"
        "  buffer.writeu32(nreq_b, 0, 1337 + phase)\n"
        "  local nt = KernelMath.noise_fill_tile_buf(nreq_b, px_b, 1)\n"
        "  local _e2 = Stage.render.upload_texture_rect(th, 0, 0, 16, 16, px_b)\n"
        "  buffer.writeu32(param_b, 0, 256 + phase)\n"
        "  local _e3 = Stage.render.dispatch_compute('proc:erosion_normal_dt', 1, 1, 1, bind_b, param_b)\n"
        "  local nw = Craft.wfc_result_buf(wh, wfc_out, 64)\n"
        "  return nt + nw + buffer.readu16(wfc_out, 6)\n"
        "end\n";

    size_t sz_a = 0, sz_b = 0;
    char* bc_a = luau_compile(src_v56_scalar, std::strlen(src_v56_scalar), &copts, &sz_a);
    char* bc_b = luau_compile(src_v57_batch,  std::strlen(src_v57_batch),  &copts, &sz_b);
    CHECK(bc_a && luau_load(L, "=pg_v56", bc_a, sz_a, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    const int ref_a = lua_ref(L, -1); lua_pop(L, 1);
    CHECK(bc_b && luau_load(L, "=pg_v57", bc_b, sz_b, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    const int ref_b = lua_ref(L, -1); lua_pop(L, 1);
    free(bc_a); free(bc_b);

    auto invoke_arm_a = [&](int32_t phase) -> double {
        lua_getref(L, ref_a);
        lua_getref(L, vtx_in_ref);
        lua_getref(L, mesh_tbls_ref);
        lua_getref(L, tex_tbls_ref);
        lua_getref(L, comp_tbls_ref);
        lua_getref(L, wfc_tbls_ref);
        lua_pushinteger(L, phase);
        CHECK(lua_pcall(L, 6, 1, 0) == LUA_OK);
        const double v = lua_tonumber(L, -1);
        lua_pop(L, 1);
        return v;
    };

    auto invoke_arm_b = [&](int32_t phase) -> double {
        lua_getref(L, ref_b);
        lua_getref(L, vtx_in_ref);
        lua_getref(L, vtx_b_ref);
        lua_getref(L, idx_b_ref);
        lua_getref(L, nreq_b_ref);
        lua_getref(L, px_b_ref);
        lua_getref(L, bind_ok_ref);
        lua_getref(L, param_b_ref);
        lua_getref(L, wfc_out_ref);
        lua_getref(L, mesh_h_ref);
        lua_getref(L, tex_h_ref);
        lua_getref(L, wfc_h_ref);
        lua_pushinteger(L, phase);
        CHECK(lua_pcall(L, 12, 1, 0) == LUA_OK);
        const double v = lua_tonumber(L, -1);
        lua_pop(L, 1);
        return v;
    };

    // Pre-timing bit-exact differential oracle!
    ph.init_scene();
    (void)invoke_arm_a(2);
    const uint64_t digest_a = ph.state_digest();
    const uint64_t ffi_a = ph.scalar_calls;
    CHECK(ffi_a == 512);

    ph.init_scene();
    (void)invoke_arm_b(2);
    const uint64_t digest_b = ph.state_digest();
    const uint64_t ffi_b = ph.fastcall_hits;
    CHECK(ffi_b == 6);
    CHECK(digest_a == digest_b);

    constexpr int Reps = 50;
    size_t hook_onalloc = 0;
    uint64_t total_fc_hits = 0;

    auto run_v56 = [&]() -> double {
        ph.init_scene();
        double acc = 0.0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            acc += invoke_arm_a(r & 3);
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    auto run_v57 = [&]() -> double {
        ph.init_scene();
        double acc = 0.0;
        slab.begin_hook();
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            acc += invoke_arm_b(r & 3);
        const uint64_t dt = thread_cpu_ns() - t0;
        slab.end_hook();
        hook_onalloc += slab.hook_onallocate_events;
        total_fc_hits += ph.fastcall_hits;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    double v56_us = 0.0, v57_us = 0.0, pct = 0.0;
    measure_paired(run_v56, run_v57, v56_us, v57_us, pct);
    CHECK(hook_onalloc == 0 && total_fc_hits >= 300);
    lua_close(L);

    const double ffi_saved = 100.0 * double(ffi_a - ffi_b) / double(ffi_a);
    return {v56_us, v57_us, pct, ffi_a, ffi_b, ffi_saved, hook_onalloc, total_fc_hits,
            (digest_a == digest_b), digest_b, sap024_runtime_wgsl_rejected,
            mobile_compute_fallback_enforced, dynamic_pool_bounds_enforced, l5_to_l4_readback_blocked, texture_override_checked};
}

// ============================================================================
// 15. Gate 15: pillar02_nav_ai_swarm_env_stage_batch
//     576 scalar FFI/frame (64 lanes x 9 Pillar-02 workstreams) vs 9 LBF fastcalls/frame
//     across LBF 224..228 (Sim) & 254..255 (Stage) = 98.44% FFI cut, 0 GC, 0 FMA,
//     bit-exact FNV-1a state_digest, and 4/4 hostile negative controls!
// ============================================================================
struct Pillar02GateResult
{
    double   v57_us = 0.0;
    double   v58_us = 0.0;
    double   saved_pct = 0.0;
    uint64_t v57_ffi = 0;
    uint64_t v58_ffi = 0;
    double   ffi_saved_pct = 0.0;
    uint64_t iters = 0;
    size_t   v5_hook_onallocate = 0;
    size_t   os_allocs = 0;
    uint64_t vm_fastcall_hits = 0;
    bool     state_digest_equal = false;
    uint64_t state_digest = 0;
    bool     g2_water_wind_canon_fp_enforced = false;
    bool     g8_stage_to_sim_isolation_enforced = false;
    bool     sap005_branchless_grant_denial_enforced = false;
    bool     st8_strobe_ratchet_and_so6_mount_enforced = false;
};

static inline Pillar02BatchHost& g15_host(lua_State* L)
{
    auto* ph = static_cast<Pillar02BatchHost*>(lua_callbacks(L)->userdata);
    CHECK(ph && ph->host_magic == Pillar02BatchHost::kHostMagic);
    return *ph;
}

static inline void g15_require_grant(lua_State* L, uint64_t grant, const char* domain)
{
    auto& ph = g15_host(L);
    if (!check_grant_branchless(ph.grant_mask, grant))
        luaL_error(L, "SAP005: %s grant denied", domain);
}

static int g15_find_path_step_scalar(lua_State* L)
{
    auto& ph = g15_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 1));
    const float fx = float(luaL_checknumber(L, 2));
    const float fy = float(luaL_checknumber(L, 3));
    const float fz = float(luaL_checknumber(L, 4));
    const float tx = float(luaL_checknumber(L, 5));
    const float ty = float(luaL_checknumber(L, 6));
    const float tz = float(luaL_checknumber(L, 7));
    const uint16_t area = static_cast<uint16_t>(luaL_checkunsigned(L, 8) & 0xFFFFu);
    const uint16_t maxp = static_cast<uint16_t>(luaL_checkunsigned(L, 9) & 0xFFFFu);
    (void)ph.eval_nav_path_lane(idx, fx, fy, fz, tx, ty, tz, area, maxp);
    lua_pushinteger(L, ph.nav_counts[idx & (Pillar02BatchHost::kLanes - 1u)]);
    return 1;
}

static int g15_eval_eqs_scalar(lua_State* L)
{
    auto& ph = g15_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 1));
    const float tx = float(luaL_checknumber(L, 2));
    const float ty = float(luaL_checknumber(L, 3));
    const float tz = float(luaL_checknumber(L, 4));
    const float rad = float(luaL_checknumber(L, 5));
    const uint32_t qh = luaL_checkunsigned(L, 6);
    const EqsScorePt16 pt = ph.eval_eqs_lane(idx, tx, ty, tz, rad, qh);
    lua_pushinteger(L, pt.score_f16);
    return 1;
}

static int g15_eval_sense_scalar(lua_State* L)
{
    auto& ph = g15_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 1));
    luaL_checktype(L, 2, LUA_TLIGHTUSERDATA);
    const uint64_t oh = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 2)));
    // The host picks the target and the sense, as it does for perception_batch.
    const auto in = Pillar02BatchHost::scene_sense_input(idx);
    const SensoryReport32 rep = ph.eval_sense_lane(idx, oh, in.target_h64, in.sense_band_alert, in.confidence_u16);
    lua_pushunsigned(L, rep.sense_band_alert);
    return 1;
}

static int g15_step_swarm_scalar(lua_State* L)
{
    auto& ph = g15_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 1));
    luaL_checktype(L, 2, LUA_TLIGHTUSERDATA);
    SwarmCmd32 cmd{};
    cmd.swarm_h64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 2)));
    cmd.target_h64 = 0ULL;
    cmd.dest_xyz[0] = float(luaL_checknumber(L, 3));
    cmd.dest_xyz[1] = float(luaL_checknumber(L, 4));
    cmd.dest_xyz[2] = float(luaL_checknumber(L, 5));
    cmd.cmd_kind = static_cast<uint16_t>(luaL_checkunsigned(L, 6) & 0xFFFFu);
    cmd.speed_flags = static_cast<uint16_t>(luaL_checkunsigned(L, 7) & 0xFFFFu);
    ph.step_swarm_lane(idx, cmd);
    lua_pushinteger(L, int(cmd.cmd_kind));
    return 1;
}

static int g15_sample_water_scalar(lua_State* L)
{
    auto& ph = g15_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 1));
    const float px = float(luaL_checknumber(L, 2));
    const float py = float(luaL_checknumber(L, 3));
    const float pz = float(luaL_checknumber(L, 4));
    const uint16_t fl = static_cast<uint16_t>(luaL_checkunsigned(L, 5) & 0xFFFFu);
    const WaterWindSample32 w = ph.eval_water_wind_lane(idx, px, py, pz, false, fl);
    lua_pushinteger(L, int(w.state_shelter_flags));
    return 1;
}

static int g15_set_hero_rig_scalar(lua_State* L)
{
    auto& ph = g15_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 1));
    luaL_checktype(L, 2, LUA_TLIGHTUSERDATA);
    const uint64_t ah = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 2)));
    HeroLightRig16 rig{};
    rig.w0 = luaL_checkunsigned(L, 3);
    rig.w1 = luaL_checkunsigned(L, 4);
    rig.w2 = luaL_checkunsigned(L, 5);
    rig.w3 = luaL_checkunsigned(L, 6);
    ph.apply_hero_rig_lane(idx, ah, rig);
    lua_pushinteger(L, 1);
    return 1;
}

static int g15_push_anim_cmd_scalar(lua_State* L)
{
    auto& ph = g15_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 1));
    luaL_checktype(L, 2, LUA_TLIGHTUSERDATA);
    AnimCmd32 cmd{};
    cmd.target_h64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 2)));
    cmd.op = static_cast<uint16_t>(luaL_checkunsigned(L, 3) & 0xFFFFu);
    cmd.param_or_slot = static_cast<uint16_t>(luaL_checkunsigned(L, 4) & 0xFFFFu);
    cmd.flags_blend_ticks = luaL_checkunsigned(L, 5);
    cmd.vec3[0] = float(luaL_checknumber(L, 6));
    cmd.vec3[1] = float(luaL_checknumber(L, 7));
    cmd.vec3[2] = float(luaL_checknumber(L, 8));
    cmd.aux_f32 = float(luaL_checknumber(L, 9));
    ph.apply_anim_lane(idx, cmd);
    lua_pushinteger(L, int(cmd.op));
    return 1;
}

static int g15_spawn_vfx_scalar(lua_State* L)
{
    auto& ph = g15_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 1));
    VfxSpawnCmd32 cmd{};
    cmd.pos[0] = float(luaL_checknumber(L, 2));
    cmd.pos[1] = float(luaL_checknumber(L, 3));
    cmd.pos[2] = float(luaL_checknumber(L, 4));
    cmd.scale_f16_dur_f16 = luaL_checkunsigned(L, 5);
    cmd.rot_oct24_flags8 = luaL_checkunsigned(L, 6);
    cmd.effect_hash = luaL_checkunsigned(L, 7);
    cmd.tint_rgba8 = luaL_checkunsigned(L, 8);
    cmd.owner_or_prio = luaL_checkunsigned(L, 9);
    ph.apply_vfx_lane(idx, cmd);
    lua_pushinteger(L, 1);
    return 1;
}

static int g15_splat_interact_scalar(lua_State* L)
{
    auto& ph = g15_host(L);
    ++ph.scalar_calls;
    const uint32_t idx = uint32_t(luaL_checkinteger(L, 1));
    InteractSplat32 s{};
    s.pos_xyz[0] = float(luaL_checknumber(L, 2));
    s.pos_xyz[1] = float(luaL_checknumber(L, 3));
    s.pos_xyz[2] = float(luaL_checknumber(L, 4));
    s.radius_m = float(luaL_checknumber(L, 5));
    s.dir_xz[0] = float(luaL_checknumber(L, 6));
    s.dir_xz[1] = float(luaL_checknumber(L, 7));
    s.strength_f16_depth_f16 = luaL_checkunsigned(L, 8);
    s.channel_flags = luaL_checkunsigned(L, 9);
    ph.apply_splat_lane(idx, s);
    lua_pushinteger(L, 1);
    return 1;
}

// --- Arm B fallback C closures (invoked when grant denied or hostile input triggers fallback) ---
static int g15_world_sample_water_batch_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimWorld, "World");
    size_t len = 0;
    auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int c = whole_i32(luaL_checknumber(L, 2));
    luaL_argcheck(L, c >= 0 && c <= 64 && size_t(c) * sizeof(WaterWindSample32) <= len, 2, "bounds");
    lua_pushunsigned(L, g15_host(L).sample_water_wind_batch_bytes(raw, len, uint32_t(c), false));
    return 1;
}

static int g15_world_sample_wind_batch_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimWorld, "World");
    size_t len = 0;
    auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int c = whole_i32(luaL_checknumber(L, 2));
    luaL_argcheck(L, c >= 0 && c <= 64 && size_t(c) * sizeof(WaterWindSample32) <= len, 2, "bounds");
    lua_pushunsigned(L, g15_host(L).sample_water_wind_batch_bytes(raw, len, uint32_t(c), true));
    return 1;
}

static int g15_world_set_weather_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimWorld, "World");
    auto& ph = g15_host(L);
    if (!ph.confirmed_tick) { ++ph.cmds_rejected; lua_pushliteral(L, "unconfirmed_tick"); return 1; }
    const float wi = float(luaL_checknumber(L, 2));
    ph.weather_intensity = std::isfinite(wi) ? std::max(0.0f, std::min(1.0f, wi)) : 0.0f;
    lua_pushnil(L);
    return 1;
}

static int g15_nav_find_paths_batch_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimNav, "Nav");
    size_t rl = 0, pl = 0, cl = 0;
    const auto* rr = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rl));
    auto* pr = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &pl));
    auto* cr = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &cl));
    const int c = whole_i32(luaL_checknumber(L, 4));
    luaL_argcheck(L, c >= 0 && c <= 64 && size_t(c) * sizeof(NavPathReq32) <= rl && size_t(c) * sizeof(NavPathPt16) <= pl &&
                         size_t(c) * sizeof(uint16_t) <= cl && (c == 0 || (rr != pr && rr != cr && pr != cr)), 4, "bounds");
    lua_pushunsigned(L, g15_host(L).find_paths_batch_bytes(rr, rl, pr, pl, cr, cl, uint32_t(c)));
    return 1;
}

static int g15_nav_tile_stats_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimNav, "Nav");
    luaL_checkvector(L, 1);
    lua_pushinteger(L, 0); lua_pushinteger(L, int(g15_host(L).active_nav_cuts));
    lua_pushinteger(L, 0); lua_pushinteger(L, 64);
    return 4;
}

static int g15_ai_eqs_query_batch_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimAi, "Ai");
    size_t rl = 0, ol = 0;
    const auto* rr = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rl));
    auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &ol));
    const int c = whole_i32(luaL_checknumber(L, 3));
    luaL_argcheck(L, c >= 0 && c <= 64 && size_t(c) * sizeof(EqsReq32) <= rl && size_t(c) * sizeof(EqsScorePt16) <= ol, 3, "bounds");
    lua_pushunsigned(L, g15_host(L).eqs_query_batch_bytes(rr, rl, oraw, ol, uint32_t(c)));
    return 1;
}

static int g15_ai_perception_batch_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimAi, "Ai");
    size_t hl = 0, ol = 0;
    const auto* hr = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &hl));
    auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &ol));
    const int c = whole_i32(luaL_checknumber(L, 3));
    luaL_argcheck(L, c >= 0 && c <= 64 && size_t(c) * sizeof(uint64_t) <= hl && size_t(c) * sizeof(SensoryReport32) <= ol &&
                         (c == 0 || hr != oraw), 3, "bounds");
    lua_pushunsigned(L, g15_host(L).perception_batch_bytes(hr, hl, oraw, ol, uint32_t(c)));
    return 1;
}

static int g15_ai_light_gem_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimAi, "Ai");
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    if (is_stage_only_handle64(h))
        luaL_error(L, "SAP042: Stage-only handle rejected in Ai");
    lua_pushnumber(L, 0.5); lua_pushinteger(L, 1);
    return 2;
}

static int g15_mounts_submit_swarm_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimMounts, "Mounts");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int c = whole_i32(luaL_checknumber(L, 2));
    const char* err = (c >= 0) ? g15_host(L).submit_swarm_cmds_batch_bytes(raw, len, uint32_t(c)) : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g15_mounts_read_swarms_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimMounts, "Mounts");
    size_t hl = 0, ol = 0;
    const auto* hr = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &hl));
    auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &ol));
    const int c = whole_i32(luaL_checknumber(L, 3));
    luaL_argcheck(L, c >= 0 && c <= 64 && size_t(c) * sizeof(uint64_t) <= hl && size_t(c) * sizeof(SwarmState32) <= ol &&
                         (c == 0 || hr != oraw), 3, "bounds");
    lua_pushunsigned(L, g15_host(L).read_swarms_batch_bytes(hr, hl, oraw, ol, uint32_t(c)));
    return 1;
}

static int g15_mounts_flight_state_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimMounts, "Mounts");
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    if (is_stage_only_handle64(h))
        luaL_error(L, "SAP042: Stage-only handle rejected in Mounts");
    lua_pushinteger(L, 2); lua_pushnumber(L, 18.0); lua_pushnumber(L, 0.05);
    lua_pushnumber(L, 24.0); lua_pushboolean(L, 0); lua_pushnumber(L, 0.9);
    return 6;
}

static int g15_fields_submit_impulses_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimFields, "Fields");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int c = whole_i32(luaL_checknumber(L, 2));
    const char* err = (c >= 0) ? g15_host(L).submit_spell_impulses_batch_bytes(raw, len, uint32_t(c)) : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g15_fields_carve_sdf_fb(lua_State* L)
{
    g15_require_grant(L, kGrantSimFields, "Fields");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int c = whole_i32(luaL_checknumber(L, 2));
    const char* err = (c >= 0) ? g15_host(L).carve_sdf_batch_bytes(raw, len, uint32_t(c)) : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g15_stage_light_submit_rigs_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageLight, "Stage.light");
    size_t al = 0, rl = 0;
    const auto* ar = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &al));
    const auto* rr = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &rl));
    const int c = whole_i32(luaL_checknumber(L, 3));
    const char* err = (c >= 0) ? g15_host(L).submit_hero_rigs_batch_bytes(ar, al, rr, rl, uint32_t(c)) : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g15_stage_light_cluster_stats_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageLight, "Stage.light");
    auto& ph = g15_host(L);
    uint32_t cs[5]{};
    ph.lights.cluster_stats(cs);
    for (uint32_t v : cs)
        lua_pushunsigned(L, v);
    return 5;
}

static int g15_stage_anim_batch_submit_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageAnim, "Stage.anim");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int c = whole_i32(luaL_checknumber(L, 2));
    const char* err = (c >= 0) ? g15_host(L).submit_anim_batch_bytes(raw, len, uint32_t(c)) : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g15_stage_anim_stats_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageAnim, "Stage.anim");
    lua_pushinteger(L, 64); lua_pushinteger(L, 128); lua_pushinteger(L, 256); lua_pushinteger(L, 42);
    return 4;
}

static int g15_stage_vfx_spawn_batch_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageVfx, "Stage.vfx");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int c = whole_i32(luaL_checknumber(L, 2));
    const char* err = (c >= 0) ? g15_host(L).submit_vfx_batch_bytes(raw, len, uint32_t(c)) : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g15_stage_vfx_stats_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageVfx, "Stage.vfx");
    auto& ph = g15_host(L);
    lua_pushinteger(L, int(ph.vfx_emitters)); lua_pushinteger(L, int(ph.vfx_particles));
    lua_pushinteger(L, int(ph.vfx_tboc_culled)); lua_pushinteger(L, int(ph.vfx_sharp_count));
    return 4;
}

static int g15_stage_render_submit_splats_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageRender, "Stage.render");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int c = whole_i32(luaL_checknumber(L, 2));
    const char* err = (c >= 0) ? g15_host(L).submit_interact_splats_batch_bytes(raw, len, uint32_t(c)) : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g15_stage_render_set_foliage_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageRender, "Stage.render");
    auto& ph = g15_host(L);
    ph.foliage_lod_bias = float(luaL_checknumber(L, 1));
    ph.foliage_wind_scale = float(luaL_checknumber(L, 2));
    return 0;
}

static int g15_stage_post_set_strobe_guard_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStagePost, "Stage.post");
    auto& ph = g15_host(L);
    const bool strict_req = lua_toboolean(L, 1) != 0;
    ph.st8.set_strict(strict_req);
    lua_pushnil(L);
    return 1;
}

static int g15_stage_post_strobe_budget_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStagePost, "Stage.post");
    const auto& ph = g15_host(L);
    lua_pushinteger(L, int(ph.st8.flashes_in_window));
    lua_pushinteger(L, int(ph.st8.max_flashes_per_sec));
    lua_pushboolean(L, ph.st8.strict_latched ? 1 : 0);
    lua_pushinteger(L, 0);
    return 4;
}

static int g15_stage_cinema_submit_track_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageCinema, "Stage.cinema");
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int c = whole_i32(luaL_checknumber(L, 2));
    const char* err = (c >= 0) ? g15_host(L).submit_cinema_track_batch_bytes(raw, len, uint32_t(c)) : "invalid_arg";
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int g15_stage_cinema_trigger_cutin_fb(lua_State* L)
{
    g15_require_grant(L, kGrantStageCinema, "Stage.cinema");
    auto& ph = g15_host(L);
    luaL_checkstring(L, 1);
    luaL_checktype(L, 2, LUA_TLIGHTUSERDATA);
    float applied_delta = 0.0f;
    if (!ph.st8.trigger_flash(0.05f, applied_delta))
    {
        ++ph.cmds_rejected;
        lua_pushnil(L);
        lua_pushliteral(L, "strobe_clamped");
        return 2;
    }
    uint64_t h64 = 0;
    if (const char* err = ph.start_cinema_track(float(luaL_optnumber(L, 4, 1.5)), h64))
    {
        lua_pushnil(L);
        lua_pushstring(L, err);
        return 2;
    }
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(h64)), TAG_RESOURCE);
    lua_pushnil(L);
    return 2;
}

static Pillar02GateResult bench_pillar02_nav_ai_swarm_env_stage_batch()
{
    SapphireVmSlab slab;
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    CHECK(L);
    SapphireVmSlab::attach_callbacks(L);
    luaL_openlibs(L);
    register_handle64_tags(L);

    Pillar02BatchHost p2;
    p2.init_scene();
    lua_callbacks(L)->userdata = &p2;

    // Arm A: 9 scalar C-closures (576 FFI/frame across 64 lanes)
    lua_createtable(L, 0, 9);
    lua_pushcfunction(L, g15_find_path_step_scalar, "find_path_step");     lua_setfield(L, -2, "find_path_step");
    lua_pushcfunction(L, g15_eval_eqs_scalar, "eval_eqs_lane");            lua_setfield(L, -2, "eval_eqs_lane");
    lua_pushcfunction(L, g15_eval_sense_scalar, "eval_sense_lane");        lua_setfield(L, -2, "eval_sense_lane");
    lua_pushcfunction(L, g15_step_swarm_scalar, "step_swarm_scalar");      lua_setfield(L, -2, "step_swarm_scalar");
    lua_pushcfunction(L, g15_sample_water_scalar, "sample_water_scalar");  lua_setfield(L, -2, "sample_water_scalar");
    lua_pushcfunction(L, g15_set_hero_rig_scalar, "set_hero_rig_scalar");  lua_setfield(L, -2, "set_hero_rig_scalar");
    lua_pushcfunction(L, g15_push_anim_cmd_scalar, "push_anim_cmd");       lua_setfield(L, -2, "push_anim_cmd");
    lua_pushcfunction(L, g15_spawn_vfx_scalar, "spawn_vfx");               lua_setfield(L, -2, "spawn_vfx");
    lua_pushcfunction(L, g15_splat_interact_scalar, "splat_interact");     lua_setfield(L, -2, "splat_interact");
    lua_setglobal(L, "P2Scalar");

    // Arm B: canonical v5.8 LBF-wired global namespaces + fallback closures
    lua_createtable(L, 0, 3);
    lua_pushcfunction(L, g15_world_sample_water_batch_fb, "sample_water_batch"); lua_setfield(L, -2, "sample_water_batch");
    lua_pushcfunction(L, g15_world_sample_wind_batch_fb, "sample_wind_batch");   lua_setfield(L, -2, "sample_wind_batch");
    lua_pushcfunction(L, g15_world_set_weather_fb, "set_weather");               lua_setfield(L, -2, "set_weather");
    lua_setglobal(L, "World");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g15_nav_find_paths_batch_fb, "find_paths_batch"); lua_setfield(L, -2, "find_paths_batch");
    lua_pushcfunction(L, g15_nav_tile_stats_fb, "tile_stats_fast");        lua_setfield(L, -2, "tile_stats_fast");
    lua_setglobal(L, "Nav");

    lua_createtable(L, 0, 3);
    lua_pushcfunction(L, g15_ai_eqs_query_batch_fb, "eqs_query_batch");     lua_setfield(L, -2, "eqs_query_batch");
    lua_pushcfunction(L, g15_ai_perception_batch_fb, "perception_batch");   lua_setfield(L, -2, "perception_batch");
    lua_pushcfunction(L, g15_ai_light_gem_fb, "light_gem_fast");            lua_setfield(L, -2, "light_gem_fast");
    lua_setglobal(L, "Ai");

    lua_createtable(L, 0, 3);
    lua_pushcfunction(L, g15_mounts_submit_swarm_fb, "submit_swarm_cmds_batch"); lua_setfield(L, -2, "submit_swarm_cmds_batch");
    lua_pushcfunction(L, g15_mounts_read_swarms_fb, "read_swarms_batch");        lua_setfield(L, -2, "read_swarms_batch");
    lua_pushcfunction(L, g15_mounts_flight_state_fb, "flight_state_fast");       lua_setfield(L, -2, "flight_state_fast");
    lua_setglobal(L, "Mounts");

    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g15_fields_submit_impulses_fb, "submit_spell_impulses_batch"); lua_setfield(L, -2, "submit_spell_impulses_batch");
    lua_pushcfunction(L, g15_fields_carve_sdf_fb, "carve_sdf_batch");                   lua_setfield(L, -2, "carve_sdf_batch");
    lua_setglobal(L, "Fields");

    lua_createtable(L, 0, 5);
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g15_stage_light_submit_rigs_fb, "submit_hero_rigs_batch"); lua_setfield(L, -2, "submit_hero_rigs_batch");
    lua_pushcfunction(L, g15_stage_light_cluster_stats_fb, "cluster_stats_fast");   lua_setfield(L, -2, "cluster_stats_fast");
    lua_setfield(L, -2, "light");
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g15_stage_anim_batch_submit_fb, "batch_submit"); lua_setfield(L, -2, "batch_submit");
    lua_pushcfunction(L, g15_stage_anim_stats_fb, "anim_stats_fast");     lua_setfield(L, -2, "anim_stats_fast");
    lua_setfield(L, -2, "anim");
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g15_stage_vfx_spawn_batch_fb, "spawn_batch");   lua_setfield(L, -2, "spawn_batch");
    lua_pushcfunction(L, g15_stage_vfx_stats_fb, "vfx_stats_fast");      lua_setfield(L, -2, "vfx_stats_fast");
    lua_setfield(L, -2, "vfx");
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g15_stage_render_submit_splats_fb, "submit_interact_splats_batch"); lua_setfield(L, -2, "submit_interact_splats_batch");
    lua_pushcfunction(L, g15_stage_render_set_foliage_fb, "set_foliage_params");             lua_setfield(L, -2, "set_foliage_params");
    lua_setfield(L, -2, "render");
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g15_stage_post_set_strobe_guard_fb, "set_strobe_guard");   lua_setfield(L, -2, "set_strobe_guard");
    lua_pushcfunction(L, g15_stage_post_strobe_budget_fb, "strobe_budget_fast");    lua_setfield(L, -2, "strobe_budget_fast");
    lua_setfield(L, -2, "post");
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, g15_stage_cinema_submit_track_fb, "submit_track_batch"); lua_setfield(L, -2, "submit_track_batch");
    lua_pushcfunction(L, g15_stage_cinema_trigger_cutin_fb, "trigger_cutin");     lua_setfield(L, -2, "trigger_cutin");
    lua_setfield(L, -2, "cinema");
    lua_setglobal(L, "Stage");

    auto make_handle_arr = [&](auto fn) -> int {
        lua_createtable(L, int(Pillar02BatchHost::kLanes), 0);
        for (uint32_t i = 0; i < Pillar02BatchHost::kLanes; ++i)
        {
            const uint64_t h = fn(i);
            lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(h)), TAG_ENTITY);
            lua_rawseti(L, -2, int(i + 1));
        }
        int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };
    const int act_t_ref = make_handle_arr([](uint32_t i) { return pack_handle64(100u + i, 1u, KIND_ACTOR); });
    const int sw_h_ref  = make_handle_arr([](uint32_t i) { return pack_handle64(i, 1u, KIND_SWARM); });

    auto make_buf = [&](size_t bytes, void** out_ptr = nullptr) -> int {
        void* p = lua_newbuffer(L, bytes);
        std::memset(p, 0, bytes);
        if (out_ptr) *out_ptr = p;
        int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };
    constexpr size_t N = Pillar02BatchHost::kLanes;
    void* nav_req_in_raw = nullptr; const int nav_req_in_ref = make_buf(N * sizeof(NavPathReq32), &nav_req_in_raw);
    const int nav_req_ref = make_buf(N * sizeof(NavPathReq32));
    const int nav_pts_ref = make_buf(N * sizeof(NavPathPt16));
    const int nav_cnt_ref = make_buf(N * sizeof(uint16_t));
    void* eqs_req_in_raw = nullptr; const int eqs_req_in_ref = make_buf(N * sizeof(EqsReq32), &eqs_req_in_raw);
    const int eqs_req_ref = make_buf(N * sizeof(EqsReq32));
    const int eqs_out_ref = make_buf(N * sizeof(EqsScorePt16));
    void* obs_in_raw = nullptr;   const int obs_in_ref   = make_buf(N * sizeof(uint64_t), &obs_in_raw);
    const int obs_b_ref   = make_buf(N * sizeof(uint64_t));
    const int sens_out_ref = make_buf(N * sizeof(SensoryReport32));
    void* sw_cmd_in_raw = nullptr;  const int sw_cmd_in_ref  = make_buf(N * sizeof(SwarmCmd32), &sw_cmd_in_raw);
    const int sw_cmd_ref  = make_buf(N * sizeof(SwarmCmd32));
    void* ww_in_raw = nullptr;   const int ww_in_ref   = make_buf(N * sizeof(WaterWindSample32), &ww_in_raw);
    const int ww_b_ref    = make_buf(N * sizeof(WaterWindSample32));
    void* act_in_raw = nullptr;   const int act_in_ref   = make_buf(N * sizeof(uint64_t), &act_in_raw);
    const int act_b_ref   = make_buf(N * sizeof(uint64_t));
    void* rig_in_raw = nullptr;   const int rig_in_ref   = make_buf(N * sizeof(HeroLightRig16), &rig_in_raw);
    const int rig_b_ref   = make_buf(N * sizeof(HeroLightRig16));
    void* anim_in_raw = nullptr;  const int anim_in_ref  = make_buf(N * sizeof(AnimCmd32), &anim_in_raw);
    const int anim_b_ref  = make_buf(N * sizeof(AnimCmd32));
    void* vfx_in_raw = nullptr;   const int vfx_in_ref   = make_buf(N * sizeof(VfxSpawnCmd32), &vfx_in_raw);
    const int vfx_b_ref   = make_buf(N * sizeof(VfxSpawnCmd32));
    void* splat_in_raw = nullptr; const int splat_in_ref = make_buf(N * sizeof(InteractSplat32), &splat_in_raw);
    const int splat_b_ref = make_buf(N * sizeof(InteractSplat32));

    const HeroLightRig16 kDefaultHeroRig = HeroLightRig16::pack(
        0.5f, 0.75f, 0.25f, 0.75f, 1.0f, 0.75f, 0.5f, 0.25f, 0.5f, 0.5f, 0.75f, 0.85f, 45.0f, 0.2f, 0.4f, 0.8f, true);

    for (uint32_t i = 0; i < N; ++i)
    {
        const uint64_t ah = pack_handle64(100u + i, 1u, KIND_ACTOR);
        const uint64_t sh = pack_handle64(i, 1u, KIND_SWARM);

        NavPathReq32 nr{};
        nr.from_xyz[0] = float(i) * 1.5f; nr.from_xyz[1] = 0.0f; nr.from_xyz[2] = float(i & 7u) * 2.0f;
        nr.radius_f16_flags_u16 = 0x3800u;
        nr.to_xyz[0] = 20.0f + float(i) * 0.5f; nr.to_xyz[1] = 1.0f; nr.to_xyz[2] = float(i) * 1.25f;
        nr.area_mask_u16_max_pts_u16 = 1u | (8u << 16);
        std::memcpy(static_cast<uint8_t*>(nav_req_in_raw) + size_t(i) * sizeof(nr), &nr, sizeof(nr));

        EqsReq32 er{};
        er.observer_h64 = ah;
        er.query_hash = 0x1000u + i;
        er.max_hits_u16_flags_u16 = 4u;
        er.target_xyz[0] = float(i) * 2.0f; er.target_xyz[1] = 0.0f; er.target_xyz[2] = float(i & 7u) * 1.5f;
        er.radius_m = 12.0f;
        std::memcpy(static_cast<uint8_t*>(eqs_req_in_raw) + size_t(i) * sizeof(er), &er, sizeof(er));

        std::memcpy(static_cast<uint8_t*>(obs_in_raw) + size_t(i) * sizeof(uint64_t), &ah, sizeof(ah));
        std::memcpy(static_cast<uint8_t*>(act_in_raw) + size_t(i) * sizeof(uint64_t), &ah, sizeof(ah));

        SwarmCmd32 sc{};
        sc.swarm_h64 = sh; sc.target_h64 = 0ULL;
        sc.dest_xyz[0] = 24.0f + float(i) * 0.5f; sc.dest_xyz[1] = 12.0f; sc.dest_xyz[2] = float(i & 7u) * 2.0f;
        sc.cmd_kind = uint16_t(i & 1u);
        sc.speed_flags = 16u;
        std::memcpy(static_cast<uint8_t*>(sw_cmd_in_raw) + size_t(i) * sizeof(sc), &sc, sizeof(sc));

        WaterWindSample32 ww{};
        ww.pos_xyz[0] = (i == 1u) ? -150.0f : ((i == 3u) ? 5500.0f : (float(i) * 1.5f));
        ww.pos_xyz[1] = (i & 1u) ? -0.5f : 0.25f;
        ww.pos_xyz[2] = (i == 2u) ? -150.0f : (float(i & 7u) * 2.0f);
        ww.state_shelter_flags = 0u;
        std::memcpy(static_cast<uint8_t*>(ww_in_raw) + size_t(i) * sizeof(ww), &ww, sizeof(ww));

        std::memcpy(static_cast<uint8_t*>(rig_in_raw) + size_t(i) * sizeof(kDefaultHeroRig), &kDefaultHeroRig, sizeof(kDefaultHeroRig));

        AnimCmd32 ac{};
        ac.target_h64 = ah;
        ac.op = uint16_t(ANIM_OP_SET_IK_TARGET + (i & 3u));
        ac.param_or_slot = uint16_t(i);
        ac.flags_blend_ticks = 4u;
        ac.vec3[0] = float(i) * 0.5f; ac.vec3[1] = 1.0f; ac.vec3[2] = 0.0f;
        ac.aux_f32 = 1.0f;
        std::memcpy(static_cast<uint8_t*>(anim_in_raw) + size_t(i) * sizeof(ac), &ac, sizeof(ac));

        VfxSpawnCmd32 vc{};
        vc.pos[0] = float(i) * 0.5f; vc.pos[1] = 1.5f; vc.pos[2] = float(i & 7u) * 1.25f;
        vc.scale_f16_dur_f16 = 0x3C003C00u;
        vc.rot_oct24_flags8 = 0x01000000u;
        vc.effect_hash = 0x56465800u + i;
        vc.tint_rgba8 = 0xFFE0C0FFu;
        vc.owner_or_prio = i;
        std::memcpy(static_cast<uint8_t*>(vfx_in_raw) + size_t(i) * sizeof(vc), &vc, sizeof(vc));

        InteractSplat32 sp{};
        sp.pos_xyz[0] = float(i) * 0.5f; sp.pos_xyz[1] = 0.0f; sp.pos_xyz[2] = float(i & 7u) * 0.5f;
        sp.radius_m = 1.5f; sp.dir_xz[0] = 1.0f; sp.dir_xz[1] = 0.0f;
        sp.strength_f16_depth_f16 = 0x3C003800u;
        sp.channel_flags = 7u;
        std::memcpy(static_cast<uint8_t*>(splat_in_raw) + size_t(i) * sizeof(sp), &sp, sizeof(sp));
    }

    luaL_sandbox(L);
    luaL_sandboxthread(L);

    lua_CompileOptions copts{};
    copts.optimizationLevel = 2;
    copts.debugLevel = 0;

    auto compile_fn = [&](const char* name, const char* src) -> int {
        size_t sz = 0;
        char* bc = luau_compile(src, std::strlen(src), &copts, &sz);
        CHECK(bc && luau_load(L, name, bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        const int ref = lua_ref(L, -1);
        lua_pop(L, 1);
        return ref;
    };

    // --- 4/4 Mandatory Hostile Negative Controls ---
    // (1) g2_water_wind_canon_fp_enforced: -0.0 -> +0.0, 4-state WaterSurfaceState, NaN/Inf/ML-cap rejected, 0 drift!
    bool g2_water_wind_canon_fp_enforced = false;
    {
        p2.init_scene();
        const int b4_ref = make_buf(4 * sizeof(WaterWindSample32));
        const int wb4_ref = make_buf(4 * sizeof(WaterWindSample32));
        void* imp_raw = nullptr; const int imp_ref = make_buf(20 * sizeof(SpellImpulseCmd64), &imp_raw);
        for (uint32_t i = 0; i < 20; ++i)
        {
            SpellImpulseCmd64 ic{};
            ic.radius_m = 4.0f; ic.radial_ns = 10.0f; ic.ttl_ticks = 4u;
            std::memcpy(static_cast<uint8_t*>(imp_raw) + size_t(i) * sizeof(ic), &ic, sizeof(ic));
        }

        const int ref_ok = compile_fn("=g15_neg1_ok",
            "return function(wb, wdb)\n"
            "  local neg0 = -0.0\n"
            "  buffer.writef32(wb, 0, neg0); buffer.writef32(wb, 4, neg0); buffer.writef32(wb, 8, neg0)\n"
            "  buffer.writeu16(wb, 28, bit32.lshift(1, 8))\n" // hint=1 -> state 0 (dry)
            "  buffer.writef32(wb, 32, 12.0); buffer.writef32(wb, 36, 0.0); buffer.writef32(wb, 40, 4.0)\n"
            "  buffer.writeu16(wb, 60, bit32.lshift(2, 8))\n" // hint=2 -> state 1 (liquid)
            "  buffer.writef32(wb, 64, 12.0); buffer.writef32(wb, 68, 0.0); buffer.writef32(wb, 72, -150.0)\n"
            "  buffer.writef32(wb, 96, 5500.0); buffer.writef32(wb, 100, 0.0); buffer.writef32(wb, 104, 0.0)\n"
            "  local n1 = World.sample_water_batch(wb, 4)\n"
            "  buffer.writef32(wdb, 0, neg0); buffer.writef32(wdb, 4, neg0); buffer.writef32(wdb, 8, neg0)\n"
            "  local n2 = World.sample_wind_batch(wdb, 1)\n"
            "  return n1, n2, buffer.readu32(wb, 0), buffer.readu32(wb, 12), buffer.readu16(wb, 28),\n"
            "         buffer.readu16(wb, 60), buffer.readu32(wb, 76), buffer.readu16(wb, 92),\n"
            "         buffer.readu32(wb, 108), buffer.readu16(wb, 124), buffer.readu32(wdb, 0)\n"
            "end\n");
        lua_getref(L, ref_ok); lua_getref(L, b4_ref); lua_getref(L, wb4_ref);
        CHECK(lua_pcall(L, 2, 11, 0) == LUA_OK);
        const bool ok_canon =
            lua_tointeger(L, -11) == 4 && lua_tointeger(L, -10) == 1 &&
            lua_tounsigned(L, -9) == 0u && lua_tounsigned(L, -8) == 0u && lua_tointeger(L, -7) == 0 &&
            lua_tointeger(L, -6) == 1 && lua_tounsigned(L, -5) == 0u && lua_tointeger(L, -4) == 2 &&
            lua_tounsigned(L, -3) == 0u && lua_tointeger(L, -2) == 3 && lua_tounsigned(L, -1) == 0u;
        lua_pop(L, 11);

        const uint64_t dig0 = p2.state_digest();
        const uint64_t rej0 = p2.cmds_rejected;
        const int ref_bad = compile_fn("=g15_neg1_bad",
            "return function(wb, ib)\n"
            "  buffer.writef32(wb, 0, 0/0)\n"
            "  local n1 = World.sample_water_batch(wb, 1)\n"
            "  buffer.writef32(wb, 0, math.huge)\n"
            "  local n2 = World.sample_water_batch(wb, 1)\n"
            "  local e_cap = Fields.submit_spell_impulses_batch(ib, 17)\n"
            "  buffer.writef32(ib, 0, 0/0)\n"
            "  local e_nan = Fields.submit_spell_impulses_batch(ib, 1)\n"
            "  return n1, n2, e_cap, e_nan\n"
            "end\n");
        p2.active_tier = 0u; // ML cap = 16 spell impulses
        lua_getref(L, ref_bad); lua_getref(L, b4_ref); lua_getref(L, imp_ref);
        CHECK(lua_pcall(L, 2, 4, 0) == LUA_OK);
        const char* e_cap = lua_tostring(L, -2);
        const char* e_nan = lua_tostring(L, -1);
        g2_water_wind_canon_fp_enforced =
            ok_canon && lua_tointeger(L, -4) == 0 && lua_tointeger(L, -3) == 0 &&
            (e_cap && std::strcmp(e_cap, "pool_exhausted") == 0) &&
            (e_nan && std::strcmp(e_nan, "invalid_arg") == 0) &&
            (p2.cmds_rejected == rej0 + 4u) &&
            (p2.state_digest() == dig0);
        lua_pop(L, 4);
        p2.active_tier = 3u;

        // A read returns a number, so a bad count or one buffer for input and output raises the script argument error.
        const int ref_raise = compile_fn("=g15_neg1_raise",
            "return function(b)\n" // 4 rows of 32 bytes
            "  return not pcall(function() return World.sample_water_batch(b, 5) end)\n"
            "    and not pcall(function() return World.sample_wind_batch(b, -1) end)\n"
            "    and not pcall(function() return Nav.find_paths_batch(b, b, b, 1) end)\n"
            "    and not pcall(function() return Ai.eqs_query_batch(b, b, 5) end)\n"
            "    and not pcall(function() return Ai.perception_batch(b, b, 1) end)\n"
            "    and not pcall(function() return Mounts.read_swarms_batch(b, b, 1) end)\n"
            "end\n");
        lua_getref(L, ref_raise); lua_getref(L, b4_ref);
        CHECK(lua_pcall(L, 1, 1, 0) == LUA_OK && lua_toboolean(L, -1));
        lua_pop(L, 1);
    }
    CHECK(g2_water_wind_canon_fp_enforced);

    // (2) g8_stage_to_sim_isolation_enforced: Stage handles rejected in Sim, 0x4000 readback rejected in Stage!
    bool g8_stage_to_sim_isolation_enforced = false;
    {
        p2.init_scene();
        const uint64_t dig0 = p2.state_digest();
        const uint64_t sim_dig0 = p2.sim_state_digest();
        const uint64_t rej0 = p2.cmds_rejected;

        push_handle64_kind(L, TAG_RESOURCE, 1u, 1u, KIND_RIBBON);       const int rib_ref = lua_ref(L, -1); lua_pop(L, 1);
        push_handle64_kind(L, TAG_RESOURCE, 2u, 1u, KIND_CINEMA_TRACK); const int cin_ref = lua_ref(L, -1); lua_pop(L, 1);
        push_handle64_kind(L, TAG_RESOURCE, 3u, 1u, KIND_WIND_VOLUME);  const int wnd_ref = lua_ref(L, -1); lua_pop(L, 1);

        void* h_bad_raw = nullptr; const int h_bad_ref = make_buf(sizeof(uint64_t), &h_bad_raw);
        const uint64_t stage_h = pack_handle64(1u, 1u, KIND_RIBBON);
        std::memcpy(h_bad_raw, &stage_h, sizeof(stage_h));

        void* eqs_bad_raw = nullptr; const int eqs_bad_ref = make_buf(sizeof(EqsReq32), &eqs_bad_raw);
        EqsReq32 eb{}; eb.observer_h64 = pack_handle64(2u, 1u, KIND_CINEMA_TRACK); eb.radius_m = 5.0f;
        std::memcpy(eqs_bad_raw, &eb, sizeof(eb));

        void* sw_bad_raw = nullptr; const int sw_bad_ref = make_buf(sizeof(SwarmCmd32), &sw_bad_raw);
        SwarmCmd32 sb{}; sb.swarm_h64 = pack_handle64(3u, 1u, KIND_WIND_VOLUME); sb.speed_flags = 16u;
        std::memcpy(sw_bad_raw, &sb, sizeof(sb));

        void* sp_rb_raw = nullptr; const int sp_rb_ref = make_buf(sizeof(InteractSplat32), &sp_rb_raw);
        InteractSplat32 sp{}; sp.radius_m = 1.0f; sp.channel_flags = 0x4000u;
        std::memcpy(sp_rb_raw, &sp, sizeof(sp));

        void* cm_rb_raw = nullptr; const int cm_rb_ref = make_buf(sizeof(CinemaTrackCmd32), &cm_rb_raw);
        CinemaTrackCmd32 cm{}; cm.flags_shutter = 0x4000u;
        std::memcpy(cm_rb_raw, &cm, sizeof(cm));

        const int eqs_o1 = make_buf(sizeof(EqsScorePt16));
        const int sens_o1 = make_buf(sizeof(SensoryReport32));
        const int sw_o1 = make_buf(sizeof(SwarmState32));

        auto must_sap042 = [&](const char* src, int href) -> bool {
            const int rfn = compile_fn("=g15_neg2_sap042", src);
            lua_getref(L, rfn); lua_getref(L, href);
            const int st = lua_pcall(L, 1, 1, 0);
            const char* e = lua_tostring(L, -1);
            const bool ok = (st != LUA_OK && e && std::strstr(e, "SAP042") != nullptr);
            lua_pop(L, 1);
            return ok;
        };
        const bool h_blk =
            must_sap042("return function(h) return Ai.light_gem_fast(h) end", rib_ref) &&
            must_sap042("return function(h) return Mounts.flight_state_fast(h) end", cin_ref) &&
            must_sap042("return function(h) return Mounts.flight_state_fast(h) end", wnd_ref);

        const int rbatch = compile_fn("=g15_neg2_batch",
            "return function(er, eo, hb, so, swc, swo, sp, cm)\n"
            "  local a = Ai.eqs_query_batch(er, eo, 1)\n"
            "  local b = Ai.perception_batch(hb, so, 1)\n"
            "  local c = Mounts.submit_swarm_cmds_batch(swc, 1)\n"
            "  local d = Mounts.read_swarms_batch(hb, swo, 1)\n"
            "  local e = Stage.render.submit_interact_splats_batch(sp, 1)\n"
            "  local f = Stage.cinema.submit_track_batch(cm, 1)\n"
            "  return a, b, c, d, e, f\n"
            "end\n");
        lua_getref(L, rbatch);
        lua_getref(L, eqs_bad_ref); lua_getref(L, eqs_o1);
        lua_getref(L, h_bad_ref); lua_getref(L, sens_o1);
        lua_getref(L, sw_bad_ref); lua_getref(L, sw_o1);
        lua_getref(L, sp_rb_ref); lua_getref(L, cm_rb_ref);
        CHECK(lua_pcall(L, 8, 6, 0) == LUA_OK);
        const char* sc = lua_tostring(L, -4);
        const char* se = lua_tostring(L, -2);
        const char* sf = lua_tostring(L, -1);
        g8_stage_to_sim_isolation_enforced =
            h_blk && lua_tointeger(L, -6) == 0 && lua_tointeger(L, -5) == 0 && lua_tointeger(L, -3) == 0 &&
            (sc && std::strcmp(sc, "so6_denied") == 0) &&
            (se && std::strcmp(se, "so6_denied") == 0) &&
            (sf && std::strcmp(sf, "so6_denied") == 0) &&
            (p2.cmds_rejected == rej0 + 6u) &&
            (p2.sim_state_digest() == sim_dig0) &&
            (p2.state_digest() == dig0);
        lua_pop(L, 6);
    }
    CHECK(g8_stage_to_sim_isolation_enforced);

    // (3) sap005_branchless_grant_denial_enforced: all 11 Pillar-02 grant bits tested across fastcall + non-fastcall!
    bool sap005_branchless_grant_denial_enforced = true;
    {
        p2.init_scene();
        const uint64_t dig0 = p2.state_digest();
        auto expect_sap005 = [&](uint64_t bit, const char* src, int r1, int r2, int r3, int nargs) -> bool {
            p2.grant_mask = kGrantAll & ~bit;
            const int fn_ref = compile_fn("=g15_neg3_g", src);
            lua_getref(L, fn_ref);
            if (nargs >= 1) lua_getref(L, r1);
            if (nargs >= 2) lua_getref(L, r2);
            if (nargs >= 3) lua_getref(L, r3);
            const int st = lua_pcall(L, nargs, 1, 0);
            const char* err = lua_tostring(L, -1);
            const bool ok = (st != LUA_OK && err != nullptr && std::strstr(err, "SAP005") != nullptr);
            lua_pop(L, 1);
            p2.grant_mask = kGrantAll;
            return ok;
        };
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantSimWorld,   "return function(b) return World.sample_water_batch(b, 1) end", ww_in_ref, 0, 0, 1);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantSimWorld,   "return function() return World.set_weather(1, 0.5) end", 0, 0, 0, 0);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantSimNav,     "return function(r, p, c) return Nav.find_paths_batch(r, p, c, 1) end", nav_req_in_ref, nav_pts_ref, nav_cnt_ref, 3);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantSimNav,     "return function() return Nav.tile_stats_fast(vector.create(0,0,0)) end", 0, 0, 0, 0);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantSimAi,      "return function(r, o) return Ai.eqs_query_batch(r, o, 1) end", eqs_req_in_ref, eqs_out_ref, 0, 2);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantSimMounts,  "return function(c) return Mounts.submit_swarm_cmds_batch(c, 1) end", sw_cmd_in_ref, 0, 0, 1);
        const int imp1_ref = make_buf(sizeof(SpellImpulseCmd64));
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantSimFields,  "return function(c) return Fields.carve_sdf_batch(c, 1) end", imp1_ref, 0, 0, 1);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStageRender,"return function(s) return Stage.render.submit_interact_splats_batch(s, 1) end", splat_in_ref, 0, 0, 1);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStageRender,"return function() Stage.render.set_foliage_params(0, 1); return 1 end", 0, 0, 0, 0);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStageLight, "return function(a, r) return Stage.light.submit_hero_rigs_batch(a, r, 1) end", act_in_ref, rig_in_ref, 0, 2);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStageLight, "return function() return Stage.light.cluster_stats_fast() end", 0, 0, 0, 0);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStagePost,  "return function() return Stage.post.strobe_budget_fast() end", 0, 0, 0, 0);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStageAnim,  "return function(a) return Stage.anim.batch_submit(a, 1) end", anim_in_ref, 0, 0, 1);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStageAnim,  "return function() return Stage.anim.anim_stats_fast() end", 0, 0, 0, 0);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStageVfx,   "return function(v) return Stage.vfx.spawn_batch(v, 1) end", vfx_in_ref, 0, 0, 1);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStageVfx,   "return function() return Stage.vfx.vfx_stats_fast() end", 0, 0, 0, 0);
        sap005_branchless_grant_denial_enforced &= expect_sap005(kGrantStageCinema,"return function(c) return Stage.cinema.submit_track_batch(c, 1) end", imp1_ref, 0, 0, 1);
        sap005_branchless_grant_denial_enforced &= (p2.state_digest() == dig0);
    }
    CHECK(sap005_branchless_grant_denial_enforced);

    // (4) st8_strobe_ratchet_and_so6_mount_enforced: one-way ST8 lock, back-to-back cutin, 0x8000 SwarmCmd32 SO6!
    bool st8_strobe_ratchet_and_so6_mount_enforced = false;
    {
        p2.init_scene();
        const uint64_t dig0 = p2.state_digest();
        void* rig_st8_raw = nullptr; const int rig_st8_ref = make_buf(sizeof(HeroLightRig16), &rig_st8_raw);
        // Key colour 24 is above the strict ST8 cap of 12.
        HeroLightRig16 rst = HeroLightRig16::pack(
            0.0f, 1.0f, 0.0f, 1.0f, 24.0f, 24.0f, 24.0f, 0.35f, 0.5f, 0.25f, 1.0f, 0.85f, 45.0f, 0.2f, 0.4f, 0.8f, true);
        std::memcpy(rig_st8_raw, &rst, sizeof(rst));

        void* cin_st8_raw = nullptr; const int cin_st8_ref = make_buf(sizeof(CinemaTrackCmd32), &cin_st8_raw);
        CinemaTrackCmd32 cst{}; cst.flags_shutter = 0x8000u;
        std::memcpy(cin_st8_raw, &cst, sizeof(cst));

        void* sw_so6_raw = nullptr; const int sw_so6_ref = make_buf(sizeof(SwarmCmd32), &sw_so6_raw);
        SwarmCmd32 sso{}; sso.swarm_h64 = pack_handle64(0u, 1u, KIND_SWARM); sso.speed_flags = 0x8000u;
        std::memcpy(sw_so6_raw, &sso, sizeof(sso));

        push_handle64_kind(L, TAG_ACTOR, 100u, 1u, KIND_ACTOR); const int a0_ref = lua_ref(L, -1); lua_pop(L, 1);

        // Accepted calls change the digest (the strict latch, the flash and the cut-in track are state);
        // the refused ones after them do not.
        const int rlock = compile_fn("=g15_neg4_lock",
            "return function(a0)\n"
            "  Stage.post.set_strobe_guard(true)\n"
            "  Stage.post.set_strobe_guard(false)\n"
            "  local _, _, strict_after, _ = Stage.post.strobe_budget_fast()\n"
            "  local h1, e1 = Stage.cinema.trigger_cutin('cut:ult', a0)\n"
            "  return strict_after, h1 ~= nil and e1 == nil\n"
            "end\n");
        lua_getref(L, rlock); lua_getref(L, a0_ref);
        CHECK(lua_pcall(L, 1, 2, 0) == LUA_OK);
        const bool lock_ok = lua_toboolean(L, -2) != 0 && lua_toboolean(L, -1) != 0;
        lua_pop(L, 2);
        const uint64_t dig_locked = p2.state_digest();

        const int rneg4 = compile_fn("=g15_neg4",
            "return function(ab, rst, cst, sso, a0)\n"
            "  local h2, e2 = Stage.cinema.trigger_cutin('cut:ult', a0)\n"
            "  local e3 = Stage.light.submit_hero_rigs_batch(ab, rst, 1)\n"
            "  local e4 = Stage.cinema.submit_track_batch(cst, 1)\n"
            "  local e5 = Mounts.submit_swarm_cmds_batch(sso, 1)\n"
            "  return h2 == nil and e2 == 'strobe_clamped',\n"
            "         e3 == 'strobe_clamped', e4 == 'strobe_clamped', e5 == 'so6_denied'\n"
            "end\n");
        lua_getref(L, rneg4);
        lua_getref(L, act_in_ref); lua_getref(L, rig_st8_ref);
        lua_getref(L, cin_st8_ref); lua_getref(L, sw_so6_ref); lua_getref(L, a0_ref);
        CHECK(lua_pcall(L, 5, 4, 0) == LUA_OK);
        st8_strobe_ratchet_and_so6_mount_enforced = lock_ok &&
            (lua_toboolean(L, -4) != 0) && (lua_toboolean(L, -3) != 0) &&
            (lua_toboolean(L, -2) != 0) && (lua_toboolean(L, -1) != 0) &&
            p2.st8.strict_latched && p2.st8.clamp_events >= 3u &&
            dig_locked != dig0 && (p2.state_digest() == dig_locked);
        lua_pop(L, 4);
    }
    CHECK(st8_strobe_ratchet_and_so6_mount_enforced);

    // --- Paired Arm A (576 scalar C-closures/frame) vs Arm B (9 LBF fastcalls/frame via 224..227, 254..255) ---
    // Both arms read every argument from the same template streams (*_in, filled once before timing) and apply
    // the same lane 0 change. Handles come from a prebuilt table in Arm A, because a script cannot read a
    // 64-bit handle out of a buffer.
    const int ref_a = compile_fn("=g15_v57_scalar",
        "return function(act_t, swh_t, nav_in, eqs_in, sw_in, ww_in, rig_in, anim_in, vfx_in, splat_in, phase)\n"
        "  local acc = 0\n"
        "  for i = 0, 63 do\n"
        "    local o = i * 32\n"
        "    local tx = if i == 0 then 20 + phase * 2 else buffer.readf32(nav_in, o + 16)\n"
        "    acc += P2Scalar.find_path_step(i, buffer.readf32(nav_in, o), buffer.readf32(nav_in, o + 4), buffer.readf32(nav_in, o + 8), tx,\n"
        "      buffer.readf32(nav_in, o + 20), buffer.readf32(nav_in, o + 24), buffer.readu16(nav_in, o + 28), buffer.readu16(nav_in, o + 30))\n"
        "    local qh = if i == 0 then 0x1000 + phase else buffer.readu32(eqs_in, o + 8)\n"
        "    acc += P2Scalar.eval_eqs_lane(i, buffer.readf32(eqs_in, o + 16), buffer.readf32(eqs_in, o + 20), buffer.readf32(eqs_in, o + 24), buffer.readf32(eqs_in, o + 28), qh)\n"
        "    acc += P2Scalar.eval_sense_lane(i, act_t[i + 1])\n"
        "    local dx = if i == 0 then 24 + phase * 0.5 else buffer.readf32(sw_in, o + 16)\n"
        "    acc += P2Scalar.step_swarm_scalar(i, swh_t[i + 1], dx, buffer.readf32(sw_in, o + 20), buffer.readf32(sw_in, o + 24), buffer.readu16(sw_in, o + 28), buffer.readu16(sw_in, o + 30))\n"
        "    local wx = if i == 0 then phase * 0.5 else buffer.readf32(ww_in, o)\n"
        "    acc += P2Scalar.sample_water_scalar(i, wx, buffer.readf32(ww_in, o + 4), buffer.readf32(ww_in, o + 8), buffer.readu16(ww_in, o + 28))\n"
        "    local r = i * 16\n"
        "    acc += P2Scalar.set_hero_rig_scalar(i, act_t[i + 1], buffer.readu32(rig_in, r), buffer.readu32(rig_in, r + 4), buffer.readu32(rig_in, r + 8), buffer.readu32(rig_in, r + 12))\n"
        "    local aux = if i == 0 then 1 + phase * 0.25 else buffer.readf32(anim_in, o + 28)\n"
        "    acc += P2Scalar.push_anim_cmd(i, act_t[i + 1], buffer.readu16(anim_in, o + 8), buffer.readu16(anim_in, o + 10), buffer.readu32(anim_in, o + 12),\n"
        "      buffer.readf32(anim_in, o + 16), buffer.readf32(anim_in, o + 20), buffer.readf32(anim_in, o + 24), aux)\n"
        "    local vpx = if i == 0 then phase else buffer.readf32(vfx_in, o)\n"
        "    acc += P2Scalar.spawn_vfx(i, vpx, buffer.readf32(vfx_in, o + 4), buffer.readf32(vfx_in, o + 8), buffer.readu32(vfx_in, o + 12), buffer.readu32(vfx_in, o + 16),\n"
        "      buffer.readu32(vfx_in, o + 20), buffer.readu32(vfx_in, o + 24), buffer.readu32(vfx_in, o + 28))\n"
        "    local spx = if i == 0 then phase * 0.25 else buffer.readf32(splat_in, o)\n"
        "    acc += P2Scalar.splat_interact(i, spx, buffer.readf32(splat_in, o + 4), buffer.readf32(splat_in, o + 8), buffer.readf32(splat_in, o + 12),\n"
        "      buffer.readf32(splat_in, o + 16), buffer.readf32(splat_in, o + 20), buffer.readu32(splat_in, o + 24), buffer.readu32(splat_in, o + 28))\n"
        "  end\n"
        "  return acc\n"
        "end\n");

    const int ref_b = compile_fn("=g15_v58_batch",
        "return function(nav_in, nav_req, nav_pts, nav_cnt, eqs_in, eqs_req, eqs_out, obs_in, obs_b, sens_out,\n"
        "                sw_in, sw_cmd, ww_in, ww_b, act_in, act_b, rig_in, rig_b, anim_in, anim_b, vfx_in, vfx_b, splat_in, splat_b, phase)\n"
        "  buffer.copy(nav_req, 0, nav_in, 0, 2048)\n"
        "  buffer.writef32(nav_req, 16, 20 + phase * 2)\n"
        "  local n1 = Nav.find_paths_batch(nav_req, nav_pts, nav_cnt, 64)\n"
        "  buffer.copy(eqs_req, 0, eqs_in, 0, 2048)\n"
        "  buffer.writeu32(eqs_req, 8, 0x1000 + phase)\n"
        "  local n2 = Ai.eqs_query_batch(eqs_req, eqs_out, 64)\n"
        "  buffer.copy(obs_b, 0, obs_in, 0, 512)\n"
        "  local n3 = Ai.perception_batch(obs_b, sens_out, 64)\n"
        "  buffer.copy(sw_cmd, 0, sw_in, 0, 2048)\n"
        "  buffer.writef32(sw_cmd, 16, 24 + phase * 0.5)\n"
        "  local _e4 = Mounts.submit_swarm_cmds_batch(sw_cmd, 64)\n"
        "  buffer.copy(ww_b, 0, ww_in, 0, 2048)\n"
        "  buffer.writef32(ww_b, 0, phase * 0.5)\n"
        "  local n5 = World.sample_water_batch(ww_b, 64)\n"
        "  buffer.copy(act_b, 0, act_in, 0, 512)\n"
        "  buffer.copy(rig_b, 0, rig_in, 0, 1024)\n"
        "  local _e6 = Stage.light.submit_hero_rigs_batch(act_b, rig_b, 64)\n"
        "  buffer.copy(anim_b, 0, anim_in, 0, 2048)\n"
        "  buffer.writef32(anim_b, 28, 1 + phase * 0.25)\n"
        "  local _e7 = Stage.anim.batch_submit(anim_b, 64)\n"
        "  buffer.copy(vfx_b, 0, vfx_in, 0, 2048)\n"
        "  buffer.writef32(vfx_b, 0, phase)\n"
        "  local _e8 = Stage.vfx.spawn_batch(vfx_b, 64)\n"
        "  buffer.copy(splat_b, 0, splat_in, 0, 2048)\n"
        "  buffer.writef32(splat_b, 0, phase * 0.25)\n"
        "  local _e9 = Stage.render.submit_interact_splats_batch(splat_b, 64)\n"
        "  return n1 + n2 + n3 + n5\n"
        "end\n");

    auto invoke_arm_a = [&](int32_t phase) -> double {
        lua_getref(L, ref_a);
        lua_getref(L, act_t_ref);      lua_getref(L, sw_h_ref);
        lua_getref(L, nav_req_in_ref); lua_getref(L, eqs_req_in_ref); lua_getref(L, sw_cmd_in_ref);
        lua_getref(L, ww_in_ref);      lua_getref(L, rig_in_ref);     lua_getref(L, anim_in_ref);
        lua_getref(L, vfx_in_ref);     lua_getref(L, splat_in_ref);
        lua_pushinteger(L, phase);
        CHECK(lua_pcall(L, 11, 1, 0) == LUA_OK);
        const double v = lua_tonumber(L, -1);
        lua_pop(L, 1);
        return v;
    };

    auto invoke_arm_b = [&](int32_t phase) -> double {
        lua_getref(L, ref_b);
        lua_getref(L, nav_req_in_ref); lua_getref(L, nav_req_ref); lua_getref(L, nav_pts_ref); lua_getref(L, nav_cnt_ref);
        lua_getref(L, eqs_req_in_ref); lua_getref(L, eqs_req_ref); lua_getref(L, eqs_out_ref);
        lua_getref(L, obs_in_ref);     lua_getref(L, obs_b_ref);   lua_getref(L, sens_out_ref);
        lua_getref(L, sw_cmd_in_ref);  lua_getref(L, sw_cmd_ref);
        lua_getref(L, ww_in_ref);      lua_getref(L, ww_b_ref);
        lua_getref(L, act_in_ref);     lua_getref(L, act_b_ref);
        lua_getref(L, rig_in_ref);     lua_getref(L, rig_b_ref);
        lua_getref(L, anim_in_ref);    lua_getref(L, anim_b_ref);
        lua_getref(L, vfx_in_ref);     lua_getref(L, vfx_b_ref);
        lua_getref(L, splat_in_ref);   lua_getref(L, splat_b_ref);
        lua_pushinteger(L, phase);
        CHECK(lua_pcall(L, 25, 1, 0) == LUA_OK);
        const double v = lua_tonumber(L, -1);
        lua_pop(L, 1);
        return v;
    };

    // Pre-timing bit-exact differential oracle (1-frame + 4-frame multi-step)!
    p2.init_scene();
    (void)invoke_arm_a(2);
    const uint64_t digest_a = p2.state_digest();
    const uint64_t ffi_a = p2.scalar_calls;
    CHECK(ffi_a == 576u);

    p2.init_scene();
    (void)invoke_arm_b(2);
    const uint64_t digest_b = p2.state_digest();
    const uint64_t ffi_b = p2.fastcall_hits;
    CHECK(ffi_b == 9u);
    CHECK(digest_a == digest_b);

    p2.init_scene();
    for (int f = 0; f < 4; ++f) (void)invoke_arm_a(f);
    const uint64_t dig4_a = p2.state_digest();
    p2.init_scene();
    for (int f = 0; f < 4; ++f) (void)invoke_arm_b(f);
    const uint64_t dig4_b = p2.state_digest();
    CHECK(dig4_a == dig4_b);

    // 200 warmup frames before paired measurement
    for (int w = 0; w < 200; ++w)
    {
        (void)invoke_arm_a(w & 3);
        (void)invoke_arm_b(w & 3);
    }

    constexpr int Reps = 125; // 16 trials * 125 = 2,000 steady frames
    size_t hook_onalloc = 0;
    uint64_t total_fc_hits = 0;
    uint64_t total_iters = 0;
    const size_t os0 = slab.os_allocs;

    auto run_v57 = [&]() -> double {
        p2.init_scene();
        double acc = 0.0;
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            acc += invoke_arm_a(r & 3);
        const uint64_t dt = thread_cpu_ns() - t0;
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    auto run_v58 = [&]() -> double {
        p2.init_scene();
        double acc = 0.0;
        slab.begin_hook();
        const uint64_t t0 = thread_cpu_ns();
        for (int r = 0; r < Reps; ++r)
            acc += invoke_arm_b(r & 3);
        const uint64_t dt = thread_cpu_ns() - t0;
        slab.end_hook();
        CHECK(p2.fastcall_hits == 9ULL * uint64_t(Reps));
        hook_onalloc += slab.hook_onallocate_events;
        total_fc_hits += p2.fastcall_hits;
        total_iters += uint64_t(Reps);
        do_not_optimize(acc);
        return double(dt) / (1000.0 * Reps);
    };

    double v57_us = 0.0, v58_us = 0.0, pct = 0.0;
    measure_paired(run_v57, run_v58, v57_us, v58_us, pct);
    const size_t steady_os_allocs = slab.os_allocs - os0;
    CHECK(hook_onalloc == 0 && steady_os_allocs == 0 && slab.os_allocs == 0);
    CHECK(total_fc_hits == 9ULL * total_iters);
    lua_close(L);

    const double ffi_saved = 100.0 * double(ffi_a - ffi_b) / double(ffi_a);
    return {v57_us, v58_us, pct, ffi_a, ffi_b, ffi_saved, total_iters,
            hook_onalloc, slab.os_allocs, total_fc_hits,
            (digest_a == digest_b), digest_b,
            g2_water_wind_canon_fp_enforced, g8_stage_to_sim_isolation_enforced,
            sap005_branchless_grant_denial_enforced, st8_strobe_ratchet_and_so6_mount_enforced};
}

int main()
{
    ScopedDeterministicFpMode fp_guard;
    CHECK(ScopedDeterministicFpMode::is_deterministic());

    const auto r1 = bench_slab_vs_malloc();
    const auto r2 = bench_dirty_thread_reset();
    const auto r3 = bench_aoe_honest();
    const auto r4 = bench_pred_v21();
    const auto r5 = bench_raycast_batch_256();
    const auto r6 = bench_event_router_steady();
    const auto r7 = bench_disclosure_q4096();
    const auto r8 = bench_fastcall_abi_crossing();
    const auto r9 = bench_stage_render_batch_push();
    const auto r10 = bench_physics_batch_push_and_query();
    const auto r11 = bench_sim_jobs_value_structs_and_kernel_dispatch();
    const auto r12 = bench_living_world_batch_sim_and_query();
    const auto r13 = bench_ui_audio_debug_coop_batch();
    const auto r14 = bench_procgen_mesh_tex_noise_wfc_batch();
    const auto r15 = bench_pillar02_nav_ai_swarm_env_stage_batch();

    printf("{\n");
    printf("  \"slab_vs_malloc\": {\"v4_us\": %.2f, \"v5_us\": %.2f, \"saved_pct\": %.2f, \"v4_boot_bytes\": %zu, \"v5_boot_bytes\": %zu, \"v5_os_allocs\": %zu, \"v5_hook_onallocate\": %zu},\n",
           r1.malloc_us, r1.slab_us, r1.slab_saved_pct, r1.malloc_boot_bytes, r1.slab_boot_bytes, r1.v5_os_allocs, r1.v5_hook_onalloc);
    printf("  \"boot_snapshot_restore\": {\"boot_us\": %.2f, \"restore_us\": %.2f, \"saved_pct\": %.2f, \"v5_os_allocs\": %zu, \"v5_hook_onallocate\": %zu},\n",
           r1.boot_us, r1.restore_us, r1.restore_saved_pct, r1.v5_os_allocs, r1.v5_hook_onalloc);
    printf("  \"dirty_thread_reset\": {\"v4_ns\": %.2f, \"v5_ns\": %.2f, \"saved_pct\": %.2f, \"v4_bytes\": %d, \"v5_bytes\": %d, \"bytes_saved_pct\": %.2f},\n",
           r2.v4_ns, r2.v5_ns, r2.saved_pct, r2.v4_bytes, r2.v5_bytes, r2.bytes_saved_pct);
    printf("  \"aoe_querybuffer64\": {\"v4_ns\": %.2f, \"v5_ns\": %.2f, \"saved_pct\": %.2f, \"v4_ffi\": %llu, \"v5_ffi\": %llu, \"ffi_saved_pct\": %.2f, \"v5_hook_onallocate\": %zu},\n",
           r3.v4_ns, r3.v5_ns, r3.saved_pct, (unsigned long long)r3.v4_ffi, (unsigned long long)r3.v5_ffi, r3.ffi_saved_pct, r3.v5_hook_onalloc);
    printf("  \"pred_vm_v2\": {\"v1_ns\": %.2f, \"v2_ns\": %.2f, \"saved_pct\": %.2f, \"direct_cpp_ns\": %.2f, \"parity_mask\": \"0x%016llx\", \"knell_cmds\": %u},\n",
           r4.v1_ns, r4.v2_ns, r4.saved_pct, r4.direct_ns, (unsigned long long)r4.parity_mask, r4.knell_cmds);
    printf("  \"raycast_batch_256\": {\"v4_ns\": %.2f, \"v5_ns\": %.2f, \"saved_pct\": %.2f, \"v5_hook_onallocate\": %zu},\n",
           r5.base_ns, r5.opt_ns, r5.saved_pct, r5.extra_a);
    printf("  \"event_router_steady\": {\"base_ns\": %.2f, \"v2_ns\": %.2f, \"saved_pct\": %.2f, \"events_per_tick\": 14, \"rules\": 62, \"csr_bytes\": %zu, \"legacy_bytes\": %zu, \"ram_saved_pct\": %.2f},\n",
           r6.base_ns, r6.opt_ns, r6.saved_pct, r6.extra_a, r6.extra_b,
           100.0 * double(r6.extra_b - r6.extra_a) / double(r6.extra_b));
    printf("  \"disclosure_lookup_q4096\": {\"base_ns\": %.2f, \"v2_ns\": %.2f, \"saved_pct\": %.2f, \"map_bytes\": %zu, \"base_bytes\": %zu, \"ram_saved_pct\": %.2f, \"drops\": %zu, \"probes_hit\": %u, \"probes_miss\": %u},\n",
           r7.base_ns, r7.opt_ns, r7.saved_pct, r7.map_bytes, r7.base_bytes, r7.ram_saved_pct, r7.drops, r7.probes_hit, r7.probes_miss);
    printf("  \"fastcall_abi_crossing\": {\"base_us\": %.2f, \"opt_us\": %.2f, \"saved_pct\": %.2f, \"table_grant_us\": %.2f, \"grant_check_saved_pct\": %.2f, \"vm_fastcall_hits\": %llu},\n",
           r8.base_us, r8.opt_us, r8.saved_pct, r8.table_grant_us, r8.grant_check_saved_pct, (unsigned long long)r8.hits);
    printf("  \"stage_render_batch_push\": {\"v51_us\": %.2f, \"v52_us\": %.2f, \"saved_pct\": %.2f, \"v51_ffi\": %llu, \"v52_ffi\": %llu, \"ffi_saved_pct\": %.2f, \"v5_hook_onallocate\": %zu, \"vm_fastcall_hits\": %llu, \"state_digest_equal\": %s, \"state_digest\": \"0x%016llx\", \"strobe_clamped\": %s, \"bad_batch_rejected\": %s},\n",
           r9.v51_us, r9.v52_us, r9.saved_pct, (unsigned long long)r9.v51_ffi, (unsigned long long)r9.v52_ffi,
           r9.ffi_saved_pct, r9.v5_hook_onallocate, (unsigned long long)r9.vm_fastcall_hits,
           r9.state_digest_equal ? "true" : "false", (unsigned long long)r9.state_digest,
           r9.strobe_clamped ? "true" : "false", r9.bad_batch_rejected ? "true" : "false");
    printf("  \"physics_batch_push_and_query\": {\"v52_us\": %.2f, \"v53_us\": %.2f, \"saved_pct\": %.2f, \"v52_ffi\": %llu, \"v53_ffi\": %llu, \"ffi_saved_pct\": %.2f, \"v5_hook_onallocate\": %zu, \"vm_fastcall_hits\": %llu, \"state_digest_equal\": %s, \"state_digest\": \"0x%016llx\", \"canon_fp_ok\": %s, \"grant_denial_ok\": %s, \"bad_input_rejected\": %s},\n",
           r10.v52_us, r10.v53_us, r10.saved_pct, (unsigned long long)r10.v52_ffi, (unsigned long long)r10.v53_ffi,
           r10.ffi_saved_pct, r10.v5_hook_onallocate, (unsigned long long)r10.vm_fastcall_hits,
           r10.state_digest_equal ? "true" : "false", (unsigned long long)r10.state_digest,
           r10.canon_fp_ok ? "true" : "false", r10.grant_denial_ok ? "true" : "false", r10.bad_input_rejected ? "true" : "false");
    printf("  \"sim_jobs_value_structs_and_kernel_dispatch\": {\"v53_us\": %.2f, \"v54_us\": %.2f, \"saved_pct\": %.2f, \"v53_ffi\": %llu, \"v54_ffi\": %llu, \"ffi_saved_pct\": %.2f, \"v5_hook_onallocate\": %zu, \"vm_fastcall_hits\": %llu, \"state_digest_equal\": %s, \"state_digest\": \"0x%016llx\", \"dom_isolation_ok\": %s, \"st8_clamped\": %s, \"grant_denial_ok\": %s},\n",
           r11.v53_us, r11.v54_us, r11.saved_pct, (unsigned long long)r11.v53_ffi, (unsigned long long)r11.v54_ffi,
           r11.ffi_saved_pct, r11.v5_hook_onallocate, (unsigned long long)r11.vm_fastcall_hits,
           r11.state_digest_equal ? "true" : "false", (unsigned long long)r11.state_digest,
           r11.dom_isolation_ok ? "true" : "false", r11.st8_clamped ? "true" : "false",
           r11.grant_denial_ok ? "true" : "false");
    printf("  \"living_world_batch_sim_and_query\": {\"v54_us\": %.2f, \"v55_us\": %.2f, \"saved_pct\": %.2f, \"v54_ffi\": %llu, \"v55_ffi\": %llu, \"ffi_saved_pct\": %.2f, \"v5_hook_onallocate\": %zu, \"vm_fastcall_hits\": %llu, \"state_digest_equal\": %s, \"state_digest\": \"0x%016llx\", \"so6_batch_rejected\": %s, \"disclosure_isolated\": %s, \"grant_denial_ok\": %s, \"barrier_enforced\": %s, \"rows_match_ids\": %s, \"short_buffer_rejected\": %s, \"zero_max_cmds_rejected\": %s, \"district_digest\": \"0x%016llx\", \"district_snapshot_us\": %.2f, \"district_kernel_us\": %.2f, \"district_saved_pct\": %.2f},\n",
           r12.v54_us, r12.v55_us, r12.saved_pct, (unsigned long long)r12.v54_ffi, (unsigned long long)r12.v55_ffi,
           r12.ffi_saved_pct, r12.v5_hook_onallocate, (unsigned long long)r12.vm_fastcall_hits,
           r12.state_digest_equal ? "true" : "false", (unsigned long long)r12.state_digest,
           r12.so6_batch_rejected ? "true" : "false", r12.disclosure_isolated ? "true" : "false",
           r12.grant_denial_ok ? "true" : "false", r12.barrier_enforced ? "true" : "false", r12.rows_match_ids ? "true" : "false",
           r12.short_buffer_rejected ? "true" : "false", r12.zero_max_cmds_rejected ? "true" : "false",
           (unsigned long long)r12.district_digest, r12.snapshot_us, r12.kernel_us, r12.district_pct);
    printf("  \"ui_audio_debug_coop_batch\": {\"v55_us\": %.2f, \"v56_us\": %.2f, \"saved_pct\": %.2f, \"v55_ffi\": %llu, \"v56_ffi\": %llu, \"ffi_saved_pct\": %.2f, \"v5_hook_onallocate\": %zu, \"vm_fastcall_hits\": %llu, \"state_digest_equal\": %s, \"state_digest\": \"0x%016llx\", \"a11y_st8_and_consent_enforced\": %s, \"is_dev_studio_stripped\": %s, \"grant_and_g2_isolation_ok\": %s, \"coop_save_barrier_enforced\": %s},\n",
           r13.v55_us, r13.v56_us, r13.saved_pct, (unsigned long long)r13.v55_ffi, (unsigned long long)r13.v56_ffi,
           r13.ffi_saved_pct, r13.v5_hook_onallocate, (unsigned long long)r13.vm_fastcall_hits,
           r13.state_digest_equal ? "true" : "false", (unsigned long long)r13.state_digest,
           r13.a11y_st8_and_consent_enforced ? "true" : "false", r13.is_dev_studio_stripped ? "true" : "false",
           r13.grant_and_g2_isolation_ok ? "true" : "false", r13.coop_save_barrier_enforced ? "true" : "false");
    printf("  \"procgen_mesh_tex_noise_wfc_batch\": {\"v56_us\": %.2f, \"v57_us\": %.2f, \"saved_pct\": %.2f, \"v56_ffi\": %llu, \"v57_ffi\": %llu, \"ffi_saved_pct\": %.2f, \"v5_hook_onallocate\": %zu, \"vm_fastcall_hits\": %llu, \"state_digest_equal\": %s, \"state_digest\": \"0x%016llx\", \"sap024_runtime_wgsl_rejected\": %s, \"mobile_compute_fallback_enforced\": %s, \"dynamic_pool_bounds_enforced\": %s, \"l5_to_l4_readback_blocked\": %s, \"texture_override_checked\": %s},\n",
           r14.v56_us, r14.v57_us, r14.saved_pct, (unsigned long long)r14.v56_ffi, (unsigned long long)r14.v57_ffi,
           r14.ffi_saved_pct, r14.v5_hook_onallocate, (unsigned long long)r14.vm_fastcall_hits,
           r14.state_digest_equal ? "true" : "false", (unsigned long long)r14.state_digest,
           r14.sap024_runtime_wgsl_rejected ? "true" : "false", r14.mobile_compute_fallback_enforced ? "true" : "false",
           r14.dynamic_pool_bounds_enforced ? "true" : "false", r14.l5_to_l4_readback_blocked ? "true" : "false",
           r14.texture_override_checked ? "true" : "false");
    printf("  \"pillar02_nav_ai_swarm_env_stage_batch\": {\"v57_us\": %.2f, \"v58_us\": %.2f, \"saved_pct\": %.2f, \"v57_ffi\": %llu, \"v58_ffi\": %llu, \"ffi_saved_pct\": %.2f, \"iters\": %llu, \"v5_hook_onallocate\": %zu, \"os_allocs\": %zu, \"vm_fastcall_hits\": %llu, \"state_digest_equal\": %s, \"state_digest\": \"0x%016llx\", \"g2_water_wind_canon_fp_enforced\": %s, \"g8_stage_to_sim_isolation_enforced\": %s, \"sap005_branchless_grant_denial_enforced\": %s, \"st8_strobe_ratchet_and_so6_mount_enforced\": %s}\n",
           r15.v57_us, r15.v58_us, r15.saved_pct, (unsigned long long)r15.v57_ffi, (unsigned long long)r15.v58_ffi,
           r15.ffi_saved_pct, (unsigned long long)r15.iters, r15.v5_hook_onallocate, r15.os_allocs,
           (unsigned long long)r15.vm_fastcall_hits, r15.state_digest_equal ? "true" : "false",
           (unsigned long long)r15.state_digest,
           r15.g2_water_wind_canon_fp_enforced ? "true" : "false",
           r15.g8_stage_to_sim_isolation_enforced ? "true" : "false",
           r15.sap005_branchless_grant_denial_enforced ? "true" : "false",
           r15.st8_strobe_ratchet_and_so6_mount_enforced ? "true" : "false");
    printf("}\n");
    return 0;
}
