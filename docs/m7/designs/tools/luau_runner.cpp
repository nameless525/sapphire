// Private helper for luau_check.py and the Sapphire Luau v5.9 native runtime modes.
// Only source from stdin reaches the compiler.
//
// Modes:
//   compile | run | pilot          -- 100% v4 backward-compatible modes (3 args: <mode> <name>)
//   v5-sim  [--stats] <name>       -- Lean deterministic (<18 KiB stdlib), FMA/FTZ guard,
//                                     SAP002 sandbox (no pairs/next/pcall/string.format),
//                                     SapphireVmSlab (onallocate == 0 hooks), canonical LUTAG 0..=10,
//                                     pinned BatchView zero-copy buffer SoA, branchless u64 grants.
//   v5-stage [--stats] <name>      -- Same as v5-sim plus Stage utf8, string.format, pairs/next/pcall.
//   --batch <mode> [--stats]       -- Framed stdin batch runner executing N scripts in one process
//                                     (uses SlabBootSnapshot O(memcpy) reset for v5 modes).
#include <Luau/Ast.h>
#include <Luau/Compiler.h>
#include <Luau/Parser.h>
#include <lua.h>
#include <lualib.h>

#include "luau_vm/slab_alloc.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <iostream>
#include <limits>
#include <memory>
#include <string>
#include <vector>

namespace {

using namespace sapphire_v5;

// ============================================================================
// Portable Bit & Saturation Helpers + G2 Canonical IEEE-754 Normalization
// ============================================================================
static inline int popcount64(uint64_t x) noexcept
{
#if defined(_MSC_VER)
    return static_cast<int>(__popcnt64(x));
#else
    return __builtin_popcountll(x);
#endif
}

static inline double canonical_qnan() noexcept
{
    uint64_t bits = 0x7FF8000000000000ULL;
    double d = 0.0;
    std::memcpy(&d, &bits, sizeof(d));
    return d;
}

static inline double canonical_f64(double v) noexcept
{
    if (std::isnan(v))
        return canonical_qnan();
    if (v == 0.0)
        return 0.0; // normalize -0.0 -> +0.0
    return v;
}

static inline float canonical_f32(float v) noexcept
{
    if (std::isnan(v))
    {
        uint32_t bits = 0x7FC00000u;
        float f = 0.0f;
        std::memcpy(&f, &bits, sizeof(f));
        return f;
    }
    if (v == 0.0f)
        return 0.0f;
    return v;
}

// ============================================================================
// Minimal Deterministic G2 Math (<2 KiB, 0 FMA, canonical +0.0 & +qNaN)
// ============================================================================
static int v5_math_abs(lua_State* L)
{
    lua_pushnumber(L, canonical_f64(std::fabs(luaL_checknumber(L, 1))));
    return 1;
}
static int v5_math_floor(lua_State* L)
{
    lua_pushnumber(L, canonical_f64(std::floor(luaL_checknumber(L, 1))));
    return 1;
}
static int v5_math_ceil(lua_State* L)
{
    lua_pushnumber(L, canonical_f64(std::ceil(luaL_checknumber(L, 1))));
    return 1;
}
static int v5_math_sqrt(lua_State* L)
{
    lua_pushnumber(L, canonical_f64(std::sqrt(luaL_checknumber(L, 1))));
    return 1;
}
// Stage only: the host libm may round these differently on another CPU, and no Stage value reaches the simulation.
static int v5_math_sin(lua_State* L)
{
    lua_pushnumber(L, canonical_f64(std::sin(luaL_checknumber(L, 1))));
    return 1;
}
static int v5_math_cos(lua_State* L)
{
    lua_pushnumber(L, canonical_f64(std::cos(luaL_checknumber(L, 1))));
    return 1;
}
static int v5_math_fmod(lua_State* L)
{
    double a = luaL_checknumber(L, 1);
    double b = luaL_checknumber(L, 2);
    lua_pushnumber(L, canonical_f64(std::fmod(a, b)));
    return 1;
}
static int v5_math_min(lua_State* L)
{
    int n = lua_gettop(L);
    double dmin = canonical_f64(luaL_checknumber(L, 1));
    bool has_nan = std::isnan(dmin);
    for (int i = 2; i <= n; ++i)
    {
        double d = canonical_f64(luaL_checknumber(L, i));
        if (std::isnan(d))
            has_nan = true;
        else if (!has_nan && d < dmin)
            dmin = d;
    }
    lua_pushnumber(L, has_nan ? canonical_qnan() : canonical_f64(dmin));
    return 1;
}
static int v5_math_max(lua_State* L)
{
    int n = lua_gettop(L);
    double dmax = canonical_f64(luaL_checknumber(L, 1));
    bool has_nan = std::isnan(dmax);
    for (int i = 2; i <= n; ++i)
    {
        double d = canonical_f64(luaL_checknumber(L, i));
        if (std::isnan(d))
            has_nan = true;
        else if (!has_nan && d > dmax)
            dmax = d;
    }
    lua_pushnumber(L, has_nan ? canonical_qnan() : canonical_f64(dmax));
    return 1;
}
static int v5_math_clamp(lua_State* L)
{
    double v = luaL_checknumber(L, 1);
    double lo = luaL_checknumber(L, 2);
    double hi = luaL_checknumber(L, 3);
    if (!(lo <= hi)) // rejects lo > hi AND NaN bounds deterministically
        luaL_error(L, "max must be greater than or equal to min");
    if (std::isnan(v))
    {
        lua_pushnumber(L, canonical_qnan());
        return 1;
    }
    double r = v < lo ? lo : (v > hi ? hi : v);
    lua_pushnumber(L, canonical_f64(r));
    return 1;
}
// Deterministic 0-FMA IEEE-754 lerp with exact +0.0 & +qNaN canonicalization.
static int v5_math_lerp(lua_State* L)
{
    double a = luaL_checknumber(L, 1);
    double b = luaL_checknumber(L, 2);
    double t = luaL_checknumber(L, 3);
    if (std::isnan(a) || std::isnan(b) || std::isnan(t))
    {
        lua_pushnumber(L, canonical_qnan());
        return 1;
    }
    if (t == 1.0)
    {
        lua_pushnumber(L, canonical_f64(b));
        return 1;
    }
    double diff = b - a;
    double prod = diff * t;
    double res = a + prod;
    lua_pushnumber(L, canonical_f64(res));
    return 1;
}
static int v5_math_sign(lua_State* L)
{
    double v = luaL_checknumber(L, 1);
    if (std::isnan(v))
    {
        lua_pushnumber(L, canonical_qnan());
        return 1;
    }
    lua_pushnumber(L, v > 0.0 ? 1.0 : (v < 0.0 ? -1.0 : 0.0));
    return 1;
}
// G2 IEEE-754 round-to-nearest-even (FE_TONEAREST via nearbyint) + canonical +0.0.
static int v5_math_round(lua_State* L)
{
    double v = luaL_checknumber(L, 1);
    lua_pushnumber(L, canonical_f64(std::nearbyint(v)));
    return 1;
}

// SAP002: v5-sim has no math.fmod, math.sin or math.cos. KernelMath has the deterministic sine and cosine.
static const luaL_Reg kV5SimMathLib[] = {
    {"abs", v5_math_abs},
    {"ceil", v5_math_ceil},
    {"clamp", v5_math_clamp},
    {"floor", v5_math_floor},
    {"lerp", v5_math_lerp},
    {"max", v5_math_max},
    {"min", v5_math_min},
    {"round", v5_math_round},
    {"sign", v5_math_sign},
    {"sqrt", v5_math_sqrt},
    {nullptr, nullptr},
};

static const luaL_Reg kV5StageMathLib[] = {
    {"abs", v5_math_abs},
    {"ceil", v5_math_ceil},
    {"clamp", v5_math_clamp},
    {"cos", v5_math_cos},
    {"floor", v5_math_floor},
    {"fmod", v5_math_fmod},
    {"lerp", v5_math_lerp},
    {"max", v5_math_max},
    {"min", v5_math_min},
    {"round", v5_math_round},
    {"sign", v5_math_sign},
    {"sin", v5_math_sin},
    {"sqrt", v5_math_sqrt},
    {nullptr, nullptr},
};

// ============================================================================
// Sapphire Luau v5.9 Runtime Host State & Canonical IDL 32-Bit Capability Grants
// ============================================================================
static constexpr uint64_t GRANT_WORLD    = kGrantSimWorld;
static constexpr uint64_t GRANT_ENTITY   = kGrantSimEntity;
static constexpr uint64_t GRANT_ACTOR    = kGrantSimActor;
static constexpr uint64_t GRANT_PHYSICS  = kGrantSimPhysics;
static constexpr uint64_t GRANT_NAV      = kGrantSimNav;
static constexpr uint64_t GRANT_AI       = kGrantSimAi;
static constexpr uint64_t GRANT_FIELDS   = kGrantSimFields;
static constexpr uint64_t GRANT_ECONOMY  = kGrantSimEconomy;
static constexpr uint64_t GRANT_SOCIAL   = kGrantSimSocial;
static constexpr uint64_t GRANT_POLITICS = kGrantSimPolitics;
static constexpr uint64_t GRANT_LIVING   = kGrantSimLiving;
static constexpr uint64_t GRANT_COMBAT   = kGrantSimCombat;
static constexpr uint64_t GRANT_QUERY    = kGrantSimQuery;
static constexpr uint64_t GRANT_EVENTS   = kGrantSimEvents;
static constexpr uint64_t GRANT_QUEST    = kGrantSimQuest;
static constexpr uint64_t GRANT_MOUNTS   = kGrantSimMounts;
static constexpr uint64_t GRANT_RULE     = kGrantSimFlow;
static constexpr uint64_t GRANT_DEFINE   = kGrantSimDefine;
static constexpr uint64_t GRANT_TEST     = kGrantSimTest;
static constexpr uint64_t GRANT_VEHICLES = kGrantSimVehicles;
static constexpr uint64_t GRANT_ALL      = kGrantAll;

struct V5RuleEntry
{
    std::string signal;
    std::string filter_key;
    int filter_ref = LUA_NOREF; // Rule.when event filter: every field must equal the event's field
    int handler_ref = LUA_NOREF;
    int where_ref = LUA_NOREF;
    int on_result_ref = LUA_NOREF;
    bool atomic = true;
    bool coalesce_per_tick = false;
    bool confirmed_only = false;
    int priority = 1; // 0 critical/early, 1 gameplay/normal, 2 flavor/late; lower runs first
    uint64_t cooldown_ticks = 0;
    uint64_t last_tick = UINT64_MAX;
};

struct V5ActionEntry
{
    std::string name;
    std::string signal;
};

struct V5StageEventEntry
{
    std::string signal;
    int fn_ref = LUA_NOREF;
};

// Physics contacts of the tick_receipts event that is being delivered. A ReceiptBatch is valid only inside
// its callback: `serial` names the event, and the batch object holds the same number.
struct TickReceipts
{
    static constexpr uint32_t kMaxControls = 4;
    static constexpr uint32_t kMaxContacts = 16;
    uint64_t serial = 0; // 0 = no event is being delivered
    uint32_t control_count = 0;
    uint32_t contacts[kMaxControls]{};
};

struct V5CounterSlot
{
    char key[64]{};
    double val = 0.0;
    bool used = false;
};

struct V5FlagSlot
{
    char key[64]{};
    bool bval = false;
    double nval = 0.0;
    bool is_bool = true;
    bool used = false;
};

struct PinnedBatchViewUd
{
    BatchViewSoA* soa = nullptr;
    int entity_buf_ref = LUA_NOREF;
    int hp_buf_ref = LUA_NOREF;
    int pos_x_buf_ref = LUA_NOREF;
    int pos_y_buf_ref = LUA_NOREF;
    int pos_z_buf_ref = LUA_NOREF;
    int vel_buf_ref = LUA_NOREF;
    int dist_sq_buf_ref = LUA_NOREF;
    int flags_buf_ref = LUA_NOREF;
    int poise_buf_ref = LUA_NOREF;
    void* entity_buf_ptr = nullptr;
    void* hp_buf_ptr = nullptr;
    void* pos_x_buf_ptr = nullptr;
    void* pos_y_buf_ptr = nullptr;
    void* pos_z_buf_ptr = nullptr;
    void* vel_buf_ptr = nullptr;
    void* dist_sq_buf_ptr = nullptr;
    void* flags_buf_ptr = nullptr;
    void* poise_buf_ptr = nullptr;
};

// Decal slots with generations. `cap` is the tier limit, so a tier change applies to the next spawn.
struct DecalPool
{
    static constexpr uint32_t kSlots = 256; // the largest tier cap (Pillar02BatchHost::kDecalCap)
    uint32_t gen[kSlots]{};
    uint8_t  alive[kSlots]{};
    uint32_t active = 0;
    uint32_t refused = 0;

    bool spawn(uint32_t cap, uint64_t& h64) noexcept
    {
        for (uint32_t i = 0; active < cap && i < kSlots; ++i)
        {
            if (alive[i])
                continue;
            alive[i] = 1u;
            gen[i] = (gen[i] % 0x00FFFFFFu) + 1u;
            ++active;
            h64 = pack_handle64(i, gen[i], KIND_STAGE_DECAL);
            return true;
        }
        ++refused;
        h64 = pack_handle64(0u, 0u, KIND_STAGE_DECAL); // generation 0 is never live
        return false;
    }
    bool is_live(uint64_t h64) const noexcept
    {
        const uint32_t i = handle64_index(h64);
        return handle64_kind(h64) == KIND_STAGE_DECAL && i < kSlots && alive[i] && gen[i] == handle64_gen(h64);
    }
    bool remove(uint64_t h64) noexcept
    {
        if (!is_live(h64))
            return false;
        alive[handle64_index(h64)] = 0u;
        --active;
        return true;
    }
};

// Materials of a mesh entity: one row for each (entity, material section) that a script wrote or overrode.
struct MeshSectionMaterial
{
    uint64_t target = 0;   // 0 = free row
    uint32_t section = 0;
    uint64_t own = 0;      // the section's own instance, created by the first direct write
    uint64_t override_inst = 0;
};

// World.set_counter / set_flag / Save.kv_* keys: whole keys of 1..63 bytes, compared with their length.
static bool host_key_ok(size_t len) noexcept { return len > 0 && len <= 63; }
template<typename Slot, size_t N>
static Slot* find_key_slot(std::array<Slot, N>& slots, const char* key, size_t len) noexcept
{
    for (Slot& s : slots)
        if (s.used && std::strlen(s.key) == len && std::memcmp(s.key, key, len) == 0)
            return &s;
    return nullptr;
}
// The slot of `key`, claimed when it is new. nullptr when every slot holds another key.
template<typename Slot, size_t N>
static Slot* claim_key_slot(std::array<Slot, N>& slots, const char* key, size_t len) noexcept
{
    if (Slot* s = find_key_slot(slots, key, len))
        return s;
    for (Slot& s : slots)
    {
        if (s.used)
            continue;
        s = Slot{};
        std::memcpy(s.key, key, len);
        s.used = true;
        return &s;
    }
    return nullptr;
}

struct V5SaveSlot
{
    char key[64]{};
    char val[256]{};
    uint16_t val_len = 0;
    bool used = false;
};

// Handles of one kind with generations. A free slot keeps its generation, so an old handle stays stale.
template<uint32_t N>
struct HandlePool
{
    uint32_t gen[N]{};
    uint8_t  alive[N]{};

    bool open(uint8_t kind, uint64_t& h64) noexcept
    {
        for (uint32_t i = 0; i < N; ++i)
        {
            if (alive[i])
                continue;
            alive[i] = 1u;
            gen[i] = (gen[i] % 0x00FFFFFFu) + 1u;
            h64 = pack_handle64(i, gen[i], kind);
            return true;
        }
        return false;
    }
    bool is_live(uint8_t kind, uint64_t h64) const noexcept
    {
        const uint32_t i = handle64_index(h64);
        return i < N && alive[i] != 0u && h64 == pack_handle64(i, gen[i], kind);
    }
    bool close(uint8_t kind, uint64_t h64) noexcept
    {
        if (!is_live(kind, h64))
            return false;
        alive[handle64_index(h64)] = 0u;
        return true;
    }
};

// A keyed request result that waits for the next tick (force_field_result, contract_result and the claim results).
struct KeyedResult
{
    const char* signal = nullptr; // string literal
    const char* field = nullptr;  // name of the handle field in the event
    static constexpr size_t kMaxKey = 96; // longest request key of a claim, as in m7_needs.py
    char key[kMaxKey + 1]{};
    uint64_t handle = 0;
    uint64_t staged_tick = 0;
    int tag = 0;
    // A contested claim (mount_result, affordance_result) also has these; claim_op is null for any other result.
    const char* claim_op = nullptr;
    const char* ordinal_field = nullptr; // "seat" or "slot"
    const char* target_field = nullptr;  // "mount" or "object"
    uint64_t target = 0;
    int ordinal = 0;
    int target_tag = 0;
};

// Attack-token leases, oldest first. D18 AI5b: at most two attackers hold a token for one target. This host
// has no lease timer; a token ends only with Ai.release_attack_token.
struct AttackTokens
{
    struct Row { uint64_t target, attacker; };
    std::array<Row, 64> rows{};
    uint32_t count = 0;

    bool request(uint64_t attacker, uint64_t target) noexcept
    {
        uint32_t held = 0;
        for (uint32_t i = 0; i < count; ++i)
        {
            if (rows[i].target != target)
                continue;
            if (rows[i].attacker == attacker)
                return true;
            ++held;
        }
        if (held >= 2u || count >= rows.size())
            return false;
        rows[count++] = Row{target, attacker};
        return true;
    }
    void release(uint64_t attacker, uint64_t target) noexcept
    {
        uint32_t kept = 0;
        for (uint32_t i = 0; i < count; ++i)
            if (rows[i].target != target || rows[i].attacker != attacker)
                rows[kept++] = rows[i];
        count = kept;
    }
    uint64_t owner(uint64_t target) const noexcept // the oldest lease, or 0
    {
        for (uint32_t i = 0; i < count; ++i)
            if (rows[i].target == target)
                return rows[i].attacker;
        return 0;
    }
};

// A hook attempt that met an input barrier on a predicted tick. It runs once more when the inputs are complete.
struct BarrierRetry
{
    uint32_t rule = 0; // index in V5HostState::rules
    int arg_ref = LUA_NOREF;
    uint64_t tick = 0;
};

// Every function of the API by domain table (luau_runner_names.py writes the list from the IDL).
struct ApiName { const char* domain; const char* member; uint8_t modes; };
static constexpr uint8_t kApiModeSim = 1, kApiModeStage = 2;
static const ApiName kApiNames[] = {
#include "luau_runner_names.inc"
};
static constexpr size_t kApiNameCount = sizeof(kApiNames) / sizeof(kApiNames[0]);

struct V5HostState
{
    SapphireVmSlab* slab = nullptr;
    QueryBuffer64 qbuf{};
    BatchViewSoA batch_view{};
    SapphireCmdRing cmd_ring{};
    StageRenderCmdRing stage_ring{};
    PhysicsBatchHost phys_host{};
    SimJobsHost jobs_host{};
    LivingWorldBatchHost lw_host{};
    Pillar5BatchHost p5_host{};
    ProcGenBatchHost procgen_host{};
    Pillar02BatchHost p2_host{};
    PinnedBatchViewUd* pinned_view = nullptr;
    int pinned_view_ref = LUA_NOREF;
    std::vector<V5RuleEntry> rules;
    std::vector<V5ActionEntry> actions;
    std::vector<V5StageEventEntry> stage_events;
    TickReceipts receipts{};
    uint64_t receipt_serial = 0;
    std::array<V5CounterSlot, 128> world_counters{};
    std::array<V5FlagSlot, 128> world_flags{};
    std::array<V5SaveSlot, 64> save_kv{};
    HandlePool<32> force_fields{};
    HandlePool<64> contracts{};
    AttackTokens attack_tokens{};
    std::array<KeyedResult, 64> keyed_results{}; // oldest first
    uint32_t keyed_result_count = 0;
    std::vector<BarrierRetry> barrier_retries;
    uint32_t hook_depth = 0;     // rule handlers on the stack
    bool barrier_abort = false;  // the running attempt met an input barrier on a predicted tick
    uint64_t fuel_used = 0;      // loop back edges, calls and returns of the running script
    // First kApiNames row and table address of each open domain. Written once when the surface opens; a boot
    // snapshot restores the tables to the same addresses.
    struct ApiDomain { const void* table; uint32_t first; };
    std::array<ApiDomain, 128> api_domains{};
    uint32_t api_domain_count = 0;
    DecalPool decals{};
    std::array<MeshSectionMaterial, StageRenderCmdRing::kMaterialSlots> mesh_materials{};
    std::array<uint64_t, 32> contact_sealed_actors{}; // actors under the SO6 contact seal (test probe)
    bool haptics_sealed{}; // the clamp refuses the class of the released cue, so Seal #2 refuses its haptics (test probe)
    std::string scratch_fmt; // owned above lua_pcall -> zero longjmp UB in v5_str_format
    std::string* captured_stdout = nullptr;
    uint64_t grant_mask = GRANT_ALL;
    uint64_t current_tick = 0;
    uint64_t batch_aoe_calls = 0;
    uint64_t batch_targets_applied = 0;
    uint64_t total_damage_applied = 0;
    uint64_t total_gauge_applied = 0;
    uint64_t grant_denials = 0;
    uint32_t next_stage_handle_id = 1;
    bool is_stage = false;
    bool is_dev = true;
    bool strict_sandbox = false;
    bool allow_test_probes = false;
    bool confirmed_tick = true;
    St8StrobeGuard st8_guard{};

    St8StrobeGuard* st8() noexcept { return &st8_guard; }

    void set_confirmed_tick(bool c) noexcept
    {
        confirmed_tick = c;
        lw_host.confirmed_tick = c;
        p5_host.confirmed_tick = c;
        p2_host.confirmed_tick = c;
    }

    void set_tick(uint64_t tick) noexcept
    {
        current_tick = tick;
        procgen_host.current_tick = tick;
        p2_host.advance_sim_tick(tick);
    }

    // Queues the event {key, outcome = "accepted", <field> = handle, tick} for the next tick.
    bool queue_keyed_result(const char* signal, const char* field, const char* key, size_t key_len,
                            uint64_t handle, int tag) noexcept
    {
        if (keyed_result_count >= keyed_results.size())
            return false;
        KeyedResult& kr = keyed_results[keyed_result_count++];
        kr = KeyedResult{};
        kr.signal = signal;
        kr.field = field;
        std::memcpy(kr.key, key, key_len);
        kr.handle = handle;
        kr.staged_tick = current_tick;
        kr.tag = tag;
        return true;
    }

    // Claims whose result has not been delivered, and true in `busy` when one of them has this key.
    uint32_t pending_claims(const char* key, bool& busy) const noexcept
    {
        uint32_t n = 0;
        busy = false;
        for (uint32_t i = 0; i < keyed_result_count; ++i)
        {
            if (!keyed_results[i].claim_op)
                continue;
            ++n;
            busy |= std::strcmp(keyed_results[i].key, key) == 0;
        }
        return n;
    }

    void sync_st8_to_subsystems() noexcept
    {
        stage_ring.st8 = st8_guard;
        p2_host.st8 = st8_guard;
        if (st8_guard.strict_latched)
            jobs_host.st8.set_strict(true);
        jobs_host.st8.tighten_limits(
            st8_guard.max_flashes_per_sec, st8_guard.max_luma_delta, st8_guard.max_light_intensity);
        if (st8_guard.flashes_in_window > jobs_host.st8.flashes_in_window)
            jobs_host.st8.flashes_in_window = st8_guard.flashes_in_window;
        if (st8_guard.strobe_clamped)
            jobs_host.st8.strobe_clamped = true;
        if (st8_guard.clamp_events > jobs_host.st8.clamp_events)
            jobs_host.st8.clamp_events = st8_guard.clamp_events;
        if (st8_guard.strict_latched || st8_guard.strobe_clamped)
            p5_host.st8_strobe_ratchet = true;
    }

    void sync_st8_after(const St8StrobeGuard& src, bool merge_strict = true) noexcept
    {
        if (merge_strict && src.strict_latched)
            st8_guard.set_strict(true);
        if (merge_strict)
            st8_guard.tighten_limits(src.max_flashes_per_sec, src.max_luma_delta, src.max_light_intensity);
        if (src.flashes_in_window > st8_guard.flashes_in_window)
            st8_guard.flashes_in_window = src.flashes_in_window;
        if (src.strobe_clamped)
            st8_guard.strobe_clamped = true;
        if (src.clamp_events > st8_guard.clamp_events)
            st8_guard.clamp_events = src.clamp_events;
        if (p5_host.st8_strobe_ratchet)
            st8_guard.strobe_clamped = true;
        sync_st8_to_subsystems();
    }

    void reset_runtime()
    {
        qbuf = QueryBuffer64{};
        batch_view.count = 0;
        batch_view.flags = 0;
        batch_view.survivor_mask_lo = 0;
        cmd_ring.clear();
        stage_ring.clear_state();
        phys_host.init_scene();
        jobs_host.init_scene();
        lw_host.init_scene();
        p5_host.init_scene();
        procgen_host.init_scene();
        procgen_host.materials = &stage_ring;
        p2_host.init_scene();
        p2_host.clear_swarm_pool();
        st8_guard.reset_for_vm();
        set_confirmed_tick(true);
        sync_st8_to_subsystems();
        rules.clear();
        actions.clear();
        stage_events.clear();
        receipts = TickReceipts{};
        receipt_serial = 0;
        world_counters.fill(V5CounterSlot{});
        world_flags.fill(V5FlagSlot{});
        save_kv.fill(V5SaveSlot{});
        force_fields = HandlePool<32>{};
        contracts = HandlePool<64>{};
        attack_tokens = AttackTokens{};
        keyed_result_count = 0;
        barrier_retries.clear();
        hook_depth = 0;
        barrier_abort = false;
        fuel_used = 0;
        decals = DecalPool{};
        mesh_materials.fill(MeshSectionMaterial{});
        contact_sealed_actors.fill(0ULL);
        haptics_sealed = false;
        scratch_fmt.clear();
        grant_mask = GRANT_ALL;
        set_tick(0);
        next_stage_handle_id = 1;
        batch_aoe_calls = 0;
        batch_targets_applied = 0;
        total_damage_applied = 0;
        total_gauge_applied = 0;
        grant_denials = 0;
    }

    void populate_demo_qbuf(uint32_t count)
    {
        qbuf.count = count > 64 ? 64 : count;
        qbuf.survivor_mask = qbuf.count == 64 ? ~0ULL : ((1ULL << qbuf.count) - 1ULL);
        for (uint32_t i = 0; i < qbuf.count; ++i)
        {
            qbuf.handle64[i] = pack_handle64(100u + i, 1u, KIND_ACTOR);
            qbuf.pos_q10_x[i] = int32_t((i + 1) * 1024);
            qbuf.pos_q10_y[i] = 0;
            qbuf.pos_q10_z[i] = int32_t((i & 3) * 512);
            qbuf.soa_hp[i] = 100;
            qbuf.flags_faction[i] = 0x02u; // hostile
            qbuf.dist_sq_q8[i] = (i + 1) * 256u;
        }
    }

    void populate_demo_batch_view(uint32_t count)
    {
        const uint32_t n = count > BatchViewSoA::kMaxEntities ? BatchViewSoA::kMaxEntities : count;
        batch_view.count = n;
        batch_view.flags = 0;
        batch_view.survivor_mask_lo = (n >= 64) ? ~0ULL : ((1ULL << n) - 1ULL);
        for (uint32_t i = 0; i < n; ++i)
        {
            batch_view.handle64[i] = pack_handle64(100u + i, 1u, KIND_ACTOR);
            batch_view.pos_x[i] = float(i + 1);
            batch_view.pos_y[i] = 0.0f;
            batch_view.pos_z[i] = float(i & 3) * 0.5f;
            batch_view.vel_xyz[i * 3 + 0] = 0.0f;
            batch_view.vel_xyz[i * 3 + 1] = 0.0f;
            batch_view.vel_xyz[i * 3 + 2] = 0.0f;
            batch_view.hp[i] = 100000 + int32_t(i * 10); // >65,535 proves int32 HP (no u16 overflow!)
            batch_view.max_hp[i] = 200000;
            batch_view.poise[i] = 50;
            batch_view.dist_sq_q8[i] = (i + 1) * 256u;
            batch_view.entity_flags[i] = 0x02u;
        }
        if (pinned_view && n > 0)
        {
            const size_t bytes = size_t(n) * sizeof(int32_t);
            std::memcpy(pinned_view->entity_buf_ptr, batch_view.handle64, size_t(n) * sizeof(uint64_t));
            std::memcpy(pinned_view->hp_buf_ptr, batch_view.hp, bytes);
            std::memcpy(pinned_view->pos_x_buf_ptr, batch_view.pos_x, bytes);
            std::memcpy(pinned_view->pos_y_buf_ptr, batch_view.pos_y, bytes);
            std::memcpy(pinned_view->pos_z_buf_ptr, batch_view.pos_z, bytes);
            std::memcpy(pinned_view->vel_buf_ptr, batch_view.vel_xyz, size_t(n) * 3 * sizeof(float));
            std::memcpy(pinned_view->dist_sq_buf_ptr, batch_view.dist_sq_q8, bytes);
            std::memcpy(pinned_view->flags_buf_ptr, batch_view.entity_flags, bytes);
            std::memcpy(pinned_view->poise_buf_ptr, batch_view.poise, bytes);
        }
    }
};

static inline V5HostState& host_state(lua_State* L) noexcept
{
    return *static_cast<V5HostState*>(lua_callbacks(L)->userdata);
}

static inline void require_grant(lua_State* L, uint64_t req_mask, const char* domain_name)
{
    auto& hs = host_state(L);
    if (!check_grant_branchless(hs.grant_mask, req_mask))
    {
        ++hs.grant_denials;
        luaL_error(L, "SAP005: missing capability grant for %s", domain_name);
    }
}

// ============================================================================
// Minimal Deterministic Base / Bit32 / Table / Buffer / Vector / String
// ============================================================================
static int v5_base_assert(lua_State* L)
{
    if (!lua_toboolean(L, 1))
        luaL_error(L, "%s", luaL_optstring(L, 2, "assertion failed!"));
    return lua_gettop(L);
}
static int v5_base_error(lua_State* L)
{
    int level = luaL_optinteger(L, 2, 1);
    lua_settop(L, 1);
    if (lua_isstring(L, 1) && level > 0)
    {
        luaL_where(L, level);
        lua_pushvalue(L, 1);
        lua_concat(L, 2);
    }
    lua_error(L);
}
static int v5_base_type(lua_State* L)
{
    luaL_checkany(L, 1);
    lua_pushstring(L, luaL_typename(L, 1));
    return 1;
}
static int v5_base_typeof(lua_State* L)
{
    luaL_checkany(L, 1);
    if (lua_type(L, 1) == LUA_TLIGHTUSERDATA)
    {
        int tag = lua_lightuserdatatag(L, 1);
        uint64_t packed = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
        lua_pushstring(L, handle64_type_name(tag, packed));
        return 1;
    }
    if (luaL_getmetafield(L, 1, "__type"))
        return 1;
    lua_pushstring(L, luaL_typename(L, 1));
    return 1;
}
// lua_tolstring variant for script-visible text. luaL_tolstring prints a heap address for functions,
// tables, userdata, threads and buffers; that text changes with ASLR. Without a __tostring metamethod
// these values print their __type name, or the plain type name. QueryBuffer64 is light userdata whose
// payload is a host pointer, so it prints its type name too.
static const char* v5_tolstring(lua_State* L, int idx, size_t* len)
{
    idx = lua_absindex(L, idx);
    switch (lua_type(L, idx))
    {
    case LUA_TLIGHTUSERDATA:
        if (lua_lightuserdatatag(L, idx) != TAG_QUERY_BUF)
            break;
        lua_pushliteral(L, "QueryBuffer64");
        return lua_tolstring(L, -1, len);
    case LUA_TFUNCTION:
    case LUA_TTABLE:
    case LUA_TUSERDATA:
    case LUA_TTHREAD:
    case LUA_TBUFFER:
        if (luaL_getmetafield(L, idx, "__tostring"))
        {
            lua_pop(L, 1);
            break;
        }
        if (luaL_getmetafield(L, idx, "__type"))
        {
            if (lua_isstring(L, -1))
                return lua_tolstring(L, -1, len);
            lua_pop(L, 1);
        }
        lua_pushstring(L, luaL_typename(L, idx));
        return lua_tolstring(L, -1, len);
    default:
        break;
    }
    return luaL_tolstring(L, idx, len);
}
static int v5_base_tostring(lua_State* L)
{
    luaL_checkany(L, 1);
    v5_tolstring(L, 1, nullptr);
    return 1;
}
static int v5_base_tonumber(lua_State* L)
{
    const int base = luaL_optinteger(L, 2, 10);
    if (base != 10)
    {
        luaL_argcheck(L, base >= 2 && base <= 36, 2, "base out of range");
        // Optional blanks and a sign, then digits of that base to the end. A negative number stays negative:
        // tonumber("-ff", 16) is -255, while stock Luau 740 gives 18446744073709552000 (it reads an unsigned value).
        const char* s = luaL_checkstring(L, 1);
        auto blank = [](char c) { return c == ' ' || (c >= '\t' && c <= '\r'); };
        while (blank(*s))
            ++s;
        const bool negative = (*s == '-');
        if (*s == '-' || *s == '+')
            ++s;
        if (base == 16 && s[0] == '0' && (s[1] == 'x' || s[1] == 'X'))
            s += 2;
        uint64_t v = 0;
        bool any = false, overflow = false;
        for (;; ++s)
        {
            int digit = -1;
            if (*s >= '0' && *s <= '9')
                digit = *s - '0';
            else if (*s >= 'a' && *s <= 'z')
                digit = *s - 'a' + 10;
            else if (*s >= 'A' && *s <= 'Z')
                digit = *s - 'A' + 10;
            if (digit < 0 || digit >= base)
                break;
            any = true;
            if (v > (UINT64_MAX - uint64_t(digit)) / uint64_t(base))
                overflow = true;
            v = v * uint64_t(base) + uint64_t(digit);
        }
        while (blank(*s))
            ++s;
        if (!any || *s != '\0')
        {
            lua_pushnil(L);
            return 1;
        }
        const double mag = double(overflow ? UINT64_MAX : v);
        lua_pushnumber(L, canonical_f64(negative ? -mag : mag));
        return 1;
    }
    luaL_checkany(L, 1);
    int isnum = 0;
    double n = lua_tonumberx(L, 1, &isnum);
    if (isnum)
        lua_pushnumber(L, canonical_f64(n));
    else
        lua_pushnil(L);
    return 1;
}
static int v5_base_select(lua_State* L)
{
    int n = lua_gettop(L);
    if (lua_type(L, 1) == LUA_TSTRING && *lua_tostring(L, 1) == '#')
    {
        lua_pushinteger(L, n - 1);
        return 1;
    }
    int i = luaL_checkinteger(L, 1);
    if (i < 0)
        i = n + i;
    else if (i > n)
        i = n;
    luaL_argcheck(L, 1 <= i, 1, "index out of range");
    return n - i;
}
static int v5_base_next(lua_State* L)
{
    luaL_checktype(L, 1, LUA_TTABLE);
    lua_settop(L, 2);
    if (lua_next(L, 1))
        return 2;
    lua_pushnil(L);
    return 1;
}
// Pre-cached C-closure upvalue -> 0 B GC alloc per pairs()/ipairs() call!
static int v5_base_pairs_cached(lua_State* L)
{
    luaL_checktype(L, 1, LUA_TTABLE);
    lua_pushvalue(L, lua_upvalueindex(1));
    lua_pushvalue(L, 1);
    lua_pushnil(L);
    return 3;
}
static int v5_ipairs_aux(lua_State* L)
{
    int i = luaL_checkinteger(L, 2) + 1;
    luaL_checktype(L, 1, LUA_TTABLE);
    lua_pushinteger(L, i);
    lua_rawgeti(L, 1, i);
    return lua_isnil(L, -1) ? 0 : 2;
}
static int v5_base_ipairs_cached(lua_State* L)
{
    luaL_checktype(L, 1, LUA_TTABLE);
    lua_pushvalue(L, lua_upvalueindex(1));
    lua_pushvalue(L, 1);
    lua_pushinteger(L, 0);
    return 3;
}
static int v5_base_pcall(lua_State* L)
{
    luaL_checkany(L, 1);
    int status = lua_pcall(L, lua_gettop(L) - 1, LUA_MULTRET, 0);
    lua_pushboolean(L, status == 0);
    lua_insert(L, 1);
    return lua_gettop(L);
}
static int v5_base_print(lua_State* L)
{
    auto& hs = host_state(L);
    int n = lua_gettop(L);
    for (int i = 1; i <= n; ++i)
    {
        size_t len = 0;
        const char* s = v5_tolstring(L, i, &len);
        if (hs.captured_stdout)
        {
            if (i > 1)
                hs.captured_stdout->push_back('\t');
            if (s)
                hs.captured_stdout->append(s, len);
        }
        else
        {
            if (i > 1)
                std::cout.put('\t');
            if (s)
                std::cout.write(s, std::streamsize(len));
        }
        lua_pop(L, 1);
    }
    if (hs.captured_stdout)
        hs.captured_stdout->push_back('\n');
    else
        std::cout.put('\n');
    return 0;
}

static const luaL_Reg kV5SimBaseLib[] = {
    {"assert", v5_base_assert},
    {"error", v5_base_error},
    {"print", v5_base_print},
    {"select", v5_base_select},
    {"tonumber", v5_base_tonumber},
    {"tostring", v5_base_tostring},
    {"type", v5_base_type},
    {"typeof", v5_base_typeof},
    {nullptr, nullptr},
};

static int v5_bit32_band(lua_State* L)
{
    uint32_t r = ~0u;
    int n = lua_gettop(L);
    for (int i = 1; i <= n; ++i)
        r &= luaL_checkunsigned(L, i);
    lua_pushunsigned(L, r);
    return 1;
}
static int v5_bit32_bor(lua_State* L)
{
    uint32_t r = 0u;
    int n = lua_gettop(L);
    for (int i = 1; i <= n; ++i)
        r |= luaL_checkunsigned(L, i);
    lua_pushunsigned(L, r);
    return 1;
}
static int v5_bit32_bxor(lua_State* L)
{
    uint32_t r = 0u;
    int n = lua_gettop(L);
    for (int i = 1; i <= n; ++i)
        r ^= luaL_checkunsigned(L, i);
    lua_pushunsigned(L, r);
    return 1;
}
static int v5_bit32_bnot(lua_State* L)
{
    lua_pushunsigned(L, ~luaL_checkunsigned(L, 1));
    return 1;
}
static int v5_bit32_lshift(lua_State* L)
{
    uint32_t v = luaL_checkunsigned(L, 1);
    int s = luaL_checkinteger(L, 2);
    lua_pushunsigned(L, (s >= 32 || s <= -32) ? 0u : (s >= 0 ? (v << s) : (v >> -s)));
    return 1;
}
static int v5_bit32_rshift(lua_State* L)
{
    uint32_t v = luaL_checkunsigned(L, 1);
    int s = luaL_checkinteger(L, 2);
    lua_pushunsigned(L, (s >= 32 || s <= -32) ? 0u : (s >= 0 ? (v >> s) : (v << -s)));
    return 1;
}
static int v5_bit32_btest(lua_State* L)
{
    uint32_t r = ~0u;
    int n = lua_gettop(L);
    for (int i = 1; i <= n; ++i)
        r &= luaL_checkunsigned(L, i);
    lua_pushboolean(L, r != 0);
    return 1;
}
static const luaL_Reg kV5Bit32Lib[] = {
    {"band", v5_bit32_band},
    {"bnot", v5_bit32_bnot},
    {"bor", v5_bit32_bor},
    {"btest", v5_bit32_btest},
    {"bxor", v5_bit32_bxor},
    {"lshift", v5_bit32_lshift},
    {"rshift", v5_bit32_rshift},
    {nullptr, nullptr},
};

static int v5_table_create(lua_State* L)
{
    int count = luaL_checkinteger(L, 1);
    luaL_argcheck(L, count >= 0 && count <= 65536, 1, "count out of range");
    lua_createtable(L, count, 0);
    if (!lua_isnoneornil(L, 2))
    {
        for (int i = 1; i <= count; ++i)
        {
            lua_pushvalue(L, 2);
            lua_rawseti(L, -2, i);
        }
    }
    return 1;
}
static int v5_table_clear(lua_State* L)
{
    luaL_checktype(L, 1, LUA_TTABLE);
    lua_cleartable(L, 1);
    return 0;
}
static int v5_table_freeze(lua_State* L)
{
    luaL_checktype(L, 1, LUA_TTABLE);
    lua_setreadonly(L, 1, 1);
    lua_pushvalue(L, 1);
    return 1;
}
static int v5_table_isfrozen(lua_State* L)
{
    luaL_checktype(L, 1, LUA_TTABLE);
    lua_pushboolean(L, lua_getreadonly(L, 1));
    return 1;
}
static const luaL_Reg kV5TableLib[] = {
    {"clear", v5_table_clear},
    {"create", v5_table_create},
    {"freeze", v5_table_freeze},
    {"isfrozen", v5_table_isfrozen},
    {nullptr, nullptr},
};

static int v5_buf_create(lua_State* L)
{
    int sz = luaL_checkinteger(L, 1);
    luaL_argcheck(L, sz >= 0 && sz <= (1 << 20), 1, "size out of range");
    lua_newbuffer(L, size_t(sz));
    return 1;
}
static int v5_buf_len(lua_State* L)
{
    size_t len = 0;
    luaL_checkbuffer(L, 1, &len);
    lua_pushinteger(L, int(len));
    return 1;
}
static int v5_buf_readu32(lua_State* L)
{
    size_t len = 0;
    const auto* p = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    luaL_argcheck(L, off >= 0 && size_t(off) + 4 <= len, 2, "offset out of range");
    uint32_t v = 0;
    std::memcpy(&v, p + off, 4);
    lua_pushunsigned(L, v);
    return 1;
}
static int v5_buf_writeu32(lua_State* L)
{
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    uint32_t v = luaL_checkunsigned(L, 3);
    luaL_argcheck(L, off >= 0 && size_t(off) + 4 <= len, 2, "offset out of range");
    std::memcpy(p + off, &v, 4);
    return 0;
}
static int v5_buf_readi32(lua_State* L)
{
    size_t len = 0;
    const auto* p = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    luaL_argcheck(L, off >= 0 && size_t(off) + 4 <= len, 2, "offset out of range");
    int32_t v = 0;
    std::memcpy(&v, p + off, 4);
    lua_pushinteger(L, v);
    return 1;
}
static int v5_buf_writei32(lua_State* L)
{
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    int32_t v = luaL_checkinteger(L, 3);
    luaL_argcheck(L, off >= 0 && size_t(off) + 4 <= len, 2, "offset out of range");
    std::memcpy(p + off, &v, 4);
    return 0;
}
static int v5_buf_readf32(lua_State* L)
{
    size_t len = 0;
    const auto* p = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    luaL_argcheck(L, off >= 0 && size_t(off) + 4 <= len, 2, "offset out of range");
    float v = 0.0f;
    std::memcpy(&v, p + off, 4);
    lua_pushnumber(L, canonical_f64(double(v)));
    return 1;
}
static int v5_buf_writef32(lua_State* L)
{
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    float v = canonical_f32(static_cast<float>(luaL_checknumber(L, 3)));
    luaL_argcheck(L, off >= 0 && size_t(off) + 4 <= len, 2, "offset out of range");
    std::memcpy(p + off, &v, 4);
    return 0;
}
static int v5_buf_readu8(lua_State* L)
{
    size_t len = 0;
    const auto* p = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    luaL_argcheck(L, off >= 0 && size_t(off) + 1 <= len, 2, "offset out of range");
    lua_pushunsigned(L, p[off]);
    return 1;
}
static int v5_buf_writeu8(lua_State* L)
{
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    uint32_t v = luaL_checkunsigned(L, 3);
    luaL_argcheck(L, off >= 0 && size_t(off) + 1 <= len, 2, "offset out of range");
    p[off] = static_cast<uint8_t>(v & 0xFFu);
    return 0;
}
static int v5_buf_readu16(lua_State* L)
{
    size_t len = 0;
    const auto* p = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    luaL_argcheck(L, off >= 0 && size_t(off) + 2 <= len, 2, "offset out of range");
    uint16_t v = 0;
    std::memcpy(&v, p + off, 2);
    lua_pushunsigned(L, v);
    return 1;
}
static int v5_buf_writeu16(lua_State* L)
{
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    uint32_t v = luaL_checkunsigned(L, 3);
    luaL_argcheck(L, off >= 0 && size_t(off) + 2 <= len, 2, "offset out of range");
    uint16_t u = static_cast<uint16_t>(v & 0xFFFFu);
    std::memcpy(p + off, &u, 2);
    return 0;
}
static int v5_buf_fill(lua_State* L)
{
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    uint32_t val = luaL_checkunsigned(L, 3);
    luaL_argcheck(L, off >= 0 && size_t(off) <= len, 2, "offset out of range");
    int cnt = luaL_optinteger(L, 4, int(len) - off);
    luaL_argcheck(L, off >= 0 && cnt >= 0 && size_t(off) + size_t(cnt) <= len, 2, "fill out of range");
    std::memset(p + off, static_cast<int>(val & 0xFFu), size_t(cnt));
    return 0;
}
static int v5_buf_readf64(lua_State* L)
{
    size_t len = 0;
    const auto* p = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    luaL_argcheck(L, off >= 0 && size_t(off) + 8 <= len, 2, "offset out of range");
    double v = 0.0;
    std::memcpy(&v, p + off, 8);
    lua_pushnumber(L, canon_f64(v));
    return 1;
}
static int v5_buf_writef64(lua_State* L)
{
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    double v = canon_f64(luaL_checknumber(L, 3));
    luaL_argcheck(L, off >= 0 && size_t(off) + 8 <= len, 2, "offset out of range");
    std::memcpy(p + off, &v, 8);
    return 0;
}
static int v5_buf_copy(lua_State* L)
{
    size_t dlen = 0, slen = 0;
    auto* dst = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &dlen));
    int doff = luaL_checkinteger(L, 2);
    const auto* src = static_cast<const uint8_t*>(luaL_checkbuffer(L, 3, &slen));
    int soff = luaL_optinteger(L, 4, 0);
    luaL_argcheck(L, soff >= 0 && size_t(soff) <= slen, 4, "offset out of range");
    int cnt = luaL_optinteger(L, 5, int(slen) - soff);
    luaL_argcheck(L, doff >= 0 && soff >= 0 && cnt >= 0 &&
                         size_t(doff) + size_t(cnt) <= dlen && size_t(soff) + size_t(cnt) <= slen,
                  5, "copy out of range");
    if (cnt > 0)
        std::memmove(dst + doff, src + soff, size_t(cnt));
    return 0;
}
static const luaL_Reg kV5BufferLib[] = {
    {"copy", v5_buf_copy},
    {"create", v5_buf_create},
    {"fill", v5_buf_fill},
    {"len", v5_buf_len},
    {"readf32", v5_buf_readf32},
    {"readf64", v5_buf_readf64},
    {"readi32", v5_buf_readi32},
    {"readu16", v5_buf_readu16},
    {"readu32", v5_buf_readu32},
    {"readu8", v5_buf_readu8},
    {"writef32", v5_buf_writef32},
    {"writef64", v5_buf_writef64},
    {"writei32", v5_buf_writei32},
    {"writeu16", v5_buf_writeu16},
    {"writeu32", v5_buf_writeu32},
    {"writeu8", v5_buf_writeu8},
    {nullptr, nullptr},
};

// Deterministic G2 vector library (0-FMA, canonical +0.0 & +qNaN).
static int v5_vec_create(lua_State* L)
{
    float x = canonical_f32(static_cast<float>(luaL_checknumber(L, 1)));
    float y = canonical_f32(static_cast<float>(luaL_checknumber(L, 2)));
    float z = canonical_f32(static_cast<float>(luaL_optnumber(L, 3, 0.0)));
    lua_pushvector(L, x, y, z);
    return 1;
}
static int v5_vec_magnitude(lua_State* L)
{
    const float* v = luaL_checkvector(L, 1);
    float xx = v[0] * v[0];
    float yy = v[1] * v[1];
    float zz = v[2] * v[2];
    float sum = (xx + yy) + zz;
    lua_pushnumber(L, canonical_f64(double(std::sqrt(sum))));
    return 1;
}
static int v5_vec_dot(lua_State* L)
{
    const float* a = luaL_checkvector(L, 1);
    const float* b = luaL_checkvector(L, 2);
    float p0 = a[0] * b[0];
    float p1 = a[1] * b[1];
    float p2 = a[2] * b[2];
    lua_pushnumber(L, canonical_f64(double((p0 + p1) + p2)));
    return 1;
}
static int v5_vec_normalize(lua_State* L)
{
    const float* v = luaL_checkvector(L, 1);
    float xx = v[0] * v[0];
    float yy = v[1] * v[1];
    float zz = v[2] * v[2];
    float len = std::sqrt((xx + yy) + zz);
    // D35 §1.1 DET_VEC_NORM: zero-length or NaN vectors MUST yield canonical +qNaN (0x7FC00000).
    if (len == 0.0f || std::isnan(len))
    {
        float q = canonical_f32(std::numeric_limits<float>::quiet_NaN());
        lua_pushvector(L, q, q, q);
        return 1;
    }
    lua_pushvector(L, canonical_f32(v[0] / len), canonical_f32(v[1] / len), canonical_f32(v[2] / len));
    return 1;
}
static const luaL_Reg kV5VectorLib[] = {
    {"create", v5_vec_create},
    {"dot", v5_vec_dot},
    {"magnitude", v5_vec_magnitude},
    {"normalize", v5_vec_normalize},
    {nullptr, nullptr},
};

static int v5_str_len(lua_State* L)
{
    size_t l = 0;
    luaL_checklstring(L, 1, &l);
    lua_pushinteger(L, int(l));
    return 1;
}
static int v5_str_byte(lua_State* L)
{
    size_t l = 0;
    const char* s = luaL_checklstring(L, 1, &l);
    const int first_in = luaL_optinteger(L, 2, 1);
    const int last_in = luaL_optinteger(L, 3, first_in);
    int64_t first = first_in < 0 ? int64_t(l) + first_in + 1 : first_in;
    int64_t last = last_in < 0 ? int64_t(l) + last_in + 1 : last_in;
    if (first < 1)
        first = 1;
    if (last > int64_t(l))
        last = int64_t(l);
    if (first > last)
        return 0;
    const int64_t n = last - first + 1;
    if (n >= int64_t(LUAI_MAXCSTACK))
        luaL_error(L, "string slice too long");
    luaL_checkstack(L, int(n), "string slice too long");
    for (int64_t i = 0; i < n; ++i)
        lua_pushinteger(L, static_cast<unsigned char>(s[size_t(first - 1 + i)]));
    return int(n);
}
static int v5_str_sub(lua_State* L)
{
    size_t l = 0;
    const char* s = luaL_checklstring(L, 1, &l);
    int start = luaL_checkinteger(L, 2);
    int end = luaL_optinteger(L, 3, int(l));
    if (start < 0)
        start = int(l) + start + 1;
    if (end < 0)
        end = int(l) + end + 1;
    if (start < 1)
        start = 1;
    if (end > int(l))
        end = int(l);
    if (start <= end)
        lua_pushlstring(L, s + start - 1, size_t(end - start + 1));
    else
        lua_pushliteral(L, "");
    return 1;
}

// Helper for dynamic-size snprintf appending directly into host scratch_fmt (no 127 B truncation,
// no C++ objects on the Luau callback stack -> zero longjmp UB!).
template<class T>
static void append_snprintf(std::string& out, const char* cfmt, T val)
{
    char stack_buf[128];
    int n = std::snprintf(stack_buf, sizeof(stack_buf), cfmt, val);
    if (n <= 0)
        return;
    if (static_cast<size_t>(n) < sizeof(stack_buf))
    {
        out.append(stack_buf, static_cast<size_t>(n));
        return;
    }
    const size_t old_sz = out.size();
    out.resize(old_sz + static_cast<size_t>(n) + 1);
    std::snprintf(&out[old_sz], static_cast<size_t>(n) + 1, cfmt, val);
    out.resize(old_sz + static_cast<size_t>(n));
}

// Stage-only string.format: ZERO non-trivial C++ objects live on stack across Luau throws!
// Fixes: missing-arg check, cross-arch double->int64/uint64 UB, snprintf flag UB,
// embedded NUL in %s, locale-independent NaN/Inf/+0.0, and 127 B truncation.
static int v5_str_format(lua_State* L)
{
    auto& hs = host_state(L);
    size_t flen = 0;
    const char* fmt = luaL_checklstring(L, 1, &flen);
    const int nargs = lua_gettop(L);
    int arg = 1;

    std::string& out = hs.scratch_fmt;
    out.clear();
    out.reserve(flen + 32);

    for (size_t i = 0; i < flen; ++i)
    {
        if (fmt[i] != '%')
        {
            out.push_back(fmt[i]);
            continue;
        }
        if (i + 1 < flen && fmt[i + 1] == '%')
        {
            out.push_back('%');
            ++i;
            continue;
        }
        const size_t spec_start = i;
        ++i;
        bool f_minus = false, f_plus = false, f_space = false, f_zero = false, f_hash = false;
        while (i < flen)
        {
            char c = fmt[i];
            if (c == '-')      f_minus = true;
            else if (c == '+') f_plus = true;
            else if (c == ' ') f_space = true;
            else if (c == '0') f_zero = true;
            else if (c == '#') f_hash = true;
            else break;
            ++i;
        }
        int width = 0;
        bool has_width = false;
        while (i < flen && fmt[i] >= '0' && fmt[i] <= '9')
        {
            has_width = true;
            if (width < 100000)
                width = width * 10 + (fmt[i] - '0');
            ++i;
        }
        int prec = 0;
        bool has_prec = false;
        if (i < flen && fmt[i] == '.')
        {
            has_prec = true;
            ++i;
            while (i < flen && fmt[i] >= '0' && fmt[i] <= '9')
            {
                if (prec < 100000)
                    prec = prec * 10 + (fmt[i] - '0');
                ++i;
            }
        }
        if (i >= flen || (i - spec_start) > 24 || width > 65536 || prec > 65536)
            luaL_error(L, "invalid format specifier");

        const char spec = fmt[i];
        ++arg;
        if (arg > nargs)
            luaL_error(L, "missing argument #%d to 'format'", arg);

        char cfmt[32];
        const size_t raw_len = i - spec_start + 1;
        std::memcpy(cfmt, fmt + spec_start, raw_len);
        cfmt[raw_len] = '\0';

        if (spec == 's')
        {
            if (f_plus || f_space || f_zero || f_hash)
                luaL_error(L, "invalid flags for %%s specifier");
            size_t sl = 0;
            const char* s = v5_tolstring(L, arg, &sl);
            const size_t use_len = has_prec ? std::min(sl, static_cast<size_t>(prec)) : sl;
            const size_t pad = (has_width && static_cast<size_t>(width) > use_len)
                ? (static_cast<size_t>(width) - use_len) : 0;
            if (!f_minus && pad > 0)
                out.append(pad, ' ');
            out.append(s, use_len);
            if (f_minus && pad > 0)
                out.append(pad, ' ');
            lua_pop(L, 1);
        }
        else if (spec == 'd' || spec == 'i')
        {
            if (f_hash)
                luaL_error(L, "invalid '#' flag for integer specifier");
            const double d = luaL_checknumber(L, arg);
            if (!std::isfinite(d) || d < -9223372036854775808.0 || d >= 9223372036854775808.0)
                luaL_error(L, "argument #%d out of signed 64-bit integer range", arg);
            const long long v = static_cast<long long>(d);
            // Insert "ll" before final specifier character.
            cfmt[raw_len - 1] = 'l';
            cfmt[raw_len] = 'l';
            cfmt[raw_len + 1] = spec;
            cfmt[raw_len + 2] = '\0';
            append_snprintf(out, cfmt, v);
        }
        else if (spec == 'u' || spec == 'x' || spec == 'X')
        {
            if (f_plus || f_space || (spec == 'u' && f_hash))
                luaL_error(L, "invalid flags for unsigned/hex specifier");
            const double d = luaL_checknumber(L, arg);
            if (!std::isfinite(d) || d < -9223372036854775808.0 || d >= 18446744073709551616.0)
                luaL_error(L, "argument #%d out of unsigned 64-bit integer range", arg);
            // Cross-arch deterministic conversion: negative finite integers map via int64_t -> uint64_t
            // identically on ARM64 and x86-64 (zero UB!).
            const unsigned long long v = (d < 0.0)
                ? static_cast<unsigned long long>(static_cast<int64_t>(d))
                : static_cast<unsigned long long>(d);
            cfmt[raw_len - 1] = 'l';
            cfmt[raw_len] = 'l';
            cfmt[raw_len + 1] = spec;
            cfmt[raw_len + 2] = '\0';
            append_snprintf(out, cfmt, v);
        }
        else if (spec == 'f' || spec == 'g' || spec == 'e')
        {
            const double v = canonical_f64(luaL_checknumber(L, arg));
            if (std::isnan(v))
            {
                out.append("nan", 3);
            }
            else if (std::isinf(v))
            {
                if (v < 0.0)
                    out.append("-inf", 4);
                else
                    out.append("inf", 3);
            }
            else
            {
                const size_t before = out.size();
                append_snprintf(out, cfmt, v);
                // Normalize decimal separator if process locale were ever non-C.
                for (size_t k = before; k < out.size(); ++k)
                    if (out[k] == ',')
                        out[k] = '.';
            }
        }
        else
        {
            luaL_error(L, "unsupported format specifier");
        }
    }
    lua_pushlstring(L, out.data(), out.size());
    return 1;
}

static const luaL_Reg kV5SimStringLib[] = {
    {"byte", v5_str_byte},
    {"len", v5_str_len},
    {"sub", v5_str_sub},
    {nullptr, nullptr},
};

static const luaL_Reg kV5StageStringLib[] = {
    {"byte", v5_str_byte},
    {"format", v5_str_format},
    {"len", v5_str_len},
    {"sub", v5_str_sub},
    {nullptr, nullptr},
};

// ============================================================================
// Handle64 & BitMask64 Builtins (Canonical LUTAG 0..=10; rejects QueryBuf/BitMask64!)
// ============================================================================
static inline void require_handle_forge_allowed(lua_State* L)
{
    if (host_state(L).strict_sandbox)
        luaL_error(L, "SAP050: public Handle64 constructor forbidden under --strict-sandbox");
}

static int v5_h64_actor(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_ENTITY, idx, gen, KIND_ACTOR);
    return 1;
}
static int v5_h64_entity(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_ENTITY, idx, gen, KIND_ENTITY);
    return 1;
}
static int v5_h64_object(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_OBJECT, idx, gen, KIND_OBJECT);
    return 1;
}
static int v5_h64_fact(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t slot = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    uint64_t tok = pack_fact_token64(static_cast<uint16_t>(slot), uint64_t(gen), KIND_FACT);
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(tok)), TAG_FACT);
    return 1;
}
static int v5_h64_zone(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_ZONE, idx, gen, KIND_ZONE);
    return 1;
}
static int v5_h64_quest(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_RESOURCE, idx, gen, KIND_QUEST);
    return 1;
}
static int v5_h64_anim(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_ANIM, idx, gen, KIND_ANIM);
    return 1;
}
static int v5_h64_decal(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_RESOURCE, idx, gen, KIND_STAGE_DECAL);
    return 1;
}
static int v5_h64_light(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_RESOURCE, idx, gen, KIND_STAGE_LIGHT);
    return 1;
}
static int v5_h64_material_inst(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_RESOURCE, idx, gen, KIND_STAGE_MATERIAL_INST);
    return 1;
}
static int v5_h64_mesh_batch(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_RESOURCE, idx, gen, KIND_STAGE_MESH_BATCH);
    return 1;
}
static int v5_h64_rigid_body(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_ENTITY, idx, gen, KIND_RIGID_BODY);
    return 1;
}
static int v5_h64_joint(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_OBJECT, idx, gen, KIND_JOINT);
    return 1;
}
static int v5_h64_sensor(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_ZONE, idx, gen, KIND_SENSOR_VOLUME);
    return 1;
}
static int v5_h64_vehicle(lua_State* L)
{
    require_handle_forge_allowed(L);
    uint32_t idx = luaL_checkunsigned(L, 1);
    uint32_t gen = luaL_optunsigned(L, 2, 1u);
    push_handle64_kind(L, TAG_ENTITY, idx, gen, KIND_VEHICLE);
    return 1;
}
static int v5_h64_citizen(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_ENTITY, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_CITIZEN);
    return 1;
}
static int v5_h64_polity(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_WORLD, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_POLITY);
    return 1;
}
static int v5_h64_district(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_DISTRICT);
    return 1;
}
static int v5_h64_venue(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_VENUE);
    return 1;
}
static int v5_h64_contract(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_OBJECT, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_CONTRACT);
    return 1;
}
static int v5_h64_warrant(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_OBJECT, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_WARRANT);
    return 1;
}
static int v5_h64_squad(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_ENTITY, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_SQUAD);
    return 1;
}
static int v5_h64_swarm(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_ENTITY, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_SWARM);
    return 1;
}
static int v5_h64_nav_cut(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_NAV_CUT);
    return 1;
}
static int v5_h64_flow_field(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_FLOW_FIELD);
    return 1;
}
static int v5_h64_waystone(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_WAYSTONE);
    return 1;
}
static int v5_h64_portal(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_PORTAL);
    return 1;
}
static int v5_h64_ribbon(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_RESOURCE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_RIBBON);
    return 1;
}
static int v5_h64_cinema_track(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_RESOURCE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_CINEMA_TRACK);
    return 1;
}
static int v5_h64_wind_volume(lua_State* L)
{
    require_handle_forge_allowed(L);
    push_handle64_kind(L, TAG_RESOURCE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_WIND_VOLUME);
    return 1;
}
static int v5_h64_index(lua_State* L)
{
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const int tag = lua_lightuserdatatag(L, 1);
    if (!is_valid_handle64_tag(tag))
        luaL_error(L, "Handle64.index rejects non-handle lightuserdata (tag %d)", tag);
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    lua_pushunsigned(L, tag == TAG_FACT ? uint32_t(fact_token64_slot(h)) : handle64_index(h));
    return 1;
}
static int v5_h64_gen(lua_State* L)
{
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const int tag = lua_lightuserdatatag(L, 1);
    if (!is_valid_handle64_tag(tag))
        luaL_error(L, "Handle64.gen rejects non-handle lightuserdata (tag %d)", tag);
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    lua_pushnumber(L, tag == TAG_FACT ? double(fact_token64_gen(h)) : double(handle64_gen(h)));
    return 1;
}
static int v5_h64_kind(lua_State* L)
{
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const int tag = lua_lightuserdatatag(L, 1);
    if (!is_valid_handle64_tag(tag))
        luaL_error(L, "Handle64.kind rejects non-handle lightuserdata (tag %d)", tag);
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    lua_pushunsigned(L, handle64_kind(h));
    return 1;
}
static int v5_h64_bitmask(lua_State* L)
{
    uint32_t lo = luaL_checkunsigned(L, 1);
    uint32_t hi = luaL_optunsigned(L, 2, 0u);
    push_bitmask64(L, (uint64_t(hi) << 32) | uint64_t(lo));
    return 1;
}
static int v5_h64_bitmask_or(lua_State* L)
{
    uint64_t a = 0, b = 0;
    if (!read_bitmask64(L, 1, a) || !read_bitmask64(L, 2, b))
        luaL_error(L, "expected BitMask64");
    push_bitmask64(L, a | b);
    return 1;
}
static int v5_h64_bitmask_has(lua_State* L)
{
    uint64_t m = 0;
    if (!read_bitmask64(L, 1, m))
        luaL_error(L, "expected BitMask64");
    int bit = luaL_checkinteger(L, 2);
    lua_pushboolean(L, bit >= 0 && bit < 64 && ((m >> bit) & 1ULL) != 0);
    return 1;
}
static int v5_h64_bitmask_count(lua_State* L)
{
    uint64_t m = 0;
    if (!read_bitmask64(L, 1, m))
        luaL_error(L, "expected BitMask64");
    lua_pushinteger(L, popcount64(m));
    return 1;
}

static const luaL_Reg kV5HandleLib[] = {
    {"actor", v5_h64_actor},
    {"anim", v5_h64_anim},
    {"bitmask", v5_h64_bitmask},
    {"bitmask_count", v5_h64_bitmask_count},
    {"bitmask_has", v5_h64_bitmask_has},
    {"bitmask_or", v5_h64_bitmask_or},
    {"citizen", v5_h64_citizen},
    {"cinema_track", v5_h64_cinema_track},
    {"contract", v5_h64_contract},
    {"decal", v5_h64_decal},
    {"district", v5_h64_district},
    {"entity", v5_h64_entity},
    {"fact", v5_h64_fact},
    {"flow_field", v5_h64_flow_field},
    {"gen", v5_h64_gen},
    {"index", v5_h64_index},
    {"joint", v5_h64_joint},
    {"kind", v5_h64_kind},
    {"light", v5_h64_light},
    {"material_inst", v5_h64_material_inst},
    {"mesh_batch", v5_h64_mesh_batch},
    {"nav_cut", v5_h64_nav_cut},
    {"object", v5_h64_object},
    {"polity", v5_h64_polity},
    {"portal", v5_h64_portal},
    {"quest", v5_h64_quest},
    {"ribbon", v5_h64_ribbon},
    {"rigid_body", v5_h64_rigid_body},
    {"sensor", v5_h64_sensor},
    {"squad", v5_h64_squad},
    {"swarm", v5_h64_swarm},
    {"vehicle", v5_h64_vehicle},
    {"venue", v5_h64_venue},
    {"warrant", v5_h64_warrant},
    {"waystone", v5_h64_waystone},
    {"wind_volume", v5_h64_wind_volume},
    {"zone", v5_h64_zone},
    {nullptr, nullptr},
};

// Strict sandbox Handle64: inspect & bitmask ops ONLY (zero public handle forge constructors!)
static const luaL_Reg kV5HandleLibStrict[] = {
    {"bitmask", v5_h64_bitmask},
    {"bitmask_count", v5_h64_bitmask_count},
    {"bitmask_has", v5_h64_bitmask_has},
    {"bitmask_or", v5_h64_bitmask_or},
    {"gen", v5_h64_gen},
    {"index", v5_h64_index},
    {"kind", v5_h64_kind},
    {nullptr, nullptr},
};

// ============================================================================
// Pinned BatchView Userdata (0 B per-hook alloc, real metatable + buffer SoA)
// ============================================================================
static constexpr const char* kBatchViewMt = "SapphireBatchView";

static PinnedBatchViewUd* check_batch_view(lua_State* L, int idx)
{
    return static_cast<PinnedBatchViewUd*>(luaL_checkudata(L, idx, kBatchViewMt));
}

static int v5_bview_count(lua_State* L)
{
    auto* bv = check_batch_view(L, 1);
    lua_pushunsigned(L, bv->soa->count);
    return 1;
}
static int v5_bview_actor_at(lua_State* L)
{
    auto* bv = check_batch_view(L, 1);
    int idx1 = luaL_checkinteger(L, 2); // 1-based canonical Luau indexing
    if (idx1 < 1 || static_cast<uint32_t>(idx1) > bv->soa->count)
    {
        lua_pushnil(L);
        return 1;
    }
    uint64_t h = bv->soa->handle64[idx1 - 1];
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(h)), TAG_ENTITY);
    return 1;
}
static int v5_bview_hp_at(lua_State* L)
{
    auto* bv = check_batch_view(L, 1);
    int idx1 = luaL_checkinteger(L, 2);
    if (idx1 < 1 || static_cast<uint32_t>(idx1) > bv->soa->count)
    {
        lua_pushinteger(L, 0);
        return 1;
    }
    lua_pushinteger(L, bv->soa->hp[idx1 - 1]);
    return 1;
}
static int v5_bview_to_mask64(lua_State* L)
{
    auto* bv = check_batch_view(L, 1);
    push_bitmask64(L, bv->soa->survivor_mask_lo);
    return 1;
}
static int v5_bview_index(lua_State* L)
{
    auto* bv = check_batch_view(L, 1);
    size_t klen = 0;
    const char* key = luaL_checklstring(L, 2, &klen);
    if (klen == 8 && std::memcmp(key, "capacity", 8) == 0) { lua_pushunsigned(L, BatchViewSoA::kMaxEntities); return 1; }
    if (klen == 10 && std::memcmp(key, "entity_buf", 10) == 0) { lua_getref(L, bv->entity_buf_ref); return 1; }
    if (klen == 6 && std::memcmp(key, "hp_buf", 6) == 0) { lua_getref(L, bv->hp_buf_ref); return 1; }
    if (klen == 9 && std::memcmp(key, "pos_x_buf", 9) == 0) { lua_getref(L, bv->pos_x_buf_ref); return 1; }
    if (klen == 9 && std::memcmp(key, "pos_y_buf", 9) == 0) { lua_getref(L, bv->pos_y_buf_ref); return 1; }
    if (klen == 9 && std::memcmp(key, "pos_z_buf", 9) == 0) { lua_getref(L, bv->pos_z_buf_ref); return 1; }
    if (klen == 7 && std::memcmp(key, "vel_buf", 7) == 0) { lua_getref(L, bv->vel_buf_ref); return 1; }
    if (klen == 11 && std::memcmp(key, "dist_sq_buf", 11) == 0) { lua_getref(L, bv->dist_sq_buf_ref); return 1; }
    if (klen == 9 && std::memcmp(key, "flags_buf", 9) == 0) { lua_getref(L, bv->flags_buf_ref); return 1; }
    if (klen == 9 && std::memcmp(key, "poise_buf", 9) == 0) { lua_getref(L, bv->poise_buf_ref); return 1; }
    // Fall back to method table stored as upvalue 1 (0 alloc!).
    lua_pushvalue(L, 2);
    lua_rawget(L, lua_upvalueindex(1));
    return 1;
}

static void init_pinned_batch_view(lua_State* L, V5HostState& hs)
{
    // Method table
    lua_createtable(L, 0, 4);
    lua_pushcfunction(L, v5_bview_count, "count");       lua_setfield(L, -2, "count");
    lua_pushcfunction(L, v5_bview_actor_at, "actor_at"); lua_setfield(L, -2, "actor_at");
    lua_pushcfunction(L, v5_bview_hp_at, "hp_at");       lua_setfield(L, -2, "hp_at");
    lua_pushcfunction(L, v5_bview_to_mask64, "to_mask64"); lua_setfield(L, -2, "to_mask64");

    // Metatable
    luaL_newmetatable(L, kBatchViewMt);
    lua_pushliteral(L, "BatchView");
    lua_setfield(L, -2, "__type");
    lua_pushvalue(L, -2); // method table as upvalue 1
    lua_pushcclosure(L, v5_bview_index, "batch_view_index", 1);
    lua_setfield(L, -2, "__index");
    lua_pop(L, 1); // pop metatable
    lua_pop(L, 1); // pop method table

    // Allocate pinned userdata & 9 pinned SoA column buffers ONCE off-step!
    auto* ud = static_cast<PinnedBatchViewUd*>(lua_newuserdata(L, sizeof(PinnedBatchViewUd)));
    std::memset(ud, 0, sizeof(PinnedBatchViewUd));
    ud->soa = &hs.batch_view;
    luaL_getmetatable(L, kBatchViewMt);
    lua_setmetatable(L, -2);
    hs.pinned_view = ud;
    hs.pinned_view_ref = lua_ref(L, -1);
    lua_pop(L, 1);

    const size_t col_bytes = size_t(BatchViewSoA::kMaxEntities) * sizeof(int32_t);
    auto alloc_col = [&](int& ref_out, void*& ptr_out, size_t sz) {
        ptr_out = lua_newbuffer(L, sz);
        ref_out = lua_ref(L, -1);
        lua_pop(L, 1);
    };
    alloc_col(ud->entity_buf_ref, ud->entity_buf_ptr, size_t(BatchViewSoA::kMaxEntities) * sizeof(uint64_t));
    alloc_col(ud->hp_buf_ref, ud->hp_buf_ptr, col_bytes);
    alloc_col(ud->pos_x_buf_ref, ud->pos_x_buf_ptr, col_bytes);
    alloc_col(ud->pos_y_buf_ref, ud->pos_y_buf_ptr, col_bytes);
    alloc_col(ud->pos_z_buf_ref, ud->pos_z_buf_ptr, col_bytes);
    alloc_col(ud->vel_buf_ref, ud->vel_buf_ptr, size_t(BatchViewSoA::kMaxEntities) * 3 * sizeof(float));
    alloc_col(ud->dist_sq_buf_ref, ud->dist_sq_buf_ptr, col_bytes);
    alloc_col(ud->flags_buf_ref, ud->flags_buf_ptr, col_bytes);
    alloc_col(ud->poise_buf_ref, ud->poise_buf_ptr, col_bytes);
}

// ============================================================================
// QueryBuffer64 (v5.0 compat) & BatchView (v5.1 zero-copy buffer SoA) FFI
// ============================================================================
static int v5_query_batch_actors_near(lua_State* L)
{
    require_grant(L, GRANT_QUERY, "Query");
    auto& hs = host_state(L);
    uint32_t count = 8u;
    if (lua_istable(L, 3))
    {
        lua_getfield(L, 3, "max_hits");
        if (lua_isnumber(L, -1))
            count = lua_tounsigned(L, -1);
        lua_pop(L, 1);
    }
    else
    {
        count = luaL_optunsigned(L, 3, 8u);
    }
    hs.populate_demo_qbuf(count);
    lua_pushlightuserdatatagged(L, &hs.qbuf, TAG_QUERY_BUF);
    return 1;
}
static int v5_query_batch_view(lua_State* L)
{
    require_grant(L, GRANT_QUERY | GRANT_ACTOR, "Query");
    auto& hs = host_state(L);
    uint32_t count = 64u;
    if (lua_istable(L, 3))
    {
        lua_getfield(L, 3, "max_hits");
        if (lua_isnumber(L, -1))
            count = lua_tounsigned(L, -1);
        lua_pop(L, 1);
    }
    else
    {
        count = luaL_optunsigned(L, 3, 64u);
    }
    luaL_argcheck(L, count <= BatchViewSoA::kMaxEntities, 3, "a BatchView holds at most 1024 entities");
    hs.populate_demo_batch_view(count);
    lua_getref(L, hs.pinned_view_ref);
    return 1;
}
static int v5_qbuf_count(lua_State* L)
{
    auto* qb = static_cast<QueryBuffer64*>(lua_tolightuserdatatagged(L, 1, TAG_QUERY_BUF));
    if (!qb)
        luaL_error(L, "expected QueryBuffer64");
    lua_pushunsigned(L, qb->count);
    return 1;
}
static int v5_qbuf_actor_at(lua_State* L)
{
    auto* qb = static_cast<QueryBuffer64*>(lua_tolightuserdatatagged(L, 1, TAG_QUERY_BUF));
    if (!qb)
        luaL_error(L, "expected QueryBuffer64");
    uint32_t idx = luaL_checkunsigned(L, 2);
    if (idx >= qb->count)
    {
        lua_pushnil(L);
        return 1;
    }
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(qb->handle64[idx])), TAG_ENTITY);
    return 1;
}
static int v5_qbuf_hp_at(lua_State* L)
{
    auto* qb = static_cast<QueryBuffer64*>(lua_tolightuserdatatagged(L, 1, TAG_QUERY_BUF));
    if (!qb)
        luaL_error(L, "expected QueryBuffer64");
    uint32_t idx = luaL_checkunsigned(L, 2);
    lua_pushinteger(L, idx < qb->count ? qb->soa_hp[idx] : 0);
    return 1;
}
static int v5_qbuf_to_mask64(lua_State* L)
{
    auto* qb = static_cast<QueryBuffer64*>(lua_tolightuserdatatagged(L, 1, TAG_QUERY_BUF));
    if (!qb)
        luaL_error(L, "expected QueryBuffer64");
    push_bitmask64(L, qb->survivor_mask);
    return 1;
}

static int v5_actor_hp(lua_State* L)
{
    require_grant(L, GRANT_ACTOR, "Actor");
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const int tag = lua_lightuserdatatag(L, 1);
    if (tag != TAG_ENTITY)
        luaL_error(L, "Actor.hp expects an Actor handle");
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    const uint32_t idx = handle64_index(h);
    auto& hs = host_state(L);
    if (idx >= 100u && idx - 100u < hs.batch_view.count)
    {
        lua_pushinteger(L, hs.batch_view.hp[idx - 100u]);
        return 1;
    }
    lua_pushinteger(L, 100);
    return 1;
}

// Damage and gauge amounts are whole numbers in 0..2^31-1. A double outside that range has no defined
// conversion to an integer, so it is rejected before any cast.
static uint32_t check_amount_u32(lua_State* L, int idx)
{
    const double d = luaL_checknumber(L, idx);
    if (!(d >= 0.0 && d <= 2147483647.0) || d != std::floor(d))
        luaL_error(L, "invalid_arg");
    return static_cast<uint32_t>(d);
}
static uint32_t opt_amount_u32(lua_State* L, int idx)
{
    return lua_isnoneornil(L, idx) ? 0u : check_amount_u32(L, idx);
}

static constexpr uint32_t kWireAoeDamageAndGauge = 0x0618u; // Combat.aoe_damage_and_gauge
static constexpr uint32_t kWireAoeApplyBatch     = 0x1602u; // Combat.aoe_apply_batch

// LBF_SAPPHIRE_BATCH_APPLY: supports:
//   - Canonical v5.1 3-arg: Combat.aoe_apply_batch(view: BatchView, mask: BitMask64, spec: AoeBatchSpec)
//   - Direct BatchView 2/3-arg: Combat.aoe_apply_batch(view: BatchView, dmg_or_spec, gauge?)
//   - Canonical IDL BitMask64: Combat.aoe_damage_and_gauge(mask: BitMask64, spec: AoeBatchSpec)
//   - Legacy QueryBuffer64 compat: Combat.aoe_damage_and_gauge(qb: QueryBuffer64, dmg_or_spec, gauge?)
// Returns SapphireError?: nil on success. When the ring cannot take every target it returns
// "cmd_ring_full" and stages nothing.
// Stages ALL mutations exclusively into hs.cmd_ring (keeping SharedHostPage / QueryBuffer64 read-only!).
static int v5_combat_aoe_damage_and_gauge(lua_State* L)
{
    require_grant(L, GRANT_COMBAT, "Combat");
    auto& hs = host_state(L);
    uint32_t dmg = 0;
    uint32_t gauge = 0;

    auto read_amounts = [&](int idx) {
        if (lua_istable(L, idx))
        {
            lua_getfield(L, idx, "amount");
            dmg = opt_amount_u32(L, -1);
            lua_pop(L, 1);
            lua_getfield(L, idx, "gauge_amount");
            gauge = opt_amount_u32(L, -1);
            lua_pop(L, 1);
        }
        else
        {
            dmg = check_amount_u32(L, idx);
            gauge = opt_amount_u32(L, idx + 1);
        }
    };
    auto stage_targets = [&](uint32_t wire_id, const uint64_t* handles, uint32_t n, bool has_mask, uint64_t mask) {
        auto selected = [&](uint32_t i) { return !has_mask || (i < 64u && ((mask >> i) & 1ULL) != 0ULL); };
        uint32_t want = 0;
        for (uint32_t i = 0; i < n; ++i)
            want += selected(i) ? 1u : 0u;
        if (want > SapphireCmdRing::kCapacity - hs.cmd_ring.count)
        {
            lua_pushliteral(L, "cmd_ring_full");
            return 1;
        }
        const uint64_t payload = (uint64_t(gauge) << 32) | uint64_t(dmg);
        for (uint32_t i = 0; i < n; ++i)
        {
            if (selected(i))
                hs.cmd_ring.push(wire_id, dmg, handles[i], payload);
        }
        hs.total_damage_applied += uint64_t(dmg) * want;
        hs.total_gauge_applied += uint64_t(gauge) * want;
        ++hs.batch_aoe_calls;
        hs.batch_targets_applied += want;
        lua_pushnil(L);
        return 1;
    };

    // Pinned BatchView userdata path (up to 1,024 entities, zero-copy SoA + S3 staging ring!)
    if (lua_type(L, 1) == LUA_TUSERDATA)
    {
        auto* bv = check_batch_view(L, 1);
        uint64_t mask = 0;
        const bool has_mask = read_bitmask64(L, 2, mask);
        read_amounts(has_mask ? 3 : 2);
        return stage_targets(kWireAoeApplyBatch, bv->soa->handle64, bv->soa->count, has_mask, mask);
    }

    // S3 isolation: the QueryBuffer64 snapshot stays read-only; mutations go into hs.cmd_ring only.
    const QueryBuffer64* qb = nullptr;
    uint64_t mask = 0;
    if (read_bitmask64(L, 1, mask))
    {
        luaL_checktype(L, 2, LUA_TTABLE);
        qb = &hs.qbuf;
        mask &= qb->survivor_mask;
    }
    else
    {
        qb = static_cast<const QueryBuffer64*>(lua_tolightuserdatatagged(L, 1, TAG_QUERY_BUF));
        if (!qb)
            luaL_error(L, "expected BitMask64, BatchView, or QueryBuffer64");
        mask = qb->survivor_mask;
    }
    read_amounts(2);
    return stage_targets(kWireAoeDamageAndGauge, qb->handle64, qb->count, true, mask);
}

// ============================================================================
// Rule.on / Rule.emit / Rule.set_tick — ZERO longjmp UB, ZERO UAF across re-entrancy!
// ============================================================================
// One signal keeps at most this many rules, so Rule.emit can snapshot all of them on the stack.
static constexpr size_t kMaxRulesPerSignal = 256;
static constexpr int kDefaultRulePriority = 1;

// A string argument that is compared with a list of names. strcmp stops at a zero byte, so a string that holds one gives
// "", which is no name of any list. "clamp_canonical\0x" is not "clamp_canonical".
static const char* check_name(lua_State* L, int idx)
{
    size_t len = 0;
    const char* s = luaL_checklstring(L, idx, &len);
    return std::strlen(s) == len ? s : "";
}

// A TimeSkipMode of World.time_skip_checked or Coop.request_calendar_vote. Nil is "analytical_exact".
static bool time_skip_mode_ok(lua_State* L, int idx)
{
    const char* mode = lua_isnoneornil(L, idx) ? "analytical_exact" : check_name(L, idx);
    return std::strcmp(mode, "analytical_exact") == 0 || std::strcmp(mode, "until_next_event") == 0 ||
           std::strcmp(mode, "bounded_days") == 0;
}

static int check_rule_priority(lua_State* L, int idx)
{
    if (lua_type(L, idx) == LUA_TNUMBER)
    {
        const double d = lua_tonumber(L, idx);
        if (d == 0.0) return 0;
        if (d == 1.0) return 1;
        if (d == 2.0) return 2;
    }
    else if (lua_type(L, idx) == LUA_TSTRING)
    {
        const char* ps = check_name(L, idx);
        if (std::strcmp(ps, "critical") == 0 || std::strcmp(ps, "early") == 0) return 0;
        if (std::strcmp(ps, "gameplay") == 0 || std::strcmp(ps, "normal") == 0) return 1;
        if (std::strcmp(ps, "flavor") == 0 || std::strcmp(ps, "late") == 0) return 2;
    }
    luaL_error(L, "Rule priority must be critical (0), gameplay (1) or flavor (2)");
}

static void require_rule_capacity(lua_State* L, const V5HostState& hs, const char* sig, size_t slen)
{
    size_t n = 0;
    for (const V5RuleEntry& r : hs.rules)
        n += (r.signal.size() == slen && std::memcmp(r.signal.data(), sig, slen) == 0) ? 1u : 0u;
    if (n >= kMaxRulesPerSignal)
        luaL_error(L, "rule_capacity_exceeded");
}

static bool rule_is_throttled(const V5RuleEntry& r, uint64_t tick) noexcept
{
    if (r.coalesce_per_tick && r.last_tick == tick)
        return true;
    return r.cooldown_ticks > 0 && r.last_tick != UINT64_MAX && tick < r.last_tick + r.cooldown_ticks;
}

// True when every field of the filter table equals the same field of the event at stack index 2.
static bool rule_filter_matches(lua_State* L, int filter_ref, bool has_arg)
{
    if (!has_arg || !lua_istable(L, 2))
        return false;
    lua_getref(L, filter_ref);
    bool equal = true;
    lua_pushnil(L);
    while (equal && lua_next(L, -2))
    {
        lua_pushvalue(L, -2);
        lua_gettable(L, 2);
        equal = lua_rawequal(L, -1, -2) != 0;
        lua_pop(L, equal ? 2 : 3);
    }
    lua_pop(L, 1);
    return equal;
}

static int v5_rule_on(lua_State* L)
{
    require_grant(L, GRANT_RULE, "Rule");
    // Extract ALL Lua inputs into POD locals BEFORE constructing V5RuleEntry (0 longjmp UB!).
    size_t slen = 0;
    const char* sig = luaL_checklstring(L, 1, &slen);
    const char* key_ptr = nullptr;
    size_t key_len = 0;
    bool atomic = true;
    bool coalesce_per_tick = false;
    bool confirmed_only = false;
    int priority = kDefaultRulePriority;
    uint64_t cooldown_ticks = 0;
    int where_ref = LUA_NOREF;
    int on_result_ref = LUA_NOREF;
    int fn_idx = (lua_isnil(L, 2) && lua_gettop(L) >= 3) ? 3 : 2;

    if (lua_istable(L, 2))
    {
        fn_idx = 3;
        lua_getfield(L, 2, "atomic");
        if (lua_isboolean(L, -1))
            atomic = lua_toboolean(L, -1) != 0;
        lua_pop(L, 1);
        lua_getfield(L, 2, "coalesce");
        if (lua_isstring(L, -1))
            coalesce_per_tick = std::strcmp(check_name(L, -1), "per_tick") == 0;
        lua_pop(L, 1);
        lua_getfield(L, 2, "confirmed_only");
        if (lua_isboolean(L, -1))
            confirmed_only = lua_toboolean(L, -1) != 0;
        lua_pop(L, 1);
        lua_getfield(L, 2, "cooldown");
        if (lua_isnumber(L, -1))
        {
            const int cd = lua_tointeger(L, -1);
            cooldown_ticks = cd > 0 ? uint64_t(cd) : 0ULL;
        }
        lua_pop(L, 1);
        lua_getfield(L, 2, "priority");
        if (!lua_isnil(L, -1))
            priority = check_rule_priority(L, -1);
        lua_pop(L, 1);
        lua_getfield(L, 2, "where");
        if (lua_isfunction(L, -1))
            where_ref = lua_ref(L, -1);
        lua_pop(L, 1);
        lua_getfield(L, 2, "on_result");
        if (lua_isfunction(L, -1))
            on_result_ref = lua_ref(L, -1);
        lua_pop(L, 1);
        lua_getfield(L, 2, "key");
        if (lua_isstring(L, -1))
            key_ptr = lua_tolstring(L, -1, &key_len);
        else
            lua_pop(L, 1);
    }
    luaL_checktype(L, fn_idx, LUA_TFUNCTION);
    auto& hs = host_state(L);
    require_rule_capacity(L, hs, sig, slen);
    const int handler_ref = lua_ref(L, fn_idx);

    {
        V5RuleEntry entry;
        entry.signal.assign(sig, slen);
        if (key_ptr && key_len > 0)
            entry.filter_key.assign(key_ptr, key_len);
        entry.handler_ref = handler_ref;
        entry.where_ref = where_ref;
        entry.on_result_ref = on_result_ref;
        entry.atomic = atomic;
        entry.coalesce_per_tick = coalesce_per_tick;
        entry.confirmed_only = confirmed_only;
        entry.priority = priority;
        entry.cooldown_ticks = cooldown_ticks;
        hs.rules.push_back(std::move(entry));
    }
    if (key_ptr)
        lua_pop(L, 1);
    lua_pushinteger(L, int(hs.rules.size()));
    return 1;
}

static int v5_rule_emit(lua_State* L);

// Sends every keyed result that an earlier tick staged. Nothing is sent on a predicted tick.
static void deliver_keyed_results(lua_State* L)
{
    auto& hs = host_state(L);
    for (uint32_t i = 0; hs.confirmed_tick && i < hs.keyed_result_count;)
    {
        if (hs.keyed_results[i].staged_tick >= hs.current_tick)
        {
            ++i;
            continue;
        }
        const KeyedResult kr = hs.keyed_results[i];
        for (uint32_t j = i + 1; j < hs.keyed_result_count; ++j)
            hs.keyed_results[j - 1] = hs.keyed_results[j];
        --hs.keyed_result_count;
        lua_pushcfunction(L, v5_rule_emit, "emit");
        lua_pushstring(L, kr.signal);
        lua_createtable(L, 0, 4);
        lua_pushstring(L, kr.key);
        lua_setfield(L, -2, "key");
        lua_pushliteral(L, "accepted");
        lua_setfield(L, -2, "outcome");
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(kr.handle)), kr.tag);
        lua_setfield(L, -2, kr.field);
        if (kr.claim_op)
        {
            lua_pushstring(L, kr.claim_op);
            lua_setfield(L, -2, "operation");
            lua_pushboolean(L, 1);
            lua_setfield(L, -2, "current");
            lua_pushinteger(L, kr.ordinal);
            lua_setfield(L, -2, kr.ordinal_field);
            lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(kr.target)), kr.target_tag);
            lua_setfield(L, -2, kr.target_field);
        }
        else
        {
            lua_pushnumber(L, double(hs.current_tick));
            lua_setfield(L, -2, "tick");
        }
        lua_call(L, 2, 0);
    }
}

static int v5_rule_set_tick(lua_State* L)
{
    require_grant(L, GRANT_RULE, "Rule");
    auto& hs = host_state(L);
    hs.set_tick(uint64_t(luaL_checkunsigned(L, 1)));
    deliver_keyed_results(L);
    return 0;
}

enum class RuleAttempt { Skipped, Invoked, Undone, Failed };

// where, handler and on_result of one rule. arg_idx = 0 for no event. A failure leaves its error on the stack.
static bool call_rule_functions(lua_State* L, uint32_t rule, int arg_idx, uint64_t tick, bool& invoked)
{
    auto& hs = host_state(L);
    const int handler_ref = hs.rules[rule].handler_ref;
    const int where_ref = hs.rules[rule].where_ref;
    const int on_result_ref = hs.rules[rule].on_result_ref;
    invoked = false;
    if (where_ref != LUA_NOREF)
    {
        lua_getref(L, where_ref);
        if (arg_idx)
            lua_pushvalue(L, arg_idx);
        if (lua_pcall(L, arg_idx ? 1 : 0, 1, 0) != LUA_OK)
            return false;
        const bool pass = lua_toboolean(L, -1) != 0;
        lua_pop(L, 1);
        if (!pass)
            return true;
    }
    // An earlier handler may have emitted this signal again, so check once more right before the call.
    if (rule_is_throttled(hs.rules[rule], tick))
        return true;
    hs.rules[rule].last_tick = tick;
    lua_getref(L, handler_ref);
    if (arg_idx)
        lua_pushvalue(L, arg_idx);
    if (lua_pcall(L, arg_idx ? 1 : 0, on_result_ref != LUA_NOREF ? 1 : 0, 0) != LUA_OK)
        return false;
    if (on_result_ref != LUA_NOREF)
    {
        lua_getref(L, on_result_ref);
        lua_insert(L, -2);
        if (lua_pcall(L, 1, 0, 0) != LUA_OK)
            return false;
    }
    invoked = true;
    return true;
}

// One hook attempt. On a predicted tick the outermost attempt keeps a copy of the host state. When the
// attempt meets an input barrier (Coop.is_confirmed_tick), the copy comes back: staged commands, board
// writes, cooldowns and new rules are gone, the fuel stays spent, and the attempt waits in barrier_retries.
// Script variables are not undone here; an engine host gets that from its VM snapshot.
static RuleAttempt attempt_rule(lua_State* L, uint32_t rule, int arg_idx, uint64_t tick)
{
    auto& hs = host_state(L);
    std::unique_ptr<V5HostState> before;
    if (!hs.confirmed_tick && hs.hook_depth == 0)
        before.reset(new V5HostState(hs));
    ++hs.hook_depth;
    bool invoked = false;
    const bool ok = call_rule_functions(L, rule, arg_idx, tick, invoked);
    --hs.hook_depth;
    if (before && hs.barrier_abort)
    {
        const uint64_t fuel = hs.fuel_used;
        hs = *before;
        hs.fuel_used = fuel;
        if (!ok)
            lua_pop(L, 1);
        BarrierRetry retry;
        retry.rule = rule;
        retry.tick = tick;
        if (arg_idx)
            retry.arg_ref = lua_ref(L, arg_idx);
        hs.barrier_retries.push_back(retry);
        return RuleAttempt::Undone;
    }
    if (!ok)
        return RuleAttempt::Failed;
    return invoked ? RuleAttempt::Invoked : RuleAttempt::Skipped;
}

// The inputs are complete: every undone attempt runs once more, in its first order.
static void run_barrier_retries(lua_State* L)
{
    auto& hs = host_state(L);
    std::vector<BarrierRetry> retries;
    retries.swap(hs.barrier_retries);
    for (const BarrierRetry& retry : retries)
    {
        int arg_idx = 0;
        if (retry.arg_ref != LUA_NOREF)
        {
            lua_getref(L, retry.arg_ref);
            lua_unref(L, retry.arg_ref);
            arg_idx = lua_gettop(L);
        }
        if (attempt_rule(L, retry.rule, arg_idx, retry.tick) == RuleAttempt::Failed)
            lua_error(L);
        if (arg_idx)
            lua_settop(L, arg_idx - 1);
    }
}

// Copies {priority, order} of the matching rules to the stack before the first call, so a handler that
// calls Rule.on, and so grows hs.rules, does not disturb the loop. Rules are never removed.
static int v5_rule_emit(lua_State* L)
{
    require_grant(L, GRANT_RULE, "Rule");
    auto& hs = host_state(L);
    size_t slen = 0;
    const char* sig = luaL_checklstring(L, 1, &slen);
    const int has_arg = lua_gettop(L) >= 2;
    const uint64_t tick = hs.current_tick; // only the host (or SapphireV5/Rule.set_tick) advances the tick

    const char* ev_key = nullptr;
    size_t ev_key_len = 0;
    bool pushed_ev_key = false;
    if (has_arg && lua_istable(L, 2))
    {
        lua_getfield(L, 2, "key");
        if (lua_isstring(L, -1))
        {
            ev_key = lua_tolstring(L, -1, &ev_key_len);
            pushed_ev_key = true;
        }
        else
        {
            lua_pop(L, 1);
        }
    }

    struct SnapItem
    {
        int priority;
        uint32_t order;
    };
    SnapItem snap[kMaxRulesPerSignal]; // registration rejects rule 257 of a signal
    size_t snap_n = 0;

    const size_t total_rules = hs.rules.size();
    for (size_t i = 0; i < total_rules; ++i)
    {
        V5RuleEntry& r = hs.rules[i];
        if (r.signal.size() == slen && std::memcmp(r.signal.data(), sig, slen) == 0)
        {
            if (r.confirmed_only && !hs.confirmed_tick)
                continue;
            if (!r.filter_key.empty())
            {
                if (!ev_key || ev_key_len != r.filter_key.size() ||
                    std::memcmp(ev_key, r.filter_key.data(), ev_key_len) != 0)
                    continue;
            }
            if (rule_is_throttled(r, tick))
                continue;
            if (r.filter_ref != LUA_NOREF && !rule_filter_matches(L, r.filter_ref, has_arg != 0))
                continue;
            if (snap_n < kMaxRulesPerSignal)
                snap[snap_n++] = {r.priority, static_cast<uint32_t>(i)};
        }
    }
    if (pushed_ev_key)
        lua_pop(L, 1);

    // Insertion-sort snapshot by (priority ASC, registration order ASC) — zero alloc!
    for (size_t i = 1; i < snap_n; ++i)
    {
        const SnapItem key = snap[i];
        size_t j = i;
        while (j > 0 && (snap[j - 1].priority > key.priority ||
                         (snap[j - 1].priority == key.priority && snap[j - 1].order > key.order)))
        {
            snap[j] = snap[j - 1];
            --j;
        }
        snap[j] = key;
    }

    int invoked = 0;
    for (size_t i = 0; i < snap_n; ++i)
    {
        const RuleAttempt res = attempt_rule(L, snap[i].order, has_arg ? 2 : 0, tick);
        if (res == RuleAttempt::Failed)
            lua_error(L);
        if (res == RuleAttempt::Invoked)
            ++invoked;
    }
    lua_pushinteger(L, invoked);
    return 1;
}

// Rule.when chainable builder (POD userdata -> 0 longjmp UB!)
static constexpr const char* kRuleBuilderMt = "SapphireRuleBuilder";
struct V5RuleBuilderUd
{
    char signal[64];
    uint8_t sig_len;
    bool atomic;
    bool coalesce_per_tick;
    bool confirmed_only;
    int priority;
    uint64_t cooldown_ticks;
    int filter_ref;
    int where_ref;
    int on_result_ref;
};

// Rule.when(signal, filter?): the filter table holds event fields that must be equal. Rule options are
// set only with the builder methods, so an option name in the filter is an error.
static int v5_rule_when(lua_State* L)
{
    require_grant(L, GRANT_RULE, "Rule");
    size_t slen = 0;
    const char* sig = luaL_checklstring(L, 1, &slen);
    if (slen > sizeof(V5RuleBuilderUd::signal) - 1)
        luaL_error(L, "Rule.when signal exceeds 63 bytes");
    int filter_ref = LUA_NOREF;
    if (!lua_isnoneornil(L, 2))
    {
        luaL_checktype(L, 2, LUA_TTABLE);
        static const char* const kOptionNames[] = {
            "atomic", "coalesce", "confirmed_only", "cooldown", "on_result", "priority", "where"};
        for (const char* name : kOptionNames)
        {
            lua_rawgetfield(L, 2, name);
            if (!lua_isnil(L, -1))
                luaL_error(L, "Rule.when filter must not contain the option '%s'; use the builder method", name);
            lua_pop(L, 1);
        }
        // Copy the filter so a later change to the caller's table cannot change the rule.
        lua_createtable(L, 0, 4);
        bool any = false;
        lua_pushnil(L);
        while (lua_next(L, 2))
        {
            lua_pushvalue(L, -2);
            lua_insert(L, -2);
            lua_rawset(L, -4);
            any = true;
        }
        if (any)
            filter_ref = lua_ref(L, -1);
        lua_pop(L, 1);
    }
    auto* b = static_cast<V5RuleBuilderUd*>(lua_newuserdata(L, sizeof(V5RuleBuilderUd)));
    std::memset(b, 0, sizeof(V5RuleBuilderUd));
    std::memcpy(b->signal, sig, slen);
    b->sig_len = static_cast<uint8_t>(slen);
    b->atomic = true;
    b->priority = kDefaultRulePriority;
    b->filter_ref = filter_ref;
    b->where_ref = LUA_NOREF;
    b->on_result_ref = LUA_NOREF;
    luaL_getmetatable(L, kRuleBuilderMt);
    lua_setmetatable(L, -2);
    return 1;
}

static int v5_rb_where(lua_State* L)
{
    auto* b = static_cast<V5RuleBuilderUd*>(luaL_checkudata(L, 1, kRuleBuilderMt));
    luaL_checktype(L, 2, LUA_TFUNCTION);
    b->where_ref = lua_ref(L, 2);
    lua_pushvalue(L, 1);
    return 1;
}
static int v5_rb_cooldown(lua_State* L)
{
    auto* b = static_cast<V5RuleBuilderUd*>(luaL_checkudata(L, 1, kRuleBuilderMt));
    const int cd = luaL_checkinteger(L, 2);
    b->cooldown_ticks = cd > 0 ? uint64_t(cd) : 0ULL;
    lua_pushvalue(L, 1);
    return 1;
}
static int v5_rb_priority(lua_State* L)
{
    auto* b = static_cast<V5RuleBuilderUd*>(luaL_checkudata(L, 1, kRuleBuilderMt));
    b->priority = check_rule_priority(L, 2);
    lua_pushvalue(L, 1);
    return 1;
}
static int v5_rb_confirmed_only(lua_State* L)
{
    auto* b = static_cast<V5RuleBuilderUd*>(luaL_checkudata(L, 1, kRuleBuilderMt));
    b->confirmed_only = true;
    lua_pushvalue(L, 1);
    return 1;
}
static int v5_rb_atomic(lua_State* L)
{
    auto* b = static_cast<V5RuleBuilderUd*>(luaL_checkudata(L, 1, kRuleBuilderMt));
    b->atomic = true;
    lua_pushvalue(L, 1);
    return 1;
}
static int v5_rb_coalesce(lua_State* L)
{
    auto* b = static_cast<V5RuleBuilderUd*>(luaL_checkudata(L, 1, kRuleBuilderMt));
    if (lua_isstring(L, 2))
        b->coalesce_per_tick = std::strcmp(check_name(L, 2), "per_tick") == 0;
    else
        b->coalesce_per_tick = lua_toboolean(L, 2) != 0;
    lua_pushvalue(L, 1);
    return 1;
}
static int v5_rb_on_result(lua_State* L)
{
    auto* b = static_cast<V5RuleBuilderUd*>(luaL_checkudata(L, 1, kRuleBuilderMt));
    luaL_checktype(L, 2, LUA_TFUNCTION);
    b->on_result_ref = lua_ref(L, 2);
    lua_pushvalue(L, 1);
    return 1;
}
static int v5_rb_run(lua_State* L)
{
    require_grant(L, GRANT_RULE, "Rule");
    auto* b = static_cast<V5RuleBuilderUd*>(luaL_checkudata(L, 1, kRuleBuilderMt));
    luaL_checktype(L, 2, LUA_TFUNCTION);
    auto& hs = host_state(L);
    require_rule_capacity(L, hs, b->signal, b->sig_len);
    const int href = lua_ref(L, 2);
    {
        V5RuleEntry entry;
        entry.signal.assign(b->signal, b->sig_len);
        entry.filter_ref = b->filter_ref;
        entry.handler_ref = href;
        entry.where_ref = b->where_ref;
        entry.on_result_ref = b->on_result_ref;
        entry.atomic = b->atomic;
        entry.coalesce_per_tick = b->coalesce_per_tick;
        entry.confirmed_only = b->confirmed_only;
        entry.priority = b->priority;
        entry.cooldown_ticks = b->cooldown_ticks;
        hs.rules.push_back(std::move(entry));
    }
    lua_pushinteger(L, int(hs.rules.size()));
    return 1;
}

static void register_rule_builder_mt(lua_State* L)
{
    luaL_newmetatable(L, kRuleBuilderMt);
    lua_pushliteral(L, "RuleBuilder");
    lua_setfield(L, -2, "__type");
    lua_createtable(L, 0, 8);
    lua_pushcfunction(L, v5_rb_where, "where");                  lua_setfield(L, -2, "where");
    lua_pushcfunction(L, v5_rb_cooldown, "cooldown");            lua_setfield(L, -2, "cooldown");
    lua_pushcfunction(L, v5_rb_priority, "priority");            lua_setfield(L, -2, "priority");
    lua_pushcfunction(L, v5_rb_confirmed_only, "confirmed_only");lua_setfield(L, -2, "confirmed_only");
    lua_pushcfunction(L, v5_rb_atomic, "atomic");                lua_setfield(L, -2, "atomic");
    lua_pushcfunction(L, v5_rb_coalesce, "coalesce");            lua_setfield(L, -2, "coalesce");
    lua_pushcfunction(L, v5_rb_on_result, "on_result");          lua_setfield(L, -2, "on_result");
    lua_pushcfunction(L, v5_rb_run, "run");                      lua_setfield(L, -2, "run");
    lua_setfield(L, -2, "__index");
    lua_pop(L, 1);
}

// Define.action: supports both canonical Define.action(name, spec) and table form Define.action({key=..., signal/sim_signal=...})
// Zero non-trivial C++ objects alive across Lua checks/throws AND keeps Lua strings anchored on stack until copied!
static int v5_define_action(lua_State* L)
{
    require_grant(L, GRANT_DEFINE, "Define");
    const int base_top = lua_gettop(L);
    const char* name = nullptr;
    size_t nlen = 0;
    const char* sig = "";
    size_t slen = 0;
    int spec_idx = 2;

    if (lua_istable(L, 1))
    {
        spec_idx = 1;
        lua_getfield(L, 1, "key"); // keep anchored on stack!
        name = luaL_checklstring(L, -1, &nlen);
    }
    else
    {
        name = luaL_checklstring(L, 1, &nlen);
        luaL_checktype(L, 2, LUA_TTABLE);
    }

    lua_getfield(L, spec_idx, "signal"); // keep anchored on stack!
    if (lua_isstring(L, -1))
    {
        sig = lua_tolstring(L, -1, &slen);
    }
    else
    {
        lua_pop(L, 1);
        lua_getfield(L, spec_idx, "sim_signal"); // keep anchored on stack!
        if (lua_isstring(L, -1))
            sig = lua_tolstring(L, -1, &slen);
    }

    auto& hs = host_state(L);
    {
        V5ActionEntry act;
        act.name.assign(name, nlen);
        act.signal.assign(sig, slen);
        hs.actions.push_back(std::move(act));
    }
    lua_settop(L, base_top);
    lua_pushinteger(L, int(hs.actions.size()));
    return 1;
}

static inline void require_test_probes_allowed(lua_State* L, const char* fn_name)
{
    const auto& hs = host_state(L);
    if (hs.strict_sandbox && !hs.allow_test_probes)
        luaL_error(L, "SAP050: %s forbidden under --strict-sandbox without --test-probes", fn_name);
}

// SapphireV5 probe & grant control hooks
static int v5_probe_begin(lua_State* L)
{
    auto& hs = host_state(L);
    if (hs.slab)
        hs.slab->begin_hook();
    return 0;
}
static int v5_probe_end(lua_State* L)
{
    auto& hs = host_state(L);
    size_t ev = 0, bytes = 0, ext = 0;
    if (hs.slab)
    {
        hs.slab->end_hook();
        ev = hs.slab->hook_onallocate_events;
        bytes = hs.slab->hook_onallocate_bytes;
        ext = hs.slab->hook_ext_allocs;
    }
    lua_pushunsigned(L, unsigned(ev));
    lua_pushunsigned(L, unsigned(bytes));
    lua_pushunsigned(L, unsigned(ext));
    return 3;
}
static int v5_probe_fp_ok(lua_State* L)
{
    lua_pushboolean(L, ScopedDeterministicFpMode::is_deterministic());
    return 1;
}
static int v5_probe_set_grants(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.set_grants");
    auto& hs = host_state(L);
    uint32_t lo = luaL_checkunsigned(L, 1);
    uint32_t hi = luaL_optunsigned(L, 2, 0u);
    hs.grant_mask = (uint64_t(hi) << 32) | uint64_t(lo);
    hs.stage_ring.grant_mask = hs.grant_mask;
    hs.p2_host.grant_mask = hs.grant_mask;
    return 0;
}
static int v5_probe_staged_cmds(lua_State* L)
{
    auto& hs = host_state(L);
    lua_pushunsigned(L, hs.cmd_ring.count);
    return 1;
}
static int v5_probe_set_strict_sandbox(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.set_strict_sandbox");
    auto& hs = host_state(L);
    hs.strict_sandbox = lua_toboolean(L, 1) != 0;
    return 0;
}
static int v5_probe_set_confirmed_tick(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.set_confirmed_tick");
    auto& hs = host_state(L);
    const bool c = lua_toboolean(L, 1) != 0;
    hs.set_confirmed_tick(c);
    if (c)
    {
        run_barrier_retries(L);
        deliver_keyed_results(L);
    }
    return 0;
}
static int v5_probe_set_dev_mode(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.set_dev_mode");
    auto& hs = host_state(L);
    const bool d = lua_toboolean(L, 1) != 0;
    if (hs.strict_sandbox && d && !hs.allow_test_probes)
        luaL_error(L, "SAP050: SapphireV5.set_dev_mode forbidden under --strict-sandbox");
    hs.is_dev = d;
    hs.p5_host.is_dev = d;
    hs.p2_host.is_dev = d;
    return 0;
}
static int v5_probe_lookup_disclosure(lua_State* L)
{
    auto& hs = host_state(L);
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const uint64_t tok = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    uint32_t probes = 0;
    const uint32_t val = hs.lw_host.lookup_disclosure_ct(tok, probes);
    if (val == 0u)
        lua_pushnil(L);
    else
        lua_pushunsigned(L, val);
    lua_pushunsigned(L, probes);
    return 2;
}
static int v5_probe_make_citizen(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_citizen");
    push_handle64_kind(L, TAG_ENTITY, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_CITIZEN);
    return 1;
}
static int v5_probe_make_polity(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_polity");
    push_handle64_kind(L, TAG_WORLD, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_POLITY);
    return 1;
}
static int v5_probe_make_wfc_session(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_wfc_session");
    push_handle64_kind(L, TAG_RESOURCE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_WFC_SESSION);
    return 1;
}
static int v5_probe_make_waystone(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_waystone");
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_WAYSTONE);
    return 1;
}
static int v5_probe_make_portal(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_portal");
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_PORTAL);
    return 1;
}
static int v5_probe_make_ribbon(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_ribbon");
    push_handle64_kind(L, TAG_RESOURCE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_RIBBON);
    return 1;
}
static int v5_probe_make_cinema_seq(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_cinema_seq");
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_STAGE_SEQUENCE);
    return 1;
}
static int v5_probe_make_actor(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_actor");
    push_handle64_kind(L, TAG_ENTITY, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_ACTOR);
    return 1;
}
// Starts a tick_receipts event: fills hs.receipts, and sets `batch` and `control_count` in the payload at
// index 2. The probe's payload may give `controls`, the contact count of each control; the default is one
// control with one contact.
static void begin_tick_receipts(lua_State* L, V5HostState& hs)
{
    TickReceipts r;
    r.control_count = 1u;
    r.contacts[0] = 1u;
    lua_getfield(L, 2, "controls");
    if (!lua_isnil(L, -1))
    {
        luaL_checktype(L, -1, LUA_TTABLE);
        const int n = lua_objlen(L, -1);
        if (n < 1 || n > int(TickReceipts::kMaxControls))
            luaL_error(L, "tick_receipts takes 1 to 4 controls");
        r.control_count = uint32_t(n);
        for (int i = 0; i < n; ++i)
        {
            lua_rawgeti(L, -1, i + 1);
            r.contacts[i] = luaL_checkunsigned(L, -1);
            if (r.contacts[i] > TickReceipts::kMaxContacts)
                luaL_error(L, "tick_receipts takes at most 16 contacts for one control");
            lua_pop(L, 1);
        }
    }
    lua_pop(L, 1);
    r.serial = ++hs.receipt_serial;
    auto* serial = static_cast<uint64_t*>(lua_newuserdata(L, sizeof(uint64_t)));
    *serial = r.serial;
    if (luaL_newmetatable(L, "ReceiptBatch"))
    {
        lua_pushliteral(L, "ReceiptBatch");
        lua_setfield(L, -2, "__type");
        lua_setreadonly(L, -1, 1);
    }
    lua_setmetatable(L, -2);
    lua_setfield(L, 2, "batch");
    lua_pushunsigned(L, r.control_count);
    lua_setfield(L, 2, "control_count");
    hs.receipts = r;
}
// Contacts of (receipts, control_index) at stack indices 1 and 2. A foreign or expired batch and an index
// outside 1..control_count raise an error.
static uint32_t check_control_contacts(lua_State* L)
{
    const TickReceipts& r = host_state(L).receipts;
    const auto* serial = static_cast<const uint64_t*>(luaL_checkudata(L, 1, "ReceiptBatch"));
    luaL_argcheck(L, r.serial != 0 && *serial == r.serial, 1, "expired receipt batch");
    const int control = luaL_checkinteger(L, 2);
    luaL_argcheck(L, control >= 1 && uint32_t(control) <= r.control_count, 2, "control_index out of range");
    return r.contacts[control - 1];
}

static int v5_probe_emit_stage_event(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.emit_stage_event");
    auto& hs = host_state(L);
    size_t slen = 0;
    const char* sig = luaL_checklstring(L, 1, &slen);
    bool has_ev = lua_gettop(L) >= 2 && !lua_isnil(L, 2);
    // Stage time moves with frame_render, by its dt_sec or by 1/60 s, before the hooks run.
    if (slen == 12 && std::memcmp(sig, "frame_render", 12) == 0)
    {
        double dt = 1.0 / 60.0;
        if (has_ev && lua_istable(L, 2))
        {
            lua_getfield(L, 2, "dt_sec");
            if (lua_isnumber(L, -1))
                dt = lua_tonumber(L, -1);
            lua_pop(L, 1);
        }
        hs.p2_host.advance_cinema(static_cast<float>(dt));
    }
    const TickReceipts outer = hs.receipts;
    if (slen == 13 && std::memcmp(sig, "tick_receipts", 13) == 0)
    {
        if (!has_ev)
        {
            lua_settop(L, 1);
            lua_createtable(L, 0, 2);
            has_ev = true;
        }
        luaL_checktype(L, 2, LUA_TTABLE);
        begin_tick_receipts(L, hs);
    }
    struct StageSnap { int ref; };
    StageSnap snaps[128]{};
    size_t n = 0;
    for (size_t i = 0; i < hs.stage_events.size(); ++i)
    {
        if (hs.stage_events[i].signal.size() == slen &&
            std::memcmp(hs.stage_events[i].signal.data(), sig, slen) == 0)
        {
            if (n < 128)
                snaps[n++].ref = hs.stage_events[i].fn_ref;
        }
    }
    int fired = 0;
    for (size_t i = 0; i < n; ++i)
    {
        lua_getref(L, snaps[i].ref);
        if (has_ev)
            lua_pushvalue(L, 2);
        else
            lua_createtable(L, 0, 0);
        if (lua_pcall(L, 1, 0, 0) != LUA_OK)
        {
            hs.receipts = outer;
            lua_error(L);
        }
        ++fired;
    }
    hs.receipts = outer; // the batch expires with its event
    lua_pushinteger(L, fired);
    return 1;
}
// -> playback rate, shutter degrees, grammar shot ordinal, seconds left of the shot, live tracks
static int v5_probe_cinema_state(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.cinema_state");
    const auto& p2 = host_state(L).p2_host;
    lua_pushnumber(L, p2.cinema_playback_rate);
    lua_pushunsigned(L, p2.cinema_shutter_deg);
    lua_pushunsigned(L, p2.cinema_shot);
    lua_pushnumber(L, p2.cinema_shot_left_s);
    lua_pushunsigned(L, p2.active_cinema_tracks);
    return 5;
}
static int v5_probe_set_active_tier(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.set_active_tier");
    auto& hs = host_state(L);
    if (lua_isnumber(L, 1))
    {
        int t = luaL_checkinteger(L, 1);
        hs.procgen_host.active_tier = uint32_t(t & 3);
        hs.p2_host.active_tier = uint32_t(t & 3);
        return 0;
    }
    const char* s = check_name(L, 1);
    if (std::strcmp(s, "ML") == 0) { hs.procgen_host.active_tier = 0u; hs.p2_host.active_tier = 0u; }
    else if (std::strcmp(s, "MH") == 0) { hs.procgen_host.active_tier = 1u; hs.p2_host.active_tier = 1u; }
    else if (std::strcmp(s, "DL") == 0) { hs.procgen_host.active_tier = 2u; hs.p2_host.active_tier = 2u; }
    else if (std::strcmp(s, "DH") == 0) { hs.procgen_host.active_tier = 3u; hs.p2_host.active_tier = 3u; }
    else luaL_error(L, "invalid tier %s", s);
    return 0;
}
static int v5_probe_l4_wfc_digest(lua_State* L)
{
    const uint64_t h = host_state(L).procgen_host.l4_wfc_digest();
    lua_pushunsigned(L, uint32_t(h & 0xFFFFFFFFu));
    lua_pushunsigned(L, uint32_t(h >> 32));
    return 2;
}
static int v5_probe_make_district(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_district");
    push_handle64_kind(L, TAG_ZONE, luaL_checkunsigned(L, 1), luaL_optunsigned(L, 2, 1u), KIND_DISTRICT);
    return 1;
}
static int v5_probe_make_fact(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.make_fact");
    const uint32_t slot = luaL_checkunsigned(L, 1);
    const uint32_t gen = luaL_optunsigned(L, 2, 1u);
    const uint64_t tok = pack_fact_token64(static_cast<uint16_t>(slot), uint64_t(gen), KIND_FACT);
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(tok)), TAG_FACT);
    return 1;
}
// Puts an actor under (or takes it out of) the SO6 contact seal, so tests can reach "so6_denied".
static int v5_probe_set_contact_seal(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.set_contact_seal");
    auto& hs = host_state(L);
    luaL_checktype(L, 1, LUA_TLIGHTUSERDATA);
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 1)));
    const bool seal = lua_toboolean(L, 2) != 0;
    for (uint64_t& row : hs.contact_sealed_actors)
        if (row == h)
            row = 0ULL;
    if (!seal)
        return 0;
    for (uint64_t& row : hs.contact_sealed_actors)
    {
        if (row == 0ULL)
        {
            row = h;
            return 0;
        }
    }
    luaL_error(L, "SapphireV5.set_contact_seal table is full");
}
// Makes the clamp refuse (or allow) the class of the released cue, so tests can reach "so6_denied" of the haptic calls.
static int v5_probe_set_haptic_seal(lua_State* L)
{
    require_test_probes_allowed(L, "SapphireV5.set_haptic_seal");
    host_state(L).haptics_sealed = lua_toboolean(L, 1) != 0;
    return 0;
}
static int v5_probe_mat_param_at(lua_State* L)
{
    auto& hs = host_state(L);
    const uint32_t slot = luaL_checkunsigned(L, 1);
    const uint32_t param = luaL_optunsigned(L, 2, 9u); // MaterialParam id, default ROUGHNESS
    luaL_argcheck(L, slot < StageRenderCmdRing::kMaterialSlots, 1, "material slot out of range");
    luaL_argcheck(L, param < StageRenderCmdRing::kMaterialParams, 2, "material parameter out of range");
    lua_pushnumber(L, canon_f64(double(hs.stage_ring.mat_params[slot][param])));
    return 1;
}

// ============================================================================
// Phase 5 v5.2 Stage Rendering Host Surface (Stage.{render,light,post,material,mesh,decal})
// Zero-alloc steady path, branchless u64 grant checks, ST8 one-way tightening,
// MaterialParamBlock128 clamping (roughness >= 0.045), HeroLightRig16 validation.
// ============================================================================
static inline uint64_t check_handle64_any(lua_State* L, int idx, const char* fn_name);

static inline uint32_t stage_extract_slot(lua_State* L, int idx)
{
    if (lua_type(L, idx) == LUA_TLIGHTUSERDATA)
    {
        const int tag = lua_lightuserdatatag(L, idx);
        if (!is_valid_handle64_tag(tag))
            luaL_error(L, "invalid Handle64 tag %d", tag);
        const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, idx)));
        return handle64_index(h);
    }
    return luaL_checkunsigned(L, idx);
}

static inline uint16_t clamp_rounded_u16(double rounded) noexcept
{
    if (rounded <= 0.0) return 0u;
    if (rounded >= 65535.0) return 65535u;
    return static_cast<uint16_t>(rounded);
}

static inline int16_t clamp_q13_2_i16(double v) noexcept
{
    const double r = std::nearbyint(v * 4.0);
    if (r <= -32768.0) return INT16_MIN;
    if (r >= 32767.0) return INT16_MAX;
    return static_cast<int16_t>(r);
}

static inline int32_t clamp_q13_2_i32(double v) noexcept
{
    const double r = std::nearbyint(v * 4.0);
    if (r <= -2147483648.0) return INT32_MIN;
    if (r >= 2147483647.0) return INT32_MAX;
    return static_cast<int32_t>(r);
}

static inline double wrap_angle_tau(double angle_rad) noexcept
{
    constexpr double kTwoPi = 6.28318530717958647692;
    double w = angle_rad - kTwoPi * std::floor(angle_rad * (1.0 / kTwoPi));
    if (w < 0.0 || w >= kTwoPi)
        w = 0.0;
    return w;
}

// Replaced ALL 60 former Stage noop stubs with capability-checked + arg-validated implementations (Bug B1 fix!)
static inline void check_opt_vec3(lua_State* L, int idx)
{
    if (!lua_isnoneornil(L, idx))
        (void)luaL_checkvector(L, idx);
}

static inline void check_opt_finite(lua_State* L, int idx)
{
    if (!lua_isnoneornil(L, idx))
    {
        const double v = luaL_checknumber(L, idx);
        if (!std::isfinite(v))
            luaL_error(L, "argument #%d must be finite", idx);
    }
}

static inline const char* check_nonempty_str(lua_State* L, int idx)
{
    size_t len = 0;
    const char* s = luaL_checklstring(L, idx, &len);
    return (len > 0) ? s : nullptr;
}

template <uint64_t Grant>
static int stage_cmd_str_optf_void(lua_State* L, const char* dom)
{
    require_grant(L, Grant, dom);
    (void)luaL_checkstring(L, 1);
    check_opt_finite(L, 2);
    ++host_state(L).stage_ring.cmds_processed;
    return 0;
}

// --- Stage.render (B1 fixes + v5.8 additions) ---
static int v5_stage_render_invalidate_gi(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    check_opt_vec3(L, 1);
    check_opt_finite(L, 2);
    ++host_state(L).stage_ring.cmds_processed;
    return 0;
}

static int v5_stage_render_invalidate_vsm_static(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    (void)luaL_checkvector(L, 1);
    const double r = luaL_checknumber(L, 2);
    if (!std::isfinite(r) || r <= 0.0)
        luaL_error(L, "radius_m must be finite and > 0");
    ++host_state(L).stage_ring.cmds_processed;
    return 0;
}

static int v5_stage_render_set_debug_view(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    const char* m = check_nonempty_str(L, 1);
    if (!m)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    ++host_state(L).stage_ring.cmds_processed;
    lua_pushnil(L);
    return 1;
}

static int v5_stage_render_set_table_opt_nil(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    luaL_checktype(L, 1, LUA_TTABLE);
    ++host_state(L).stage_ring.cmds_processed;
    lua_pushnil(L);
    return 1;
}

static bool contact_sealed(const V5HostState& hs, uint64_t h64) noexcept
{
    for (uint64_t sealed : hs.contact_sealed_actors)
        if (sealed != 0ULL && sealed == h64)
            return true;
    return false;
}

// True when argument idx is an actor under seal_2_contact. A caller then changes nothing.
static bool contact_sealed_arg(lua_State* L, int idx)
{
    if (lua_type(L, idx) != LUA_TLIGHTUSERDATA)
        return false;
    return contact_sealed(host_state(L), static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, idx))));
}

// The return type has no error, so a sealed actor only counts as refused.
static int v5_stage_render_set_hero_light(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    const uint32_t slot = stage_extract_slot(L, 1);
    const float* dir = luaL_checkvector(L, 2);
    if (contact_sealed_arg(L, 1))
    {
        ++hs.stage_ring.cmds_rejected;
        return 0;
    }
    const float inten = hs.st8_guard.clamp_light_intensity(static_cast<float>(luaL_checknumber(L, 3)));
    hs.sync_st8_to_subsystems();
    hs.stage_ring.hero_rig = HeroLightRig16::pack(
        dir[0], dir[1], dir[2], 1.0f, inten, inten, inten);
    hs.stage_ring.apply_light_update(slot, inten, 8.0f);
    hs.sync_st8_after(hs.stage_ring.st8);
    return 0;
}

static int v5_stage_render_set_ink_params(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    const double w = luaL_checknumber(L, 1);
    const double th = luaL_checknumber(L, 2);
    if (!std::isfinite(w) || !std::isfinite(th) || w < 0.0 || th < 0.0)
        luaL_error(L, "ink params must be finite non-negative");
    ++host_state(L).stage_ring.cmds_processed;
    return 0;
}

static int v5_stage_render_set_kuwahara(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    luaL_checktype(L, 1, LUA_TBOOLEAN);
    if (!lua_isnoneornil(L, 2))
    {
        const double r = luaL_checknumber(L, 2);
        if (!std::isfinite(r) || r < 0.0)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
    }
    ++host_state(L).stage_ring.cmds_processed;
    lua_pushnil(L);
    return 1;
}

static int v5_stage_render_set_kuwahara_v2(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    luaL_checktype(L, 1, LUA_TBOOLEAN);
    const double rad = luaL_checknumber(L, 2);
    const double aniso = luaL_checknumber(L, 3);
    const double sharp = luaL_checknumber(L, 4);
    if (!std::isfinite(rad) || rad < 0.0 || !std::isfinite(aniso) || aniso < 0.0 || aniso > 1.0 || !std::isfinite(sharp))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    ++host_state(L).stage_ring.cmds_processed;
    lua_pushnil(L);
    return 1;
}

static int v5_stage_render_set_str_norm_void(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    if (!check_nonempty_str(L, 1))
        luaL_error(L, "key must be non-empty");
    const double v = luaL_checknumber(L, 2);
    if (!std::isfinite(v))
        luaL_error(L, "value must be finite");
    ++host_state(L).stage_ring.cmds_processed;
    return 0;
}

static int v5_stage_render_set_lod_bias(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    if (!std::isfinite(luaL_checknumber(L, 1)))
        luaL_error(L, "lod bias must be finite");
    check_opt_finite(L, 2);
    ++host_state(L).stage_ring.cmds_processed;
    return 0;
}

static int v5_stage_render_set_style_preset(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    if (!check_nonempty_str(L, 1))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    ++host_state(L).stage_ring.cmds_processed;
    lua_pushnil(L);
    return 1;
}

static int v58_stage_render_caps_fast(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    static const char* const kTiers[4] = {"ML", "MH", "DL", "DH"};
    const uint32_t t = hs.p2_host.active_tier & 3u;
    lua_pushstring(L, kTiers[t]);
    lua_pushunsigned(L, 512u);
    lua_pushunsigned(L, Pillar02BatchHost::kDecalCap[t]);
    lua_pushunsigned(L, ProcGenBatchHost::kCustomSlots[t]);
    push_bitmask64(L, uint64_t(hs.p2_host.render_caps_mask));
    return 5;
}

static int v58_stage_render_pack_interact_splat(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    size_t len = 0;
    auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int idx = luaL_checkinteger(L, 2);
    if (idx < 0 || (size_t(idx) + 1u) * sizeof(InteractSplat32) > len)
        luaL_error(L, "Stage.render.pack_interact_splat index out of range");
    const float* pos = luaL_checkvector(L, 3);
    const float rad = canon_f32(static_cast<float>(luaL_checknumber(L, 4)));
    const float* dir = luaL_checkvector(L, 5);
    const float str = canon_f32(static_cast<float>(luaL_checknumber(L, 6)));
    const float dep = canon_f32(static_cast<float>(luaL_checknumber(L, 7)));
    const uint32_t cflags = luaL_checkunsigned(L, 8);
    InteractSplat32 sp{};
    sp.pos_xyz[0] = canon_f32(pos[0]);
    sp.pos_xyz[1] = canon_f32(pos[1]);
    sp.pos_xyz[2] = canon_f32(pos[2]);
    sp.radius_m = rad;
    sp.dir_xz[0] = canon_f32(dir[0]);
    sp.dir_xz[1] = canon_f32(dir[2]);
    sp.strength_f16_depth_f16 = uint32_t(encode_f16(str)) | (uint32_t(encode_f16(dep)) << 16);
    sp.channel_flags = cflags;
    std::memcpy(raw + size_t(idx) * sizeof(InteractSplat32), &sp, sizeof(sp));
    return 0;
}

// A count, size or offset argument: -1, which every check refuses, when it is not a whole int32.
static int whole_arg(lua_State* L, int arg)
{
    return whole_i32(luaL_checknumber(L, arg));
}
// The row count of a call without an error code: 0..cap, else an argument error.
static int row_count_arg(lua_State* L, int arg, int cap)
{
    const int count = whole_arg(L, arg);
    luaL_argcheck(L, count >= 0 && count <= cap, arg, "row count out of range");
    return count;
}
static int v58_stage_render_submit_interact_splats_batch(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int count = whole_arg(L, 2);
    if (count < 0)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    const char* err = hs.p2_host.submit_interact_splats_batch_bytes(raw, len, uint32_t(count));
    if (err) { lua_pushstring(L, err); return 1; }
    hs.stage_ring.cmds_processed += uint64_t(count);
    lua_pushnil(L);
    return 1;
}

static int v58_stage_render_set_foliage_params(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    hs.p2_host.foliage_lod_bias = canon_f32(static_cast<float>(luaL_checknumber(L, 1)));
    hs.p2_host.foliage_wind_scale = canon_f32(static_cast<float>(luaL_checknumber(L, 2)));
    hs.p2_host.foliage_grass_dens = canon_f32(static_cast<float>(luaL_optnumber(L, 3, 1.0)));
    ++hs.stage_ring.cmds_processed;
    return 0;
}

static int v58_stage_render_set_snow_params(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    hs.p2_host.snow_depth_scale = canon_f32(static_cast<float>(luaL_checknumber(L, 1)));
    (void)luaL_checknumber(L, 2);
    check_opt_finite(L, 3);
    ++hs.stage_ring.cmds_processed;
    return 0;
}

// --- Stage.render ---
static int v5_stage_render_create_batch_buf(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    int max_cmds = luaL_checkinteger(L, 1);
    luaL_argcheck(L, max_cmds >= 1 && max_cmds <= 4096, 1, "max_cmds out of range");
    lua_newbuffer(L, static_cast<size_t>(max_cmds) * sizeof(RenderCmd16));
    return 1;
}

static int v5_stage_render_pack_handle(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int off = luaL_checkinteger(L, 2);
    luaL_argcheck(L, off >= 0 && static_cast<size_t>(off) + 8 <= len, 2, "offset out of range");
    luaL_checktype(L, 3, LUA_TLIGHTUSERDATA);
    const int tag = lua_lightuserdatatag(L, 3);
    if (!is_valid_handle64_tag(tag))
        luaL_error(L, "Stage.render.pack_handle rejects non-handle lightuserdata (tag %d)", tag);
    const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, 3)));
    std::memcpy(p + off, &h, sizeof(h));
    return 0;
}

static int v5_stage_drain_render_batch_for(lua_State* L, uint64_t req_grant, const char* domain_name)
{
    require_grant(L, req_grant, domain_name);
    auto& hs = host_state(L);
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int count = whole_arg(L, 2);
    if (const char* err = batch_size_error(count, len, sizeof(RenderCmd16), 1024))
    {
        lua_pushstring(L, err);
        return 1;
    }
    if (const char* err = hs.stage_ring.validate_render_batch(raw, static_cast<uint32_t>(count), hs.grant_mask))
    {
        ++hs.stage_ring.cmds_rejected;
        lua_pushstring(L, err);
        return 1;
    }
    hs.sync_st8_to_subsystems();
    hs.stage_ring.drain_render_batch_bytes(raw, static_cast<uint32_t>(count));
    hs.sync_st8_after(hs.stage_ring.st8);
    lua_pushnil(L);
    return 1;
}

static int v5_stage_render_submit_batch(lua_State* L)
{
    return v5_stage_drain_render_batch_for(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
}

static int v5_stage_post_submit_batch(lua_State* L)
{
    return v5_stage_drain_render_batch_for(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
}

static int v5_stage_mesh_submit_batch(lua_State* L)
{
    return v5_stage_drain_render_batch_for(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
}

static int v5_stage_render_set_workflow_defaults(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    const char* wf = check_name(L, 1);
    const bool valid =
        std::strcmp(wf, "standard_pbr") == 0 || std::strcmp(wf, "stylized_pbr") == 0 ||
        std::strcmp(wf, "anime_character") == 0 ||
        std::strcmp(wf, "StandardPBR") == 0 || std::strcmp(wf, "StylizedPBR") == 0 ||
        std::strcmp(wf, "AnimeCharacter") == 0;
    if (!valid)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    lua_pushnil(L);
    return 1;
}

static int v5_stage_render_active_tier(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    static const char* const kTiers[4] = {"ML", "MH", "DL", "DH"};
    lua_pushstring(L, kTiers[host_state(L).procgen_host.active_tier & 3u]);
    return 1;
}

// The host calls every full pool "pool_exhausted". `listed` is the code that the IDL lists for this member.
static const char* full_pool_as(const char* err, const char* listed) noexcept
{
    return err && std::strcmp(err, "pool_exhausted") == 0 ? listed : err;
}

// --- SapphireHostApi v5.7 Stage.render / Stage.mesh / Stage.material / Stage.define ---
static inline uint64_t check_handle64_any(lua_State* L, int idx, const char* fn_name);

static int v57_stage_mesh_create_dynamic_mesh(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    auto& hs = host_state(L);
    const int mv = luaL_checkinteger(L, 1);
    const int mi = luaL_checkinteger(L, 2);
    if (mv <= 0 || mi < 0)
    {
        lua_pushnil(L);
        lua_pushliteral(L, "invalid_arg");
        return 2;
    }
    uint64_t h64 = 0;
    const char* err = hs.procgen_host.create_dynamic_mesh(uint32_t(mv), uint32_t(mi), h64);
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

// The result of Struct.set_f32 and Stage.jobs.set_f32: nil, "stale_handle" for a row that is gone, or "invalid_arg" for
// the row key, another field that is not f32, a read-only world row or a value that is not finite.
static int push_field_write_result(lua_State* L, bool ok, bool row_live)
{
    if (ok)
        lua_pushnil(L);
    else
        lua_pushstring(L, row_live ? "invalid_arg" : "stale_handle");
    return 1;
}

// The options of a kernel or a table that no executor has yet (SAP039). A script must not believe that it got them, so
// each raises an argument error. The other spellings of the default pass: no value, "clamp_canonical" and false.
static void check_job_options(lua_State* L, int arg)
{
    if (lua_isnoneornil(L, arg))
        return;
    luaL_checktype(L, arg, LUA_TTABLE);
    lua_rawgetfield(L, arg, "overflow");
    if (!lua_isnil(L, -1))
    {
        const char* policy = lua_type(L, -1) == LUA_TSTRING ? check_name(L, -1) : "";
        if (std::strcmp(policy, "fail_deterministic") == 0)
            luaL_argerror(L, arg, "SAP039: overflow = \"fail_deterministic\" is not available yet; use \"clamp_canonical\"");
        luaL_argcheck(L, std::strcmp(policy, "clamp_canonical") == 0, arg, "overflow is not a JobOverflowPolicy");
    }
    lua_rawgetfield(L, arg, "double_buffered");
    if (!lua_isnil(L, -1))
    {
        luaL_argcheck(L, lua_isboolean(L, -1), arg, "double_buffered is not a boolean");
        if (lua_toboolean(L, -1))
            luaL_argerror(L, arg, "SAP039: double_buffered = true is not available yet; use \"clamp_canonical\"");
    }
    lua_pop(L, 2);
}

// The rows of a batch read must not overwrite the ids, keys or requests that it still has to read.
static void check_two_buffers(lua_State* L, int count, const void* in, const void* out, int out_arg)
{
    luaL_argcheck(L, count == 0 || in != out, out_arg, "input and output need two buffers");
}

static int v57_stage_mesh_upload_dynamic_mesh(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    auto& hs = host_state(L);
    const uint64_t h64 = check_handle64_any(L, 1, "Stage.mesh.upload_dynamic_mesh");
    size_t vlen = 0, ilen = 0;
    const auto* vraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &vlen));
    const int vc = whole_arg(L, 3);
    const auto* iraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 4, &ilen));
    const int ic = whole_arg(L, 5);
    const float* bmin = luaL_checkvector(L, 6);
    const float* bmax = luaL_checkvector(L, 7);
    if (vc < 0 || ic < 0)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    const char* err = hs.procgen_host.upload_dynamic_mesh_bytes(h64, vraw, vlen, uint32_t(vc), iraw, ilen, uint32_t(ic), bmin, bmax);
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int v57_stage_mesh_pack_vertex_ml16(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    size_t len = 0;
    auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int idx = luaL_checkinteger(L, 2);
    luaL_argcheck(L, idx >= 0 && (size_t(idx) + 1u) * sizeof(CoreVertexMl16) <= len, 2, "vertex index out of range");
    const float* p = luaL_checkvector(L, 3);
    const uint16_t oct = static_cast<uint16_t>(luaL_checkunsigned(L, 4) & 0xFFFFu);
    const uint32_t uv = luaL_checkunsigned(L, 5);
    const uint32_t rgba = luaL_checkunsigned(L, 6);
    CoreVertexMl16 v{};
    ProcGenBatchHost::pack_vertex_lane(v, p[0], p[1], p[2], oct, uv, rgba);
    std::memcpy(raw + size_t(idx) * sizeof(CoreVertexMl16), &v, sizeof(v));
    return 0;
}

static int v57_stage_mesh_extrude_spline_mesh(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    auto& hs = host_state(L);
    const uint64_t h64 = check_handle64_any(L, 1, "Stage.mesh.extrude_spline_mesh");
    size_t plen = 0;
    (void)luaL_checkbuffer(L, 2, &plen);
    const int count = whole_arg(L, 3);
    const double radius = luaL_checknumber(L, 4);
    const int segs = whole_arg(L, 5);
    if (handle64_kind(h64) == KIND_DYNAMIC_MESH && !hs.procgen_host.mesh_live(h64))
    {
        lua_pushliteral(L, "stale_handle");
        return 1;
    }
    if (handle64_kind(h64) != KIND_DYNAMIC_MESH || count < 2 || segs < 3 || segs > 32 ||
        !std::isfinite(radius) || radius <= 0.0 || size_t(count) * 12u > plen)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    if (count > 1024)
    {
        lua_pushliteral(L, "batch_overflow");
        return 1;
    }
    ++hs.procgen_host.cmds_processed;
    lua_pushnil(L);
    return 1;
}

static int v57_stage_mesh_release_dynamic_mesh(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    const uint64_t h64 = check_handle64_any(L, 1, "Stage.mesh.release_dynamic_mesh");
    const char* err = host_state(L).procgen_host.release_dynamic_mesh(h64);
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int v57_stage_mesh_dynamic_mesh_stats_fast(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    const auto& ph = host_state(L).procgen_host;
    lua_pushunsigned(L, ph.mesh_active_count);
    lua_pushunsigned(L, ph.mesh_pool_used_bytes);
    lua_pushunsigned(L, ProcGenBatchHost::kMeshCapBytes[ph.active_tier & 3u]);
    lua_pushunsigned(L, ph.mesh_uploads_this_frame);
    return 4;
}

static int v57_stage_mesh_submit_dynamic_uploads_batch(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    auto& hs = host_state(L);
    size_t clen = 0, vlen = 0, ilen = 0;
    const auto* craw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &clen));
    const auto* vraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &vlen));
    const auto* iraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 3, &ilen));
    const int count = whole_arg(L, 4);
    if (count < 0)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    const char* err = hs.procgen_host.submit_dynamic_uploads_batch_bytes(craw, clen, vraw, vlen, iraw, ilen, uint32_t(count));
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int v57_stage_render_create_dynamic_texture(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    const int w = luaL_checkinteger(L, 1);
    const int h = luaL_checkinteger(L, 2);
    const char* fmt_s = check_name(L, 3);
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
    const char* err = hs.procgen_host.create_dynamic_texture(uint32_t(w), uint32_t(h), fmt, h64);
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

static int v57_stage_render_upload_texture_rect(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    const uint64_t h64 = check_handle64_any(L, 1, "Stage.render.upload_texture_rect");
    const int x = whole_arg(L, 2);
    const int y = whole_arg(L, 3);
    const int w = whole_arg(L, 4);
    const int h = whole_arg(L, 5);
    size_t plen = 0;
    const auto* praw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 6, &plen));
    if (x < 0 || y < 0 || w <= 0 || h <= 0)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    const char* err = hs.procgen_host.upload_texture_rect_bytes(h64, uint32_t(x), uint32_t(y), uint32_t(w), uint32_t(h), praw, plen);
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int v57_stage_render_submit_texture_uploads_batch(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    size_t clen = 0, plen = 0;
    const auto* craw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &clen));
    const auto* praw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &plen));
    const int count = whole_arg(L, 3);
    if (count < 0)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    const char* err = hs.procgen_host.submit_texture_uploads_batch_bytes(craw, clen, praw, plen, uint32_t(count));
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int v57_stage_render_generate_texture_mips(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    const uint64_t h64 = check_handle64_any(L, 1, "Stage.render.generate_texture_mips");
    if (handle64_kind(h64) != KIND_DYNAMIC_TEX)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    if (!hs.procgen_host.tex_live(h64))
    {
        lua_pushliteral(L, "stale_handle");
        return 1;
    }
    hs.procgen_host.rebuild_all_mips();
    lua_pushnil(L);
    return 1;
}

static int v57_stage_render_release_dynamic_texture(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    const uint64_t h64 = check_handle64_any(L, 1, "Stage.render.release_dynamic_texture");
    const char* err = host_state(L).procgen_host.release_dynamic_texture(h64);
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int v57_stage_render_dispatch_compute(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    size_t klen = 0, blen = 0, plen = 0;
    const char* key = luaL_checklstring(L, 1, &klen);
    const int gx = whole_arg(L, 2);
    const int gy = whole_arg(L, 3);
    const int gz = whole_arg(L, 4);
    const auto* braw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 5, &blen));
    const auto* praw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 6, &plen));
    if (gx <= 0 || gy <= 0 || gz <= 0)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    const char* err = hs.procgen_host.dispatch_compute_bytes(key, klen, uint32_t(gx), uint32_t(gy), uint32_t(gz), braw, blen, praw, plen);
    err = full_pool_as(err, "tier_fallback_required"); // every custom slot of the tier is in use
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int v57_stage_render_submit_custom_pass(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    auto& hs = host_state(L);
    size_t klen = 0, blen = 0, plen = 0;
    const char* key = luaL_checklstring(L, 1, &klen);
    const uint64_t mesh_h64 = check_handle64_any(L, 2, "Stage.render.submit_custom_pass");
    const auto* braw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 3, &blen));
    const auto* praw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 4, &plen));
    const char* err = hs.procgen_host.submit_custom_pass_bytes(key, klen, mesh_h64, braw, blen, praw, plen);
    err = full_pool_as(err, "tier_fallback_required"); // every custom slot of the tier is in use
    if (err) lua_pushstring(L, err); else lua_pushnil(L);
    return 1;
}

static int v57_stage_render_procgen_gpu_stats_fast(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    const auto& ph = host_state(L).procgen_host;
    lua_pushunsigned(L, ph.mesh_pool_used_bytes);
    lua_pushunsigned(L, ph.tex_pool_used_bytes);
    lua_pushunsigned(L, ph.custom_slots_used);
    lua_pushunsigned(L, ProcGenBatchHost::kCustomSlots[ph.active_tier & 3u]);
    lua_pushunsigned(L, ph.compute_dispatches);
    lua_pushunsigned(L, ph.compute_fallbacks);
    return 6;
}

static int v57_stage_mat_set_texture_override(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    auto& hs = host_state(L);
    const uint64_t inst = check_handle64_any(L, 1, "Stage.material.set_texture_override");
    const int slot = luaL_checkinteger(L, 2);
    const uint64_t tex = check_handle64_any(L, 3, "Stage.material.set_texture_override");
    if (const char* err = hs.procgen_host.set_texture_override(inst, slot, tex)) // counts the write
        lua_pushstring(L, err);
    else
        lua_pushnil(L);
    return 1;
}

static int v57_stage_mat_clear_texture_override(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    auto& hs = host_state(L);
    const uint64_t inst = check_handle64_any(L, 1, "Stage.material.clear_texture_override");
    const int slot = luaL_checkinteger(L, 2);
    const bool live = hs.stage_ring.material_live(inst);
    if (!live || slot < 0 || slot >= int(ProcGenBatchHost::kMatOverrideSlots))
    {
        lua_pushstring(L, live ? "invalid_arg" : "stale_handle");
        return 1;
    }
    hs.procgen_host.mat_tex_overrides[handle64_index(inst)][slot] = 0ULL;
    ++hs.procgen_host.cmds_processed;
    lua_pushnil(L);
    return 1;
}

static int v5_stage_render_capabilities(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.render");
    lua_createtable(L, 0, 8);
    lua_pushinteger(L, 512); lua_setfield(L, -2, "max_local_lights");
    lua_pushinteger(L, 256); lua_setfield(L, -2, "max_decals");
    lua_pushboolean(L, 1);   lua_setfield(L, -2, "supports_kuwahara");
    lua_pushboolean(L, 1);   lua_setfield(L, -2, "supports_volumetric_clouds");
    lua_pushboolean(L, 1);   lua_setfield(L, -2, "supports_bokeh_dof");
    lua_pushboolean(L, 1);   lua_setfield(L, -2, "supports_hdr10");
    lua_pushboolean(L, 1);   lua_setfield(L, -2, "supports_radiance_cascades");
    lua_pushboolean(L, 1);   lua_setfield(L, -2, "supports_transmission");
    return 1;
}

// --- Stage.light ---
static int v5_stage_light_set_hero_rig(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
    auto& hs = host_state(L);
    (void)stage_extract_slot(L, 1);
    luaL_checktype(L, 2, LUA_TTABLE);
    if (contact_sealed_arg(L, 1))
    {
        ++hs.stage_ring.cmds_rejected;
        lua_pushliteral(L, "so6_denied");
        return 1;
    }
    float dx = 0.0f, dy = 1.0f, dz = 0.0f;
    float tr = 1.0f, tg = 1.0f, tb = 1.0f;
    float weight = 1.0f, rim_i = 0.5f, yaw_deg = 45.0f;
    bool catchlight = true;

    lua_getfield(L, 2, "key_dir");
    if (lua_isvector(L, -1))
    {
        const float* v = lua_tovector(L, -1);
        dx = v[0]; dy = v[1]; dz = v[2];
    }
    lua_pop(L, 1);

    lua_getfield(L, 2, "key_color");
    if (lua_isvector(L, -1))
    {
        const float* v = lua_tovector(L, -1);
        tr = v[0]; tg = v[1]; tb = v[2];
    }
    lua_pop(L, 1);

    lua_getfield(L, 2, "key_intensity");
    if (lua_isnumber(L, -1))
    {
        float ki = hs.st8_guard.clamp_light_intensity(static_cast<float>(lua_tonumber(L, -1)));
        tr *= ki; tg *= ki; tb *= ki;
        hs.sync_st8_to_subsystems();
    }
    lua_pop(L, 1);

    lua_getfield(L, 2, "weight");
    if (lua_isnumber(L, -1))
        weight = static_cast<float>(lua_tonumber(L, -1));
    lua_pop(L, 1);

    lua_getfield(L, 2, "rim_intensity");
    if (lua_isnumber(L, -1))
        rim_i = static_cast<float>(lua_tonumber(L, -1));
    lua_pop(L, 1);

    lua_getfield(L, 2, "azimuth_clamp_deg");
    if (lua_isnumber(L, -1))
        yaw_deg = static_cast<float>(lua_tonumber(L, -1));
    lua_pop(L, 1);

    lua_getfield(L, 2, "catchlight");
    if (lua_isboolean(L, -1))
        catchlight = lua_toboolean(L, -1) != 0;
    lua_pop(L, 1);

    hs.stage_ring.hero_rig = HeroLightRig16::pack(
        dx, dy, dz, weight, tr, tg, tb, 0.35f, rim_i, 0.25f, 1.0f, 0.85f,
        yaw_deg, 0.2f, 0.4f, catchlight ? 0.8f : 0.0f, true);
    ++hs.stage_ring.cmds_processed;
    lua_pushnil(L);
    return 1;
}

static int v5_stage_light_clear_hero_rig(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
    auto& hs = host_state(L);
    hs.stage_ring.hero_rig = HeroLightRig16{};
    return 0;
}

static uint64_t check_light_handle(lua_State* L, int idx, const char* fn_name)
{
    const uint64_t h = check_handle64_any(L, idx, fn_name);
    if (handle64_kind(h) != KIND_STAGE_LIGHT)
        luaL_error(L, "%s expected LightHandle", fn_name);
    return h;
}

static bool finite3(const float* v) noexcept
{
    return std::isfinite(v[0]) && std::isfinite(v[1]) && std::isfinite(v[2]);
}

// Every way to spawn a light goes through here, so each one gets the ST8 intensity clamp and a slot of
// the light pool. A light above the cap is counted in refused_count.
static bool spawn_clamped_light(V5HostState& hs, double intensity, double range_m, uint64_t& h64)
{
    if (!hs.stage_ring.lights.spawn(h64))
    {
        h64 = pack_handle64(0u, 0u, KIND_STAGE_LIGHT); // generation 0 is never live
        return false;
    }
    hs.sync_st8_to_subsystems();
    hs.stage_ring.apply_light_update(handle64_index(h64), static_cast<float>(intensity), static_cast<float>(range_m));
    hs.sync_st8_after(hs.stage_ring.st8);
    return true;
}

static void push_resource_handle(lua_State* L, uint64_t h64)
{
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(h64)), TAG_RESOURCE);
}

static int v5_stage_light_spawn_point(lua_State* L) // (pos, color, intensity, radius_m, shadow?)
{
    require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
    (void)luaL_checkvector(L, 1);
    (void)luaL_checkvector(L, 2);
    const double intensity = luaL_checknumber(L, 3);
    const double radius = luaL_checknumber(L, 4);
    uint64_t h64 = 0;
    (void)spawn_clamped_light(host_state(L), intensity, radius, h64);
    push_resource_handle(L, h64);
    return 1;
}

static int v5_stage_light_spawn_spot(lua_State* L) // (pos, dir, color, intensity, range_m, inner, outer, shadow?)
{
    require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
    (void)luaL_checkvector(L, 1);
    (void)luaL_checkvector(L, 2);
    (void)luaL_checkvector(L, 3);
    const double intensity = luaL_checknumber(L, 4);
    const double range = luaL_checknumber(L, 5);
    (void)luaL_checknumber(L, 6);
    (void)luaL_checknumber(L, 7);
    uint64_t h64 = 0;
    (void)spawn_clamped_light(host_state(L), intensity, range, h64);
    push_resource_handle(L, h64);
    return 1;
}

static int v5_stage_light_spawn_area(lua_State* L) // (pos, rot, color, intensity, width_m, height_m, range_m)
{
    require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
    (void)luaL_checkvector(L, 1);
    luaL_checkany(L, 2);
    (void)luaL_checkvector(L, 3);
    const double intensity = luaL_checknumber(L, 4);
    (void)luaL_checknumber(L, 5);
    (void)luaL_checknumber(L, 6);
    const double range = luaL_checknumber(L, 7);
    uint64_t h64 = 0;
    (void)spawn_clamped_light(host_state(L), intensity, range, h64);
    push_resource_handle(L, h64);
    return 1;
}

static int v5_stage_light_update_light(lua_State* L) // (handle, pos, color, intensity, radius_m?)
{
    require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
    auto& hs = host_state(L);
    const uint64_t h = check_light_handle(L, 1, "Stage.light.update_light");
    const float* pos = luaL_checkvector(L, 2);
    const float* color = luaL_checkvector(L, 3);
    const double intensity = luaL_checknumber(L, 4);
    const bool has_radius = !lua_isnoneornil(L, 5);
    const double radius = has_radius ? luaL_checknumber(L, 5) : 0.0;
    if (!hs.stage_ring.lights.is_live(h))
    {
        lua_pushliteral(L, "stale_handle");
        return 1;
    }
    if (!finite3(pos) || !finite3(color) || !std::isfinite(intensity) || intensity < 0.0 ||
        (has_radius && (!std::isfinite(radius) || radius <= 0.0)))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    const uint32_t slot = handle64_index(h);
    hs.sync_st8_to_subsystems();
    hs.stage_ring.apply_light_update(slot, static_cast<float>(intensity),
                                     has_radius ? static_cast<float>(radius) : hs.stage_ring.light_radius[slot]);
    hs.sync_st8_after(hs.stage_ring.st8);
    ++hs.stage_ring.single_calls;
    lua_pushnil(L);
    return 1;
}

static int v5_stage_light_submit_batch(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
    auto& hs = host_state(L);
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int count = whole_arg(L, 2);
    const char* err = batch_size_error(count, len, sizeof(LightCmd32), 512);
    if (!err)
        err = hs.stage_ring.light_cmds_error(raw, uint32_t(count));
    if (err)
    {
        lua_pushstring(L, err);
        return 1;
    }
    hs.sync_st8_to_subsystems();
    for (int i = 0; i < count; ++i)
    {
        LightCmd32 lc;
        std::memcpy(&lc, raw + static_cast<size_t>(i) * sizeof(LightCmd32), sizeof(LightCmd32));
        hs.stage_ring.apply_light_update(lc.stable_source_id, decode_f16(lc.intensity_f16), lc.radius_m);
    }
    hs.sync_st8_after(hs.stage_ring.st8);
    ++hs.stage_ring.batch_calls;
    lua_pushnil(L);
    return 1;
}

static int v5_stage_light_cluster_stats(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
    uint32_t stats[5]{};
    host_state(L).stage_ring.cluster_stats(stats);
    static const char* const kFields[5] = {
        "active_lights", "tier_cap", "shadow_tiles_used", "shadow_tiles_cap", "refused_count"};
    lua_createtable(L, 0, 5);
    for (int i = 0; i < 5; ++i)
    {
        lua_pushunsigned(L, stats[i]);
        lua_setfield(L, -2, kFields[i]);
    }
    return 1;
}

// --- Stage.post ---
static int v5_stage_post_set_tonemap(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
    auto& hs = host_state(L);
    if (lua_isstring(L, 1))
    {
        const char* m = check_name(L, 1);
        if (std::strcmp(m, "agx") == 0 || std::strcmp(m, "AgX") == 0)
            hs.stage_ring.tonemap_mode = 1;
        else if (std::strcmp(m, "khronos_pbr_neutral") == 0 || std::strcmp(m, "KhronosPBRNeutral") == 0)
            hs.stage_ring.tonemap_mode = 2;
        else if (std::strcmp(m, "anime_film") == 0 || std::strcmp(m, "AnimeFilm") == 0)
            hs.stage_ring.tonemap_mode = 0;
        else
            hs.stage_ring.tonemap_mode = 0;
    }
    else
    {
        hs.stage_ring.tonemap_mode = luaL_optunsigned(L, 1, 0u);
    }
    ++hs.stage_ring.cmds_processed;
    return 0;
}

static int v5_stage_post_set_strobe_guard(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
    auto& hs = host_state(L);
    const bool strict = lua_toboolean(L, 1) != 0;
    // One-way tightening ratchet: true latches strict mode; false NEVER loosens once latched!
    hs.st8_guard.set_strict(strict);
    hs.sync_st8_to_subsystems();
    return 0;
}

static int v5_stage_post_strobe_budget(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
    auto& hs = host_state(L);
    lua_createtable(L, 0, 4);
    lua_pushunsigned(L, hs.st8_guard.flashes_in_window);           lua_setfield(L, -2, "flashes_in_last_sec");
    lua_pushunsigned(L, hs.st8_guard.max_flashes_per_sec);         lua_setfield(L, -2, "max_flashes_per_sec");
    lua_pushboolean(L, hs.st8_guard.strict_latched ? 1 : 0);       lua_setfield(L, -2, "reduced_flashes_active");
    lua_pushliteral(L, "none"); lua_setfield(L, -2, "daltonize_mode");
    return 1;
}

static int v5_stage_post_trigger_impact_frame(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
    auto& hs = host_state(L);
    (void)luaL_optstring(L, 1, "invert");
    const float req_delta = static_cast<float>(luaL_optnumber(L, 2, 1.0)) * 0.10f;
    float applied = 0.0f;
    if (!hs.st8_guard.trigger_flash(req_delta, applied))
    {
        hs.sync_st8_to_subsystems();
        lua_pushliteral(L, "strobe_clamped");
        return 1;
    }
    hs.sync_st8_to_subsystems();
    ++hs.stage_ring.cmds_processed;
    lua_pushnil(L);
    return 1;
}

// --- Stage.material ---
// MaterialParam names, D17's MaterialParamBlock128 indices 0..=27. The VEC_* names are vec4 indices.
struct MatParamName { const char* name; int id; };
static constexpr MatParamName kMatParams[] = {
    {"BASE_COLOR_R", 0},      {"BASE_COLOR_G", 1},       {"BASE_COLOR_B", 2},      {"BASE_COLOR_A", 3},
    {"EMISSIVE_R", 4},        {"EMISSIVE_G", 5},         {"EMISSIVE_B", 6},        {"ALPHA_CUTOFF", 7},
    {"METALLIC", 8},          {"ROUGHNESS", 9},          {"NORMAL_SCALE", 10},     {"AO_STRENGTH", 11},
    {"DIELECTRIC_F0", 12},    {"CLEARCOAT", 13},         {"CLEARCOAT_ROUGH", 14},  {"ANISOTROPY", 15},
    {"ANISO_COS", 16},        {"ANISO_SIN", 17},         {"SSS_WRAP", 18},         {"CEL_STEP", 19},
    {"TINT_R", 20},           {"TINT_G", 21},            {"TINT_B", 22},           {"RIM_INTENSITY", 23},
    {"TRANSMISSION", 24},     {"THICKNESS", 25},         {"UV_SCALE_DISSOLVE", 26},{"CEL_RAMP_ROW", 27},
    {"VEC_BASE_COLOR", 0},    {"VEC_EMISSIVE", 1},       {"VEC_SSS_OR_RIM_TINT", 5},
};
static constexpr size_t kMatScalarNames = 28; // the first 28 rows name scalars

static bool name_equals_ignore_case(const char* a, const char* b) noexcept
{
    for (; *a && *b; ++a, ++b)
    {
        const char ca = (*a >= 'a' && *a <= 'z') ? char(*a - 'a' + 'A') : *a;
        if (ca != *b)
            return false;
    }
    return *a == *b;
}
// Scalar id for a MaterialParam name in any letter case, or -1.
static int mat_scalar_by_name(const char* name) noexcept
{
    for (size_t i = 0; i < kMatScalarNames; ++i)
        if (name_equals_ignore_case(name, kMatParams[i].name))
            return kMatParams[i].id;
    return -1;
}
// First scalar of the colour a name selects ("base_color", "emissive", "tint" or the VEC_* name), or -1.
static int mat_color_base_by_name(const char* name) noexcept
{
    if (name_equals_ignore_case(name, "BASE_COLOR") || name_equals_ignore_case(name, "VEC_BASE_COLOR")) return 0;
    if (name_equals_ignore_case(name, "EMISSIVE") || name_equals_ignore_case(name, "VEC_EMISSIVE")) return 4;
    if (name_equals_ignore_case(name, "TINT") || name_equals_ignore_case(name, "VEC_SSS_OR_RIM_TINT")) return 20;
    return -1;
}

static bool is_mesh_entity_kind(uint8_t kind) noexcept
{
    return kind == KIND_ENTITY || kind == KIND_ACTOR || kind == KIND_CITIZEN;
}

// Where a material write goes. `slot` is kNoMaterialSlot when the first write must still create an instance.
static constexpr uint32_t kNoMaterialSlot = ~0u;
static constexpr uint32_t kMaxMeshSection = 65534u; // MatParamCmd16.mat_slot; 0xFFFF means "no section"
struct MaterialRef
{
    uint32_t slot = kNoMaterialSlot;
    MeshSectionMaterial* row = nullptr; // the row of (target, section), else a free row, else nullptr
};

static MeshSectionMaterial* find_mesh_material(V5HostState& hs, uint64_t target, uint32_t section) noexcept
{
    MeshSectionMaterial* free_row = nullptr;
    for (MeshSectionMaterial& r : hs.mesh_materials)
    {
        if (r.target == target && r.section == section)
            return &r;
        if (r.target == 0ULL && !free_row)
            free_row = &r;
    }
    return free_row;
}

// Finds the material of a target and changes nothing. A MaterialInstHandle must be live, and its section is
// ignored. For an Entity or Actor, `section` is the mesh's material section: it uses the override instance, or
// an instance of its own. `section` is a key and is never added to a material slot.
static const char* find_material(V5HostState& hs, uint64_t target, uint32_t section, MaterialRef& out)
{
    out = MaterialRef{};
    if (handle64_kind(target) == KIND_STAGE_MATERIAL_INST)
    {
        out.slot = handle64_index(target);
        return hs.stage_ring.material_live(target) ? nullptr : "stale_handle";
    }
    if (section > kMaxMeshSection || !is_mesh_entity_kind(handle64_kind(target)))
        return "invalid_arg";
    if (handle64_gen(target) == 0u)
        return "stale_handle";
    out.row = find_mesh_material(hs, target, section);
    if (out.row && out.row->target != 0ULL)
    {
        const uint64_t inst = hs.stage_ring.material_live(out.row->override_inst) ? out.row->override_inst : out.row->own;
        if (inst != 0ULL)
            out.slot = handle64_index(inst);
    }
    return nullptr;
}

// Creates the instance that a section still needs. False when no row or no material slot is free.
static bool create_mesh_material(V5HostState& hs, uint64_t target, uint32_t section, MaterialRef& ref)
{
    if (ref.slot != kNoMaterialSlot)
        return true;
    uint64_t inst = 0;
    if (!ref.row || !hs.stage_ring.alloc_material(inst))
        return false;
    ref.row->target = target;
    ref.row->section = section;
    ref.row->own = inst;
    ref.slot = handle64_index(inst);
    return true;
}

// Code of a call that needs a new instance or row when all are in use. A host may return only the codes that
// the IDL lists for a member, and only these three list "cmd_ring_full".
static const char* materials_full_code(const char* fn_name) noexcept
{
    for (const char* lists_it : {"Stage.material.set_scalar", "Stage.material.set_color", "Stage.material.set_color_id"})
        if (std::strcmp(fn_name, lists_it) == 0)
            return "cmd_ring_full";
    return "invalid_arg";
}

// Reads (target, section) at the given stack indices; section_idx 0 means section 0. On an error it counts
// one rejection and pushes the code.
static bool check_material_target(lua_State* L, const char* fn_name, int target_idx, int section_idx, uint32_t& slot)
{
    auto& hs = host_state(L);
    const uint64_t target = check_handle64_any(L, target_idx, fn_name);
    const uint32_t section = section_idx ? luaL_checkunsigned(L, section_idx) : 0u;
    MaterialRef ref;
    const char* err = find_material(hs, target, section, ref);
    if (!err && !create_mesh_material(hs, target, section, ref))
        err = materials_full_code(fn_name);
    if (err)
    {
        ++hs.stage_ring.cmds_rejected;
        lua_pushstring(L, err);
        return false;
    }
    slot = ref.slot;
    return true;
}

struct MatWrite { uint8_t param; float val; };

// Applies the writes of one setter, or none: a value that is not finite refuses the call.
template <size_t N>
static int write_material(lua_State* L, const char* fn_name, const MatWrite (&writes)[N])
{
    auto& hs = host_state(L);
    for (const MatWrite& w : writes)
    {
        if (!std::isfinite(w.val))
        {
            ++hs.stage_ring.cmds_rejected;
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
    }
    uint32_t slot = 0;
    if (!check_material_target(L, fn_name, 1, 2, slot))
        return 1;
    for (const MatWrite& w : writes)
        hs.stage_ring.apply_mat_scalar(slot, w.param, w.val);
    ++hs.stage_ring.single_calls;
    lua_pushnil(L);
    return 1;
}

static float check_f32(lua_State* L, int idx) { return static_cast<float>(luaL_checknumber(L, idx)); }

// cos and sin without libm, so every host stores the same bits. |error| < 1e-10 after reduction to pi/4.
static void det_cos_sin(double angle_rad, float& c_out, float& s_out) noexcept
{
    constexpr double kHalfPi = 1.57079632679489661923;
    const double a = wrap_angle_tau(angle_rad);
    const double q = std::floor(a / kHalfPi + 0.5);
    const double r = a - q * kHalfPi, r2 = r * r;
    const double s = r * (1.0 - r2 / 6.0 * (1.0 - r2 / 20.0 * (1.0 - r2 / 42.0 * (1.0 - r2 / 72.0 * (1.0 - r2 / 110.0)))));
    const double c = 1.0 - r2 / 2.0 * (1.0 - r2 / 12.0 * (1.0 - r2 / 30.0 * (1.0 - r2 / 56.0 * (1.0 - r2 / 90.0 * (1.0 - r2 / 132.0)))));
    double cs[2] = {c, s};
    switch (int(q) & 3)
    {
    case 1: cs[0] = -s; cs[1] = c; break;
    case 2: cs[0] = -c; cs[1] = -s; break;
    case 3: cs[0] = s; cs[1] = -c; break;
    default: break;
    }
    c_out = canon_f32(static_cast<float>(cs[0]));
    s_out = canon_f32(static_cast<float>(cs[1]));
}

// Error of a call under seal_2_contact that takes an Actor target, or nullptr.
static const char* sealed_actor_error(const V5HostState& hs, uint64_t target, bool args_ok)
{
    const uint8_t kind = handle64_kind(target);
    if (kind != KIND_ACTOR && kind != KIND_CITIZEN)
        return "invalid_arg";
    if (handle64_gen(target) == 0u)
        return "stale_handle";
    if (contact_sealed(hs, target))
        return "so6_denied";
    return args_ok ? nullptr : "invalid_arg";
}

static int v5_stage_mat_create_instance(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    (void)luaL_checkstring(L, 1);
    uint64_t h64 = 0;
    if (!host_state(L).stage_ring.alloc_material(h64))
        h64 = pack_handle64(0u, 0u, KIND_STAGE_MATERIAL_INST); // generation 0 is never live
    push_resource_handle(L, h64);
    return 1;
}

static int v5_stage_mat_set_scalar(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    const uint32_t param_id = luaL_checkunsigned(L, 3);
    const float val = check_f32(L, 4);
    if (param_id >= StageRenderCmdRing::kMaterialParams)
    {
        ++host_state(L).stage_ring.cmds_rejected;
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    return write_material(L, "Stage.material.set_scalar", {{static_cast<uint8_t>(param_id), val}});
}

static int v5_stage_mat_set_pbr(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    const float* rgb = luaL_checkvector(L, 3);
    const float metallic = check_f32(L, 4);
    const float roughness = check_f32(L, 5);
    return write_material(L, "Stage.material.set_pbr",
                          {{0u, rgb[0]}, {1u, rgb[1]}, {2u, rgb[2]}, {8u, metallic}, {9u, roughness}});
}

static int v5_stage_mat_set_emissive(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    const float* rgb = luaL_checkvector(L, 3);
    const float strength = check_f32(L, 4);
    return write_material(L, "Stage.material.set_emissive",
                          {{4u, rgb[0] * strength}, {5u, rgb[1] * strength}, {6u, rgb[2] * strength}});
}

static int v5_stage_mat_set_clearcoat(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    float factor = check_f32(L, 3);
    const float rough = check_f32(L, 4);
    // Slot 13 stores -1..1 because hair keeps its shift there; a clearcoat factor is 0..1.
    if (std::isfinite(factor))
        factor = factor < 0.0f ? 0.0f : (factor > 1.0f ? 1.0f : factor);
    return write_material(L, "Stage.material.set_clearcoat", {{13u, factor}, {14u, rough}});
}

static int v5_stage_mat_set_sss(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    const float wrap = check_f32(L, 3);
    const float* tint = luaL_checkvector(L, 4);
    return write_material(L, "Stage.material.set_sss", {{18u, wrap}, {20u, tint[0]}, {21u, tint[1]}, {22u, tint[2]}});
}

static int v5_stage_mat_set_cel_rim(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    const float cel_step = check_f32(L, 3);
    const float rim_i = check_f32(L, 4);
    const float* tint = luaL_checkvector(L, 5);
    return write_material(L, "Stage.material.set_cel_rim",
                          {{19u, cel_step}, {23u, rim_i}, {20u, tint[0]}, {21u, tint[1]}, {22u, tint[2]}});
}

// Error of a set_batch buffer, or nullptr. It changes nothing: it counts the instances and rows that the
// batch must create, and refuses the batch when fewer are free.
static const char* mat_batch_error(V5HostState& hs, const uint8_t* raw, uint32_t count)
{
    uint32_t free_slots = 0, free_rows = 0;
    for (uint32_t s = 0; s < StageRenderCmdRing::kMaterialSlots; ++s)
        free_slots += hs.stage_ring.material_slot_live(s) ? 0u : 1u;
    for (const MeshSectionMaterial& r : hs.mesh_materials)
        free_rows += r.target == 0ULL ? 1u : 0u;

    struct NewSection { uint64_t target; uint32_t section; };
    std::array<NewSection, StageRenderCmdRing::kMaterialSlots> fresh;
    uint32_t fresh_count = 0, fresh_rows = 0;
    for (uint32_t i = 0; i < count; ++i)
    {
        MatParamCmd16 c;
        std::memcpy(&c, raw + size_t(i) * sizeof(MatParamCmd16), sizeof(MatParamCmd16));
        const bool packed = (c.flags & 1u) != 0u;
        if ((c.flags & ~3u) != 0u ||
            (packed ? c.param_id != 0u && c.param_id != 4u && c.param_id != 20u
                    : c.param_id >= StageRenderCmdRing::kMaterialParams || !std::isfinite(c.f32_val)))
            return "invalid_arg";
        MaterialRef ref;
        if (const char* err = find_material(hs, c.target_h64, c.mat_slot, ref))
            return err;
        if (ref.slot != kNoMaterialSlot)
            continue;
        const auto end = fresh.begin() + fresh_count;
        if (std::any_of(fresh.begin(), end, [&](const NewSection& n) { return n.target == c.target_h64 && n.section == c.mat_slot; }))
            continue;
        fresh_rows += ref.row && ref.row->target != 0ULL ? 0u : 1u; // an override that was released leaves its row
        if (fresh_count >= free_slots || fresh_rows > free_rows)
            return "batch_overflow";
        fresh[fresh_count++] = {c.target_h64, c.mat_slot};
    }
    return nullptr;
}

// All or nothing: a refused batch writes no parameter and creates no instance.
static int v5_stage_mat_set_batch(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
    auto& hs = host_state(L);
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int count = whole_arg(L, 2);
    if (const char* err = batch_size_error(count, len, sizeof(MatParamCmd16), 1024))
    {
        lua_pushstring(L, err);
        return 1;
    }
    if (const char* err = mat_batch_error(hs, raw, static_cast<uint32_t>(count)))
    {
        ++hs.stage_ring.cmds_rejected;
        lua_pushstring(L, err);
        return 1;
    }
    for (int i = 0; i < count; ++i)
    {
        MatParamCmd16 c;
        std::memcpy(&c, raw + static_cast<size_t>(i) * sizeof(MatParamCmd16), sizeof(MatParamCmd16));
        MaterialRef ref;
        (void)find_material(hs, c.target_h64, c.mat_slot, ref);
        if (create_mesh_material(hs, c.target_h64, c.mat_slot, ref))
        {
            if (c.flags & 1u)
                for (uint32_t k = 0; k < (c.param_id == 0u ? 4u : 3u); ++k)
                    hs.stage_ring.apply_mat_scalar(ref.slot, static_cast<uint8_t>(c.param_id + k), float((c.rgba8_val >> (8u * k)) & 0xFFu) / 255.0f);
            else
                hs.stage_ring.apply_mat_scalar(ref.slot, c.param_id, c.f32_val);
        }
    }
    ++hs.stage_ring.batch_calls;
    lua_pushnil(L);
    return 1;
}

// --- Stage.mesh ---
static int v5_stage_mesh_create_instance_batch(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    (void)luaL_checkstring(L, 1);
    auto& hs = host_state(L);
    push_handle64_kind(L, TAG_RESOURCE, hs.next_stage_handle_id++, 1u, KIND_STAGE_MESH_BATCH);
    return 1;
}

static int v5_stage_mesh_submit_instances_buf(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    auto& hs = host_state(L);
    (void)luaL_checkstring(L, 1);
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &len));
    int count = whole_arg(L, 3);
    if (const char* err = batch_size_error(count, len, sizeof(InstanceXform48), 1024))
    {
        lua_pushstring(L, err);
        return 1;
    }
    for (int i = 0; i < count; ++i)
    {
        InstanceXform48 xf;
        std::memcpy(&xf, raw + static_cast<size_t>(i) * sizeof(InstanceXform48), sizeof(InstanceXform48));
        for (int k = 0; k < 4; ++k)
        {
            if (!std::isfinite(xf.row0[k]) || !std::isfinite(xf.row1[k]) || !std::isfinite(xf.row2[k]))
            {
                lua_pushliteral(L, "invalid_arg");
                return 1;
            }
        }
    }
    hs.stage_ring.instance_count += static_cast<uint32_t>(count);
    ++hs.stage_ring.batch_calls;
    hs.stage_ring.cmds_processed += static_cast<uint64_t>(count);
    lua_pushnil(L);
    return 1;
}

static int v5_stage_mesh_set_lod_bias(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    auto& hs = host_state(L);
    const uint32_t slot = stage_extract_slot(L, 1);
    const float lod_bias = static_cast<float>(luaL_checknumber(L, 2));
    const float vis_f = lua_isboolean(L, 3) ? (lua_toboolean(L, 3) ? 1.0f : 0.0f) : 1.0f;
    hs.stage_ring.apply_mesh_lod_vis(slot, lod_bias, vis_f);
    ++hs.stage_ring.single_calls;
    lua_pushnil(L);
    return 1;
}

static int v5_stage_mesh_set_visibility(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
    auto& hs = host_state(L);
    const uint32_t slot = stage_extract_slot(L, 1);
    const bool vis = lua_toboolean(L, 2) != 0;
    if (contact_sealed_arg(L, 1))
    {
        ++hs.stage_ring.cmds_rejected;
        lua_pushliteral(L, "so6_denied");
        return 1;
    }
    hs.stage_ring.mesh_visible[slot & 127u] = vis ? 1u : 0u;
    ++hs.stage_ring.single_calls;
    ++hs.stage_ring.cmds_processed;
    lua_pushnil(L);
    return 1;
}

// --- Stage.decal ---
static uint32_t decal_tier_cap(const V5HostState& hs) noexcept
{
    return Pillar02BatchHost::kDecalCap[hs.p2_host.active_tier & 3u];
}

// The return type has no error, so a decal above the tier cap comes back as a handle that is never live and
// counts as refused in stats_fast. Stage.decal.try_spawn returns "pool_exhausted" instead.
static int v5_stage_decal_spawn(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageDecal, "Stage.decal");
    auto& hs = host_state(L);
    uint64_t h64 = 0;
    if (hs.decals.spawn(decal_tier_cap(hs), h64))
        ++hs.stage_ring.cmds_processed;
    else
        ++hs.stage_ring.cmds_rejected;
    hs.stage_ring.decal_count = hs.decals.active;
    push_resource_handle(L, h64);
    return 1;
}

static int v5_stage_decal_spawn_batch(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageDecal, "Stage.decal");
    auto& hs = host_state(L);
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    int count = whole_arg(L, 2);
    if (const char* err = batch_size_error(count, len, sizeof(DecalCmd48), 256))
    {
        lua_pushstring(L, err);
        return 1;
    }
    for (int i = 0; i < count; ++i)
    {
        DecalCmd48 dc;
        std::memcpy(&dc, raw + static_cast<size_t>(i) * sizeof(DecalCmd48), sizeof(DecalCmd48));
        if (!std::isfinite(dc.cx) || !std::isfinite(dc.cy) || !std::isfinite(dc.cz) ||
            !std::isfinite(dc.qx) || !std::isfinite(dc.qy) || !std::isfinite(dc.qz) || !std::isfinite(dc.qw) ||
            !std::isfinite(dc.hx) || !std::isfinite(dc.hy) || !std::isfinite(dc.hz) ||
            dc.hx <= 0.0f || dc.hy <= 0.0f || dc.hz <= 0.0f)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
    }
    const uint32_t cap = decal_tier_cap(hs);
    if (hs.decals.active + static_cast<uint32_t>(count) > cap)
    {
        hs.decals.refused += static_cast<uint32_t>(count);
        ++hs.stage_ring.cmds_rejected;
        lua_pushliteral(L, "capacity_full");
        return 1;
    }
    for (int i = 0; i < count; ++i)
    {
        uint64_t h64 = 0;
        (void)hs.decals.spawn(cap, h64);
    }
    hs.stage_ring.decal_count = hs.decals.active;
    ++hs.stage_ring.batch_calls;
    hs.stage_ring.cmds_processed += static_cast<uint64_t>(count);
    lua_pushnil(L);
    return 1;
}

static int v5_stage_decal_stats(lua_State* L)
{
    require_grant(L, StageRenderCmdRing::kGrantStageDecal, "Stage.decal");
    auto& hs = host_state(L);
    lua_createtable(L, 0, 2);
    lua_pushunsigned(L, hs.decals.active); lua_setfield(L, -2, "active_count");
    lua_pushunsigned(L, decal_tier_cap(hs)); lua_setfield(L, -2, "tier_cap");
    return 1;
}

static void push_subtable(lua_State* L, const char* name, const luaL_Reg* funcs)
{
    int count = 0;
    for (const luaL_Reg* f = funcs; f->name; ++f)
        ++count;
    lua_createtable(L, 0, count);
    for (const luaL_Reg* f = funcs; f->name; ++f)
    {
        lua_pushcfunction(L, f->func, f->name);
        lua_setfield(L, -2, f->name);
    }
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, name);
}

struct SubtableConst { const char* name; int value; };
static void push_subtable_with_consts(lua_State* L, const char* name, const luaL_Reg* funcs,
                                      const SubtableConst* consts, int nconsts)
{
    int count = nconsts;
    for (const luaL_Reg* f = funcs; f->name; ++f)
        ++count;
    lua_createtable(L, 0, count);
    for (const luaL_Reg* f = funcs; f->name; ++f)
    {
        lua_pushcfunction(L, f->func, f->name);
        lua_setfield(L, -2, f->name);
    }
    for (int i = 0; i < nconsts; ++i)
    {
        lua_pushinteger(L, consts[i].value);
        lua_setfield(L, -2, consts[i].name);
    }
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, name);
}

// Rows of one district (its 8 commodities) or, for district 0, of all markets. 0 rows for a bad handle.
static uint32_t copy_district_markets(const LivingWorldBatchHost& lw, uint64_t district, uint8_t* out, uint32_t max_rows) noexcept
{
    uint32_t first = 0, num = LivingWorldBatchHost::kNumMarkets;
    if (district != 0ULL)
    {
        first = handle64_index(district) << 3;
        num = 8u;
        if (handle64_kind(district) != KIND_DISTRICT || handle64_index(district) >= LivingWorldBatchHost::kNumMarkets / 8u)
            return 0;
    }
    const uint32_t n = std::min(num, max_rows);
    if (n > 0)
        std::memcpy(out, &lw.markets[first], size_t(n) * sizeof(MarketRow32));
    return n;
}
static uint32_t copy_all_polities(const LivingWorldBatchHost& lw, uint8_t* out, uint32_t max_rows) noexcept
{
    const uint32_t n = std::min(LivingWorldBatchHost::kNumPolities + 0u, max_rows);
    if (n > 0)
        std::memcpy(out, lw.polities, size_t(n) * sizeof(PolityState48));
    return n;
}

static inline uint64_t check_cinema_sequence(lua_State* L, int idx, const char* fn_name)
{
    const uint64_t h = check_handle64_any(L, idx, fn_name);
    if (handle64_kind(h) != KIND_STAGE_SEQUENCE)
        luaL_error(L, "%s expected StageSequence", fn_name);
    return h;
}

static void open_v5_stage_surface(lua_State* L)
{
    // Frozen MaterialParam constant table (kMatParams above)
    lua_createtable(L, 0, int(sizeof(kMatParams) / sizeof(kMatParams[0])));
    for (const auto& e : kMatParams)
    {
        lua_pushinteger(L, e.id);
        lua_setfield(L, -2, e.name);
    }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "MaterialParam");

    lua_createtable(L, 0, 8);

    static const luaL_Reg kStageRender[] = {
        {"active_tier", v5_stage_render_active_tier},
        {"capabilities", v5_stage_render_capabilities},
        {"caps_fast", v58_stage_render_caps_fast},
        {"create_batch_buf", v5_stage_render_create_batch_buf},
        {"create_dynamic_texture", v57_stage_render_create_dynamic_texture},
        {"dispatch_compute", v57_stage_render_dispatch_compute},
        {"generate_texture_mips", v57_stage_render_generate_texture_mips},
        {"invalidate_gi", v5_stage_render_invalidate_gi},
        {"invalidate_vsm_static", v5_stage_render_invalidate_vsm_static},
        {"pack_handle", v5_stage_render_pack_handle},
        {"pack_interact_splat", v58_stage_render_pack_interact_splat},
        {"procgen_gpu_stats_fast", v57_stage_render_procgen_gpu_stats_fast},
        {"release_dynamic_texture", v57_stage_render_release_dynamic_texture},
        {"set_debug_view", v5_stage_render_set_debug_view},
        {"set_foliage_params", v58_stage_render_set_foliage_params},
        {"set_gi_params", v5_stage_render_set_table_opt_nil},
        {"set_hero_light", v5_stage_render_set_hero_light},
        {"set_ink_params", v5_stage_render_set_ink_params},
        {"set_kuwahara", v5_stage_render_set_kuwahara},
        {"set_kuwahara_v2", v5_stage_render_set_kuwahara_v2},
        {"set_lut_blend", v5_stage_render_set_str_norm_void},
        {"set_meshlet_lod_bias", v5_stage_render_set_lod_bias},
        {"set_shadow_params", v5_stage_render_set_table_opt_nil},
        {"set_snow_params", v58_stage_render_set_snow_params},
        {"set_style_preset", v5_stage_render_set_style_preset},
        {"set_terrain_lod_bias", v5_stage_render_set_lod_bias},
        {"set_weather_fx", v5_stage_render_set_str_norm_void},
        {"set_workflow_defaults", v5_stage_render_set_workflow_defaults},
        {"submit_batch", v5_stage_render_submit_batch},
        {"submit_custom_pass", v57_stage_render_submit_custom_pass},
        {"submit_interact_splats_batch", v58_stage_render_submit_interact_splats_batch},
        {"submit_texture_uploads_batch", v57_stage_render_submit_texture_uploads_batch},
        {"upload_texture_rect", v57_stage_render_upload_texture_rect},
        {nullptr, nullptr},
    };
    static const SubtableConst kStageRenderConsts[] = {
        {"DYN_TEX_UPLOAD_STRIDE", int(sizeof(DynTexUploadCmd32))},
        {"CUSTOM_DISPATCH_STRIDE", int(sizeof(CustomDispatchCmd32))},
        {"INTERACT_SPLAT_STRIDE", int(sizeof(InteractSplat32))},
    };
    push_subtable_with_consts(L, "render", kStageRender, kStageRenderConsts, 3);

    // --- Stage.light (B1 fixes + v5.8 additions) ---
    auto sl_bind_preset = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        if (!check_nonempty_str(L, 1)) { lua_pushliteral(L, "invalid_arg"); return 1; }
        check_opt_finite(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sl_invalidate_probes = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        check_opt_vec3(L, 1);
        check_opt_finite(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sl_remove_light = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        const uint64_t h = check_light_handle(L, 1, "Stage.light.remove_light");
        if (hs.stage_ring.lights.remove(h))
            ++hs.stage_ring.cmds_processed;
        else
            ++hs.stage_ring.cmds_rejected;
        return 0;
    };
    auto sl_set_spec_nil = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        luaL_checktype(L, 1, LUA_TTABLE);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sl_set_ibl_tint = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        (void)luaL_checkvector(L, 1);
        (void)luaL_checkvector(L, 2);
        (void)hs.st8_guard.clamp_light_intensity(static_cast<float>(luaL_checknumber(L, 3)));
        hs.sync_st8_to_subsystems();
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto sl_set_color_temp = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        const uint64_t h = check_light_handle(L, 1, "Stage.light.set_light_color_temp");
        const double temp_k = luaL_checknumber(L, 2);
        const float inten = static_cast<float>(luaL_checknumber(L, 3));
        if (!std::isfinite(temp_k) || temp_k < 500.0 || temp_k > 40000.0 || !std::isfinite(inten) || inten < 0.0f)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        if (!hs.stage_ring.lights.is_live(h))
        {
            lua_pushliteral(L, "stale_handle");
            return 1;
        }
        const uint32_t slot = handle64_index(h);
        hs.sync_st8_to_subsystems();
        hs.stage_ring.apply_light_update(slot, inten, hs.stage_ring.light_radius[slot]);
        hs.sync_st8_after(hs.stage_ring.st8);
        lua_pushnil(L);
        return 1;
    };
    auto sl_set_sun_or_moon = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        (void)luaL_checkvector(L, 1);
        (void)luaL_checkvector(L, 2);
        (void)hs.st8_guard.clamp_light_intensity(static_cast<float>(luaL_checknumber(L, 3)));
        hs.sync_st8_to_subsystems();
        check_opt_finite(L, 4);
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto sl_set_underwater = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        (void)luaL_checkvector(L, 1);
        check_opt_finite(L, 2);
        check_opt_finite(L, 3);
        check_opt_finite(L, 4);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sl_pack_hero_rig = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(HeroLightRig16) > len)
            luaL_error(L, "Stage.light.pack_hero_rig index out of range");
        const float* kd = luaL_checkvector(L, 3);
        const float* kc = luaL_checkvector(L, 4);
        const float ki_in = static_cast<float>(luaL_checknumber(L, 5));
        const float* rc = luaL_checkvector(L, 6);
        const float ri = static_cast<float>(luaL_checknumber(L, 7));
        const bool cl = lua_toboolean(L, 8) != 0;
        if (!lua_isnoneornil(L, 9) && luaL_checknumber(L, 9) != 0.0)
            luaL_error(L, "flags is reserved and must be 0");
        // The largest channel of colour * intensity is what the ST8 cap limits, so a packed rig is never refused.
        float ki = std::isfinite(ki_in) && ki_in > 0.0f ? ki_in : 0.0f;
        const float cap = hs.st8_guard.max_light_intensity;
        const float peak = std::max(kc[0], std::max(kc[1], kc[2]));
        if (ki != ki_in || (peak > 0.0f && peak * ki > cap))
        {
            if (peak > 0.0f && peak * ki > cap)
                ki = cap / peak;
            hs.st8_guard.strobe_clamped = true;
            ++hs.st8_guard.clamp_events;
            hs.sync_st8_to_subsystems();
        }
        HeroLightRig16 rig = HeroLightRig16::pack(
            kd[0], kd[1], kd[2], 1.0f, kc[0] * ki, kc[1] * ki, kc[2] * ki,
            0.35f, ri, 0.25f, rc[0], rc[1], 45.0f, 0.2f, 0.4f, cl ? 0.8f : 0.0f, true);
        std::memcpy(raw + size_t(idx) * sizeof(HeroLightRig16), &rig, sizeof(rig));
        return 0;
    };
    auto sl_submit_hero_rigs = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        size_t alen = 0, rlen = 0;
        const auto* araw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &alen));
        const auto* rraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &rlen));
        const int count = whole_arg(L, 3);
        if (count < 0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        for (size_t i = 0; i < size_t(count) && (i + 1) * sizeof(uint64_t) <= alen; ++i)
        {
            uint64_t actor = 0;
            std::memcpy(&actor, araw + i * sizeof(actor), sizeof(actor));
            if (contact_sealed(hs, actor))
            {
                ++hs.p2_host.cmds_rejected;
                lua_pushliteral(L, "so6_denied");
                return 1;
            }
        }
        hs.sync_st8_to_subsystems();
        const char* err = hs.p2_host.submit_hero_rigs_batch_bytes(araw, alen, rraw, rlen, uint32_t(count));
        hs.sync_st8_after(hs.p2_host.st8);
        if (err) { lua_pushstring(L, err); return 1; }
        if (count > 0)
            std::memcpy(&hs.stage_ring.hero_rig, rraw, sizeof(HeroLightRig16));
        hs.stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto sl_cluster_stats_fast = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        uint32_t stats[5]{};
        host_state(L).stage_ring.cluster_stats(stats);
        for (uint32_t v : stats)
            lua_pushunsigned(L, v);
        return 5;
    };
    auto sl_try_spawn_point = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        const float* pos = luaL_checkvector(L, 1);
        const float* col = luaL_checkvector(L, 2);
        const double inten = luaL_checknumber(L, 3);
        const double rad = luaL_checknumber(L, 4);
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]) ||
            !std::isfinite(col[0]) || !std::isfinite(col[1]) || !std::isfinite(col[2]) ||
            !std::isfinite(inten) || inten < 0.0 || !std::isfinite(rad) || rad <= 0.0)
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        uint64_t h64 = 0;
        if (!spawn_clamped_light(hs, inten, rad, h64))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        push_resource_handle(L, h64);
        lua_pushnil(L);
        return 2;
    };
    auto sl_try_spawn_spot = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        const float* pos = luaL_checkvector(L, 1);
        const float* dir = luaL_checkvector(L, 2);
        const float* col = luaL_checkvector(L, 3);
        const double inten = luaL_checknumber(L, 4);
        const double range = luaL_checknumber(L, 5);
        const double inner_deg = luaL_checknumber(L, 6);
        const double outer_deg = luaL_checknumber(L, 7);
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]) ||
            !std::isfinite(dir[0]) || !std::isfinite(dir[1]) || !std::isfinite(dir[2]) ||
            !std::isfinite(col[0]) || !std::isfinite(col[1]) || !std::isfinite(col[2]) ||
            !std::isfinite(inten) || inten < 0.0 || !std::isfinite(range) || range <= 0.0 ||
            !std::isfinite(inner_deg) || inner_deg < 0.0 || !std::isfinite(outer_deg) || outer_deg < inner_deg)
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        uint64_t h64 = 0;
        if (!spawn_clamped_light(hs, inten, range, h64))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        push_resource_handle(L, h64);
        lua_pushnil(L);
        return 2;
    };
    auto sl_set_ocean_state = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        hs.p2_host.ocean_sea_state = luaL_checkunsigned(L, 1);
        (void)luaL_checkvector(L, 2);
        hs.p2_host.ocean_swell_amp_m = canon_f32(static_cast<float>(luaL_checknumber(L, 3)));
        hs.p2_host.ocean_chop = canon_f32(static_cast<float>(luaL_checknumber(L, 4)));
        hs.p2_host.ocean_foam_bias = canon_f32(static_cast<float>(luaL_optnumber(L, 5, 0.25)));
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto sl_spawn_wind_volume = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        const float* pos = luaL_checkvector(L, 1);
        const double rad = luaL_checknumber(L, 2);
        const float* dir = luaL_checkvector(L, 3);
        check_opt_finite(L, 4);
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]) ||
            !std::isfinite(dir[0]) || !std::isfinite(dir[1]) || !std::isfinite(dir[2]) ||
            !std::isfinite(rad) || rad <= 0.0)
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        uint32_t slot = 0u, gen = 1u;
        if (!Pillar02BatchHost::alloc_pool_slot(
                hs.p2_host.wind_volume_alive, hs.p2_host.wind_volume_gen,
                hs.p2_host.active_wind_volumes, slot, gen))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        ++hs.stage_ring.cmds_processed;
        push_handle64_kind(L, TAG_RESOURCE, slot, gen, KIND_WIND_VOLUME);
        lua_pushnil(L);
        return 2;
    };
    auto sl_release_wind_volume = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageLight, "Stage.light");
        auto& hs = host_state(L);
        const uint64_t h = check_handle64_any(L, 1, "Stage.light.release_wind_volume");
        if (handle64_kind(h) != KIND_WIND_VOLUME)
            luaL_error(L, "Stage.light.release_wind_volume expected WindVolumeHandle");
        (void)Pillar02BatchHost::release_pool_slot(
            hs.p2_host.wind_volume_alive, hs.p2_host.wind_volume_gen,
            hs.p2_host.active_wind_volumes, h);
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    static const luaL_Reg kStageLight[] = {
        {"bind_preset", sl_bind_preset},
        {"clear_hero_rig", v5_stage_light_clear_hero_rig},
        {"cluster_stats", v5_stage_light_cluster_stats},
        {"cluster_stats_fast", sl_cluster_stats_fast},
        {"invalidate_probes", sl_invalidate_probes},
        {"pack_hero_rig", sl_pack_hero_rig},
        {"release_wind_volume", sl_release_wind_volume},
        {"remove_light", sl_remove_light},
        {"set_clouds", sl_set_spec_nil},
        {"set_fog", sl_set_spec_nil},
        {"set_hero_rig", v5_stage_light_set_hero_rig},
        {"set_ibl_tint", sl_set_ibl_tint},
        {"set_light_color_temp", sl_set_color_temp},
        {"set_moon", sl_set_sun_or_moon},
        {"set_ocean_state", sl_set_ocean_state},
        {"set_sky_atmo", sl_set_spec_nil},
        {"set_sun", sl_set_sun_or_moon},
        {"set_underwater_optics", sl_set_underwater},
        {"set_water_optics", sl_set_spec_nil},
        {"spawn_area", v5_stage_light_spawn_area},
        {"spawn_point", v5_stage_light_spawn_point},
        {"spawn_spot", v5_stage_light_spawn_spot},
        {"spawn_wind_volume", sl_spawn_wind_volume},
        {"submit_batch", v5_stage_light_submit_batch},
        {"submit_hero_rigs_batch", sl_submit_hero_rigs},
        {"try_spawn_point", sl_try_spawn_point},
        {"try_spawn_spot", sl_try_spawn_spot},
        {"update_light", v5_stage_light_update_light},
        {nullptr, nullptr},
    };
    static const SubtableConst kStageLightConsts[] = {
        {"HERO_LIGHT_RIG_STRIDE", int(sizeof(HeroLightRig16))},
    };
    push_subtable_with_consts(L, "light", kStageLight, kStageLightConsts, 1);

    // --- Stage.post (B1 fixes + v5.8 additions) ---
    auto sp_bind_profile = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        if (!check_nonempty_str(L, 1)) { lua_pushliteral(L, "invalid_arg"); return 1; }
        check_opt_finite(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sp_reset_upscaler = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sp_table_void = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        luaL_checktype(L, 1, LUA_TTABLE);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sp_table_nil = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        luaL_checktype(L, 1, LUA_TTABLE);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sp_color_grade = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        (void)luaL_checkvector(L, 1);
        (void)luaL_checkvector(L, 2);
        (void)luaL_checkvector(L, 3);
        check_opt_finite(L, 4);
        check_opt_finite(L, 5);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sp_set_hdr = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        const double pw = luaL_checknumber(L, 1);
        if (!std::isfinite(pw) || pw <= 0.0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        check_opt_finite(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sp_light_shafts = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        if (!std::isfinite(luaL_checknumber(L, 1)) || !std::isfinite(luaL_checknumber(L, 2)))
            luaL_error(L, "light_shafts params must be finite");
        check_opt_vec3(L, 3);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sp_set_lut = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        const char* k = check_nonempty_str(L, 1);
        const double w = luaL_checknumber(L, 2);
        if (!k || !std::isfinite(w) || w < 0.0 || w > 1.0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sp_motion_blur = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        if (!std::isfinite(luaL_checknumber(L, 1))) luaL_error(L, "shutter_angle_deg must be finite");
        check_opt_finite(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sp_nums3_void = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        if (!std::isfinite(luaL_checknumber(L, 1)) || !std::isfinite(luaL_checknumber(L, 2)))
            luaL_error(L, "post scalar must be finite");
        check_opt_finite(L, 3);
        check_opt_finite(L, 4);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sp_set_upscaler = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        const char* m = check_name(L, 1);
        const bool ok = (std::strcmp(m, "auto") == 0 || std::strcmp(m, "tsr_v2") == 0 ||
                              std::strcmp(m, "metalfx") == 0 || std::strcmp(m, "external_plugin") == 0 ||
                              std::strcmp(m, "spatial_ml") == 0 || std::strcmp(m, "native") == 0);
        if (!ok) { lua_pushliteral(L, "invalid_arg"); return 1; }
        check_opt_finite(L, 2);
        check_opt_finite(L, 3);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sp_strobe_budget_fast = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        auto& hs = host_state(L);
        lua_pushunsigned(L, hs.st8_guard.flashes_in_window);
        lua_pushunsigned(L, hs.st8_guard.max_flashes_per_sec);
        lua_pushboolean(L, hs.st8_guard.strict_latched ? 1 : 0);
        lua_pushunsigned(L, 0u);
        return 4;
    };
    auto sp_drr_stats_fast = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStagePost, "Stage.post");
        const uint32_t t = host_state(L).p2_host.active_tier & 3u;
        lua_pushnumber(L, t == 0u ? 0.75 : 1.0);
        lua_pushliteral(L, "auto");
        lua_pushunsigned(L, 0u);
        lua_pushunsigned(L, t == 0u ? 3200u : 1800u);
        lua_pushboolean(L, 0);
        return 5;
    };
    static const luaL_Reg kStagePost[] = {
        {"bind_profile", sp_bind_profile},
        {"drr_stats_fast", sp_drr_stats_fast},
        {"reset_upscaler_history", sp_reset_upscaler},
        {"set_bloom", sp_table_void},
        {"set_bokeh_dof", sp_table_nil},
        {"set_color_grade", sp_color_grade},
        {"set_exposure", sp_table_void},
        {"set_hdr_output", sp_set_hdr},
        {"set_light_shafts", sp_light_shafts},
        {"set_lut", sp_set_lut},
        {"set_motion_blur", sp_motion_blur},
        {"set_screen_tone", sp_nums3_void},
        {"set_speedlines", sp_nums3_void},
        {"set_strobe_guard", v5_stage_post_set_strobe_guard},
        {"set_tonemap", v5_stage_post_set_tonemap},
        {"set_upscaler", sp_set_upscaler},
        {"set_vignette_grain", sp_nums3_void},
        {"strobe_budget", v5_stage_post_strobe_budget},
        {"strobe_budget_fast", sp_strobe_budget_fast},
        {"submit_batch", v5_stage_post_submit_batch},
        {"trigger_impact_frame", v5_stage_post_trigger_impact_frame},
        {nullptr, nullptr},
    };
    push_subtable(L, "post", kStagePost);

    // --- Stage.material (B1 fixes + v5.8 additions) ---
    auto sm_bind_receipt = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        (void)luaL_checkstring(L, 1);
        luaL_checktype(L, 2, LUA_TTABLE);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sm_set_float = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        auto& hs = host_state(L);
        const int param = mat_scalar_by_name(luaL_checkstring(L, 2));
        const float val = check_f32(L, 3);
        uint32_t slot = 0;
        if (param < 0 || !std::isfinite(val))
            ++hs.stage_ring.cmds_rejected;
        else if (check_material_target(L, "Stage.material.set_float", 1, 0, slot))
            hs.stage_ring.apply_mat_scalar(slot, static_cast<uint8_t>(param), val);
        return 0;
    };
    // SO6 contact seal: a sealed actor refuses the call and keeps every parameter.
    auto sm_drive_character = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        auto& hs = host_state(L);
        const uint64_t target = check_handle64_any(L, 1, "Stage.material.drive_character");
        const int param = mat_scalar_by_name(luaL_checkstring(L, 2));
        const float val = check_f32(L, 3);
        uint32_t slot = 0;
        if (const char* err = sealed_actor_error(hs, target, param >= 0 && std::isfinite(val)))
        {
            ++hs.stage_ring.cmds_rejected;
            lua_pushstring(L, err);
            return 1;
        }
        if (!check_material_target(L, "Stage.material.drive_character", 1, 0, slot))
            return 1;
        hs.stage_ring.apply_mat_scalar(slot, static_cast<uint8_t>(param), val);
        lua_pushnil(L);
        return 1;
    };
    auto sm_release_inst = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        auto& hs = host_state(L);
        const uint64_t h = check_handle64_any(L, 1, "Stage.material.release_instance");
        if (handle64_kind(h) != KIND_STAGE_MATERIAL_INST)
            luaL_error(L, "Stage.material.release_instance expected MaterialInstHandle");
        if (!hs.stage_ring.free_material(h))
        {
            ++hs.stage_ring.cmds_rejected;
            return 0;
        }
        // The next instance in this slot starts without overrides.
        std::memset(hs.procgen_host.mat_tex_overrides[handle64_index(h)], 0,
                    sizeof(hs.procgen_host.mat_tex_overrides[0]));
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto sm_set_color = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        auto& hs = host_state(L);
        const int base = mat_color_base_by_name(luaL_checkstring(L, 2));
        const float rgb[3] = {check_f32(L, 3), check_f32(L, 4), check_f32(L, 5)};
        const float a = static_cast<float>(luaL_optnumber(L, 6, 1.0));
        if (base < 0 || !finite3(rgb) || !std::isfinite(a))
        {
            ++hs.stage_ring.cmds_rejected;
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        uint32_t slot = 0;
        if (!check_material_target(L, "Stage.material.set_color", 1, 0, slot))
            return 1;
        for (int i = 0; i < 3; ++i)
            hs.stage_ring.apply_mat_scalar(slot, static_cast<uint8_t>(base + i), rgb[i]);
        if (base == 0)
            hs.stage_ring.apply_mat_scalar(slot, 3u, a);
        lua_pushnil(L);
        return 1;
    };
    // The fourth scalar of vec4 1 is ALPHA_CUTOFF and that of vec4 5 is RIM_INTENSITY, so only id 0 takes alpha.
    auto sm_set_color_id = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        const uint32_t vec_id = luaL_checkunsigned(L, 3);
        const float* rgb = luaL_checkvector(L, 4);
        const float a = check_f32(L, 5);
        if ((vec_id != 0u && vec_id != 1u && vec_id != 5u) || !std::isfinite(a))
        {
            ++host_state(L).stage_ring.cmds_rejected;
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        const auto base = static_cast<uint8_t>(vec_id * 4u);
        if (vec_id == 0u)
            return write_material(L, "Stage.material.set_color_id",
                                  {{0u, rgb[0]}, {1u, rgb[1]}, {2u, rgb[2]}, {3u, a}});
        return write_material(L, "Stage.material.set_color_id",
                              {{base, rgb[0]}, {uint8_t(base + 1u), rgb[1]}, {uint8_t(base + 2u), rgb[2]}});
    };
    auto sm_set_dissolve = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        auto& hs = host_state(L);
        const float v = check_f32(L, 2);
        uint32_t slot = 0;
        if (!std::isfinite(v))
            ++hs.stage_ring.cmds_rejected;
        else if (check_material_target(L, "Stage.material.set_dissolve", 1, 0, slot))
            hs.stage_ring.apply_mat_scalar(slot, 7u, v);
        return 0;
    };
    // Wetness has no parameter of its own: it blends the roughness toward the wet film (apply_mat_wetness).
    auto sm_set_wetness = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        const float v = check_f32(L, 2);
        uint32_t slot = 0;
        if (check_material_target(L, "Stage.material.set_wetness", 1, 0, slot))
            host_state(L).stage_ring.apply_mat_wetness(slot, v);
        return 0;
    };
    auto sm_set_scar = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        auto& hs = host_state(L);
        const uint64_t target = check_handle64_any(L, 1, "Stage.material.set_scar");
        const uint32_t scar = luaL_checkunsigned(L, 2); // four UV scars, 0..3
        const float* uv = luaL_checkvector(L, 3);
        const double intensity = luaL_checknumber(L, 4);
        const bool ok = scar < 4u && finite3(uv) && std::isfinite(intensity) && intensity >= 0.0;
        if (const char* err = sealed_actor_error(hs, target, ok))
        {
            ++hs.stage_ring.cmds_rejected;
            lua_pushstring(L, err);
            return 1;
        }
        ++hs.stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sm_pack_param_cmd = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(MatParamCmd16) > len)
            luaL_error(L, "Stage.material.pack_param_cmd index out of range");
        MatParamCmd16 c{};
        c.target_h64 = check_handle64_any(L, 3, "Stage.material.pack_param_cmd");
        const uint32_t section = luaL_checkunsigned(L, 4);
        const uint32_t param_id = luaL_checkunsigned(L, 5);
        // 0xFFFF is the section of a direct MaterialInstHandle record.
        const uint32_t max_section = handle64_kind(c.target_h64) == KIND_STAGE_MATERIAL_INST ? 0xFFFFu : kMaxMeshSection;
        if (section > max_section || param_id >= StageRenderCmdRing::kMaterialParams)
            luaL_error(L, "invalid_arg");
        c.mat_slot = static_cast<uint16_t>(section);
        c.param_id = static_cast<uint8_t>(param_id);
        c.flags = static_cast<uint8_t>(luaL_optunsigned(L, 7, 0u) & 0xFFu);
        if (c.flags & 1u)
            c.rgba8_val = luaL_checkunsigned(L, 6);
        else
            c.f32_val = canon_f32(static_cast<float>(luaL_checknumber(L, 6)));
        std::memcpy(raw + size_t(idx) * sizeof(MatParamCmd16), &c, sizeof(c));
        return 0;
    };
    auto sm_try_create_inst = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        if (!check_nonempty_str(L, 1))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "not_found"); // no material has an empty key
            return 2;
        }
        uint64_t h64 = 0;
        if (!host_state(L).stage_ring.alloc_material(h64))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        push_resource_handle(L, h64);
        lua_pushnil(L);
        return 2;
    };
    auto sm_set_anisotropy = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        const float strength = check_f32(L, 3);
        const double rotation = luaL_checknumber(L, 4);
        float c = 1.0f, s = 0.0f;
        if (std::isfinite(rotation))
            det_cos_sin(rotation, c, s);
        else
            c = std::numeric_limits<float>::quiet_NaN(); // refused by write_material
        return write_material(L, "Stage.material.set_anisotropy", {{15u, strength}, {16u, c}, {17u, s}});
    };
    auto sm_set_transmission = [](lua_State* L) -> int { // (target, slot, factor, ior, thickness_m?)
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        const float factor = check_f32(L, 3);
        const bool has_ior = !lua_isnoneornil(L, 4);
        const double ior = has_ior ? luaL_checknumber(L, 4) : 1.0;
        const bool has_thickness = !lua_isnoneornil(L, 5);
        const float thickness = has_thickness ? check_f32(L, 5) : 0.0f;
        if (!std::isfinite(ior) || ior < 1.0 || !std::isfinite(thickness) || thickness < 0.0f)
        {
            ++host_state(L).stage_ring.cmds_rejected;
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        const double k = (ior - 1.0) / (ior + 1.0);
        const auto f0 = static_cast<float>(k * k);
        constexpr const char* kFn = "Stage.material.set_transmission";
        if (has_ior && has_thickness)
            return write_material(L, kFn, {{24u, factor}, {25u, thickness}, {12u, f0}});
        if (has_ior)
            return write_material(L, kFn, {{24u, factor}, {12u, f0}});
        if (has_thickness)
            return write_material(L, kFn, {{24u, factor}, {25u, thickness}});
        return write_material(L, kFn, {{24u, factor}});
    };
    auto sm_set_hair_marschner = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMaterial, "Stage.material");
        const float shift = check_f32(L, 3);
        const float rough = check_f32(L, 4);
        const float* tint = luaL_checkvector(L, 5);
        return write_material(L, "Stage.material.set_hair_marschner",
                              {{13u, shift}, {14u, rough}, {20u, tint[0]}, {21u, tint[1]}, {22u, tint[2]}});
    };
    static const luaL_Reg kStageMat[] = {
        {"bind_receipt", sm_bind_receipt},
        {"clear_texture_override", v57_stage_mat_clear_texture_override},
        {"create_instance", v5_stage_mat_create_instance},
        {"drive_character", sm_drive_character},
        {"pack_param_cmd", sm_pack_param_cmd},
        {"release_instance", sm_release_inst},
        {"set_anisotropy", sm_set_anisotropy},
        {"set_batch", v5_stage_mat_set_batch},
        {"set_cel_rim", v5_stage_mat_set_cel_rim},
        {"set_clearcoat", v5_stage_mat_set_clearcoat},
        {"set_color", sm_set_color},
        {"set_color_id", sm_set_color_id},
        {"set_dissolve", sm_set_dissolve},
        {"set_emissive", v5_stage_mat_set_emissive},
        {"set_float", sm_set_float},
        {"set_hair_marschner", sm_set_hair_marschner},
        {"set_pbr", v5_stage_mat_set_pbr},
        {"set_scalar", v5_stage_mat_set_scalar},
        {"set_scar", sm_set_scar},
        {"set_sss", v5_stage_mat_set_sss},
        {"set_texture_override", v57_stage_mat_set_texture_override},
        {"set_transmission", sm_set_transmission},
        {"set_wetness", sm_set_wetness},
        {"try_create_instance", sm_try_create_inst},
        {nullptr, nullptr},
    };
    push_subtable(L, "material", kStageMat);

    // --- Stage.mesh (B1 fixes + v5.8 additions) ---
    auto sme_clear_mat_ovr = [](lua_State* L) -> int { // (target, slot?): no slot clears every section
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        auto& hs = host_state(L);
        const uint64_t target = check_handle64_any(L, 1, "Stage.mesh.clear_material_override");
        const bool all = lua_isnoneornil(L, 2);
        const uint32_t section = all ? 0u : luaL_checkunsigned(L, 2);
        for (MeshSectionMaterial& r : hs.mesh_materials)
        {
            if (r.target != target || (!all && r.section != section))
                continue;
            r.override_inst = 0ULL;
            if (r.own == 0ULL)
                r = MeshSectionMaterial{};
        }
        ++hs.stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sme_release_inst_batch = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        const uint64_t h = check_handle64_any(L, 1, "Stage.mesh.release_instance_batch");
        if (handle64_kind(h) != KIND_STAGE_MESH_BATCH)
            luaL_error(L, "Stage.mesh.release_instance_batch expected MeshBatchHandle");
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sme_set_impostor_crowd = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        auto& hs = host_state(L);
        (void)luaL_checkstring(L, 1); // archetype_key
        size_t len = 0;
        (void)luaL_checkbuffer(L, 2, &len);
        const int count = whole_arg(L, 3);
        if (const char* err = batch_size_error(count, len, sizeof(CrowdInstance32), 1024))
        {
            lua_pushstring(L, err);
            return 1;
        }
        hs.p2_host.crowd_instances += uint32_t(count);
        hs.stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto sme_set_mat_ovr = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        auto& hs = host_state(L);
        const uint64_t target = check_handle64_any(L, 1, "Stage.mesh.set_material_override");
        const uint32_t section = luaL_checkunsigned(L, 2);
        const uint64_t h = check_handle64_any(L, 3, "Stage.mesh.set_material_override");
        const char* err = nullptr;
        if (section > kMaxMeshSection || !is_mesh_entity_kind(handle64_kind(target)) || handle64_kind(h) != KIND_STAGE_MATERIAL_INST)
            err = "invalid_arg";
        else if (handle64_gen(target) == 0u || !hs.stage_ring.material_live(h))
            err = "stale_handle";
        MeshSectionMaterial* row = err ? nullptr : find_mesh_material(hs, target, section);
        if (!err && !row)
            err = materials_full_code("Stage.mesh.set_material_override");
        if (err)
        {
            ++hs.stage_ring.cmds_rejected;
            lua_pushstring(L, err);
            return 1;
        }
        row->target = target;
        row->section = section;
        row->override_inst = h;
        ++hs.stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sme_set_outline = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        (void)stage_extract_slot(L, 1);
        const double ws = luaL_checknumber(L, 2);
        check_opt_vec3(L, 3);
        if (!std::isfinite(ws) || ws < 0.0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sme_set_layers = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        (void)stage_extract_slot(L, 1);
        uint64_t mask = 0;
        if (!read_bitmask64(L, 2, mask))
            (void)luaL_checkunsigned(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sme_update_inst_batch = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        (void)check_handle64_any(L, 1, "Stage.mesh.update_instance_batch");
        size_t len = 0;
        (void)luaL_checkbuffer(L, 2, &len);
        const int count = whole_arg(L, 3);
        if (const char* err = batch_size_error(count, len, sizeof(InstanceXform48), 1024))
        {
            lua_pushstring(L, err);
            return 1;
        }
        host_state(L).stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto sme_pack_crowd_inst = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(CrowdInstance32) > len)
            luaL_error(L, "Stage.mesh.pack_crowd_instance index out of range");
        const float* pos = luaL_checkvector(L, 3);
        const double yaw = luaL_checknumber(L, 4);
        const double scale = luaL_checknumber(L, 5);
        const uint32_t clip = luaL_checkunsigned(L, 6);
        const double phase = luaL_checknumber(L, 7);
        const uint32_t tint = luaL_checkunsigned(L, 8);
        const uint32_t flags = luaL_optunsigned(L, 9, 0u);
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]) ||
            !std::isfinite(yaw) || !std::isfinite(scale) || !std::isfinite(phase))
        {
            luaL_error(L, "Stage.mesh.pack_crowd_instance non-finite argument");
        }
        constexpr double kInvTwoPiU16 = 65535.0 / 6.28318530717958647692;
        const double yaw_wrapped = wrap_angle_tau(yaw);
        const uint16_t yaw_q16 = clamp_rounded_u16(std::nearbyint(yaw_wrapped * kInvTwoPiU16));
        const uint16_t scale_q16 = clamp_rounded_u16(std::nearbyint(scale * 256.0));
        const uint16_t phase_q16 = clamp_rounded_u16(std::nearbyint(phase * 65535.0));
        CrowdInstance32 ci{};
        ci.pos[0] = canon_f32(pos[0]);
        ci.pos[1] = canon_f32(pos[1]);
        ci.pos[2] = canon_f32(pos[2]);
        ci.yaw_q16_scale_q16 = uint32_t(yaw_q16) | (uint32_t(scale_q16) << 16);
        ci.clip_id_phase_q16 = (clip & 0xFFFFu) | (uint32_t(phase_q16) << 16);
        ci.tint_rgba8 = tint;
        ci.arch_lod_flags = flags;
        ci.citizen_slot = uint32_t(idx);
        std::memcpy(raw + size_t(idx) * sizeof(CrowdInstance32), &ci, sizeof(ci));
        return 0;
    };
    auto sme_submit_swarm_buf = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        auto& hs = host_state(L);
        (void)luaL_checkstring(L, 1);
        size_t len = 0;
        (void)luaL_checkbuffer(L, 2, &len);
        const int count = whole_arg(L, 3);
        if (const char* err = batch_size_error(count, len, sizeof(SwarmInstanceData32), 1024))
        {
            lua_pushstring(L, err);
            return 1;
        }
        hs.p2_host.swarm_gpu_count += uint32_t(count);
        hs.stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto sme_try_create_inst_batch = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageMesh, "Stage.mesh");
        const char* k = check_nonempty_str(L, 1);
        const int max_i = luaL_checkinteger(L, 2);
        if (!k || max_i <= 0)
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        auto& hs = host_state(L);
        push_handle64_kind(L, TAG_RESOURCE, hs.next_stage_handle_id++, 1u, KIND_STAGE_MESH_BATCH);
        lua_pushnil(L);
        return 2;
    };
    static const luaL_Reg kStageMesh[] = {
        {"clear_material_override", sme_clear_mat_ovr},
        {"create_dynamic_mesh", v57_stage_mesh_create_dynamic_mesh},
        {"create_instance_batch", v5_stage_mesh_create_instance_batch},
        {"dynamic_mesh_stats_fast", v57_stage_mesh_dynamic_mesh_stats_fast},
        {"extrude_spline_mesh", v57_stage_mesh_extrude_spline_mesh},
        {"pack_crowd_instance", sme_pack_crowd_inst},
        {"pack_vertex_ml16", v57_stage_mesh_pack_vertex_ml16},
        {"release_dynamic_mesh", v57_stage_mesh_release_dynamic_mesh},
        {"release_instance_batch", sme_release_inst_batch},
        {"set_impostor_crowd_buf", sme_set_impostor_crowd},
        {"set_lod_bias", v5_stage_mesh_set_lod_bias},
        {"set_material_override", sme_set_mat_ovr},
        {"set_outline_override", sme_set_outline},
        {"set_render_layers", sme_set_layers},
        {"set_visibility", v5_stage_mesh_set_visibility},
        {"submit_batch", v5_stage_mesh_submit_batch},
        {"submit_dynamic_uploads_batch", v57_stage_mesh_submit_dynamic_uploads_batch},
        {"submit_instances_buf", v5_stage_mesh_submit_instances_buf},
        {"submit_swarm_buf", sme_submit_swarm_buf},
        {"try_create_instance_batch", sme_try_create_inst_batch},
        {"update_instance_batch", sme_update_inst_batch},
        {"upload_dynamic_mesh", v57_stage_mesh_upload_dynamic_mesh},
        {nullptr, nullptr},
    };
    static const SubtableConst kStageMeshConsts[] = {
        {"CORE_VERTEX_ML16_STRIDE", int(sizeof(CoreVertexMl16))},
        {"DYN_MESH_UPLOAD_STRIDE", int(sizeof(DynMeshUploadCmd32))},
        {"CROWD_INSTANCE_STRIDE", int(sizeof(CrowdInstance32))},
        {"SWARM_INSTANCE_STRIDE", int(sizeof(SwarmInstanceData32))},
    };
    push_subtable_with_consts(L, "mesh", kStageMesh, kStageMeshConsts, 4);

    // --- Stage.decal (B1 fixes + v5.8 additions) ---
    auto sd_clear_tag = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageDecal, "Stage.decal");
        (void)luaL_checkstring(L, 1);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sd_remove = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageDecal, "Stage.decal");
        auto& hs = host_state(L);
        const uint64_t h = check_handle64_any(L, 1, "Stage.decal.remove");
        if (handle64_kind(h) != KIND_STAGE_DECAL)
            luaL_error(L, "Stage.decal.remove expected DecalHandle");
        if (hs.decals.remove(h))
            ++hs.stage_ring.cmds_processed;
        else
            ++hs.stage_ring.cmds_rejected;
        hs.stage_ring.decal_count = hs.decals.active;
        return 0;
    };
    auto sd_set_emissive = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageDecal, "Stage.decal");
        const uint64_t h = check_handle64_any(L, 1, "Stage.decal.set_emissive");
        (void)luaL_checkvector(L, 2);
        const double st = luaL_checknumber(L, 3);
        if (!host_state(L).decals.is_live(h)) { lua_pushliteral(L, "stale_handle"); return 1; }
        if (!std::isfinite(st) || st < 0.0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sd_set_fade_or_opacity = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageDecal, "Stage.decal");
        const uint64_t h = check_handle64_any(L, 1, "Stage.decal.set_param");
        const double v = luaL_checknumber(L, 2);
        if (!host_state(L).decals.is_live(h)) { lua_pushliteral(L, "stale_handle"); return 1; }
        if (!std::isfinite(v) || v < 0.0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sd_try_spawn = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageDecal, "Stage.decal");
        auto& hs = host_state(L);
        const char* k = check_nonempty_str(L, 1);
        (void)luaL_checkvector(L, 2);
        if (!k) { lua_pushnil(L); lua_pushliteral(L, "invalid_arg"); return 2; }
        uint64_t h64 = 0;
        if (!hs.decals.spawn(decal_tier_cap(hs), h64))
        {
            ++hs.stage_ring.cmds_rejected;
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        hs.stage_ring.decal_count = hs.decals.active;
        ++hs.stage_ring.cmds_processed;
        push_resource_handle(L, h64);
        lua_pushnil(L);
        return 2;
    };
    auto sd_stats_fast = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageDecal, "Stage.decal");
        auto& hs = host_state(L);
        lua_pushunsigned(L, hs.decals.active);
        lua_pushunsigned(L, decal_tier_cap(hs));
        lua_pushunsigned(L, hs.decals.refused);
        return 3;
    };
    static const luaL_Reg kStageDecal[] = {
        {"clear_tag", sd_clear_tag},
        {"remove", sd_remove},
        {"set_emissive", sd_set_emissive},
        {"set_fade", sd_set_fade_or_opacity},
        {"set_opacity", sd_set_fade_or_opacity},
        {"spawn", v5_stage_decal_spawn},
        {"spawn_batch", v5_stage_decal_spawn_batch},
        {"stats", v5_stage_decal_stats},
        {"stats_fast", sd_stats_fast},
        {"try_spawn", sd_try_spawn},
        {nullptr, nullptr},
    };
    push_subtable(L, "decal", kStageDecal);

    // --- Stage.define (v5.7 + v5.8 cook builders, kGrantStageDefine!) ---
    auto stage_define_graph = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDefine, "Stage.define");
        (void)luaL_checkstring(L, 1);
        luaL_checktype(L, 2, LUA_TTABLE);
        ++host_state(L).jobs_host.structs_defined;
        return 0;
    };
    auto stage_define_soa_table = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDefine, "Stage.define");
        (void)luaL_checkstring(L, 1);
        luaL_checktype(L, 2, LUA_TTABLE);
        check_job_options(L, 2);
        ++host_state(L).jobs_host.structs_defined;
        return 0;
    };
    auto stage_define_cutin = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDefine, "Stage.define");
        size_t klen = 0;
        (void)luaL_checklstring(L, 1, &klen);
        if (klen == 0)
            luaL_error(L, "SAP069: Stage.define.cutin_preset key must be non-empty");
        luaL_checktype(L, 2, LUA_TTABLE);

        lua_getfield(L, 2, "strobe_safe");
        const bool strobe_safe = lua_isboolean(L, -1) && lua_toboolean(L, -1) != 0;
        lua_pop(L, 1);
        if (!strobe_safe)
            luaL_error(L, "SAP069: Stage.define.cutin_preset requires strobe_safe = true");

        lua_getfield(L, 2, "duration_sec");
        const bool has_dur = lua_isnumber(L, -1) != 0;
        const double dur_sec = has_dur ? lua_tonumber(L, -1) : 0.0;
        lua_pop(L, 1);
        if (!has_dur || !std::isfinite(dur_sec) || dur_sec <= 0.0)
            luaL_error(L, "SAP069: Stage.define.cutin_preset requires finite duration_sec > 0");

        lua_getfield(L, 2, "max_flashes");
        const bool has_mf = lua_isnumber(L, -1) != 0;
        const double max_flashes = has_mf ? lua_tonumber(L, -1) : -1.0;
        lua_pop(L, 1);
        if (!has_mf || !std::isfinite(max_flashes) || max_flashes < 0.0 || max_flashes > 1.0 ||
            (max_flashes / dur_sec) > 3.0)
            luaL_error(L, "SAP069: Stage.define.cutin_preset exceeds ST8 max_flashes / 3 flashes/s limit");

        lua_getfield(L, 2, "spatial_halo_px");
        if (!lua_isnil(L, -1))
        {
            const bool is_n = lua_isnumber(L, -1) != 0;
            const double halo = is_n ? lua_tonumber(L, -1) : -1.0;
            lua_pop(L, 1);
            if (!is_n || !std::isfinite(halo) || halo < 0.0 || halo > 16.0)
                luaL_error(L, "SAP069: Stage.define.cutin_preset spatial_halo_px must be finite in [0, 16]");
        }
        else
        {
            lua_pop(L, 1);
        }

        lua_getfield(L, 2, "flashes_per_sec");
        if (!lua_isnil(L, -1))
        {
            const bool is_n = lua_isnumber(L, -1) != 0;
            const double fps = is_n ? lua_tonumber(L, -1) : -1.0;
            lua_pop(L, 1);
            if (!is_n || !std::isfinite(fps) || fps < 0.0 || fps > 3.0)
                luaL_error(L, "SAP069: Stage.define.cutin_preset exceeds ST8 3 flashes/s limit");
        }
        else
        {
            lua_pop(L, 1);
        }

        ++host_state(L).jobs_host.structs_defined;
        return 0;
    };
    auto stage_define_custom_wgsl = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDefine, "Stage.define");
        (void)luaL_checkstring(L, 1);
        luaL_checktype(L, 2, LUA_TTABLE);
        lua_getfield(L, 2, "readback");
        const bool rb_true = lua_isboolean(L, -1) && lua_toboolean(L, -1) != 0;
        lua_pop(L, 1);
        if (rb_true)
            luaL_error(L, "SAP060: Stage.define custom shader/compute forbids readback = true");
        lua_getfield(L, 2, "tiers");
        if (lua_istable(L, -1))
        {
            const int n = lua_objlen(L, -1);
            for (int i = 1; i <= n; ++i)
            {
                lua_rawgeti(L, -1, i);
                if (lua_isstring(L, -1))
                {
                    const char* t = lua_tostring(L, -1);
                    if (std::strcmp(t, "ML") == 0 || std::strcmp(t, "MH") == 0)
                        luaL_error(L, "SAP024: Stage.define custom shader/compute forbids mobile tier %s", t);
                }
                lua_pop(L, 1);
            }
        }
        lua_pop(L, 1);
        lua_getfield(L, 2, "mobile_fallback");
        const bool has_fb = !lua_isnil(L, -1);
        lua_pop(L, 1);
        if (!has_fb)
            luaL_error(L, "SAP061: Stage.define custom shader/compute requires mobile_fallback");
        ++host_state(L).jobs_host.structs_defined;
        return 0;
    };
    static const luaL_Reg kStageDefine[] = {
        {"anim_chooser", stage_define_graph},
        {"a11y_preset", stage_define_graph},
        {"audio_bus", stage_define_graph},
        {"camera_rig", stage_define_graph},
        {"compute_kernel", stage_define_custom_wgsl},
        {"custom_shader", stage_define_custom_wgsl},
        {"cutin_preset", stage_define_cutin},
        {"decal_atlas", stage_define_graph},
        {"ik_rig", stage_define_graph},
        {"lighting_preset", stage_define_graph},
        {"material", stage_define_graph},
        {"material_graph", stage_define_graph},
        {"mix_snapshot", stage_define_graph},
        {"motion_graph", stage_define_graph},
        {"movie_sequence", stage_define_graph},
        {"music_graph", stage_define_graph},
        {"post_profile", stage_define_graph},
        {"soa_table", stage_define_soa_table},
        {"sound_patch", stage_define_graph},
        {"studio_panel", stage_define_graph},
        {"ui", stage_define_graph},
        {"ui_theme", stage_define_graph},
        {"value_struct", stage_define_graph},
        {"vfx_graph", stage_define_graph},
        {"vfx_sheet", stage_define_graph},
        {nullptr, nullptr},
    };
    push_subtable(L, "define", kStageDefine);

    // SapphireHostApi v5.4 Stage.jobs (L5 presentation-only parallel jobs, Stage.render bit 7!)
    auto stage_jobs_define = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.jobs");
        auto& hs = host_state(L);
        (void)luaL_checkstring(L, 1);
        check_job_options(L, 2);
        const uint32_t kid = hs.jobs_host.next_kernel_id++;
        push_kernel_handle64(L, pack_kernel_handle64(true, 0x5405u, kid));
        return 1;
    };
    auto stage_jobs_ref = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.jobs");
        auto& hs = host_state(L);
        const uint32_t tid = luaL_checkunsigned(L, 1);
        const uint32_t sid = luaL_checkunsigned(L, 2);
        const uint32_t row = luaL_checkunsigned(L, 3);
        push_struct_ref64(L, pack_struct_ref64(1u, uint16_t(tid), uint16_t(sid), hs.jobs_host.l5_gen, row));
        return 1;
    };
    auto stage_jobs_read_f32 = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.jobs");
        auto& hs = host_state(L);
        uint64_t ref = 0;
        if (!read_struct_ref64(L, 1, ref))
            luaL_error(L, "Stage.jobs.struct_read_f32 expects StructRef64");
        if (struct_ref64_dom(ref) != 1u)
            luaL_error(L, "SAP041: Stage.jobs.struct_read_f32 rejects L4 StructRef64 (dom=0)");
        const uint32_t fid = luaL_checkunsigned(L, 2);
        float out = 0.0f;
        if (!hs.jobs_host.read_field_f32(1u, ref, fid, out))
            luaL_error(L, "Stage.jobs.struct_read_f32 invalid ref or field");
        lua_pushnumber(L, canon_f64(double(out)));
        return 1;
    };
    auto stage_jobs_write_f32 = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.jobs");
        auto& hs = host_state(L);
        uint64_t ref = 0;
        if (!read_struct_ref64(L, 1, ref))
            luaL_error(L, "Stage.jobs.struct_write_f32 expects StructRef64");
        if (struct_ref64_dom(ref) != 1u)
            luaL_error(L, "SAP041: Stage.jobs.struct_write_f32 rejects L4 mutable StructRef64 (dom=0)");
        const uint32_t fid = luaL_checkunsigned(L, 2);
        const float val = static_cast<float>(luaL_checknumber(L, 3));
        const bool ok = hs.jobs_host.write_field_f32(1u, ref, fid, val);
        hs.sync_st8_after(hs.jobs_host.st8, false);
        return push_field_write_result(L, ok, hs.jobs_host.struct_row_live(1u, ref));
    };
    auto stage_jobs_enqueue = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.jobs");
        auto& hs = host_state(L);
        uint64_t kh = 0;
        if (!read_kernel_handle64(L, 1, kh))
            luaL_error(L, "Stage.jobs.enqueue expects KernelHandle64");
        if (!kernel_handle64_is_stage(kh))
            luaL_error(L, "SAP041: Stage.jobs.enqueue rejects L4 Sim KernelHandle64");
        const float cx = static_cast<float>(luaL_optnumber(L, 2, 0.0));
        const float cy = static_cast<float>(luaL_optnumber(L, 3, 4.0));
        const float cz = static_cast<float>(luaL_optnumber(L, 4, 0.0));
        const float dt = static_cast<float>(luaL_optnumber(L, 5, 1.0 / 60.0));
        const uint32_t emitted = hs.jobs_host.exec_l5_flock_job(cx, cy, cz, dt);
        hs.sync_st8_after(hs.jobs_host.st8, false);
        lua_pushunsigned(L, emitted);
        return 1;
    };
    auto stage_jobs_stats = [](lua_State* L) -> int {
        require_grant(L, StageRenderCmdRing::kGrantStageRender, "Stage.jobs");
        auto& hs = host_state(L);
        lua_createtable(L, 0, 3);
        lua_pushunsigned(L, uint32_t(hs.jobs_host.l5_job_calls)); lua_setfield(L, -2, "l5_jobs");
        lua_pushunsigned(L, hs.jobs_host.stage_cmd_count);        lua_setfield(L, -2, "stage_cmds");
        lua_pushboolean(L, hs.jobs_host.st8.strobe_clamped ? 1 : 0); lua_setfield(L, -2, "strobe_clamped");
        return 1;
    };
    static const luaL_Reg kStageJobs[] = {
        {"define", stage_jobs_define},
        {"dispatch", stage_jobs_enqueue},
        {"enqueue", stage_jobs_enqueue},
        {"get_f32", stage_jobs_read_f32},
        {"ref_stage", stage_jobs_ref},
        {"set_f32", stage_jobs_write_f32},
        {"stats", stage_jobs_stats},
        {"struct_read_f32", stage_jobs_read_f32},
        {"struct_write_f32", stage_jobs_write_f32},
        {nullptr, nullptr},
    };
    static const SubtableConst kStageJobsConsts[] = {
        {"STAGE_CMD_STRIDE", int(sizeof(StageCmd32))},
        {"STG_MESH_INSTANCE", STG_MESH_INSTANCE}, {"STG_MESH_VIS_LOD", STG_MESH_VIS_LOD},
        {"STG_VFX_SPAWN_PARTICLE", STG_VFX_SPAWN_PARTICLE}, {"STG_VFX_PARAM_SET", STG_VFX_PARAM_SET},
        {"STG_DECAL_SPAWN", STG_DECAL_SPAWN}, {"STG_LIGHT_UPDATE", STG_LIGHT_UPDATE},
        {"STG_MAT_PARAM", STG_MAT_PARAM}, {"STG_DEBUG_PRIM", STG_DEBUG_PRIM},
    };
    push_subtable_with_consts(L, "jobs", kStageJobs, kStageJobsConsts, sizeof(kStageJobsConsts) / sizeof(kStageJobsConsts[0]));

    // SapphireHostApi v5.5/v5.6 Stage Living-World & Pillar 05 Surface:
    // Stage.IS_DEV, Stage.sim_read, Stage.debug, Stage.map, Stage.profiler,
    // Stage.ui, Stage.audio, Stage.foley, Stage.loc, Stage.a11y, Stage.studio, Stage.platform
    lua_pushboolean(L, host_state(L).is_dev ? 1 : 0);
    lua_setfield(L, -2, "IS_DEV");

    auto stage_sim_read_cal = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        auto& hs = host_state(L);
        lua_pushunsigned(L, hs.lw_host.cal_year);
        lua_pushunsigned(L, hs.lw_host.cal_day);
        lua_pushunsigned(L, hs.lw_host.cal_hour);
        lua_pushunsigned(L, hs.lw_host.cal_min);
        lua_pushunsigned(L, hs.lw_host.cal_season);
        lua_pushnumber(L, double(hs.lw_host.cal_tick));
        return 6;
    };
    auto stage_sim_read_stats = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        auto& hs = host_state(L);
        lua_pushunsigned(L, LivingWorldBatchHost::kNumCitizens);
        lua_pushunsigned(L, LivingWorldBatchHost::kNumMarkets);
        lua_pushunsigned(L, LivingWorldBatchHost::kNumPolities);
        lua_pushunsigned(L, LivingWorldBatchHost::kNumHabitats);
        lua_pushunsigned(L, uint32_t(hs.lw_host.cmds_processed));
        lua_pushunsigned(L, hs.lw_host.rumors_queued);
        return 6;
    };
    auto stage_sim_read_markets = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        auto& hs = host_state(L);
        const uint64_t district = check_handle64_any(L, 1, "Stage.sim_read.market_ticker_buf");
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &len));
        int max_rows = luaL_checkinteger(L, 3);
        if (max_rows < 0 || size_t(max_rows) * sizeof(MarketRow32) > len)
            luaL_error(L, "Stage.sim_read.market_ticker_buf buffer too small");
        lua_pushunsigned(L, copy_district_markets(hs.lw_host, district, out, uint32_t(max_rows)));
        return 1;
    };
    auto stage_sim_read_polities = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        auto& hs = host_state(L);
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int max_rows = luaL_checkinteger(L, 2);
        if (max_rows < 0 || size_t(max_rows) * sizeof(PolityState48) > len)
            luaL_error(L, "Stage.sim_read.polity_summary_buf buffer too small");
        lua_pushunsigned(L, copy_all_polities(hs.lw_host, out, uint32_t(max_rows)));
        return 1;
    };
    auto stage_sim_read_citizen_card = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        auto& hs = host_state(L);
        const uint32_t idx = stage_extract_slot(L, 1) & (LivingWorldBatchHost::kNumCitizens - 1u);
        const CitizenState48& c = hs.lw_host.citizens[idx];
        lua_pushunsigned(L, c.district_venue & 0xFFFFu);
        lua_pushunsigned(L, c.polity_lod_act & 0xFFFFu);
        lua_pushunsigned(L, c.schedule_state);
        lua_pushunsigned(L, c.age_days);
        lua_pushunsigned(L, uint32_t(c.needs_wealth_u64 >> 32));
        return 5;
    };
    auto stage_sim_read_coop_net = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        auto& hs = host_state(L);
        lua_pushnumber(L, double(hs.p5_host.local_rtt_ms));
        lua_pushnumber(L, 4.0); // jitter_ms
        lua_pushunsigned(L, hs.p5_host.local_loss_bps);
        lua_pushunsigned(L, 0u); // rollback_depth
        lua_pushunsigned(L, uint32_t(hs.current_tick));
        lua_pushunsigned(L, Pillar5BatchHost::kNumPeers);
        return 6;
    };
    auto stage_sim_read_phys_stats = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        auto& hs = host_state(L);
        lua_pushunsigned(L, PhysicsBatchHost::kNumBodies);
        lua_pushunsigned(L, 128u);
        lua_pushunsigned(L, hs.phys_host.contact_count);
        lua_pushunsigned(L, 7u);
        lua_pushunsigned(L, hs.phys_host.static_bp_epoch);
        return 5;
    };
    auto stage_sim_read_wfc = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        auto& hs = host_state(L);
        const uint64_t h64 = check_handle64_any(L, 1, "Stage.sim_read.wfc_result_buf");
        size_t olen = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        const int max_c = luaL_checkinteger(L, 3);
        if (max_c < 0 || size_t(max_c) * sizeof(WfcCellOut16) > olen)
            luaL_error(L, "Stage.sim_read.wfc_result_buf buffer too small");
        lua_pushunsigned(L, hs.procgen_host.read_wfc_result_buf_bytes(h64, out, olen, uint32_t(max_c)));
        return 1;
    };
    auto stage_sim_read_local_player = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        push_handle64_kind(L, TAG_ENTITY, 1u, 1u, KIND_ACTOR);
        return 1;
    };
    auto stage_sim_read_local_slot = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        lua_pushunsigned(L, host_state(L).p5_host.local_slot_id);
        return 1;
    };
    auto stage_sim_read_interior = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        lua_pushboolean(L, 0);
        lua_pushunsigned(L, 0u);
        lua_pushliteral(L, "open_sky");
        return 3;
    };
    auto stage_sim_read_swim = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        (void)check_handle64_any(L, 1, "Stage.sim_read.swim_state_fast");
        lua_pushunsigned(L, 0u);
        lua_pushunsigned(L, 0u);
        lua_pushnumber(L, 0.0);
        lua_pushvector(L, 0.0f, 0.0f, 0.0f);
        return 4;
    };
    auto stage_sim_read_weather_env = [](lua_State* L) -> int {
        require_grant(L, kGrantStageSimRead, "Stage.sim_read");
        auto& hs = host_state(L);
        static const char* const kWp[] = {"clear","overcast","rain","storm","blizzard","fog_bank","sandstorm","aurora","mana_storm"};
        lua_pushstring(L, kWp[hs.p2_host.weather_preset % 9u]);
        lua_pushnumber(L, canon_f64(double(hs.p2_host.weather_intensity)));
        lua_pushvector(L, 4.0f, 0.0f, 2.0f);
        lua_pushliteral(L, "open_sky");
        return 4;
    };
    static const luaL_Reg kStageSimRead[] = {
        {"calendar_fast", stage_sim_read_cal},
        {"citizen_card_fast", stage_sim_read_citizen_card},
        {"coop_net_telemetry_fast", stage_sim_read_coop_net},
        {"interior_state_fast", stage_sim_read_interior},
        {"local_player", stage_sim_read_local_player},
        {"local_slot", stage_sim_read_local_slot},
        {"market_ticker_buf", stage_sim_read_markets},
        {"physics_stats_fast", stage_sim_read_phys_stats},
        {"polity_summary_buf", stage_sim_read_polities},
        {"swim_state_fast", stage_sim_read_swim},
        {"weather_env_fast", stage_sim_read_weather_env},
        {"wfc_result_buf", stage_sim_read_wfc},
        {"worldsim_stats_fast", stage_sim_read_stats},
        {nullptr, nullptr},
    };
    static const SubtableConst kStageSimReadConsts[] = {
        {"WFC_CELL_STRIDE", int(sizeof(WfcCellOut16))},
    };
    push_subtable_with_consts(L, "sim_read", kStageSimRead, kStageSimReadConsts, 1);

    auto require_dev_mode = [](lua_State* L, const char* domain) {
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: %s is stripped when Stage.IS_DEV == false", domain);
    };
    auto validate_map_pins = [](const uint8_t* raw, int count) -> bool {
        for (int i = 0; i < count; ++i)
        {
            MapPinCmd32 pin{};
            std::memcpy(&pin, raw + size_t(i) * sizeof(MapPinCmd32), sizeof(MapPinCmd32));
            if (!std::isfinite(pin.px) || !std::isfinite(pin.py) || !std::isfinite(pin.pz))
                return false;
        }
        return true;
    };

    auto stage_debug_set_overlay = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        uint64_t mask = 0;
        if (!read_bitmask64(L, 1, mask))
            mask = uint64_t(luaL_optunsigned(L, 1, 0u));
        hs.lw_host.living_overlay_flags = mask;
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto stage_debug_draw_living = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        const char* err = batch_size_error(count, len, sizeof(MapPinCmd32), 1024);
        if (!err)
            err = LivingWorldBatchHost::map_pins_error(raw, uint32_t(count));
        if (err)
        {
            lua_pushstring(L, err);
            return 1;
        }
        hs.lw_host.map_pins_count += uint32_t(count);
        hs.stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto stage_debug_pack_trace = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int idx = luaL_checkinteger(L, 2);
        int op = luaL_checkinteger(L, 3);
        uint32_t id_or_fmt = luaL_checkunsigned(L, 4);
        const float* pos = luaL_checkvector(L, 5);
        uint32_t a0 = luaL_optunsigned(L, 6, 0u);
        uint32_t a1 = luaL_optunsigned(L, 7, 0u);
        uint32_t rgba = luaL_optunsigned(L, 8, 0xFFFFFFFFu);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(DebugTraceCmd32) > len)
            luaL_error(L, "Stage.debug.pack_trace_cmd index out of bounds");
        DebugTraceCmd32 cmd{};
        cmd.op = static_cast<uint16_t>(op & 0xFFFF);
        cmd.flags = 0u;
        cmd.id_or_fmt = id_or_fmt;
        cmd.x = canon_f32(pos[0]);
        cmd.y = canon_f32(pos[1]);
        cmd.z = canon_f32(pos[2]);
        cmd.a0_bits = a0;
        cmd.a1_bits = a1;
        cmd.rgba32 = rgba;
        std::memcpy(raw + size_t(idx) * sizeof(DebugTraceCmd32), &cmd, sizeof(cmd));
        return 0;
    };
    auto stage_debug_submit_trace = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        if (const char* err = batch_size_error(count, len, sizeof(DebugTraceCmd32), 1024))
        {
            lua_pushstring(L, err);
            return 1;
        }
        const char* err = hs.p5_host.drain_debug_trace_batch_bytes(raw, uint32_t(count));
        if (err)
            lua_pushstring(L, err);
        else
            lua_pushnil(L);
        return 1;
    };
    auto stage_debug_causal_trace = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        (void)stage_extract_slot(L, 1);
        int max_hops = luaL_checkinteger(L, 2);
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &len));
        const uint32_t avail = uint32_t(len / sizeof(DebugTraceCmd32));
        const uint32_t n = (max_hops > 0 && uint32_t(max_hops) < avail) ? uint32_t(max_hops) : avail;
        const uint32_t copied = n > Pillar5BatchHost::kNumDebug ? Pillar5BatchHost::kNumDebug : n;
        if (copied > 0)
            std::memcpy(out, host_state(L).p5_host.trace_ring, size_t(copied) * sizeof(DebugTraceCmd32));
        lua_pushunsigned(L, copied);
        return 1;
    };
    auto stage_debug_causal_mark = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        DebugTraceCmd32 cmd{};
        cmd.op = 6u;
        cmd.id_or_fmt = luaL_checkunsigned(L, 1);
        cmd.a0_bits = stage_extract_slot(L, 2);
        cmd.a1_bits = static_cast<uint32_t>(luaL_checkinteger(L, 3));
        (void)hs.p5_host.step_debug_trace_lane(cmd);
        return 0;
    };
    auto stage_debug_digest_diff = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        uint32_t t_lo = luaL_checkunsigned(L, 1);
        (void)luaL_checkunsigned(L, 2);
        lua_pushboolean(L, 0);
        lua_pushunsigned(L, t_lo);
        lua_pushunsigned(L, 0u);
        lua_pushunsigned(L, 0u);
        return 4;
    };
    auto stage_debug_flight_crumb = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        DebugTraceCmd32 cmd{};
        cmd.op = 5u;
        cmd.id_or_fmt = luaL_checkunsigned(L, 1);
        cmd.a0_bits = luaL_optunsigned(L, 2, 0u);
        cmd.a1_bits = luaL_optunsigned(L, 3, 0u);
        (void)hs.p5_host.step_debug_trace_lane(cmd);
        return 0;
    };
    auto stage_debug_srepro = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        (void)luaL_checkstring(L, 1);
        lua_pushnil(L);
        return 1;
    };
    auto stage_debug_mcp_emit = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        DebugTraceCmd32 cmd{};
        cmd.op = 7u;
        cmd.id_or_fmt = luaL_checkunsigned(L, 1);
        cmd.a0_bits = luaL_checkunsigned(L, 2);
        (void)hs.p5_host.step_debug_trace_lane(cmd);
        return 0;
    };
    auto stage_debug_mcp_ccs = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        uint32_t mask = luaL_checkunsigned(L, 1);
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &len));
        int max_b = luaL_checkinteger(L, 3);
        if (max_b < 0 || size_t(max_b) > len)
            luaL_error(L, "Stage.debug.mcp_query_ccs_buf buffer too small");
        uint32_t w = (max_b >= 16) ? 16u : uint32_t(max_b);
        if (w >= 16u)
        {
            uint64_t dig = hs.p5_host.state_digest();
            std::memcpy(out, &mask, 4);
            std::memcpy(out + 4, &hs.p5_host.trace_head, 4);
            std::memcpy(out + 8, &dig, 8);
        }
        lua_pushunsigned(L, w);
        return 1;
    };
    auto stage_debug_mcp_diff = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        size_t plen = 0, olen = 0;
        (void)luaL_checkbuffer(L, 1, &plen);
        const int pcnt = whole_arg(L, 2);
        const int ticks = luaL_checkinteger(L, 3);
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 4, &olen));
        if (pcnt < 0 || pcnt > 1024 || size_t(pcnt) * sizeof(StudioPatchCmd32) > plen || ticks < 1 || ticks > 600 || olen < 64)
        {
            lua_pushunsigned(L, 0u);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        // SpeculativeDiffReceipt64: sandbox_digest u64 @0, base_digest u64 @8, perf_delta_ns i64 @16,
        // mem_delta_b i64 @24, then u32 state_diffs @32, a11y_faults @36, flash_faults @40, focus_traps @44,
        // audio_clips @48, first_blame_edge @52, sarif_count @56, rollback_clean @60. The runner runs no
        // sandbox copy: it reports two equal digests, no difference and a clean rollback.
        const uint64_t dig = host_state(L).p5_host.state_digest();
        const uint32_t clean = 1u;
        std::memset(out, 0, 64);
        std::memcpy(out, &dig, 8);
        std::memcpy(out + 8, &dig, 8);
        std::memcpy(out + 60, &clean, 4);
        lua_pushunsigned(L, 64u);
        lua_pushnil(L);
        return 2;
    };
    (void)require_dev_mode;
    (void)validate_map_pins;
    auto stage_debug_draw_batch = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        size_t len = 0;
        (void)luaL_checkbuffer(L, 1, &len);
        const int count = whole_arg(L, 2);
        if (const char* err = batch_size_error(count, len, sizeof(DebugTraceCmd32), 1024))
        {
            lua_pushstring(L, err);
            return 1;
        }
        hs.stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto stage_debug_draw_geom = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.debug");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto stage_debug_draw_polyline = [](lua_State* L) -> int { // points of three f32
        require_grant(L, kGrantStageDebug, "Stage.debug");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.debug is stripped when Stage.IS_DEV == false");
        size_t len = 0;
        (void)luaL_checkbuffer(L, 1, &len);
        luaL_argcheck(L, size_t(row_count_arg(L, 2, 1024)) * 12u <= len, 2, "polyline buffer too small");
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    lua_createtable(L, 0, 26);
    lua_pushinteger(L, int(sizeof(DebugTraceCmd32))); lua_setfield(L, -2, "DEBUG_TRACE_STRIDE");
    lua_pushcfunction(L, stage_debug_causal_mark, "causal_mark_event");         lua_setfield(L, -2, "causal_mark_event");
    lua_pushcfunction(L, stage_debug_causal_trace, "causal_trace_buf");         lua_setfield(L, -2, "causal_trace_buf");
    lua_pushcfunction(L, stage_debug_digest_diff, "digest_diff_fast");          lua_setfield(L, -2, "digest_diff_fast");
    lua_pushcfunction(L, stage_debug_draw_batch, "draw_batch");                 lua_setfield(L, -2, "draw_batch");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_box");                    lua_setfield(L, -2, "draw_box");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_capsule");                lua_setfield(L, -2, "draw_capsule");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_frustum");                lua_setfield(L, -2, "draw_frustum");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_line");                   lua_setfield(L, -2, "draw_line");
    lua_pushcfunction(L, stage_debug_draw_living, "draw_living_batch");         lua_setfield(L, -2, "draw_living_batch");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_nav_path");               lua_setfield(L, -2, "draw_nav_path");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_physics_body");           lua_setfield(L, -2, "draw_physics_body");
    lua_pushcfunction(L, stage_debug_draw_polyline, "draw_polyline_buf");           lua_setfield(L, -2, "draw_polyline_buf");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_ray");                    lua_setfield(L, -2, "draw_ray");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_sphere");                 lua_setfield(L, -2, "draw_sphere");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_text");                   lua_setfield(L, -2, "draw_text");
    lua_pushcfunction(L, stage_debug_draw_geom, "draw_text_id");                lua_setfield(L, -2, "draw_text_id");
    lua_pushcfunction(L, stage_debug_flight_crumb, "flight_crumb_id");          lua_setfield(L, -2, "flight_crumb_id");
    lua_pushcfunction(L, stage_debug_draw_geom, "log");                         lua_setfield(L, -2, "log");
    lua_pushcfunction(L, stage_debug_mcp_emit, "mcp_emit_event");               lua_setfield(L, -2, "mcp_emit_event");
    lua_pushcfunction(L, stage_debug_mcp_ccs, "mcp_query_ccs_buf");             lua_setfield(L, -2, "mcp_query_ccs_buf");
    lua_pushcfunction(L, stage_debug_mcp_diff, "mcp_speculative_diff");         lua_setfield(L, -2, "mcp_speculative_diff");
    lua_pushcfunction(L, stage_debug_pack_trace, "pack_trace_cmd");             lua_setfield(L, -2, "pack_trace_cmd");
    lua_pushcfunction(L, stage_debug_srepro, "request_srepro_capture");         lua_setfield(L, -2, "request_srepro_capture");
    lua_pushcfunction(L, stage_debug_set_overlay, "set_living_world_overlay");  lua_setfield(L, -2, "set_living_world_overlay");
    lua_pushcfunction(L, stage_debug_draw_geom, "set_physics_overlay");         lua_setfield(L, -2, "set_physics_overlay");
    lua_pushcfunction(L, stage_debug_submit_trace, "submit_trace_batch");       lua_setfield(L, -2, "submit_trace_batch");
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, "debug");

    auto stage_map_submit_pins = [](lua_State* L) -> int {
        require_grant(L, kGrantStageMap, "Stage.map");
        auto& hs = host_state(L);
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        const char* err = batch_size_error(count, len, sizeof(MapPinCmd32), 1024);
        if (!err)
            err = LivingWorldBatchHost::map_pins_error(raw, uint32_t(count));
        if (err)
        {
            lua_pushstring(L, err);
            return 1;
        }
        hs.lw_host.map_pins_count += uint32_t(count);
        hs.stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto stage_map_set_territory = [](lua_State* L) -> int {
        require_grant(L, kGrantStageMap, "Stage.map");
        auto& hs = host_state(L);
        size_t len = 0;
        (void)luaL_checkbuffer(L, 1, &len);
        int count = row_count_arg(L, 2, 256);
        if (size_t(count) * 4u > len)
            luaL_error(L, "Stage.map.set_territory_overlay buffer too small");
        hs.lw_host.territory_districts = uint32_t(count);
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    lua_createtable(L, 0, 3);
    lua_pushinteger(L, int(sizeof(MapPinCmd32))); lua_setfield(L, -2, "MAP_PIN_STRIDE");
    lua_pushcfunction(L, stage_map_set_territory, "set_territory_overlay"); lua_setfield(L, -2, "set_territory_overlay");
    lua_pushcfunction(L, stage_map_submit_pins, "submit_pins_batch");       lua_setfield(L, -2, "submit_pins_batch");
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, "map");

    auto stage_profiler_ws = [](lua_State* L) -> int {
        require_grant(L, kGrantStageProfiler, "Stage.profiler");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.profiler.worldsim_stats_fast is stripped when Stage.IS_DEV == false");
        lua_pushunsigned(L, LivingWorldBatchHost::kNumCitizens);
        lua_pushunsigned(L, 9500u); // budget bps
        lua_pushunsigned(L, uint32_t(hs.lw_host.cmds_processed));
        lua_pushunsigned(L, uint32_t(hs.lw_host.cmds_rejected));
        lua_pushunsigned(L, uint32_t(hs.lw_host.batch_calls));
        return 5;
    };
    auto stage_profiler_counter_id = [](lua_State* L) -> int {
        require_grant(L, kGrantStageProfiler, "Stage.profiler");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.profiler.counter_id is stripped when Stage.IS_DEV == false");
        uint32_t cid = luaL_checkunsigned(L, 1);
        float val = canon_f32(static_cast<float>(luaL_checknumber(L, 2)));
        hs.p5_host.counters[cid & 15u] = val;
        return 0;
    };
    auto stage_profiler_frame_budget = [](lua_State* L) -> int {
        require_grant(L, kGrantStageProfiler, "Stage.profiler");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.profiler is stripped when Stage.IS_DEV == false");
        lua_pushnumber(L, 420.0);
        lua_pushnumber(L, 1500.0);
        lua_pushnumber(L, 96.0);
        lua_pushnumber(L, 12.0);
        return 4;
    };
    auto stage_profiler_vm_stats = [](lua_State* L) -> int {
        require_grant(L, kGrantStageProfiler, "Stage.profiler");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.profiler is stripped when Stage.IS_DEV == false");
        lua_pushnumber(L, double(hs.slab ? hs.slab->live_bytes : 0));
        lua_pushnumber(L, double(hs.slab ? hs.slab->hook_onallocate_events : 0));
        lua_pushnumber(L, double(hs.p5_host.batch_calls));
        lua_pushnumber(L, double(hs.p5_host.cmds_processed));
        return 4;
    };
    auto stage_profiler_rg_stats = [](lua_State* L) -> int {
        require_grant(L, kGrantStageProfiler, "Stage.profiler");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.profiler is stripped when Stage.IS_DEV == false");
        lua_pushnumber(L, 5400.0);
        lua_pushnumber(L, 18.0);
        lua_pushnumber(L, 420.0);
        lua_pushnumber(L, 256.0);
        lua_pushnumber(L, 12.0);
        return 5;
    };
    auto stage_profiler_job_stats = [](lua_State* L) -> int {
        require_grant(L, kGrantStageProfiler, "Stage.profiler");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.profiler is stripped when Stage.IS_DEV == false");
        lua_pushunsigned(L, uint32_t(hs.jobs_host.l4_job_calls));
        lua_pushunsigned(L, uint32_t(hs.jobs_host.l5_job_calls));
        lua_pushunsigned(L, 0u);
        lua_pushunsigned(L, 0u);
        return 4;
    };
    auto stage_profiler_au_stats = [](lua_State* L) -> int {
        require_grant(L, kGrantStageProfiler, "Stage.profiler");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.profiler is stripped when Stage.IS_DEV == false");
        lua_pushnumber(L, 14.0);
        lua_pushnumber(L, 38.0);
        lua_pushnumber(L, double(Pillar5BatchHost::kNumAudio));
        lua_pushnumber(L, double(Pillar5BatchHost::kNumUi));
        return 4;
    };
    static const luaL_Reg kStageProfiler[] = {
        {"audio_ui_stats_fast", stage_profiler_au_stats},
        {"counter_id", stage_profiler_counter_id},
        {"frame_budget_fast", stage_profiler_frame_budget},
        {"job_fuel_stats_fast", stage_profiler_job_stats},
        {"render_graph_stats_fast", stage_profiler_rg_stats},
        {"vm_stats_fast", stage_profiler_vm_stats},
        {"worldsim_stats_fast", stage_profiler_ws},
        {nullptr, nullptr},
    };
    push_subtable(L, "profiler", kStageProfiler);

    // --- Stage.ui (v5.6 Pillar 05) ---
    auto stage_ui_pack_patch = [](lua_State* L) -> int {
        require_grant(L, kGrantStageUi, "Stage.ui");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(UiPatchCmd32) > len)
            luaL_error(L, "Stage.ui.pack_patch_cmd index out of bounds");
        const double px = luaL_checknumber(L, 5);
        const double py = luaL_checknumber(L, 6);
        const double pw = luaL_checknumber(L, 7);
        const double ph = luaL_checknumber(L, 8);
        if (!std::isfinite(px) || !std::isfinite(py) || !std::isfinite(pw) || !std::isfinite(ph))
            luaL_error(L, "Stage.ui.pack_patch_cmd non-finite rect argument");
        UiPatchCmd32 cmd{};
        cmd.widget_id = luaL_checkunsigned(L, 3);
        cmd.op = static_cast<uint16_t>(luaL_checkinteger(L, 4) & 0xFFFF);
        cmd.x_q13_2 = clamp_q13_2_i32(px);
        cmd.y_q13_2 = clamp_q13_2_i32(py);
        cmd.w_q13_2 = clamp_q13_2_i32(pw);
        cmd.h_q13_2 = clamp_q13_2_i32(ph);
        float v0 = canon_f32(static_cast<float>(luaL_optnumber(L, 9, 0.0)));
        std::memcpy(&cmd.val0_bits, &v0, 4);
        cmd.val1_u32 = luaL_optunsigned(L, 10, 0u);
        cmd.flags = static_cast<uint16_t>(luaL_optunsigned(L, 11, 0u) & 0xFFFFu);
        std::memcpy(raw + size_t(idx) * sizeof(UiPatchCmd32), &cmd, sizeof(cmd));
        return 0;
    };
    auto stage_ui_submit_patch = [](lua_State* L) -> int {
        require_grant(L, kGrantStageUi, "Stage.ui");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        const char* err = batch_size_error(count, len, sizeof(UiPatchCmd32), 1024);
        if (!err)
            err = host_state(L).p5_host.drain_ui_patch_batch_bytes(raw, uint32_t(count));
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto stage_ui_pack_spring = [](lua_State* L) -> int {
        require_grant(L, kGrantStageUi, "Stage.ui");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(UiSpringCmd32) > len)
            luaL_error(L, "Stage.ui.pack_spring_cmd index out of bounds");
        UiSpringCmd32 cmd{};
        cmd.widget_id = luaL_checkunsigned(L, 3);
        cmd.prop_id = static_cast<uint16_t>(luaL_checkinteger(L, 4) & 0xFFFF);
        cmd.target = canon_f32(static_cast<float>(luaL_checknumber(L, 5)));
        cmd.vel_impulse = canon_f32(static_cast<float>(luaL_checknumber(L, 6)));
        cmd.stiffness = canon_f32(static_cast<float>(luaL_checknumber(L, 7)));
        cmd.damping = canon_f32(static_cast<float>(luaL_checknumber(L, 8)));
        cmd.mass = 1.0f;
        cmd.flags = static_cast<uint16_t>(luaL_optunsigned(L, 9, 2u) & 0xFFFFu);
        cmd.preset_id = 0u;
        std::memcpy(raw + size_t(idx) * sizeof(UiSpringCmd32), &cmd, sizeof(cmd));
        return 0;
    };
    auto stage_ui_submit_spring = [](lua_State* L) -> int {
        require_grant(L, kGrantStageUi, "Stage.ui");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        auto& hs = host_state(L);
        const char* err = batch_size_error(count, len, sizeof(UiSpringCmd32), 1024);
        if (!err)
            err = hs.p5_host.drain_ui_spring_batch_bytes(raw, uint32_t(count));
        if (hs.p5_host.st8_strobe_ratchet)
            hs.sync_st8_after(hs.stage_ring.st8);
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto stage_ui_hud_layout = [](lua_State* L) -> int {
        require_grant(L, kGrantStageUi, "Stage.ui");
        uint32_t wid = luaL_checkunsigned(L, 1) & (Pillar5BatchHost::kNumUi - 1u);
        const UiWidgetState& w = host_state(L).p5_host.ui[wid];
        lua_pushnumber(L, double(w.x_q13_2) * 0.25);
        lua_pushnumber(L, double(w.y_q13_2) * 0.25);
        lua_pushnumber(L, double(w.w_q13_2) * 0.25);
        lua_pushnumber(L, double(w.h_q13_2) * 0.25);
        lua_pushnumber(L, 1.0);
        lua_pushnumber(L, canon_f64(double(w.pos)));
        return 6;
    };
    auto stage_ui_theme_metrics = [](lua_State* L) -> int {
        require_grant(L, kGrantStageUi, "Stage.ui");
        lua_pushnumber(L, 203.0);
        lua_pushnumber(L, 1.0);
        lua_pushnumber(L, 1.0);
        lua_pushnumber(L, 0.0);
        return 4;
    };
    auto stage_ui_ime_state = [](lua_State* L) -> int {
        require_grant(L, kGrantStageUi, "Stage.ui");
        lua_pushboolean(L, 0);
        lua_pushnumber(L, 0.0);
        lua_pushnumber(L, 0.0);
        lua_pushnumber(L, 0.0);
        lua_pushnumber(L, 0.0);
        return 5;
    };
    auto stage_ui_noop = [](lua_State* L) -> int {
        require_grant(L, kGrantStageUi, "Stage.ui");
        ++host_state(L).p5_host.cmds_processed;
        return 0;
    };
    auto stage_ui_focus_widget = [](lua_State* L) -> int {
        require_grant(L, kGrantStageUi, "Stage.ui");
        (void)luaL_checkstring(L, 1);
        ++host_state(L).p5_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    lua_createtable(L, 0, 27);
    lua_pushinteger(L, int(sizeof(UiPatchCmd32)));  lua_setfield(L, -2, "UI_PATCH_STRIDE");
    lua_pushinteger(L, int(sizeof(UiSpringCmd32))); lua_setfield(L, -2, "UI_SPRING_STRIDE");
    lua_pushinteger(L, UI_OP_RECT);        lua_setfield(L, -2, "UI_OP_RECT");
    lua_pushinteger(L, UI_OP_OPACITY);     lua_setfield(L, -2, "UI_OP_OPACITY");
    lua_pushinteger(L, UI_OP_SCALE);       lua_setfield(L, -2, "UI_OP_SCALE");
    lua_pushinteger(L, UI_OP_ROT);         lua_setfield(L, -2, "UI_OP_ROT");
    lua_pushinteger(L, UI_OP_TEXT_ID);     lua_setfield(L, -2, "UI_OP_TEXT_ID");
    lua_pushinteger(L, UI_OP_COLOR);       lua_setfield(L, -2, "UI_OP_COLOR");
    lua_pushinteger(L, UI_OP_VISIBLE);     lua_setfield(L, -2, "UI_OP_VISIBLE");
    lua_pushinteger(L, UI_OP_ANCHOR_PILL); lua_setfield(L, -2, "UI_OP_ANCHOR_PILL");
    lua_pushcfunction(L, stage_ui_focus_widget, "focus_widget");         lua_setfield(L, -2, "focus_widget");
    lua_pushcfunction(L, stage_ui_hud_layout, "hud_layout_fast");        lua_setfield(L, -2, "hud_layout_fast");
    lua_pushcfunction(L, stage_ui_ime_state, "ime_state_fast");          lua_setfield(L, -2, "ime_state_fast");
    lua_pushcfunction(L, stage_ui_pack_patch, "pack_patch_cmd");         lua_setfield(L, -2, "pack_patch_cmd");
    lua_pushcfunction(L, stage_ui_pack_spring, "pack_spring_cmd");       lua_setfield(L, -2, "pack_spring_cmd");
    lua_pushcfunction(L, stage_ui_noop, "set_conlang_fluency");          lua_setfield(L, -2, "set_conlang_fluency");
    lua_pushcfunction(L, stage_ui_noop, "set_diegetic_dissolve");        lua_setfield(L, -2, "set_diegetic_dissolve");
    lua_pushcfunction(L, stage_ui_noop, "set_ime_rect");                 lua_setfield(L, -2, "set_ime_rect");
    lua_pushcfunction(L, stage_ui_noop, "set_layout_isolated");          lua_setfield(L, -2, "set_layout_isolated");
    lua_pushcfunction(L, stage_ui_noop, "set_paper_white_nits");         lua_setfield(L, -2, "set_paper_white_nits");
    lua_pushcfunction(L, stage_ui_noop, "set_theme_lens");               lua_setfield(L, -2, "set_theme_lens");
    lua_pushcfunction(L, stage_ui_noop, "show_caption_id");              lua_setfield(L, -2, "show_caption_id");
    lua_pushcfunction(L, stage_ui_noop, "show_toast_id");                lua_setfield(L, -2, "show_toast_id");
    lua_pushcfunction(L, stage_ui_submit_patch, "submit_patch_batch");   lua_setfield(L, -2, "submit_patch_batch");
    lua_pushcfunction(L, stage_ui_submit_spring, "submit_spring_batch"); lua_setfield(L, -2, "submit_spring_batch");
    lua_pushcfunction(L, stage_ui_theme_metrics, "theme_metrics_fast");  lua_setfield(L, -2, "theme_metrics_fast");
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, "ui");

    // --- Stage.input (v5.6 local-only haptic/trigger + SO6 foreign-slot rejection) ---
    // Seal #2 covers every haptic call (D35 "Local haptics"). Leaves the error on the stack when it refuses.
    static const auto stage_haptics_sealed = [](lua_State* L) -> bool {
        auto& hs = host_state(L);
        if (!hs.haptics_sealed)
            return false;
        ++hs.p5_host.cmds_rejected;
        lua_pushliteral(L, "so6_denied");
        return true;
    };
    auto stage_input_play_local_haptic = [](lua_State* L) -> int {
        require_grant(L, kGrantStageInput, "Stage.input");
        size_t len = 0;
        (void)luaL_checkbuffer(L, 1, &len);
        if (stage_haptics_sealed(L))
            return 1;
        if (len == 0)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        ++host_state(L).p5_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    // Arguments idx.. = HapticSide, TriggerEffectMode, start_pos and force.
    static const auto trigger_effect_ok = [](lua_State* L, int idx) -> bool {
        const char* side = check_name(L, idx);
        const char* mode = check_name(L, idx + 1);
        const double start_pos = luaL_checknumber(L, idx + 2);
        const double force = luaL_checknumber(L, idx + 3);
        bool side_ok = false, mode_ok = false;
        for (const char* name : {"left", "right", "both"})
            side_ok = side_ok || std::strcmp(side, name) == 0;
        for (const char* name : {"off", "feedback", "weapon", "vibration"})
            mode_ok = mode_ok || std::strcmp(mode, name) == 0;
        return side_ok && mode_ok && start_pos >= 0.0 && start_pos <= 1.0 && force >= 0.0 && force <= 1.0; // NaN fails
    };
    auto stage_input_set_local_trigger = [](lua_State* L) -> int {
        require_grant(L, kGrantStageInput, "Stage.input");
        const bool ok = trigger_effect_ok(L, 1);
        if (stage_haptics_sealed(L))
            return 1;
        if (!ok)
        {
            ++host_state(L).p5_host.cmds_rejected;
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        ++host_state(L).p5_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto stage_input_play_haptic_legacy = [](lua_State* L) -> int {
        require_grant(L, kGrantStageInput, "Stage.input");
        auto& hs = host_state(L);
        uint32_t slot = luaL_checkunsigned(L, 1);
        size_t len = 0;
        (void)luaL_checkbuffer(L, 2, &len);
        if (stage_haptics_sealed(L))
            return 1;
        if (slot != hs.p5_host.local_slot_id)
        {
            ++hs.p5_host.cmds_rejected;
            lua_pushliteral(L, "so6_denied");
            return 1;
        }
        ++hs.p5_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto stage_input_set_trigger_legacy = [](lua_State* L) -> int {
        require_grant(L, kGrantStageInput, "Stage.input");
        auto& hs = host_state(L);
        uint32_t slot = luaL_checkunsigned(L, 1);
        const bool ok = trigger_effect_ok(L, 2);
        if (stage_haptics_sealed(L))
            return 1;
        if (slot != hs.p5_host.local_slot_id || !ok)
        {
            ++hs.p5_host.cmds_rejected;
            lua_pushstring(L, slot != hs.p5_host.local_slot_id ? "so6_denied" : "invalid_arg");
            return 1;
        }
        ++hs.p5_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    static const luaL_Reg kStageInput[] = {
        {"play_haptic_curve", stage_input_play_haptic_legacy},
        {"play_local_haptic_curve", stage_input_play_local_haptic},
        {"set_local_trigger_effect", stage_input_set_local_trigger},
        {"set_trigger_effect", stage_input_set_trigger_legacy},
        {nullptr, nullptr},
    };
    push_subtable(L, "input", kStageInput);

    // --- Stage.audio & Stage.foley (v5.6 Pillar 05) ---
    auto stage_audio_pack_cmd = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(AudioCmd32) > len)
            luaL_error(L, "Stage.audio.pack_cmd index out of bounds");
        AudioCmd32 cmd{};
        cmd.op = static_cast<uint16_t>(luaL_checkinteger(L, 3) & 0xFFFF);
        cmd.asset_or_bus_id = luaL_checkunsigned(L, 4);
        if (!lua_isnoneornil(L, 5))
        {
            if (lua_type(L, 5) == LUA_TNUMBER)
                cmd.handle_or_ent_h64 = pack_handle64(luaL_checkunsigned(L, 5), 1u, KIND_AUDIO);
            else
                cmd.handle_or_ent_h64 = check_handle64_any(L, 5, "Stage.audio.pack_cmd");
        }
        if (lua_isvector(L, 6))
        {
            const float* p = lua_tovector(L, 6);
            cmd.px = canon_f32(p[0]);
            cmd.py = canon_f32(p[1]);
            cmd.pz = canon_f32(p[2]);
        }
        cmd.param_f32 = canon_f32(static_cast<float>(luaL_optnumber(L, 7, 1.0)));
        cmd.flags = static_cast<uint16_t>(luaL_optunsigned(L, 8, 0u) & 0xFFFFu);
        std::memcpy(raw + size_t(idx) * sizeof(AudioCmd32), &cmd, sizeof(cmd));
        return 0;
    };
    auto stage_audio_submit = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        const char* err = batch_size_error(count, len, sizeof(AudioCmd32), 1024);
        if (!err)
            err = host_state(L).p5_host.drain_audio_batch_bytes(raw, uint32_t(count));
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    // The older name of submit_batch. Its list of codes has no batch_overflow.
    auto stage_audio_batch_post = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int count = whole_arg(L, 2);
        if (count < 0 || count > 1024 || size_t(count) * sizeof(AudioCmd32) > len)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        const char* err = host_state(L).p5_host.drain_audio_batch_bytes(raw, uint32_t(count));
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto stage_audio_pack_rtpc = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(AudioRtpcCmd16) > len)
            luaL_error(L, "Stage.audio.pack_rtpc index out of bounds");
        AudioRtpcCmd16 cmd{};
        cmd.rtpc_id = luaL_checkunsigned(L, 3);
        cmd.target_or_bus_id = luaL_checkunsigned(L, 4);
        cmd.value_f32 = canon_f32(static_cast<float>(luaL_checknumber(L, 5)));
        cmd.slew_ms = static_cast<uint16_t>(luaL_optunsigned(L, 6, 0u) & 0xFFFFu);
        cmd.flags = 0u;
        std::memcpy(raw + size_t(idx) * sizeof(AudioRtpcCmd16), &cmd, sizeof(cmd));
        return 0;
    };
    auto stage_audio_submit_rtpc = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        const char* err = batch_size_error(count, len, sizeof(AudioRtpcCmd16), 1024);
        if (!err)
            err = host_state(L).p5_host.drain_rtpc_batch_bytes(raw, uint32_t(count));
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto stage_audio_beat_fast = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        lua_pushnumber(L, 120.0);
        lua_pushnumber(L, 1.0);
        lua_pushnumber(L, 1.0);
        lua_pushnumber(L, 0.25);
        lua_pushnumber(L, 42.0);
        lua_pushnumber(L, 4800.0);
        return 6;
    };
    auto stage_audio_mixer_stats = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        lua_pushunsigned(L, Pillar5BatchHost::kNumAudio);
        lua_pushunsigned(L, 128u);
        lua_pushnumber(L, -14.0);
        lua_pushnumber(L, 0.35);
        lua_pushunsigned(L, 0u);
        return 5;
    };
    auto stage_audio_post_handle = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        auto& hs = host_state(L);
        (void)luaL_checkstring(L, 1);
        push_resource_handle(L, hs.p5_host.mint_voice());
        return 1;
    };
    auto stage_audio_spawn_patch = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        auto& hs = host_state(L);
        (void)luaL_checkstring(L, 1);
        push_handle64_kind(L, TAG_RESOURCE, hs.next_stage_handle_id++, 1u, KIND_SOUND_PATCH);
        return 1;
    };
    // Stops a post_event voice or a sound patch. A handle that is no longer live is ignored.
    auto stage_audio_stop_voice = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        const uint8_t kind = handle64_kind(check_handle64_any(L, 1, "Stage.audio.stop_voice"));
        if (kind != KIND_AUDIO && kind != KIND_SOUND_PATCH)
            luaL_error(L, "Stage.audio.stop_voice expects an AudioHandle or a SoundPatchHandle");
        check_opt_finite(L, 2);
        ++host_state(L).p5_host.cmds_processed;
        return 0;
    };
    auto stage_audio_noop = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        ++host_state(L).p5_host.cmds_processed;
        return 0;
    };
    auto stage_audio_ok_nil = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAudio, "Stage.audio");
        ++host_state(L).p5_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    lua_createtable(L, 0, 28);
    lua_pushinteger(L, int(sizeof(AudioCmd32)));     lua_setfield(L, -2, "AUDIO_CMD_STRIDE");
    lua_pushinteger(L, int(sizeof(AudioRtpcCmd16))); lua_setfield(L, -2, "AUDIO_RTPC_STRIDE");
    lua_pushinteger(L, AUD_OP_POST);          lua_setfield(L, -2, "AUD_OP_POST");
    lua_pushinteger(L, AUD_OP_STOP);          lua_setfield(L, -2, "AUD_OP_STOP");
    lua_pushinteger(L, AUD_OP_POS_VEL);       lua_setfield(L, -2, "AUD_OP_POS_VEL");
    lua_pushinteger(L, AUD_OP_BUS_GAIN);      lua_setfield(L, -2, "AUD_OP_BUS_GAIN");
    lua_pushinteger(L, AUD_OP_STEM_GAIN);     lua_setfield(L, -2, "AUD_OP_STEM_GAIN");
    lua_pushinteger(L, AUD_OP_DUCK);          lua_setfield(L, -2, "AUD_OP_DUCK");
    lua_pushinteger(L, AUD_OP_PORTAL_OCCL);   lua_setfield(L, -2, "AUD_OP_PORTAL_OCCL");
    lua_pushinteger(L, AUD_OP_PATCH_PARAM);   lua_setfield(L, -2, "AUD_OP_PATCH_PARAM");
    lua_pushinteger(L, AUD_OP_QUANT_CUE);     lua_setfield(L, -2, "AUD_OP_QUANT_CUE");
    lua_pushinteger(L, AUD_OP_FOLEY_TRIGGER); lua_setfield(L, -2, "AUD_OP_FOLEY_TRIGGER");
    lua_pushcfunction(L, stage_audio_batch_post, "batch_post");                   lua_setfield(L, -2, "batch_post");
    lua_pushcfunction(L, stage_audio_beat_fast, "beat_info_fast");            lua_setfield(L, -2, "beat_info_fast");
    lua_pushcfunction(L, stage_audio_mixer_stats, "mixer_stats_fast");        lua_setfield(L, -2, "mixer_stats_fast");
    lua_pushcfunction(L, stage_audio_pack_cmd, "pack_cmd");                   lua_setfield(L, -2, "pack_cmd");
    lua_pushcfunction(L, stage_audio_pack_rtpc, "pack_rtpc");                 lua_setfield(L, -2, "pack_rtpc");
    lua_pushcfunction(L, stage_audio_post_handle, "post_event_handle");       lua_setfield(L, -2, "post_event_handle");
    lua_pushcfunction(L, stage_audio_ok_nil, "quantize_cue");                 lua_setfield(L, -2, "quantize_cue");
    lua_pushcfunction(L, stage_audio_noop, "set_drc_profile");                lua_setfield(L, -2, "set_drc_profile");
    lua_pushcfunction(L, stage_audio_noop, "set_listener_hrtf");              lua_setfield(L, -2, "set_listener_hrtf");
    lua_pushcfunction(L, stage_audio_noop, "set_portal_occlusion");           lua_setfield(L, -2, "set_portal_occlusion");
    lua_pushcfunction(L, stage_audio_ok_nil, "set_sound_patch_param");        lua_setfield(L, -2, "set_sound_patch_param");
    lua_pushcfunction(L, stage_audio_spawn_patch, "spawn_sound_patch");       lua_setfield(L, -2, "spawn_sound_patch");
    lua_pushcfunction(L, stage_audio_stop_voice, "stop_voice");                     lua_setfield(L, -2, "stop_voice");
    lua_pushcfunction(L, stage_audio_submit, "submit_batch");                 lua_setfield(L, -2, "submit_batch");
    lua_pushcfunction(L, stage_audio_submit_rtpc, "submit_rtpc_batch");       lua_setfield(L, -2, "submit_rtpc_batch");
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, "audio");

    auto stage_foley_submit = [](lua_State* L) -> int {
        require_grant(L, kGrantStageFoley, "Stage.foley");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        const char* err = batch_size_error(count, len, sizeof(AudioCmd32), 1024);
        for (int i = 0; !err && i < count; ++i)
        {
            AudioCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(cmd), sizeof(cmd));
            if (cmd.op != AUD_OP_FOLEY_TRIGGER)
                err = "invalid_arg";
        }
        if (!err)
            err = host_state(L).p5_host.drain_audio_batch_bytes(raw, uint32_t(count));
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto stage_foley_contact_count = [](lua_State* L) -> int {
        require_grant(L, kGrantStageEvents | kGrantStageSimRead | kGrantStageFoley, "Stage.foley");
        lua_pushunsigned(L, check_control_contacts(L));
        return 1;
    };
    auto stage_foley_contact_at = [](lua_State* L) -> int {
        require_grant(L, kGrantStageEvents | kGrantStageSimRead | kGrantStageFoley, "Stage.foley");
        const uint32_t contacts = check_control_contacts(L);
        const int ordinal = luaL_checkinteger(L, 3);
        luaL_argcheck(L, ordinal >= 1 && uint32_t(ordinal) <= contacts, 3, "contact ordinal out of range");
        lua_pushliteral(L, "stone");
        lua_pushliteral(L, "leather");
        lua_pushliteral(L, "footstep");
        lua_pushnumber(L, 12.5);
        return 4;
    };
    static const luaL_Reg kStageFoley[] = {
        {"contact_at_fast", stage_foley_contact_at},
        {"contact_count_fast", stage_foley_contact_count},
        {"submit_batch", stage_foley_submit},
        {nullptr, nullptr},
    };
    push_subtable(L, "foley", kStageFoley);

    // --- Stage.loc (v5.6 Pillar 05) ---
    auto stage_loc_resolve = [](lua_State* L) -> int {
        require_grant(L, kGrantStageLoc, "Stage.loc");
        size_t slen = 0;
        const char* s = luaL_checklstring(L, 1, &slen);
        uint32_t h = 2166136261u;
        for (size_t i = 0; i < slen; ++i)
        {
            h ^= static_cast<uint8_t>(s[i]);
            h *= 16777619u;
        }
        lua_pushunsigned(L, (h % 9999u) + 1u);
        return 1;
    };
    auto stage_loc_format_one = [](lua_State* L) -> int {
        require_grant(L, kGrantStageLoc, "Stage.loc");
        uint32_t loc_id = luaL_checkunsigned(L, 1);
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &len));
        int off = luaL_checkinteger(L, 3);
        int cap = luaL_checkinteger(L, 4);
        int32_t a0 = luaL_optinteger(L, 5, 0);
        if (off < 0 || cap < 0 || size_t(off) + size_t(cap) > len)
            luaL_error(L, "Stage.loc.format_id_buf out of bounds");
        uint32_t w = Pillar5BatchHost::format_loc_ascii(loc_id, a0, out + off, uint32_t(cap));
        lua_pushunsigned(L, w);
        return 1;
    };
    auto stage_loc_format_batch = [](lua_State* L) -> int {
        require_grant(L, kGrantStageLoc, "Stage.loc");
        size_t rlen = 0, olen = 0;
        auto* reqs = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
        int count = whole_arg(L, 2);
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &olen));
        if (count < 0 || count > 1024 || size_t(count) * sizeof(LocFormatReq32) > rlen)
            luaL_error(L, "Stage.loc.format_batch_buf buffer too small");
        check_two_buffers(L, count, reqs, out, 3);
        luaL_argcheck(L, Pillar5BatchHost::loc_ranges_ok(reqs, uint32_t(count), olen), 1, "text range outside the buffer or before the end of the last one");
        uint32_t w = host_state(L).p5_host.format_loc_batch_bytes(reqs, uint32_t(count), out, olen);
        lua_pushunsigned(L, w);
        return 1;
    };
    auto stage_loc_active_chain = [](lua_State* L) -> int {
        require_grant(L, kGrantStageLoc, "Stage.loc");
        lua_pushunsigned(L, 0x656E5553u);
        lua_pushunsigned(L, 1u);
        lua_pushunsigned(L, 0u);
        return 3;
    };
    auto stage_loc_plural = [](lua_State* L) -> int {
        require_grant(L, kGrantStageLoc, "Stage.loc");
        double v = luaL_checknumber(L, 1);
        lua_pushstring(L, v == 1.0 ? "one" : "other");
        return 1;
    };
    auto stage_loc_writing = [](lua_State* L) -> int {
        require_grant(L, kGrantStageLoc, "Stage.loc");
        lua_pushliteral(L, "horizontal_tb");
        return 1;
    };
    auto stage_loc_swap_status = [](lua_State* L) -> int {
        require_grant(L, kGrantStageLoc, "Stage.loc");
        lua_pushboolean(L, 0);
        lua_pushunsigned(L, 1u);
        lua_pushunsigned(L, 0u);
        return 3;
    };
    auto stage_loc_request_swap = [](lua_State* L) -> int {
        require_grant(L, kGrantStageLoc, "Stage.loc");
        (void)luaL_checkstring(L, 1);
        lua_pushnil(L);
        return 1;
    };
    auto stage_loc_format_currency = [](lua_State* L) -> int {
        require_grant(L, kGrantStageLoc, "Stage.loc");
        int32_t amount_q16 = luaL_checkinteger(L, 1);
        (void)luaL_checkstring(L, 2);
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &len));
        int off = luaL_checkinteger(L, 4);
        int cap = luaL_checkinteger(L, 5);
        if (off < 0 || cap < 0 || size_t(off) + size_t(cap) > len)
            luaL_error(L, "Stage.loc.format_currency_q16_buf out of bounds");
        int32_t whole = amount_q16 >> 16;
        uint32_t w = Pillar5BatchHost::format_loc_ascii(1u, whole, out + off, uint32_t(cap));
        lua_pushunsigned(L, w);
        return 1;
    };
    lua_createtable(L, 0, 11);
    lua_pushinteger(L, int(sizeof(LocFormatReq32))); lua_setfield(L, -2, "LOC_FORMAT_REQ_STRIDE");
    lua_pushcfunction(L, stage_loc_active_chain, "active_chain_fast");          lua_setfield(L, -2, "active_chain_fast");
    lua_pushcfunction(L, stage_loc_format_batch, "format_batch_buf");           lua_setfield(L, -2, "format_batch_buf");
    lua_pushcfunction(L, stage_loc_format_currency, "format_currency_q16_buf"); lua_setfield(L, -2, "format_currency_q16_buf");
    lua_pushcfunction(L, stage_loc_format_one, "format_id_buf");                lua_setfield(L, -2, "format_id_buf");
    lua_pushcfunction(L, stage_loc_plural, "plural_category");             lua_setfield(L, -2, "plural_category");
    lua_pushcfunction(L, stage_loc_request_swap, "request_locale_swap");   lua_setfield(L, -2, "request_locale_swap");
    lua_pushcfunction(L, stage_loc_resolve, "resolve_id");                 lua_setfield(L, -2, "resolve_id");
    lua_pushcfunction(L, stage_loc_swap_status, "swap_status_fast");       lua_setfield(L, -2, "swap_status_fast");
    lua_pushcfunction(L, stage_loc_writing, "writing_mode");               lua_setfield(L, -2, "writing_mode");
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, "loc");

    // --- Stage.a11y (v5.6 Pillar 05, mounted on Stage.platform bit 17) ---
    auto stage_a11y_pack_node = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(A11yNodeCmd32) > len)
            luaL_error(L, "Stage.a11y.pack_node_cmd index out of bounds");
        const double px = luaL_checknumber(L, 8);
        const double py = luaL_checknumber(L, 9);
        const double pw = luaL_checknumber(L, 10);
        const double ph = luaL_checknumber(L, 11);
        if (!std::isfinite(px) || !std::isfinite(py) || !std::isfinite(pw) || !std::isfinite(ph))
            luaL_error(L, "Stage.a11y.pack_node_cmd non-finite rect argument");
        A11yNodeCmd32 cmd{};
        cmd.node_id = luaL_checkunsigned(L, 3);
        cmd.parent_id = luaL_checkunsigned(L, 4);
        cmd.name_loc_id = luaL_checkunsigned(L, 5);
        cmd.role_u16 = static_cast<uint16_t>(luaL_checkunsigned(L, 6) & 0xFFFFu);
        cmd.state_flags = static_cast<uint16_t>(luaL_checkunsigned(L, 7) & 0xFFFFu);
        cmd.x_q13_2 = clamp_q13_2_i16(px);
        cmd.y_q13_2 = clamp_q13_2_i16(py);
        cmd.w_q13_2 = clamp_q13_2_i16(pw);
        cmd.h_q13_2 = clamp_q13_2_i16(ph);
        cmd.value_f32 = canon_f32(static_cast<float>(luaL_optnumber(L, 12, 0.0)));
        cmd.action_mask = luaL_optunsigned(L, 13, 0u);
        std::memcpy(raw + size_t(idx) * sizeof(A11yNodeCmd32), &cmd, sizeof(cmd));
        return 0;
    };
    auto stage_a11y_submit_nodes = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        const char* err = batch_size_error(count, len, sizeof(A11yNodeCmd32), 1024);
        if (!err)
            err = host_state(L).p5_host.drain_a11y_nodes_batch_bytes(raw, uint32_t(count));
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto stage_a11y_submit_sdh = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        const char* err = batch_size_error(count, len, sizeof(SdhCueCmd32), 1024);
        if (!err)
            err = host_state(L).p5_host.drain_sdh_batch_bytes(raw, uint32_t(count));
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto stage_a11y_speak = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        (void)luaL_checkunsigned(L, 1);
        ++host_state(L).p5_host.tts_spoken;
        lua_pushnil(L);
        return 1;
    };
    auto stage_a11y_flush_tts = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        host_state(L).p5_host.tts_spoken = 0u;
        return 0;
    };
    auto stage_a11y_prefs = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        auto& hs = host_state(L);
        uint64_t f = 0; // A11yFlag bits
        if (hs.p5_host.st8_reduce_motion) f |= 1ULL << 4; // REDUCE_MOTION
        if (hs.st8_guard.strict_latched)  f |= 1ULL << 5; // PHOTOSENSITIVE_SAFE
        push_bitmask64(L, f);
        lua_pushnumber(L, 100.0);
        lua_pushnumber(L, 1.0);
        lua_pushnumber(L, 1.0);
        lua_pushnumber(L, 0.0);
        lua_pushnumber(L, (hs.st8_guard.strict_latched || hs.st8_guard.strobe_clamped || hs.p5_host.st8_strobe_ratchet) ? 1.0 : 0.0);
        return 6;
    };
    auto stage_a11y_strobe = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        auto& hs = host_state(L);
        lua_pushunsigned(L, hs.st8_guard.flashes_in_window);
        lua_pushunsigned(L, hs.st8_guard.max_flashes_per_sec);
        lua_pushboolean(L, (hs.st8_guard.strict_latched || hs.p5_host.st8_strobe_ratchet) ? 1 : 0);
        lua_pushunsigned(L, 0u);
        return 4;
    };
    auto stage_a11y_set_daltonize = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        (void)luaL_checkstring(L, 1);
        (void)luaL_checknumber(L, 2);
        return 0;
    };
    auto stage_a11y_set_comfort = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        if (lua_toboolean(L, 5))
            host_state(L).p5_host.st8_reduce_motion = true;
        return 0;
    };
    auto stage_a11y_remap_conflicts = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform | kGrantStageInput, "Stage.a11y");
        (void)luaL_checkstring(L, 1);
        lua_pushunsigned(L, 0u);
        return 1;
    };
    auto stage_a11y_apply_remap = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform | kGrantStageInput, "Stage.a11y");
        (void)luaL_checkstring(L, 1);
        ++host_state(L).p5_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    lua_createtable(L, 0, 16);
    lua_pushinteger(L, int(sizeof(A11yNodeCmd32))); lua_setfield(L, -2, "A11Y_NODE_STRIDE");
    lua_pushinteger(L, int(sizeof(SdhCueCmd32)));   lua_setfield(L, -2, "SDH_CUE_STRIDE");
    lua_pushcfunction(L, stage_a11y_speak, "announce_loc");                 lua_setfield(L, -2, "announce_loc");
    lua_pushcfunction(L, stage_a11y_apply_remap, "apply_remap_preset");     lua_setfield(L, -2, "apply_remap_preset");
    lua_pushcfunction(L, stage_a11y_flush_tts, "flush_tts");                lua_setfield(L, -2, "flush_tts");
    lua_pushcfunction(L, stage_a11y_pack_node, "pack_node_cmd");            lua_setfield(L, -2, "pack_node_cmd");
    lua_pushcfunction(L, stage_a11y_prefs, "prefs_fast");                   lua_setfield(L, -2, "prefs_fast");
    lua_pushcfunction(L, stage_a11y_remap_conflicts, "remap_conflict_count"); lua_setfield(L, -2, "remap_conflict_count");
    lua_pushcfunction(L, stage_a11y_set_comfort, "set_comfort_sliders"); lua_setfield(L, -2, "set_comfort_sliders");
    lua_pushcfunction(L, stage_a11y_set_daltonize, "set_daltonize");   lua_setfield(L, -2, "set_daltonize");
    lua_pushcfunction(L, stage_a11y_speak, "speak_menu");              lua_setfield(L, -2, "speak_menu");
    lua_pushcfunction(L, stage_a11y_strobe, "strobe_budget_fast");     lua_setfield(L, -2, "strobe_budget_fast");
    lua_pushcfunction(L, stage_a11y_submit_nodes, "submit_nodes_batch"); lua_setfield(L, -2, "submit_nodes_batch");
    lua_pushcfunction(L, stage_a11y_submit_sdh, "submit_sdh_batch");   lua_setfield(L, -2, "submit_sdh_batch");
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, "a11y");

    // --- Stage.studio (v5.6 Pillar 05, mounted on Stage.debug bit 8, IS_DEV-gated!) ---
    auto stage_studio_begin_tx = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        (void)luaL_checkstring(L, 1);
        uint32_t tx_id = ++hs.p5_host.active_tx_id;
        push_handle64_kind(L, TAG_RESOURCE, tx_id, 1u, KIND_STUDIO_TX);
        return 1;
    };
    auto stage_studio_commit_tx = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        (void)stage_extract_slot(L, 1);
        lua_pushnil(L);
        return 1;
    };
    auto stage_studio_abort_tx = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        (void)stage_extract_slot(L, 1);
        return 0;
    };
    auto stage_studio_pack_patch = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(StudioPatchCmd32) > len)
            luaL_error(L, "Stage.studio.pack_field_patch index out of bounds");
        StudioPatchCmd32 cmd{};
        uint32_t lo = luaL_checkunsigned(L, 3);
        uint32_t hi = luaL_checkunsigned(L, 4);
        cmd.prefab_node_id = (uint64_t(hi) << 32) | uint64_t(lo);
        cmd.field_hash_u32 = luaL_checkunsigned(L, 5);
        cmd.patch_op = static_cast<uint16_t>(luaL_checkinteger(L, 6) & 0xFFFF);
        cmd.flags = 0u;
        cmd.p0_f32 = canon_f32(static_cast<float>(luaL_checknumber(L, 7)));
        cmd.p1_f32 = canon_f32(static_cast<float>(luaL_optnumber(L, 8, 0.0)));
        cmd.p2_f32 = canon_f32(static_cast<float>(luaL_optnumber(L, 9, 0.0)));
        cmd.p3_f32 = canon_f32(static_cast<float>(luaL_optnumber(L, 10, 0.0)));
        std::memcpy(raw + size_t(idx) * sizeof(StudioPatchCmd32), &cmd, sizeof(cmd));
        return 0;
    };
    auto stage_studio_submit_patch = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        (void)stage_extract_slot(L, 1);
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &len));
        int count = whole_arg(L, 3);
        if (const char* err = batch_size_error(count, len, sizeof(StudioPatchCmd32), 1024))
        {
            lua_pushstring(L, err);
            return 1;
        }
        const char* err = hs.p5_host.drain_studio_patch_batch_bytes(raw, uint32_t(count));
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto stage_studio_selection = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        size_t len = 0;
        (void)luaL_checkbuffer(L, 1, &len);
        int max_c = luaL_checkinteger(L, 2);
        lua_pushunsigned(L, max_c > 0 ? 1u : 0u);
        return 1;
    };
    auto stage_studio_hot_reload = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        lua_pushunsigned(L, 1u);
        lua_pushnumber(L, 180.0);
        lua_pushunsigned(L, 1u);
        lua_pushunsigned(L, 0u);
        return 4;
    };
    auto stage_studio_ofpa_lock = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        (void)luaL_checkinteger(L, 1);
        (void)luaL_checkinteger(L, 2);
        lua_pushboolean(L, 1);
        lua_pushunsigned(L, 1u);
        lua_pushunsigned(L, 1u);
        return 3;
    };
    auto stage_studio_pie_state = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        lua_pushboolean(L, 1);
        lua_pushboolean(L, 0);
        lua_pushunsigned(L, 1u);
        return 3;
    };
    auto stage_studio_set_lookdev = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        (void)luaL_checkstring(L, 1);
        (void)luaL_optnumber(L, 2, 0.0);
        ++host_state(L).p5_host.cmds_processed;
        return 0;
    };
    auto stage_studio_set_overlay = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        uint64_t mask = 0;
        if (!read_bitmask64(L, 1, mask))
            mask = uint64_t(luaL_optunsigned(L, 1, 0u));
        hs.p5_host.studio_overlay_flags = mask;
        ++hs.p5_host.cmds_processed;
        return 0;
    };
    auto stage_studio_gpu_capture = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        if (!host_state(L).is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        (void)luaL_checkstring(L, 1);
        ++host_state(L).p5_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto stage_studio_mcp_invoke = [](lua_State* L) -> int {
        require_grant(L, kGrantStageDebug, "Stage.studio");
        auto& hs = host_state(L);
        if (!hs.is_dev)
            luaL_error(L, "SAP007: Stage.studio is stripped when Stage.IS_DEV == false");
        (void)luaL_checkstring(L, 1);
        size_t alen = 0, olen = 0;
        (void)luaL_checkbuffer(L, 2, &alen);
        int len = whole_arg(L, 3);
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 4, &olen));
        if (len < 0 || size_t(len) > alen || olen < 8)
        {
            lua_pushunsigned(L, 0u);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        uint64_t dig = hs.p5_host.state_digest();
        std::memcpy(out, &dig, 8);
        lua_pushunsigned(L, 8u);
        lua_pushnil(L);
        return 2;
    };
    lua_createtable(L, 0, 15);
    lua_pushinteger(L, int(sizeof(StudioPatchCmd32))); lua_setfield(L, -2, "STUDIO_PATCH_STRIDE");
    lua_pushcfunction(L, stage_studio_abort_tx, "abort_tx");                         lua_setfield(L, -2, "abort_tx");
    lua_pushcfunction(L, stage_studio_begin_tx, "begin_tx");                         lua_setfield(L, -2, "begin_tx");
    lua_pushcfunction(L, stage_studio_commit_tx, "commit_tx");                       lua_setfield(L, -2, "commit_tx");
    lua_pushcfunction(L, stage_studio_hot_reload, "hot_reload_stats_fast");          lua_setfield(L, -2, "hot_reload_stats_fast");
    lua_pushcfunction(L, stage_studio_mcp_invoke, "mcp_invoke_tool");                lua_setfield(L, -2, "mcp_invoke_tool");
    lua_pushcfunction(L, stage_studio_ofpa_lock, "ofpa_cell_lock_fast");             lua_setfield(L, -2, "ofpa_cell_lock_fast");
    lua_pushcfunction(L, stage_studio_pack_patch, "pack_field_patch");               lua_setfield(L, -2, "pack_field_patch");
    lua_pushcfunction(L, stage_studio_pie_state, "pie_state_fast");                  lua_setfield(L, -2, "pie_state_fast");
    lua_pushcfunction(L, stage_studio_selection, "selection_buf");                   lua_setfield(L, -2, "selection_buf");
    lua_pushcfunction(L, stage_studio_set_lookdev, "set_lookdev_mode");              lua_setfield(L, -2, "set_lookdev_mode");
    lua_pushcfunction(L, stage_studio_set_overlay, "set_studio_overlay");            lua_setfield(L, -2, "set_studio_overlay");
    lua_pushcfunction(L, stage_studio_submit_patch, "submit_field_patch_batch");     lua_setfield(L, -2, "submit_field_patch_batch");
    lua_pushcfunction(L, stage_studio_gpu_capture, "trigger_gpu_capture");           lua_setfield(L, -2, "trigger_gpu_capture");
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, "studio");

    // --- Stage.platform (v5.6 Pillar 05) ---
    auto stage_plat_safe_area = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        lua_pushnumber(L, 24.0);
        lua_pushnumber(L, 24.0);
        lua_pushnumber(L, 24.0);
        lua_pushnumber(L, 24.0);
        return 4;
    };
    auto stage_plat_display = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        lua_pushnumber(L, 1920.0);
        lua_pushnumber(L, 1080.0);
        lua_pushnumber(L, 120.0);
        lua_pushnumber(L, 600.0);
        lua_pushboolean(L, 1);
        lua_pushnumber(L, 1.0);
        return 6;
    };
    auto stage_plat_delivery = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        (void)luaL_checkstring(L, 1);
        lua_pushliteral(L, "installed");
        lua_pushunsigned(L, 10000u);
        return 2;
    };
    auto stage_plat_request_download = [](lua_State* L) -> int {
        require_grant(L, kGrantStagePlatform, "Stage.platform");
        (void)luaL_checkstring(L, 1);
        ++host_state(L).p5_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    static const luaL_Reg kStagePlatform[] = {
        {"delivery_pack_status", stage_plat_delivery},
        {"display_metrics_fast", stage_plat_display},
        {"request_pack_download", stage_plat_request_download},
        {"safe_area_insets_fast", stage_plat_safe_area},
        {nullptr, nullptr},
    };
    push_subtable(L, "platform", kStagePlatform);

    // =========================================================================
    // Fix Bug B2: Register Missing Pillar-02 Stage Namespaces
    //   Stage.anim (65), Stage.vfx (22), Stage.camera (19), Stage.cinema (16),
    //   plus Stage.events (29 signals + when/tick_receipts/frame_ui/frame_render)
    // =========================================================================

    // --- Stage.anim (kGrantStageAnim = bit 3) ---
    auto sa_ret_nil_target = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        (void)stage_extract_slot(L, 1);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sa_play_combat_contact = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        (void)stage_extract_slot(L, 1);
        auto& hs = host_state(L);
        if (contact_sealed_arg(L, 1))
        {
            ++hs.stage_ring.cmds_rejected;
            lua_pushliteral(L, "so6_denied");
            return 1;
        }
        ++hs.stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sa_ret_void_target = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        (void)stage_extract_slot(L, 1);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sa_play_montage = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        (void)stage_extract_slot(L, 1);
        auto& hs = host_state(L);
        push_handle64_kind(L, TAG_ANIM, hs.next_stage_handle_id++, 1u, KIND_MONTAGE);
        return 1;
    };
    auto sa_pack_cmd = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(AnimCmd32) > len)
            luaL_error(L, "Stage.anim.pack_cmd index out of range");
        AnimCmd32 c{};
        c.target_h64 = check_handle64_any(L, 3, "Stage.anim.pack_cmd");
        c.op = static_cast<uint16_t>(luaL_checkunsigned(L, 4) & 0xFFFFu);
        c.param_or_slot = static_cast<uint16_t>(luaL_checkunsigned(L, 5) & 0xFFFFu);
        const float* v = luaL_checkvector(L, 6);
        c.vec3[0] = canon_f32(v[0]);
        c.vec3[1] = canon_f32(v[1]);
        c.vec3[2] = canon_f32(v[2]);
        c.aux_f32 = canon_f32(static_cast<float>(luaL_optnumber(L, 7, 0.0)));
        c.flags_blend_ticks = luaL_optunsigned(L, 8, 0u) & 0xFFFFu;
        std::memcpy(raw + size_t(idx) * sizeof(AnimCmd32), &c, sizeof(c));
        return 0;
    };
    auto sa_batch_submit = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        auto& hs = host_state(L);
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int count = whole_arg(L, 2);
        if (count < 0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        const char* err = hs.p2_host.submit_anim_batch_bytes(raw, len, uint32_t(count));
        if (err) { lua_pushstring(L, err); return 1; }
        hs.stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto sa_set_facial_weights = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        (void)stage_extract_slot(L, 1);
        size_t len = 0;
        (void)luaL_checkbuffer(L, 2, &len);
        const int count = whole_arg(L, 3);
        if (count < 0 || count > 64 || size_t(count) * sizeof(float) > len) { lua_pushliteral(L, "invalid_arg"); return 1; }
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sa_get_socket_transform = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        const uint32_t slot = stage_extract_slot(L, 1);
        lua_pushvector(L, float(slot & 7u), 1.5f, 0.25f);
        lua_pushvector(L, 0.0f, 0.0f, 1.0f);
        return 2;
    };
    auto sa_get_socket_pose_fast = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        const uint32_t slot = stage_extract_slot(L, 1);
        if (lua_isstring(L, 2)) (void)lua_tostring(L, 2); else (void)luaL_optunsigned(L, 2, 0u);
        lua_pushnumber(L, canon_f64(double(slot & 7u)));
        lua_pushnumber(L, 1.45);
        lua_pushnumber(L, 0.25);
        lua_pushnumber(L, 0.0);
        lua_pushnumber(L, 0.0);
        lua_pushnumber(L, 0.0);
        lua_pushnumber(L, 1.0);
        return 7;
    };
    auto sa_anim_stats_fast = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        lua_pushunsigned(L, 8u);
        lua_pushunsigned(L, 24u);
        lua_pushunsigned(L, 64u);
        lua_pushnumber(L, 180.0);
        return 4;
    };
    auto sa_state_info = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        (void)stage_extract_slot(L, 1);
        lua_createtable(L, 0, 2);
        lua_pushboolean(L, 1); lua_setfield(L, -2, "active");
        lua_pushnumber(L, 1.0); lua_setfield(L, -2, "weight");
        return 1;
    };
    auto sa_try_spawn_fluid = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        auto& hs = host_state(L);
        (void)stage_extract_slot(L, 1);
        (void)luaL_checkstring(L, 2);
        (void)stage_extract_slot(L, 3);
        (void)luaL_checkstring(L, 4);
        if (!check_nonempty_str(L, 5))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        uint32_t slot = 0u, gen = 1u;
        if (!Pillar02BatchHost::alloc_pool_slot(
                hs.p2_host.fluid_strand_alive, hs.p2_host.fluid_strand_gen,
                hs.p2_host.active_fluid_strands, slot, gen))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        ++hs.stage_ring.cmds_processed;
        push_handle64_kind(L, TAG_RESOURCE, slot, gen, KIND_FLUID_STRAND);
        lua_pushnil(L);
        return 2;
    };
    auto sa_release_fluid = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        auto& hs = host_state(L);
        const uint64_t h = check_handle64_any(L, 1, "Stage.anim.release_fluid_strand");
        if (handle64_kind(h) != KIND_FLUID_STRAND)
            luaL_error(L, "Stage.anim.release_fluid_strand expected FluidStrandHandle");
        (void)Pillar02BatchHost::release_pool_slot(
            hs.p2_host.fluid_strand_alive, hs.p2_host.fluid_strand_gen,
            hs.p2_host.active_fluid_strands, h);
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto sa_try_attach_pin = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        auto& hs = host_state(L);
        (void)stage_extract_slot(L, 1);
        (void)luaL_checkstring(L, 2);
        const float* off = luaL_checkvector(L, 3);
        check_opt_finite(L, 4);
        if (!std::isfinite(off[0]) || !std::isfinite(off[1]) || !std::isfinite(off[2]))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        uint32_t slot = 0u, gen = 1u;
        if (!Pillar02BatchHost::alloc_pool_slot(
                hs.p2_host.cloth_pin_alive, hs.p2_host.cloth_pin_gen,
                hs.p2_host.active_cloth_pins, slot, gen))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        ++hs.stage_ring.cmds_processed;
        push_handle64_kind(L, TAG_RESOURCE, slot, gen, KIND_CLOTH_PIN);
        lua_pushnil(L);
        return 2;
    };
    auto sa_release_pin = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        auto& hs = host_state(L);
        const uint64_t h = check_handle64_any(L, 1, "Stage.anim.release_cloth_pin");
        if (handle64_kind(h) != KIND_CLOTH_PIN)
            luaL_error(L, "Stage.anim.release_cloth_pin expected ClothPinHandle");
        (void)Pillar02BatchHost::release_pool_slot(
            hs.p2_host.cloth_pin_alive, hs.p2_host.cloth_pin_gen,
            hs.p2_host.active_cloth_pins, h);
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto sa_set_cadence_rat = [](lua_State* L) -> int {
        require_grant(L, kGrantStageAnim, "Stage.anim");
        (void)stage_extract_slot(L, 1);
        const int rn = whole_arg(L, 2);
        const int rd = whole_arg(L, 3);
        if (rn <= 0 || rd <= 0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        host_state(L).p2_host.anim_time_cadence = canon_f32(float(rn) / float(rd));
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    static const luaL_Reg kStageAnim[] = {
        {"anim_stats_fast", sa_anim_stats_fast},
        {"apply_bone_impulse", sa_ret_nil_target},
        {"apply_soft_tissue_impulse", sa_ret_void_target},
        {"batch_submit", sa_batch_submit},
        {"bind_lipsync_voice", sa_ret_nil_target},
        {"clear_ik_target", sa_ret_nil_target},
        {"clear_warp_target", sa_ret_nil_target},
        {"crossfade_inertial", sa_ret_nil_target},
        {"drive_skin_react", sa_ret_nil_target},
        {"force_pose_search", sa_ret_nil_target},
        {"get_socket_pose_fast", sa_get_socket_pose_fast},
        {"get_socket_transform", sa_get_socket_transform},
        {"jump_section", sa_ret_nil_target},
        {"pack_cmd", sa_pack_cmd},
        {"play_combat_contact", sa_play_combat_contact},
        {"play_cue", sa_ret_nil_target},
        {"play_emote", sa_ret_nil_target},
        {"play_montage", sa_play_montage},
        {"release_cloth_pin", sa_release_pin},
        {"release_fluid_strand", sa_release_fluid},
        {"scale_response_strength", sa_ret_void_target},
        {"set_audio_to_facs", sa_ret_nil_target},
        {"set_bool", sa_ret_nil_target},
        {"set_cadence", sa_ret_nil_target},
        {"set_cadence_rational", sa_set_cadence_rat},
        {"set_camera_cheat", sa_ret_nil_target},
        {"set_chooser_tags", sa_ret_nil_target},
        {"set_cloth_pin", sa_ret_nil_target},
        {"set_cloth_pin_mask", sa_ret_void_target},
        {"set_cloth_wind_override", sa_ret_nil_target},
        {"set_creature_ik_target", sa_ret_nil_target},
        {"set_expression", sa_ret_nil_target},
        {"set_face_blend", sa_ret_nil_target},
        {"set_facial_weights_buf", sa_set_facial_weights},
        {"set_foot_lock", sa_ret_nil_target},
        {"set_gaze_target", sa_ret_nil_target},
        {"set_hand_gesture", sa_ret_nil_target},
        {"set_ik_target", sa_ret_nil_target},
        {"set_int", sa_ret_nil_target},
        {"set_layer_weight", sa_ret_nil_target},
        {"set_motion_db", sa_ret_nil_target},
        {"set_motion_style", sa_ret_nil_target},
        {"set_param", sa_ret_nil_target},
        {"set_physics_profile", sa_ret_nil_target},
        {"set_play_rate", sa_ret_nil_target},
        {"set_response_level", sa_ret_void_target},
        {"set_rig_param", sa_ret_nil_target},
        {"set_scene_intensity", sa_ret_nil_target},
        {"set_scene_tempo", sa_ret_nil_target},
        {"set_slime_impulse", sa_ret_nil_target},
        {"set_trajectory_hint", sa_ret_nil_target},
        {"set_warp_target", sa_ret_nil_target},
        {"set_wing_state", sa_ret_nil_target},
        {"spawn_fluid_drip", sa_ret_void_target},
        {"spawn_fluid_strand", sa_ret_void_target},
        {"start_scene", sa_ret_nil_target},
        {"state_info", sa_state_info},
        {"stop_montage", sa_ret_nil_target},
        {"stop_scene", sa_ret_nil_target},
        {"trigger", sa_ret_nil_target},
        {"trigger_getup_match", sa_ret_nil_target},
        {"trigger_ragdoll", sa_ret_nil_target},
        {"trigger_smear", sa_ret_nil_target},
        {"try_attach_cloth_pin", sa_try_attach_pin},
        {"try_spawn_fluid_strand", sa_try_spawn_fluid},
        {nullptr, nullptr},
    };
    static const SubtableConst kStageAnimConsts[] = {
        {"ANIM_CMD_STRIDE", int(sizeof(AnimCmd32))},
    };
    push_subtable_with_consts(L, "anim", kStageAnim, kStageAnimConsts, 1);

    // --- Stage.vfx (kGrantStageVfx = bit 6) ---
    auto sv_spawn_handle = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        (void)luaL_checkstring(L, 1);
        auto& hs = host_state(L);
        ++hs.p2_host.vfx_emitters;
        ++hs.stage_ring.cmds_processed;
        push_handle64_kind(L, TAG_RESOURCE, hs.next_stage_handle_id++, 1u, KIND_FX);
        return 1;
    };
    auto sv_try_spawn = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        if (!check_nonempty_str(L, 1)) { lua_pushnil(L); lua_pushliteral(L, "invalid_arg"); return 2; }
        (void)luaL_checkvector(L, 2);
        auto& hs = host_state(L);
        ++hs.p2_host.vfx_emitters;
        ++hs.stage_ring.cmds_processed;
        push_handle64_kind(L, TAG_RESOURCE, hs.next_stage_handle_id++, 1u, KIND_FX);
        lua_pushnil(L);
        return 2;
    };
    auto sv_try_ribbon = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        auto& hs = host_state(L);
        const char* k = check_nonempty_str(L, 1);
        const int max_pts = luaL_checkinteger(L, 2);
        const double width_m = luaL_checknumber(L, 3);
        const bool sharp = lua_toboolean(L, 4) != 0;
        if (!k || max_pts <= 0 || !std::isfinite(width_m) || width_m <= 0.0)
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        uint32_t slot = 0u, gen = 1u;
        if (!Pillar02BatchHost::alloc_pool_slot(
                hs.p2_host.ribbon_alive, hs.p2_host.ribbon_gen,
                hs.p2_host.active_ribbons, slot, gen))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        if (sharp) ++hs.p2_host.vfx_sharp_count;
        ++hs.stage_ring.cmds_processed;
        push_handle64_kind(L, TAG_RESOURCE, slot, gen, KIND_RIBBON);
        lua_pushnil(L);
        return 2;
    };
    auto sv_set_ribbon_pts = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        const uint64_t rh = check_handle64_any(L, 1, "Stage.vfx.set_ribbon_points_buf");
        size_t len = 0;
        (void)luaL_checkbuffer(L, 2, &len);
        const int count = whole_arg(L, 3);
        const char* err = handle64_kind(rh) != KIND_RIBBON ? "invalid_arg" : batch_size_error(count, len, 16u, 1024);
        if (err)
        {
            lua_pushstring(L, err);
            return 1;
        }
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sv_release_ribbon = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        auto& hs = host_state(L);
        const uint64_t rh = check_handle64_any(L, 1, "Stage.vfx.release_ribbon");
        if (handle64_kind(rh) != KIND_RIBBON)
            luaL_error(L, "Stage.vfx.release_ribbon expected RibbonHandle");
        (void)Pillar02BatchHost::release_pool_slot(
            hs.p2_host.ribbon_alive, hs.p2_host.ribbon_gen,
            hs.p2_host.active_ribbons, rh);
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto sv_pack_cmd = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(VfxSpawnCmd32) > len)
            luaL_error(L, "Stage.vfx.pack_cmd index out of range");
        VfxSpawnCmd32 c{};
        c.effect_hash = luaL_checkunsigned(L, 3);
        const float* pos = luaL_checkvector(L, 4);
        const float* dir = luaL_checkvector(L, 5);
        const float sc = canon_f32(static_cast<float>(luaL_checknumber(L, 6)));
        const float dur = canon_f32(static_cast<float>(luaL_checknumber(L, 7)));
        c.tint_rgba8 = luaL_checkunsigned(L, 8);
        const uint32_t flags = luaL_optunsigned(L, 9, 0u);
        c.pos[0] = canon_f32(pos[0]); c.pos[1] = canon_f32(pos[1]); c.pos[2] = canon_f32(pos[2]);
        c.scale_f16_dur_f16 = uint32_t(encode_f16(sc)) | (uint32_t(encode_f16(dur)) << 16);
        const uint32_t oct = HeroLightRig16::pack_oct24_weight(dir[0], dir[1], dir[2], 1.0f) & 0x00FFFFFFu;
        c.rot_oct24_flags8 = oct | ((flags & 0xFFu) << 24);
        c.owner_or_prio = 0u;
        std::memcpy(raw + size_t(idx) * sizeof(VfxSpawnCmd32), &c, sizeof(c));
        return 0;
    };
    auto sv_spawn_batch = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        auto& hs = host_state(L);
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int count = whole_arg(L, 2);
        if (count < 0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        hs.sync_st8_to_subsystems();
        const char* err = hs.p2_host.submit_vfx_batch_bytes(raw, len, uint32_t(count));
        hs.sync_st8_after(hs.p2_host.st8);
        if (err) { lua_pushstring(L, err); return 1; }
        hs.stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto sv_bind_receipt = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        if (!check_nonempty_str(L, 1))
            luaL_error(L, "Stage.vfx.bind_receipt key must be non-empty");
        luaL_checktype(L, 2, LUA_TTABLE);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sv_flash_light = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        auto& hs = host_state(L);
        const float* pos = luaL_checkvector(L, 1);
        const double radius = luaL_checknumber(L, 2);
        const double intensity = luaL_checknumber(L, 3);
        const double duration = luaL_checknumber(L, 4);
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]) ||
            !std::isfinite(radius) || radius <= 0.0 ||
            !std::isfinite(intensity) || intensity < 0.0 ||
            !std::isfinite(duration) || duration <= 0.0)
        {
            luaL_error(L, "Stage.vfx.flash_light invalid or non-finite arguments");
        }
        const float clamped_i = hs.st8_guard.clamp_light_intensity(static_cast<float>(intensity));
        float applied_delta = 0.0f;
        const float req_delta = clamped_i * 0.01f;
        (void)hs.st8_guard.trigger_flash(req_delta, applied_delta);
        hs.sync_st8_to_subsystems();
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto sv_set_color = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        (void)stage_extract_slot(L, 1);
        (void)luaL_checkstring(L, 2);
        if (!std::isfinite(luaL_checknumber(L, 3)) || !std::isfinite(luaL_checknumber(L, 4)) ||
            !std::isfinite(luaL_checknumber(L, 5)))
            luaL_error(L, "Stage.vfx.set_color RGB must be finite");
        check_opt_finite(L, 6);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sv_set_param = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        (void)stage_extract_slot(L, 1);
        (void)luaL_checkstring(L, 2);
        if (!std::isfinite(luaL_checknumber(L, 3)))
            luaL_error(L, "Stage.vfx.set_param value must be finite");
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sv_set_rate = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        (void)stage_extract_slot(L, 1);
        if (!std::isfinite(luaL_checknumber(L, 2)))
            luaL_error(L, "Stage.vfx.set_rate rate_scale must be finite");
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sv_spawn_decal = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        if (!check_nonempty_str(L, 1))
            luaL_error(L, "Stage.vfx.spawn_decal decal_key must be non-empty");
        const float* pos = luaL_checkvector(L, 2);
        const float* nrm = luaL_checkvector(L, 3);
        const double rad = luaL_checknumber(L, 4);
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]) ||
            !std::isfinite(nrm[0]) || !std::isfinite(nrm[1]) || !std::isfinite(nrm[2]) ||
            !std::isfinite(rad) || rad <= 0.0)
            luaL_error(L, "Stage.vfx.spawn_decal invalid spatial arguments");
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sv_stop = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        (void)stage_extract_slot(L, 1);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sv_nil_op = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        (void)stage_extract_slot(L, 1);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sv_stats_fast = [](lua_State* L) -> int {
        require_grant(L, kGrantStageVfx, "Stage.vfx");
        const auto& p2 = host_state(L).p2_host;
        lua_pushunsigned(L, p2.vfx_emitters);
        lua_pushunsigned(L, p2.vfx_particles);
        lua_pushunsigned(L, p2.vfx_tboc_culled);
        lua_pushunsigned(L, p2.vfx_sharp_count);
        return 4;
    };
    static const luaL_Reg kStageVfx[] = {
        {"bind_receipt", sv_bind_receipt},
        {"flash_light", sv_flash_light},
        {"pack_cmd", sv_pack_cmd},
        {"release_ribbon", sv_release_ribbon},
        {"set_color", sv_set_color},
        {"set_param", sv_set_param},
        {"set_param_f32", sv_nil_op},
        {"set_param_vec3", sv_nil_op},
        {"set_rate", sv_set_rate},
        {"set_ribbon_points_buf", sv_set_ribbon_pts},
        {"set_sharp_layer", sv_nil_op},
        {"set_tboc_priority", sv_nil_op},
        {"spawn", sv_spawn_handle},
        {"spawn_batch", sv_spawn_batch},
        {"spawn_beam", sv_spawn_handle},
        {"spawn_decal", sv_spawn_decal},
        {"spawn_ribbon", sv_spawn_handle},
        {"spawn_slash_ribbon", sv_spawn_handle},
        {"stop", sv_stop},
        {"try_spawn", sv_try_spawn},
        {"try_spawn_ribbon_rail", sv_try_ribbon},
        {"vfx_stats_fast", sv_stats_fast},
        {nullptr, nullptr},
    };
    static const SubtableConst kStageVfxConsts[] = {
        {"VFX_SPAWN_CMD_STRIDE", int(sizeof(VfxSpawnCmd32))},
    };
    push_subtable_with_consts(L, "vfx", kStageVfx, kStageVfxConsts, 1);

    // --- Stage.camera (kGrantStageCamera = bit 2) ---
    auto sc_add_trauma = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        const double amt = luaL_checknumber(L, 1);
        if (!std::isfinite(amt) || amt < 0.0)
            luaL_error(L, "Stage.camera.add_trauma amount must be finite >= 0");
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sc_opt_sec_void = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        check_opt_finite(L, 1);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sc_notify_cut = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sc_two_num_opt_void = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        if (!std::isfinite(luaL_checknumber(L, 1)) || !std::isfinite(luaL_checknumber(L, 2)))
            luaL_error(L, "Stage.camera numeric argument must be finite");
        check_opt_finite(L, 3);
        check_opt_finite(L, 4);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sc_num_opt_void = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        if (!std::isfinite(luaL_checknumber(L, 1)))
            luaL_error(L, "Stage.camera numeric argument must be finite");
        check_opt_finite(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        return 0;
    };
    auto sc_str_opt_nil = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        if (!check_nonempty_str(L, 1)) { lua_pushliteral(L, "invalid_arg"); return 1; }
        check_opt_finite(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sc_cycle_lock = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        if (!std::isfinite(luaL_checknumber(L, 1)))
            luaL_error(L, "Stage.camera.cycle_lock_target dir must be finite");
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sc_lock_zone = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        (void)stage_extract_slot(L, 1);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sc_set_focus = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        if (lua_type(L, 1) == LUA_TVECTOR)
            (void)luaL_checkvector(L, 1);
        else
            (void)check_handle64_any(L, 1, "Stage.camera.set_focus_target");
        check_opt_finite(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sc_set_lock_on = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        if (!lua_isnoneornil(L, 1))
            (void)check_handle64_any(L, 1, "Stage.camera.set_lock_on");
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sc_set_perspective = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        if (!check_nonempty_str(L, 1)) { lua_pushliteral(L, "invalid_arg"); return 1; }
        if (!lua_isnoneornil(L, 2))
        {
            uint64_t m = 0;
            if (!read_bitmask64(L, 2, m))
                (void)luaL_checkunsigned(L, 2);
        }
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sc_set_spring_arm = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        const double dist = luaL_checknumber(L, 1);
        const float* off = luaL_checkvector(L, 2);
        const double rad = luaL_checknumber(L, 3);
        if (!std::isfinite(dist) || dist < 0.0 ||
            !std::isfinite(off[0]) || !std::isfinite(off[1]) || !std::isfinite(off[2]) ||
            !std::isfinite(rad) || rad <= 0.0)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sc_screen_to_ray = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        const float u = static_cast<float>(luaL_checknumber(L, 1));
        const float v = static_cast<float>(luaL_checknumber(L, 2));
        if (!std::isfinite(u) || !std::isfinite(v))
            luaL_error(L, "Stage.camera.screen_to_ray non-finite UV");
        lua_pushvector(L, 0.0f, 2.0f, 0.0f);
        lua_pushvector(L, canon_f32(u - 0.5f), canon_f32(0.5f - v), 1.0f);
        return 2;
    };
    auto sc_world_to_screen = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCamera, "Stage.camera");
        const float* pos = luaL_checkvector(L, 1);
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]))
            luaL_error(L, "Stage.camera.world_to_screen non-finite position");
        lua_pushnumber(L, 0.5);
        lua_pushnumber(L, 0.5);
        lua_pushboolean(L, 1);
        return 3;
    };
    static const luaL_Reg kStageCamera[] = {
        {"add_trauma", sc_add_trauma},
        {"blend_spline", sc_str_opt_nil},
        {"clear_takeover", sc_opt_sec_void},
        {"cycle_lock_target", sc_cycle_lock},
        {"lock_sub_zone", sc_lock_zone},
        {"notify_cut", sc_notify_cut},
        {"screen_to_ray", sc_screen_to_ray},
        {"set_dof", sc_two_num_opt_void},
        {"set_focus_target", sc_set_focus},
        {"set_fov_kick", sc_two_num_opt_void},
        {"set_handheld", sc_two_num_opt_void},
        {"set_letterbox", sc_num_opt_void},
        {"set_lock_on", sc_set_lock_on},
        {"set_perspective", sc_set_perspective},
        {"set_physical_lens", sc_two_num_opt_void},
        {"set_preset", sc_str_opt_nil},
        {"set_spring_arm", sc_set_spring_arm},
        {"world_to_screen", sc_world_to_screen},
        {"y_cutaway", sc_opt_sec_void},
        {nullptr, nullptr},
    };
    push_subtable(L, "camera", kStageCamera);

    // --- Stage.narrative (stage domain bit 11) ---
    // out_buf: RagPreviewRow16 {episode_id u32 @0, loc_id u32 @4, score f32 @8, event_id u32 @12}, best score
    // first, at most min(max_rows, 10) rows. The scene has four episodes that every query finds.
    auto snr_rag_preview = [](lua_State* L) -> int {
        constexpr uint64_t kGrantStageNarrative = 1ULL << (32 + 11);
        require_grant(L, kGrantStageNarrative, "Stage.narrative");
        size_t qlen = 0, len = 0;
        (void)luaL_checklstring(L, 1, &qlen);
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &len));
        const int max_rows = luaL_checkinteger(L, 3);
        luaL_argcheck(L, max_rows >= 0 && size_t(std::min(max_rows, 10)) * 16u <= len, 3, "RagPreviewRow16 buffer too small");
        uint32_t n = 0;
        for (; qlen > 0 && n < 4u && n < uint32_t(max_rows); ++n)
        {
            const uint32_t ids[2] = {n + 1u, 1000u + n};
            const float score = 1.0f - float(n) * 0.25f;
            const uint32_t event_id = 7u + n;
            std::memcpy(out + size_t(n) * 16u, ids, 8);
            std::memcpy(out + size_t(n) * 16u + 8, &score, 4);
            std::memcpy(out + size_t(n) * 16u + 12, &event_id, 4);
        }
        lua_pushunsigned(L, n);
        return 1;
    };
    static const luaL_Reg kStageNarrative[] = {
        {"query_rag_preview", snr_rag_preview},
        {nullptr, nullptr},
    };
    push_subtable(L, "narrative", kStageNarrative);

    // --- Stage.cinema (kGrantStageCinema = bit 16) ---
    auto sci_bind_cast = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        (void)check_cinema_sequence(L, 1, "Stage.cinema.bind_cast_role");
        if (!check_nonempty_str(L, 2)) { lua_pushliteral(L, "invalid_arg"); return 1; }
        (void)check_handle64_any(L, 3, "Stage.cinema.bind_cast_role");
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_play = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        (void)check_cinema_sequence(L, 1, "Stage.cinema.play");
        host_state(L).p2_host.cinema_seq_playing = 1u;
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_skip_vote = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_seek = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        (void)check_cinema_sequence(L, 1, "Stage.cinema.seek");
        luaL_checkany(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_seek_rational = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        (void)check_cinema_sequence(L, 1, "Stage.cinema.seek_rational");
        if (!check_nonempty_str(L, 2)) { lua_pushliteral(L, "invalid_arg"); return 1; }
        const uint32_t rnum = luaL_checkunsigned(L, 3);
        const uint32_t rden = luaL_checkunsigned(L, 4);
        if (rnum == 0u || rden == 0u) { lua_pushliteral(L, "invalid_arg"); return 1; }
        auto& hs = host_state(L);
        hs.p2_host.cinema_rate_num = rnum;
        hs.p2_host.cinema_rate_den = rden;
        ++hs.stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_set_aov = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        if (!check_nonempty_str(L, 1)) { lua_pushliteral(L, "invalid_arg"); return 1; }
        if (!lua_isnoneornil(L, 2))
            (void)luaL_checkstring(L, 2);
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_set_grammar = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        static const char* const kShots[] = {"establishing", "ots", "two_shot", "dutch_tilt",
                                             "dolly_zoom", "whip_pan", "rack_focus", "cutin"}; // CinemaGrammarShot order
        auto& hs = host_state(L);
        const char* name = check_name(L, 1);
        uint32_t shot = 0;
        while (shot < 8u && std::strcmp(name, kShots[shot]) != 0)
            ++shot;
        if (lua_type(L, 2) != LUA_TVECTOR)
            (void)check_handle64_any(L, 2, "Stage.cinema.set_camera_grammar_shot");
        if (!lua_isnoneornil(L, 3) && lua_type(L, 3) != LUA_TVECTOR)
            (void)check_handle64_any(L, 3, "Stage.cinema.set_camera_grammar_shot");
        check_opt_finite(L, 4);
        // Without duration_sec the shot has no end: it stays until the next one.
        const double seconds = luaL_optnumber(L, 4, 0.0);
        if (shot == 8u || (!lua_isnoneornil(L, 4) && seconds <= 0.0)) { lua_pushliteral(L, "invalid_arg"); return 1; }
        hs.p2_host.cinema_shot = shot;
        hs.p2_host.cinema_shot_left_s = canon_f32(static_cast<float>(seconds));
        ++hs.stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_set_rate = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        (void)check_cinema_sequence(L, 1, "Stage.cinema.set_playback_rate");
        const double r = luaL_checknumber(L, 2);
        if (!std::isfinite(static_cast<float>(r))) { lua_pushliteral(L, "invalid_arg"); return 1; }
        host_state(L).p2_host.cinema_playback_rate = canon_f32(static_cast<float>(r));
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_set_shutter = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        const double ang = luaL_checknumber(L, 1);
        if (!std::isfinite(ang) || ang <= 0.0 || ang > 360.0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        check_opt_finite(L, 2);
        // The wire field holds whole degrees from 1 to 360.
        host_state(L).p2_host.cinema_shutter_deg = std::max(1u, static_cast<uint32_t>(std::floor(ang + 0.5)));
        ++host_state(L).stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_stop = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        auto& hs = host_state(L);
        const uint64_t h = check_handle64_any(L, 1, "Stage.cinema.stop");
        if (handle64_kind(h) != KIND_STAGE_SEQUENCE && handle64_kind(h) != KIND_CINEMA_TRACK)
            luaL_error(L, "Stage.cinema.stop expected StageSequence or CinemaTrackHandle");
        check_opt_finite(L, 2);
        if (const char* err = hs.p2_host.stop_cinema(h))
        {
            lua_pushstring(L, err);
            return 1;
        }
        ++hs.stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_set_aspect = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        auto& hs = host_state(L);
        const char* a = check_name(L, 1);
        if (std::strcmp(a, "ratio_16_9") == 0) hs.p2_host.cinema_aspect = 0u;
        else if (std::strcmp(a, "scope_2_39") == 0) hs.p2_host.cinema_aspect = 1u;
        else if (std::strcmp(a, "vertical_9_16") == 0) hs.p2_host.cinema_aspect = 2u;
        else hs.p2_host.cinema_aspect = 3u;
        check_opt_finite(L, 2);
        ++hs.stage_ring.cmds_processed;
        return 0;
    };
    auto sci_seek_rational_i64 = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        auto& hs = host_state(L);
        (void)check_cinema_sequence(L, 1, "Stage.cinema.seek_rational_i64");
        const uint32_t flo = luaL_checkunsigned(L, 2);
        const uint32_t fhi = luaL_checkunsigned(L, 3);
        const uint32_t rnum = luaL_checkunsigned(L, 4);
        const uint32_t rden = luaL_checkunsigned(L, 5);
        if (rnum == 0u || rden == 0u) { lua_pushliteral(L, "invalid_arg"); return 1; }
        hs.p2_host.cinema_frame_i64 = int64_t((uint64_t(fhi) << 32) | uint64_t(flo));
        hs.p2_host.cinema_rate_num = rnum;
        hs.p2_host.cinema_rate_den = rden;
        ++hs.stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_set_paused = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        auto& hs = host_state(L);
        (void)check_cinema_sequence(L, 1, "Stage.cinema.set_paused");
        luaL_checktype(L, 2, LUA_TBOOLEAN);
        hs.p2_host.cinema_seq_playing = lua_toboolean(L, 2) ? 0u : 1u;
        ++hs.stage_ring.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto sci_trigger_cutin = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        auto& hs = host_state(L);
        const char* k = check_nonempty_str(L, 1);
        (void)stage_extract_slot(L, 2);
        if (!lua_isnoneornil(L, 3))
            (void)check_handle64_any(L, 3, "Stage.cinema.trigger_cutin");
        check_opt_finite(L, 4);
        if (!k || (!lua_isnoneornil(L, 4) && lua_tonumber(L, 4) <= 0.0))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        if (hs.p2_host.active_cinema_tracks >= Pillar02BatchHost::kMaxPoolSlots)
        {
            ++hs.p2_host.cmds_rejected;
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        float applied = 0.0f;
        if (!hs.st8_guard.trigger_flash(0.15f, applied))
        {
            hs.sync_st8_to_subsystems();
            ++hs.p2_host.cmds_rejected;
            lua_pushnil(L);
            lua_pushliteral(L, "strobe_clamped");
            return 2;
        }
        hs.sync_st8_to_subsystems();
        // Without duration_sec a cut-in lasts as long as its cooked preset; the runner has none and uses 2 s.
        const float duration_s = lua_isnoneornil(L, 4) ? 2.0f : static_cast<float>(lua_tonumber(L, 4));
        uint64_t track = 0;
        if (const char* err = hs.p2_host.start_cinema_track(duration_s, track))
        {
            lua_pushnil(L);
            lua_pushstring(L, err);
            return 2;
        }
        ++hs.stage_ring.cmds_processed;
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(track)), TAG_RESOURCE);
        lua_pushnil(L);
        return 2;
    };
    auto sci_submit_track_batch = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        auto& hs = host_state(L);
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int count = whole_arg(L, 2);
        if (count < 0) { lua_pushliteral(L, "invalid_arg"); return 1; }
        hs.sync_st8_to_subsystems();
        const char* err = hs.p2_host.submit_cinema_track_batch_bytes(raw, len, uint32_t(count));
        hs.sync_st8_after(hs.p2_host.st8);
        if (err) { lua_pushstring(L, err); return 1; }
        hs.stage_ring.cmds_processed += uint64_t(count);
        lua_pushnil(L);
        return 1;
    };
    auto sci_shot_info_fast = [](lua_State* L) -> int {
        require_grant(L, kGrantStageCinema, "Stage.cinema");
        (void)check_cinema_sequence(L, 1, "Stage.cinema.shot_info_fast");
        const auto& p2 = host_state(L).p2_host;
        lua_pushboolean(L, p2.cinema_seq_playing != 0u);
        lua_pushunsigned(L, 1u);
        lua_pushunsigned(L, 1u);
        lua_pushunsigned(L, uint32_t(uint64_t(p2.cinema_frame_i64) & 0xFFFFFFFFULL));
        lua_pushunsigned(L, uint32_t(uint64_t(p2.cinema_frame_i64) >> 32));
        lua_pushunsigned(L, p2.cinema_rate_num);
        lua_pushunsigned(L, p2.cinema_rate_den);
        return 7;
    };
    static const luaL_Reg kStageCinema[] = {
        {"bind_cast_role", sci_bind_cast},
        {"play", sci_play},
        {"request_skip_vote", sci_skip_vote},
        {"seek", sci_seek},
        {"seek_rational", sci_seek_rational},
        {"seek_rational_i64", sci_seek_rational_i64},
        {"set_aov_hook", sci_set_aov},
        {"set_aspect_preset", sci_set_aspect},
        {"set_camera_grammar_shot", sci_set_grammar},
        {"set_paused", sci_set_paused},
        {"set_playback_rate", sci_set_rate},
        {"set_shutter_angle", sci_set_shutter},
        {"shot_info_fast", sci_shot_info_fast},
        {"stop", sci_stop},
        {"submit_track_batch", sci_submit_track_batch},
        {"trigger_cutin", sci_trigger_cutin},
        {nullptr, nullptr},
    };
    static const SubtableConst kStageCinemaConsts[] = {
        {"CINEMA_TRACK_CMD_STRIDE", int(sizeof(CinemaTrackCmd32))},
    };
    push_subtable_with_consts(L, "cinema", kStageCinema, kStageCinemaConsts, 1);

    // --- Stage.events (kGrantStageEvents = bit 9) ---
    auto se_reg_direct = [](const char* sig_name) {
        (void)sig_name;
    };
    (void)se_reg_direct;
    auto se_when = [](lua_State* L) -> int {
        require_grant(L, kGrantStageEvents, "Stage.events");
        size_t slen = 0;
        const char* sig = luaL_checklstring(L, 1, &slen);
        luaL_checktype(L, 2, LUA_TFUNCTION);
        const int ref = lua_ref(L, 2);
        host_state(L).stage_events.push_back(V5StageEventEntry{std::string(sig, slen), ref});
        return 0;
    };
    auto se_tick_receipts = [](lua_State* L) -> int {
        require_grant(L, kGrantStageEvents, "Stage.events");
        luaL_checktype(L, 1, LUA_TFUNCTION);
        const int ref = lua_ref(L, 1);
        host_state(L).stage_events.push_back(V5StageEventEntry{"tick_receipts", ref});
        return 0;
    };
    auto se_frame_ui = [](lua_State* L) -> int {
        require_grant(L, kGrantStageEvents, "Stage.events");
        luaL_checktype(L, 1, LUA_TFUNCTION);
        const int ref = lua_ref(L, 1);
        host_state(L).stage_events.push_back(V5StageEventEntry{"frame_ui", ref});
        return 0;
    };
    auto se_frame_render = [](lua_State* L) -> int {
        require_grant(L, kGrantStageEvents, "Stage.events");
        luaL_checktype(L, 1, LUA_TFUNCTION);
        const int ref = lua_ref(L, 1);
        host_state(L).stage_events.push_back(V5StageEventEntry{"frame_render", ref});
        return 0;
    };
    static const char* const kStageSignals[] = {
        "sequence_ready", "scene_ack", "timeline", "craft_station_beat", "dialogue_turn",
        "vo_fallback_tier", "anim_notify", "display_changed", "physics_contact_fx",
        "cloth_response", "living_world_receipts", "market_ticker", "polity_border_changed",
        "time_skip_progress", "ui_focus_changed", "audio_beat_bar", "locale_swapped",
        "a11y_prefs_changed", "ime_composition", "studio_selection_changed",
        "studio_hot_reload", "pack_delivery_progress", "procgen_ready",
        "cinema_cut", "waterline_changed", "drr_tier_changed",
    };
    lua_createtable(L, 0, 32);
    lua_pushcfunction(L, se_when, "when");                   lua_setfield(L, -2, "when");
    lua_pushcfunction(L, se_tick_receipts, "tick_receipts"); lua_setfield(L, -2, "tick_receipts");
    lua_pushcfunction(L, se_frame_ui, "frame_ui");           lua_setfield(L, -2, "frame_ui");
    lua_pushcfunction(L, se_frame_render, "frame_render");   lua_setfield(L, -2, "frame_render");
    for (const char* sig : kStageSignals)
    {
        lua_pushstring(L, sig);
        lua_setfield(L, -2, sig);
    }
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, "events");

    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Stage");

    // Color.rgba(r, g, b, a?) -> ColorRgba32
    auto color_rgba = [](lua_State* L) -> int {
        const uint32_t r = luaL_checkunsigned(L, 1) & 0xFFu;
        const uint32_t g = luaL_checkunsigned(L, 2) & 0xFFu;
        const uint32_t b = luaL_checkunsigned(L, 3) & 0xFFu;
        const uint32_t a = luaL_optunsigned(L, 4, 255u) & 0xFFu;
        lua_pushunsigned(L, r | (g << 8) | (b << 16) | (a << 24));
        return 1;
    };
    static const luaL_Reg kColorLib[] = {
        {"rgba", color_rgba},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 2);
    for (const luaL_Reg* f = kColorLib; f->name; ++f) { lua_pushcfunction(L, f->func, f->name); lua_setfield(L, -2, f->name); }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Color");

    // LivingDebugFlag, A11yFlag & StudioOverlayFlag read-only constant tables + mask(...) -> BitMask64
    struct LivingFlagEntry { const char* name; int bit; };
    auto push_flag_table = [](lua_State* L, const char* global_name, const LivingFlagEntry* entries, size_t count) {
        auto flag_mask = [](lua_State* L2) -> int {
            uint64_t mask = 0;
            const int n = lua_gettop(L2);
            for (int i = 1; i <= n; ++i)
            {
                const int bit = luaL_checkinteger(L2, i);
                luaL_argcheck(L2, bit >= 0 && bit < 64, i, "Flag bit out of range");
                mask |= (1ULL << bit);
            }
            push_bitmask64(L2, mask);
            return 1;
        };
        lua_createtable(L, 0, int(count) + 1);
        for (size_t i = 0; i < count; ++i)
        {
            lua_pushinteger(L, entries[i].bit);
            lua_setfield(L, -2, entries[i].name);
        }
        lua_pushcfunction(L, flag_mask, "mask");
        lua_setfield(L, -2, "mask");
        lua_setreadonly(L, -1, 1);
        lua_setglobal(L, global_name);
    };
    static const LivingFlagEntry kLivingFlags[] = {
        {"DISTRICTS", 0}, {"POLITY_BORDERS", 1}, {"ROUTINES", 2}, {"CONVOYS", 3},
        {"RUMORS", 4}, {"FIELDS", 5}, {"BIOSPHERE", 6}, {"UNREST", 7},
        {"LOD_TIERS", 8}, {"WARRANTS", 9}, {"MARKETS", 10}, {"SCHEDULES", 11},
    };
    push_flag_table(L, "LivingDebugFlag", kLivingFlags, sizeof(kLivingFlags) / sizeof(kLivingFlags[0]));
    static const LivingFlagEntry kPhysicsFlags[] = {
        {"COLLIDERS", 0}, {"CONTACTS", 1}, {"JOINTS", 2}, {"JOINT_LIMITS", 3},
        {"BROADPHASE", 4}, {"VELOCITIES", 5}, {"SLEEP_STATE", 6}, {"COM_INERTIA", 7},
        {"VEHICLE_WHEELS", 8}, {"CHARACTER_PROBES", 9}, {"SENSORS", 10}, {"FORCE_FIELDS", 11},
        {"DESTRUCTIBLE_BONDS", 12}, {"WATER_GRID", 13}, {"ISLANDS", 14}, {"CLOTH_PROXIES", 15},
    };
    push_flag_table(L, "PhysicsDebugFlag", kPhysicsFlags, sizeof(kPhysicsFlags) / sizeof(kPhysicsFlags[0]));

    static const LivingFlagEntry kA11yFlags[] = {
        {"SCREEN_READER", 0}, {"MENU_TTS", 1}, {"SDH_CAPTIONS", 2},
        {"HIGH_CONTRAST", 3}, {"REDUCE_MOTION", 4}, {"PHOTOSENSITIVE_SAFE", 5},
        {"DYSLEXIA_FONT", 6}, {"ONE_HANDED", 7},
    };
    push_flag_table(L, "A11yFlag", kA11yFlags, sizeof(kA11yFlags) / sizeof(kA11yFlags[0]));

    static const LivingFlagEntry kStudioOverlayFlags[] = {
        {"OFPA_CELLS", 0}, {"UI_DAMAGE_TILES", 1}, {"AUDIO_PORTALS", 2},
        {"CAUSAL_LINKS", 3}, {"A11Y_BOUNDS", 4}, {"HEATMAP_T17A", 5},
    };
    push_flag_table(L, "StudioOverlayFlag", kStudioOverlayFlags, sizeof(kStudioOverlayFlags) / sizeof(kStudioOverlayFlags[0]));

    static const LivingFlagEntry kRenderCapFlags[] = {
        {"KUWAHARA", 0}, {"VOL_CLOUDS", 1}, {"BOKEH_DOF", 2},
        {"HDR10", 3}, {"RADIANCE_CASCADES", 4}, {"TRANSMISSION", 5},
        {"BINDING_ARRAY", 6}, {"VISBUF_MESHLETS", 7}, {"DH_RT", 8},
    };
    push_flag_table(L, "RenderCapFlag", kRenderCapFlags, sizeof(kRenderCapFlags) / sizeof(kRenderCapFlags[0]));

    static const LivingFlagEntry kClothPinSlots[] = {
        {"CAPE_SHOULDER", 0}, {"CAPE_HEM", 1}, {"SKIRT_WAIST", 2},
        {"HAIR_ROOT", 3}, {"SLEEVE_CUFF", 4}, {"SASH_BELT", 5},
    };
    push_flag_table(L, "ClothPinSlot", kClothPinSlots, sizeof(kClothPinSlots) / sizeof(kClothPinSlots[0]));
}

// ============================================================================
// SapphireHostApi v5.6 Pillar 05 Sim Surface: Coop, Save, Ugc & LiveOps
// 100% G2-deterministic (0 RTT/loss leakage), complete_input_barrier enforced!
// ============================================================================
static void open_v56_pillar5_sim_surface(lua_State* L)
{
    auto reg_ro_global = [](lua_State* L2, const char* name, const luaL_Reg* funcs) {
        lua_createtable(L2, 0, 8);
        for (const luaL_Reg* f = funcs; f->name; ++f)
        {
            lua_pushcfunction(L2, f->func, f->name);
            lua_setfield(L2, -2, f->name);
        }
        lua_setreadonly(L2, -1, 1);
        lua_setglobal(L2, name);
    };
    // Coop (kGrantSimCoop)
    auto coop_is_confirmed = [](lua_State* L) -> int {
        require_grant(L, kGrantSimCoop, "Coop");
        auto& hs = host_state(L);
        if (!hs.confirmed_tick)
        {
            hs.barrier_abort = hs.hook_depth > 0;
            luaL_error(L, "input barrier: Coop.is_confirmed_tick on a predicted tick undoes this hook until the inputs are complete");
        }
        lua_pushboolean(L, 1);
        return 1;
    };
    auto coop_is_predicted = [](lua_State* L) -> int {
        require_grant(L, kGrantSimCoop, "Coop");
        lua_pushboolean(L, host_state(L).confirmed_tick ? 0 : 1);
        return 1;
    };
    auto coop_profile_fast = [](lua_State* L) -> int {
        require_grant(L, kGrantSimCoop, "Coop");
        lua_pushunsigned(L, 1u); // profile_id (desktop_aaa_500k)
        lua_pushunsigned(L, 4u); // max_players (4-player co-op cap)
        lua_pushunsigned(L, 4u); // active_players
        lua_pushunsigned(L, 1u); // authority_slot_mask
        return 4;
    };
    auto coop_session_limits = [](lua_State* L) -> int {
        require_grant(L, kGrantSimCoop, "Coop");
        lua_pushunsigned(L, Pillar5BatchHost::kNumPeers);
        lua_pushunsigned(L, 8u);
        lua_pushunsigned(L, 64u);
        lua_pushunsigned(L, 12u);
        return 4;
    };
    auto coop_read_peers = [](lua_State* L) -> int {
        require_grant(L, kGrantSimCoop, "Coop");
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int max_p = luaL_checkinteger(L, 2);
        if (max_p < 0 || size_t(max_p) * sizeof(CoopPeerRow32) > len)
            luaL_error(L, "Coop.read_peers_batch buffer too small");
        lua_pushunsigned(L, host_state(L).p5_host.read_peers_batch_bytes(out, uint32_t(max_p)));
        return 1;
    };
    auto coop_request_vote = [](lua_State* L) -> int {
        require_grant(L, kGrantSimCoop, "Coop");
        uint32_t days = luaL_checkunsigned(L, 1);
        const bool known = time_skip_mode_ok(L, 2);
        auto& hs = host_state(L);
        const char* err = hs.confirmed_tick && !known ? "invalid_arg" : hs.p5_host.try_calendar_vote(days);
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto coop_cancel_vote = [](lua_State* L) -> int {
        require_grant(L, kGrantSimCoop, "Coop");
        auto& hs = host_state(L);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        lua_pushnil(L);
        return 1;
    };
    auto coop_vote_state = [](lua_State* L) -> int {
        require_grant(L, kGrantSimCoop, "Coop");
        auto& hs = host_state(L);
        lua_pushboolean(L, hs.p5_host.calendar_votes > 0 ? 1 : 0);
        lua_pushunsigned(L, hs.p5_host.calendar_votes);
        lua_pushunsigned(L, 1u);
        lua_pushunsigned(L, Pillar5BatchHost::kNumPeers);
        lua_pushunsigned(L, uint32_t(hs.current_tick));
        return 5;
    };
    auto coop_player_actor = [](lua_State* L) -> int {
        require_grant(L, kGrantSimCoop, "Coop");
        const double slot = luaL_checknumber(L, 1);
        const auto& p5 = host_state(L).p5_host;
        for (uint32_t i = 0; i < 4u; ++i) // the 4 players of Coop.profile_fast
        {
            if (double(p5.peers[i].slot_id) == slot && (p5.peers[i].flags & 1u))
            {
                lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(p5.peers[i].actor_h64)), TAG_ENTITY);
                return 1;
            }
        }
        lua_pushnil(L);
        return 1;
    };
    lua_createtable(L, 0, 9);
    lua_pushinteger(L, int(sizeof(CoopPeerRow32))); lua_setfield(L, -2, "COOP_PEER_ROW_STRIDE");
    lua_pushcfunction(L, coop_cancel_vote, "cancel_time_vote");       lua_setfield(L, -2, "cancel_time_vote");
    lua_pushcfunction(L, coop_is_confirmed, "is_confirmed_tick");     lua_setfield(L, -2, "is_confirmed_tick");
    lua_pushcfunction(L, coop_is_predicted, "is_predicted_tick");     lua_setfield(L, -2, "is_predicted_tick");
    lua_pushcfunction(L, coop_player_actor, "player_actor");          lua_setfield(L, -2, "player_actor");
    lua_pushcfunction(L, coop_profile_fast, "profile_fast");          lua_setfield(L, -2, "profile_fast");
    lua_pushcfunction(L, coop_read_peers, "read_peers_batch");        lua_setfield(L, -2, "read_peers_batch");
    lua_pushcfunction(L, coop_request_vote, "request_calendar_vote"); lua_setfield(L, -2, "request_calendar_vote");
    lua_pushcfunction(L, coop_session_limits, "session_limits_fast"); lua_setfield(L, -2, "session_limits_fast");
    lua_pushcfunction(L, coop_vote_state, "time_vote_state_fast");    lua_setfield(L, -2, "time_vote_state_fast");
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Coop");

    // Save (kGrantSimSave)
    auto save_snapshot_meta = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        auto& hs = host_state(L);
        lua_pushunsigned(L, hs.p5_host.checkpoint_gen);
        lua_pushunsigned(L, 6u);
        lua_pushunsigned(L, uint32_t(hs.current_tick));
        lua_pushunsigned(L, 4096u);
        return 4;
    };
    auto save_dirty_stripes = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        lua_pushunsigned(L, 2u);
        lua_pushunsigned(L, 64u);
        lua_pushunsigned(L, 8192u);
        return 3;
    };
    auto save_checkpoint = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        const char* err = host_state(L).p5_host.try_save_checkpoint();
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto save_kv_has = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        size_t kl = 0;
        const char* k = luaL_checklstring(L, 1, &kl);
        lua_pushboolean(L, find_key_slot(host_state(L).save_kv, k, kl) != nullptr);
        return 1;
    };

    auto save_kv_delete = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        size_t kl = 0;
        const char* k = luaL_checklstring(L, 1, &kl);
        auto& hs = host_state(L);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        V5SaveSlot* s = find_key_slot(hs.save_kv, k, kl);
        if (!s)
        {
            lua_pushliteral(L, "not_found");
            return 1;
        }
        *s = V5SaveSlot{};
        lua_pushnil(L);
        return 1;
    };

    auto save_kv_get = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        size_t kl = 0;
        const char* k = luaL_checklstring(L, 1, &kl);
        const V5SaveSlot* s = find_key_slot(host_state(L).save_kv, k, kl);
        if (s)
            lua_pushlstring(L, s->val, s->val_len);
        else
            lua_pushnil(L);
        return 1;
    };

    // The runner keeps 64 keys of 1..63 bytes with values of at most 256 bytes.
    auto save_kv_set = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        size_t kl = 0, vl = 0;
        const char* k = luaL_checklstring(L, 1, &kl);
        const char* v = luaL_checklstring(L, 2, &vl);
        auto& hs = host_state(L);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        if (!host_key_ok(kl) || vl > sizeof(V5SaveSlot::val))
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        V5SaveSlot* s = claim_key_slot(hs.save_kv, k, kl);
        if (!s)
        {
            lua_pushliteral(L, "cmd_ring_full");
            return 1;
        }
        std::memcpy(s->val, v, vl);
        s->val_len = uint16_t(vl);
        lua_pushnil(L);
        return 1;
    };

    auto save_board = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        (void)luaL_checkinteger(L, 1);
        lua_pushnumber(L, 0.0);
        return 1;
    };
    auto save_set_board = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        (void)luaL_checkinteger(L, 1);
        (void)luaL_checknumber(L, 2);
        lua_pushnil(L);
        return 1;
    };
    auto save_state = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        (void)luaL_checkstring(L, 1);
        if (lua_istable(L, 2))
            lua_pushvalue(L, 2);
        else
            lua_createtable(L, 0, 0);
        return 1;
    };
    auto save_state_v2 = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        (void)luaL_checkstring(L, 1);
        (void)luaL_checkinteger(L, 2);
        if (lua_istable(L, 3))
            lua_pushvalue(L, 3);
        else
            lua_createtable(L, 0, 0);
        return 1;
    };
    auto save_on_cb = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "Save");
        luaL_checktype(L, 1, LUA_TFUNCTION);
        return 0;
    };
    static const luaL_Reg kSaveLib[] = {
        {"board", save_board},
        {"dirty_stripes_fast", save_dirty_stripes},
        {"kv_delete", save_kv_delete},
        {"kv_get", save_kv_get},
        {"kv_has", save_kv_has},
        {"kv_set", save_kv_set},
        {"on_config_changed", save_on_cb},
        {"on_migrate", save_on_cb},
        {"request_checkpoint", save_checkpoint},
        {"set_board", save_set_board},
        {"snapshot_meta_fast", save_snapshot_meta},
        {"state", save_state},
        {"state_v2", save_state_v2},
        {nullptr, nullptr},
    };
    reg_ro_global(L, "Save", kSaveLib);

    // Ugc (kGrantSimUgc)
    auto ugc_import_bp = [](lua_State* L) -> int {
        require_grant(L, kGrantSimUgc, "Ugc");
        const char* err = host_state(L).p5_host.try_ugc_import();
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    static const luaL_Reg kUgcLib[] = {
        {"import_blueprint", ugc_import_bp},
        {nullptr, nullptr},
    };
    reg_ro_global(L, "Ugc", kUgcLib);

    // LiveOps (kGrantSimSave / kGrantSimUgc)
    auto liveops_rev = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "LiveOps");
        lua_pushunsigned(L, 506u);
        lua_pushunsigned(L, 1u);
        lua_pushunsigned(L, 0u);
        return 3;
    };
    auto liveops_flag = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "LiveOps");
        (void)luaL_checkstring(L, 1);
        lua_pushboolean(L, 1);
        return 1;
    };
    auto liveops_sched = [](lua_State* L) -> int {
        require_grant(L, kGrantSimSave, "LiveOps");
        (void)luaL_checkstring(L, 1);
        lua_pushboolean(L, 1);
        lua_pushunsigned(L, 14u);
        return 2;
    };
    auto liveops_quota = [](lua_State* L) -> int {
        require_grant(L, kGrantSimUgc, "LiveOps");
        lua_pushunsigned(L, 64u);
        lua_pushunsigned(L, 256u);
        lua_pushunsigned(L, 0u);
        return 3;
    };
    static const luaL_Reg kLiveOpsLib[] = {
        {"content_revision_fast", liveops_rev},
        {"event_schedule_active", liveops_sched},
        {"feature_flag", liveops_flag},
        {"has_patch", liveops_flag},
        {"ugc_quota_fast", liveops_quota},
        {nullptr, nullptr},
    };
    reg_ro_global(L, "LiveOps", kLiveOpsLib);
}

// ============================================================================
// SapphireHostApi v5.3 Native Sim Physics, Character, Vehicles & CollisionLayer
// Zero-alloc batch fast paths, canonical IDL Sim grants (kGrantSimPhysics=1<<3,
// kGrantSimVehicles=1<<28), frozen RayReq32/RayHit32/PhysCmd32/WheelContact32 ABI.
// ============================================================================
static inline uint64_t check_handle64_any(lua_State* L, int idx, const char* fn_name)
{
    luaL_checktype(L, idx, LUA_TLIGHTUSERDATA);
    const int tag = lua_lightuserdatatag(L, idx);
    if (!is_valid_handle64_tag(tag))
        luaL_error(L, "%s rejects non-handle lightuserdata (tag %d)", fn_name, tag);
    return static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdata(L, idx)));
}

static inline uint64_t opt_collision_mask(lua_State* L, int idx, uint64_t def_mask = ~0ULL)
{
    if (lua_isnoneornil(L, idx))
        return def_mask;
    uint64_t m = 0;
    if (read_bitmask64(L, idx, m))
        return m;
    if (lua_isnumber(L, idx))
        return uint64_t(lua_tounsigned(L, idx));
    return def_mask;
}

static int v5_collision_layer_mask(lua_State* L)
{
    uint64_t mask = 0;
    const int n = lua_gettop(L);
    for (int i = 1; i <= n; ++i)
    {
        const int bit = luaL_checkinteger(L, i);
        luaL_argcheck(L, bit >= 0 && bit < 64, i, "CollisionLayer ordinal out of range 0..63");
        mask |= (1ULL << bit);
    }
    push_bitmask64(L, mask);
    return 1;
}

static int v5_phys_pack_handle(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int off = luaL_checkinteger(L, 2);
    luaL_argcheck(L, off >= 0 && size_t(off) + 8 <= len, 2, "offset out of range");
    const uint64_t h = check_handle64_any(L, 3, "Physics.pack_handle");
    std::memcpy(p + off, &h, sizeof(h));
    return 0;
}

// Unit direction of a ray: any finite length but zero is accepted, because max_dist alone sets the range.
static void check_ray_dir(lua_State* L, int idx, float out[3])
{
    const float* d = luaL_checkvector(L, idx);
    const double x = d[0], y = d[1], z = d[2];
    const double len = std::sqrt(x * x + y * y + z * z);
    if (!std::isfinite(len) || !(len > 0.0))
        luaL_error(L, "invalid_arg: ray direction must be finite and not zero");
    out[0] = canon_f32(float(x / len));
    out[1] = canon_f32(float(y / len));
    out[2] = canon_f32(float(z / len));
}

static int v5_phys_pack_ray(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int idx = luaL_checkinteger(L, 2);
    luaL_argcheck(L, idx >= 0 && (size_t(idx) + 1u) * sizeof(RayReq32) <= len, 2, "RayReq32 index out of range");
    const float* orig = luaL_checkvector(L, 3);
    float dir[3];
    check_ray_dir(L, 4, dir);
    const float max_dist = static_cast<float>(luaL_checknumber(L, 5));
    const uint64_t mask = opt_collision_mask(L, 6, ~0ULL);
    RayReq32 req{};
    req.ox = canon_f32(orig[0]);
    req.oy = canon_f32(orig[1]);
    req.oz = canon_f32(orig[2]);
    req.dx = canon_f32(dir[0] * max_dist);
    req.dy = canon_f32(dir[1] * max_dist);
    req.dz = canon_f32(dir[2] * max_dist);
    req.layer_mask_u64 = mask;
    std::memcpy(p + size_t(idx) * sizeof(RayReq32), &req, sizeof(RayReq32));
    return 0;
}

static int v5_phys_unpack_ray_hit(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    size_t len = 0;
    const auto* p = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int idx = luaL_checkinteger(L, 2);
    luaL_argcheck(L, idx >= 0 && (size_t(idx) + 1u) * sizeof(RayHit32) <= len, 2, "RayHit32 index out of range");
    RayHit32 hit{};
    std::memcpy(&hit, p + size_t(idx) * sizeof(RayHit32), sizeof(RayHit32));
    const bool ok = (hit.hit_flags & 1u) != 0 && hit.entity != 0;
    lua_pushboolean(L, ok);
    if (ok)
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(hit.entity)), TAG_ENTITY);
    else
        lua_pushnil(L);
    lua_pushnumber(L, canon_f64(double(hit.distance_m)));
    lua_pushvector(L, canon_f32(hit.nx), canon_f32(hit.ny), canon_f32(hit.nz));
    lua_pushunsigned(L, hit.material_id);
    lua_pushunsigned(L, hit.hit_flags);
    return 6;
}

static int v5_phys_pack_cmd(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    size_t len = 0;
    auto* p = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int idx = luaL_checkinteger(L, 2);
    luaL_argcheck(L, idx >= 0 && (size_t(idx) + 1u) * sizeof(PhysCmd32) <= len, 2, "PhysCmd32 index out of range");
    const uint32_t op = luaL_checkunsigned(L, 3);
    const uint64_t target = check_handle64_any(L, 4, "Physics.pack_cmd");
    const float* v0 = luaL_checkvector(L, 5);
    const float s0 = static_cast<float>(luaL_optnumber(L, 6, 0.0));
    const uint32_t flags = luaL_optunsigned(L, 7, 1u);
    PhysCmd32 cmd{};
    cmd.op = static_cast<uint16_t>(op & 0xFFFFu);
    cmd.flags = static_cast<uint16_t>(flags & 0xFFFFu);
    cmd.aux_u32 = 0;
    cmd.target = target;
    cmd.vx = canon_f32(v0[0]);
    cmd.vy = canon_f32(v0[1]);
    cmd.vz = canon_f32(v0[2]);
    cmd.s0 = canon_f32(s0);
    std::memcpy(p + size_t(idx) * sizeof(PhysCmd32), &cmd, sizeof(PhysCmd32));
    return 0;
}

static int v5_phys_raycast(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    const float* orig = luaL_checkvector(L, 1);
    float dir[3];
    check_ray_dir(L, 2, dir);
    const float max_dist = static_cast<float>(luaL_checknumber(L, 3));
    const uint64_t mask = opt_collision_mask(L, 4, ~0ULL);
    ++hs.phys_host.single_calls;
    const RayHit32 hit = hs.phys_host.raycast_3d(
        orig[0], orig[1], orig[2],
        dir[0] * max_dist, dir[1] * max_dist, dir[2] * max_dist, mask);
    if ((hit.hit_flags & 1u) == 0 || hit.entity == 0)
    {
        lua_pushnil(L);
        return 1;
    }
    lua_createtable(L, 0, 5);
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(hit.entity)), TAG_ENTITY);
    lua_setfield(L, -2, "entity");
    lua_pushnumber(L, canon_f64(double(hit.distance_m)));
    lua_setfield(L, -2, "distance");
    lua_pushvector(L,
                   canon_f32(orig[0] + dir[0] * hit.distance_m),
                   canon_f32(orig[1] + dir[1] * hit.distance_m),
                   canon_f32(orig[2] + dir[2] * hit.distance_m));
    lua_setfield(L, -2, "point");
    lua_pushvector(L, canon_f32(hit.nx), canon_f32(hit.ny), canon_f32(hit.nz));
    lua_setfield(L, -2, "normal");
    lua_pushunsigned(L, hit.material_id);
    lua_setfield(L, -2, "material_id");
    return 1;
}

static int v5_phys_raycast_fast(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    const float* orig = luaL_checkvector(L, 1);
    float dir[3];
    check_ray_dir(L, 2, dir);
    const float max_dist = static_cast<float>(luaL_checknumber(L, 3));
    const uint64_t mask = opt_collision_mask(L, 4, ~0ULL);
    ++hs.phys_host.single_calls;
    const RayHit32 hit = hs.phys_host.raycast_3d(
        orig[0], orig[1], orig[2],
        dir[0] * max_dist, dir[1] * max_dist, dir[2] * max_dist, mask);
    const bool ok = (hit.hit_flags & 1u) != 0 && hit.entity != 0;
    lua_pushboolean(L, ok);
    if (ok)
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(hit.entity)), TAG_ENTITY);
    else
        lua_pushnil(L);
    const float d = ok ? hit.distance_m : 0.0f;
    lua_pushvector(L,
                   canon_f32(orig[0] + dir[0] * d),
                   canon_f32(orig[1] + dir[1] * d),
                   canon_f32(orig[2] + dir[2] * d));
    lua_pushvector(L, canon_f32(hit.nx), canon_f32(hit.ny), canon_f32(hit.nz));
    lua_pushnumber(L, canon_f64(double(hit.distance_m)));
    lua_pushunsigned(L, hit.material_id);
    return 6;
}

static int v5_phys_raycast_batch(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    size_t rlen = 0, olen = 0;
    const auto* req = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
    auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int count = whole_arg(L, 3);
    luaL_argcheck(L, count >= 0 && count <= 1024 &&
                         size_t(count) * sizeof(RayReq32) <= rlen &&
                         size_t(count) * sizeof(RayHit32) <= olen,
                  3, "raycast_batch buffer bounds");
    const uint32_t traced = hs.phys_host.raycast_batch_bytes(req, out, uint32_t(count));
    lua_pushunsigned(L, traced);
    return 1;
}

static int v5_phys_sweep_batch(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    size_t rlen = 0, olen = 0;
    const auto* req_raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
    auto* out_raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int count = whole_arg(L, 3);
    luaL_argcheck(L, count >= 0 && count <= 512 &&
                         size_t(count) * sizeof(SweepReq48) <= rlen &&
                         size_t(count) * sizeof(SweepHit48) <= olen,
                  3, "sweep_batch buffer bounds");
    ++hs.phys_host.batch_calls;
    for (int i = 0; i < count; ++i)
    {
        SweepReq48 sr{};
        std::memcpy(&sr, req_raw + size_t(i) * sizeof(SweepReq48), sizeof(SweepReq48));
        const RayHit32 rh = hs.phys_host.raycast_3d(sr.ox, sr.oy, sr.oz, sr.dx, sr.dy, sr.dz, sr.layer_mask());
        SweepHit48 sh{};
        sh.entity = rh.entity;
        const float len_sq = sr.dx * sr.dx + sr.dy * sr.dy + sr.dz * sr.dz;
        const float max_d = (len_sq > 1e-12f) ? std::sqrt(len_sq) : 1.0f;
        sh.fraction = (rh.hit_flags & 1u) ? canon_f32(rh.distance_m / max_d) : -1.0f;
        sh.cx = canon_f32(sr.ox + sr.dx * (sh.fraction >= 0.0f ? sh.fraction : 0.0f));
        sh.cy = canon_f32(sr.oy + sr.dy * (sh.fraction >= 0.0f ? sh.fraction : 0.0f));
        sh.cz = canon_f32(sr.oz + sr.dz * (sh.fraction >= 0.0f ? sh.fraction : 0.0f));
        sh.nx = rh.nx; sh.ny = rh.ny; sh.nz = rh.nz;
        sh.penetration_m = 0.0f;
        sh.subshape_id = rh.subshape_id;
        sh.material_id = rh.material_id;
        sh.hit_flags = rh.hit_flags;
        std::memcpy(out_raw + size_t(i) * sizeof(SweepHit48), &sh, sizeof(SweepHit48));
    }
    lua_pushinteger(L, count);
    return 1;
}

// Penetration depth of the query shape at `c` in the box of body `b`; 0 when they do not touch.
// Shapes: 0 sphere {r}, 1 box {hx, hy, hz}, 2 capsule and 3 cylinder {r, half_h}, both along Y.
static float overlap_depth(const PhysicsBatchHost::Body& b, const SweepReq48& q) noexcept
{
    const float c[3] = {q.ox, q.oy, q.oz};
    float lo[3], hi[3];
    for (int a = 0; a < 3; ++a)
    {
        const float seg = (a == 1 && q.shape_kind >= 2) ? q.dim_y : 0.0f; // half length of the axis segment
        lo[a] = c[a] - seg - (q.shape_kind == 1 ? (a == 0 ? q.dim_x : a == 1 ? q.dim_y : q.dim_z) : 0.0f);
        hi[a] = c[a] + seg + (q.shape_kind == 1 ? (a == 0 ? q.dim_x : a == 1 ? q.dim_y : q.dim_z) : 0.0f);
    }
    const float r = q.shape_kind == 1 ? 0.0f : q.dim_x;
    float inside = 3.4e38f; // smallest push-out along an axis when the core box meets the body box
    float gap2 = 0.0f, gap_xz2 = 0.0f, gap_y = 0.0f;
    bool apart = false;
    for (int a = 0; a < 3; ++a)
    {
        const float g = std::max(b.min_p[a] - hi[a], lo[a] - b.max_p[a]); // > 0: a gap on this axis
        if (g > 0.0f)
        {
            apart = true;
            gap2 += g * g;
            if (a == 1) gap_y = g; else gap_xz2 += g * g;
        }
        inside = std::min(inside, -g);
    }
    if (q.shape_kind == 1)
        return apart ? 0.0f : inside;
    if (q.shape_kind == 3) // flat ends: the radius counts across the axis only
    {
        if (gap_y > 0.0f)
            return 0.0f;
        const float side = r - std::sqrt(gap_xz2);
        const float along = std::min(b.max_p[1] - lo[1], hi[1] - b.min_p[1]);
        return side > 0.0f ? std::min(gap_xz2 > 0.0f ? side : inside + r, along) : 0.0f;
    }
    if (!apart)
        return inside + r;
    const float d = r - std::sqrt(gap2);
    return d > 0.0f ? d : 0.0f;
}

// Physics.overlap_batch(req, out, count, max_hits): SweepReq48 with a zero displacement in, SweepHit48 out.
// Request i owns rows i*max_hits .. (i+1)*max_hits: hits by penetration descending, then entity ascending,
// then filler rows that are zero except fraction = -1. Returns the number of hit rows.
static int v5_phys_overlap_batch(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    size_t rlen = 0, olen = 0;
    const auto* req_raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
    auto* out_raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int count = whole_arg(L, 3);
    const int max_hits = luaL_checkinteger(L, 4);
    luaL_argcheck(L, max_hits >= 1 && max_hits <= 64, 4, "overlap_batch takes 1..64 hits per request");
    luaL_argcheck(L, count >= 0 && count <= 512 &&
                         size_t(count) * sizeof(SweepReq48) <= rlen &&
                         size_t(count) * size_t(max_hits) * sizeof(SweepHit48) <= olen,
                  3, "overlap_batch buffer bounds");
    luaL_argcheck(L, count == 0 || req_raw != out_raw, 2, "overlap_batch needs two buffers");
    ++hs.phys_host.batch_calls;
    uint32_t total = 0;
    for (int i = 0; i < count; ++i)
    {
        SweepReq48 q{};
        std::memcpy(&q, req_raw + size_t(i) * sizeof(SweepReq48), sizeof(SweepReq48));
        bool ok = q.dx == 0.0f && q.dy == 0.0f && q.dz == 0.0f && q.shape_kind <= 3;
        for (const float v : {q.ox, q.oy, q.oz, q.dim_x, q.dim_y, q.dim_z})
            ok = ok && std::isfinite(v);
        SweepHit48 rows[64];
        int n = 0;
        for (uint32_t k = 0; ok && k < PhysicsBatchHost::kNumBodies; ++k)
        {
            const PhysicsBatchHost::Body& b = hs.phys_host.bodies[k];
            const float depth = (b.layer_bit & q.layer_mask()) ? overlap_depth(b, q) : 0.0f;
            if (!(depth > 0.0f))
                continue;
            SweepHit48 h{};
            h.entity = b.handle;
            h.cx = canon_f32(q.ox < b.min_p[0] ? b.min_p[0] : q.ox > b.max_p[0] ? b.max_p[0] : q.ox);
            h.cy = canon_f32(q.oy < b.min_p[1] ? b.min_p[1] : q.oy > b.max_p[1] ? b.max_p[1] : q.oy);
            h.cz = canon_f32(q.oz < b.min_p[2] ? b.min_p[2] : q.oz > b.max_p[2] ? b.max_p[2] : q.oz);
            h.ny = 1.0f;
            h.penetration_m = canon_f32(depth);
            h.material_id = b.mat_id;
            h.hit_flags = 1u;
            int at = n < max_hits ? n++ : max_hits;
            while (at > 0 && (rows[at - 1].penetration_m < h.penetration_m ||
                              (rows[at - 1].penetration_m == h.penetration_m && rows[at - 1].entity > h.entity)))
            {
                if (at < max_hits)
                    rows[at] = rows[at - 1];
                --at;
            }
            if (at < max_hits)
                rows[at] = h;
        }
        total += uint32_t(n);
        for (; n < max_hits; ++n)
        {
            rows[n] = SweepHit48{};
            rows[n].fraction = -1.0f;
        }
        std::memcpy(out_raw + size_t(i) * size_t(max_hits) * sizeof(SweepHit48), rows, size_t(max_hits) * sizeof(SweepHit48));
    }
    lua_pushunsigned(L, total);
    return 1;
}

// Physics.request_force_field(desc, key): the handle comes with Events.Physics.force_field_result.
static int v5_phys_request_force_field(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    luaL_checktype(L, 1, LUA_TTABLE);
    size_t klen = 0;
    const char* key = luaL_checklstring(L, 2, &klen);
    static const char* const kKinds[] = {"radial_impulse", "radial_force", "directional", "vortex", "linear_drag", "buoyancy_zone"};
    uint32_t kind = 6;
    lua_getfield(L, 1, "kind");
    const char* ks = check_name(L, -1);
    for (uint32_t i = 0; i < 6; ++i)
        if (std::strcmp(ks, kKinds[i]) == 0)
            kind = i;
    lua_getfield(L, 1, "pos");
    const float* pos = luaL_checkvector(L, -1);
    lua_getfield(L, 1, "radius_m");
    const float radius = static_cast<float>(luaL_checknumber(L, -1));
    lua_getfield(L, 1, "strength");
    const float strength = static_cast<float>(luaL_checknumber(L, -1));
    lua_getfield(L, 1, "dir");
    const float* dir = lua_isnil(L, -1) ? nullptr : luaL_checkvector(L, -1);
    const auto finite3 = [](const float* v) { return std::isfinite(v[0]) && std::isfinite(v[1]) && std::isfinite(v[2]); };
    if (kind == 6 || !host_key_ok(klen) || std::memchr(key, 0, klen) || !finite3(pos) || (dir && !finite3(dir)) ||
        !std::isfinite(strength) || !std::isfinite(radius) || !(radius > 0.0f))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    uint64_t h = 0;
    if (hs.cmd_ring.count >= SapphireCmdRing::kCapacity || hs.keyed_result_count >= hs.keyed_results.size() ||
        !hs.force_fields.open(KIND_FORCE_FIELD, h))
    {
        lua_pushliteral(L, "cmd_ring_full");
        return 1;
    }
    uint32_t rs[2];
    std::memcpy(&rs[0], &radius, 4);
    std::memcpy(&rs[1], &strength, 4);
    hs.cmd_ring.push(0x033Au, kind, h, (uint64_t(rs[1]) << 32) | rs[0]);
    hs.queue_keyed_result("force_field_result", "field", key, klen, h, TAG_ZONE);
    lua_pushnil(L);
    return 1;
}

static int v5_phys_destroy_force_field(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Physics.destroy_force_field");
    if (!hs.force_fields.is_live(KIND_FORCE_FIELD, h))
        lua_pushliteral(L, "stale_handle");
    else if (!hs.cmd_ring.push(0x033Bu, 0u, h, 0ULL))
        lua_pushliteral(L, "cmd_ring_full");
    else
    {
        hs.force_fields.close(KIND_FORCE_FIELD, h);
        lua_pushnil(L);
    }
    return 1;
}

static int v5_phys_submit_batch(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int count = whole_arg(L, 2);
    if (const char* err = batch_size_error(count, len, sizeof(PhysCmd32), 512))
    {
        lua_pushstring(L, err);
        return 1;
    }
    const uint32_t ok = hs.phys_host.drain_phys_batch_bytes(raw, uint32_t(count));
    if (ok != uint32_t(count))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    lua_pushnil(L);
    return 1;
}

static int v5_phys_read_bodies_batch(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    size_t hlen = 0, olen = 0;
    const auto* hbuf = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &hlen));
    auto* obuf = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int count = whole_arg(L, 3);
    luaL_argcheck(L, count >= 0 && count <= 512 &&
                         size_t(count) * sizeof(uint64_t) <= hlen &&
                         size_t(count) * sizeof(BodyState48) <= olen,
                  3, "read_bodies_batch buffer bounds");
    check_two_buffers(L, count, hbuf, obuf, 2);
    const uint32_t n = hs.phys_host.read_bodies_batch_bytes(hbuf, obuf, uint32_t(count));
    lua_pushunsigned(L, n);
    return 1;
}

static int v5_phys_read_contacts_batch(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    size_t olen = 0;
    auto* obuf = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &olen));
    const int max_c = luaL_checkinteger(L, 2);
    luaL_argcheck(L, max_c >= 0 && size_t(max_c) * sizeof(ContactEvent48) <= olen, 2, "read_contacts_batch bounds");
    const uint32_t n = uint32_t(max_c) < hs.phys_host.contact_count ? uint32_t(max_c) : hs.phys_host.contact_count;
    if (n > 0)
        std::memcpy(obuf, hs.phys_host.contacts, size_t(n) * sizeof(ContactEvent48));
    lua_pushunsigned(L, n);
    return 1;
}

static int v5_phys_vec_cmd(lua_State* L, PhysCmdOp op, const char* name)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, name);
    const float* v = luaL_checkvector(L, 2);
    ++hs.phys_host.single_calls;
    if (!hs.phys_host.apply_phys_cmd(op, 1u, 0u, h, v[0], v[1], v[2], 0.0f))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    lua_pushnil(L);
    return 1;
}

static int v5_phys_impulse(lua_State* L)     { return v5_phys_vec_cmd(L, PHYS_CMD_IMPULSE, "Physics.impulse"); }
static int v5_phys_apply_force(lua_State* L) { return v5_phys_vec_cmd(L, PHYS_CMD_APPLY_FORCE, "Physics.apply_force"); }
static int v5_phys_set_vel(lua_State* L)     { return v5_phys_vec_cmd(L, PHYS_CMD_SET_VEL, "Physics.set_velocity"); }

static int v5_phys_request_joint(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    (void)luaL_checkstring(L, 1);
    const uint64_t a = check_handle64_any(L, 2, "Physics.request_joint");
    const uint64_t b = check_handle64_any(L, 3, "Physics.request_joint");
    size_t klen = 0;
    const char* key = luaL_checklstring(L, 5, &klen);
    if (klen == 0)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    if (!hs.cmd_ring.push(0x130Bu, hs.phys_host.next_joint_id, a, b))
    {
        lua_pushliteral(L, "cmd_ring_full");
        return 1;
    }
    ++hs.phys_host.next_joint_id;
    (void)key;
    lua_pushnil(L);
    return 1;
}

static int v5_phys_destroy_joint(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    const uint64_t j = check_handle64_any(L, 1, "Physics.destroy_joint");
    if (hs.cmd_ring.push(0x0307u, 0u, j, 0ULL))
        lua_pushnil(L);
    else
        lua_pushliteral(L, "cmd_ring_full");
    return 1;
}

static int v5_phys_sample_water(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    const float* p = luaL_checkvector(L, 1);
    constexpr float kWaterSurfaceY = 0.0f;
    const bool in_water = p[1] <= kWaterSurfaceY;
    const float depth = in_water ? canon_f32(kWaterSurfaceY - p[1]) : 0.0f;
    lua_pushboolean(L, in_water);
    lua_pushnumber(L, double(kWaterSurfaceY));
    lua_pushvector(L, 0.0f, 1.0f, 0.0f);
    lua_pushvector(L, 0.5f, 0.0f, 0.0f);
    lua_pushnumber(L, canon_f64(double(depth)));
    lua_pushnumber(L, 0.0);
    return 6;
}

static int v5_phys_world_stats(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Physics");
    auto& hs = host_state(L);
    uint32_t awake = 0;
    for (uint32_t i = 0; i < PhysicsBatchHost::kNumBodies; ++i)
        if (hs.phys_host.bodies[i].flags & 2u)
            ++awake;
    lua_createtable(L, 0, 5);
    lua_pushunsigned(L, awake); lua_setfield(L, -2, "active_bodies");
    lua_pushunsigned(L, PhysicsBatchHost::kNumBodies - awake); lua_setfield(L, -2, "sleeping_bodies");
    lua_pushunsigned(L, hs.phys_host.contact_count); lua_setfield(L, -2, "contact_count");
    lua_pushunsigned(L, hs.phys_host.static_bp_epoch); lua_setfield(L, -2, "static_bp_epoch");
    lua_pushunsigned(L, uint32_t(hs.phys_host.cmds_processed)); lua_setfield(L, -2, "cmds_processed");
    return 1;
}

static int v5_phys_determinism_hash(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS | GRANT_TEST, "Physics.determinism_hash");
    auto& hs = host_state(L);
    const uint64_t h = hs.phys_host.state_digest();
    lua_pushunsigned(L, uint32_t(h & 0xFFFFFFFFu));
    lua_pushunsigned(L, uint32_t(h >> 32));
    return 2;
}

// --- Character.* (sapphire.physics grant = 1ULL << 3) ---
static int v5_char_move_wish(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Character");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Character.move_wish");
    const float* v = luaL_checkvector(L, 2);
    ++hs.phys_host.single_calls;
    if (hs.phys_host.apply_phys_cmd(PHYS_CMD_CHAR_MOVE_WISH, 1u, 0u, h, v[0], v[1], v[2], 0.0f))
        lua_pushnil(L);
    else
        lua_pushliteral(L, "invalid_arg");
    return 1;
}

static int v5_char_jump(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Character");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Character.jump");
    const float scale = static_cast<float>(luaL_optnumber(L, 2, 1.0));
    ++hs.phys_host.single_calls;
    if (hs.phys_host.apply_phys_cmd(PHYS_CMD_CHAR_JUMP, 1u, 0u, h, 0.0f, 6.5f * scale, 0.0f, 0.0f))
        lua_pushnil(L);
    else
        lua_pushliteral(L, "invalid_arg");
    return 1;
}

static int v5_char_dash(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Character");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Character.dash");
    const float* d = luaL_checkvector(L, 2);
    const float dist = static_cast<float>(luaL_checknumber(L, 3));
    ++hs.phys_host.single_calls;
    if (hs.phys_host.apply_phys_cmd(PHYS_CMD_CHAR_IMPULSE, 1u, 0u, h, d[0] * dist, d[1] * dist, d[2] * dist, 0.0f))
        lua_pushnil(L);
    else
        lua_pushliteral(L, "invalid_arg");
    return 1;
}

static int v5_char_ground_state(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Character");
    (void)check_handle64_any(L, 1, "Character.ground_state");
    lua_createtable(L, 0, 5);
    lua_pushboolean(L, 1); lua_setfield(L, -2, "grounded");
    lua_pushvector(L, 0.0f, 1.0f, 0.0f); lua_setfield(L, -2, "normal");
    lua_pushnumber(L, 0.0); lua_setfield(L, -2, "slope_deg");
    lua_pushliteral(L, "stone"); lua_setfield(L, -2, "surface_mat");
    lua_pushinteger(L, 4); lua_setfield(L, -2, "coyote_ticks");
    return 1;
}

static int v5_char_ground_state_fast(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Character");
    auto& hs = host_state(L);
    (void)check_handle64_any(L, 1, "Character.ground_state_fast");
    lua_pushboolean(L, 1);
    lua_pushvector(L, 0.0f, 1.0f, 0.0f);
    lua_pushnumber(L, 0.0);
    lua_pushunsigned(L, 1u);
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(hs.phys_host.bodies[0].handle)), TAG_ENTITY);
    lua_pushvector(L, 0.0f, 0.0f, 0.0f);
    return 6;
}

static int v5_char_is_grounded(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Character");
    (void)check_handle64_any(L, 1, "Character.is_grounded");
    lua_pushboolean(L, 1);
    return 1;
}

static int v5_char_velocity(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Character");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Character.velocity");
    const uint32_t bi = hs.phys_host.body_index(h);
    const PhysicsBatchHost::Body b = bi == UINT32_MAX ? PhysicsBatchHost::Body{} : hs.phys_host.bodies[bi];
    lua_pushvector(L, canon_f32(b.lin_vel[0]), canon_f32(b.lin_vel[1]), canon_f32(b.lin_vel[2]));
    return 1;
}

static int v5_char_set_mode(lua_State* L)
{
    require_grant(L, GRANT_PHYSICS, "Character");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Character.set_mode");
    static const char* const kModes[] = {"walk", "crouch", "prone", "swim", "dive", "climb", "wall_run",
                                         "glide", "grapple", "swing", "vault", "dash", "driving"}; // MoveMode ordinals
    const char* mode = check_name(L, 2);
    for (uint32_t i = 0; i < sizeof(kModes) / sizeof(kModes[0]); ++i)
    {
        if (std::strcmp(mode, kModes[i]) != 0)
            continue;
        if (hs.cmd_ring.push(0x130Au, i, h, 0ULL))
            lua_pushnil(L);
        else
            lua_pushliteral(L, "cmd_ring_full");
        return 1;
    }
    lua_pushliteral(L, "invalid_arg");
    return 1;
}

static int v5_char_move_batch(lua_State* L)
{
    return v5_phys_submit_batch(L);
}

// --- Vehicles.* (sapphire.vehicles grant = 1ULL << 28) ---
static int v5_veh_set_wheeled_controls(lua_State* L)
{
    require_grant(L, GRANT_VEHICLES, "Vehicles");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Vehicles.set_wheeled_controls");
    luaL_checktype(L, 2, LUA_TTABLE);
    lua_getfield(L, 2, "throttle"); const float throttle = static_cast<float>(luaL_optnumber(L, -1, 0.0)); lua_pop(L, 1);
    lua_getfield(L, 2, "steer");    const float steer    = static_cast<float>(luaL_optnumber(L, -1, 0.0)); lua_pop(L, 1);
    lua_getfield(L, 2, "brake");    const float brake    = static_cast<float>(luaL_optnumber(L, -1, 0.0)); lua_pop(L, 1);
    ++hs.phys_host.single_calls;
    if (!hs.phys_host.apply_phys_cmd(PHYS_CMD_VEHICLE_CONTROLS, 1u, 0u, h, throttle, steer, brake, 0.0f))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    lua_pushnil(L);
    return 1;
}

static int v5_veh_wheel_contacts(lua_State* L)
{
    require_grant(L, GRANT_VEHICLES, "Vehicles");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Vehicles.wheel_contacts");
    size_t olen = 0;
    auto* obuf = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
    const int max_w = luaL_checkinteger(L, 3);
    luaL_argcheck(L, max_w >= 0 && max_w <= 16 && size_t(max_w) * sizeof(WheelContact32) <= olen,
                  3, "wheel_contacts buffer bounds");
    const uint32_t written = hs.phys_host.read_wheel_contacts(h, obuf, uint32_t(max_w));
    lua_pushunsigned(L, written);
    return 1;
}

static int v5_veh_drivetrain_state(lua_State* L)
{
    require_grant(L, GRANT_VEHICLES, "Vehicles");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Vehicles.drivetrain_state");
    const uint32_t bi = hs.phys_host.body_index(h);
    if (bi == UINT32_MAX) // no such vehicle: an engine that does not run
    {
        lua_pushboolean(L, 0);
        lua_pushnumber(L, 0.0);
        lua_pushnumber(L, 0.0);
        lua_pushinteger(L, 0);
        lua_pushnumber(L, 0.0);
        lua_pushboolean(L, 0);
        return 6;
    }
    const auto& b = hs.phys_host.bodies[bi];
    const float spd = std::sqrt(b.lin_vel[0] * b.lin_vel[0] + b.lin_vel[1] * b.lin_vel[1] + b.lin_vel[2] * b.lin_vel[2]);
    lua_pushboolean(L, 1);
    lua_pushnumber(L, canon_f64(double(spd)));
    lua_pushnumber(L, canon_f64(1200.0 + double(spd) * 140.0));
    lua_pushinteger(L, spd > 10.0f ? 2 : 1);
    lua_pushnumber(L, 0.25);
    lua_pushboolean(L, 1);
    return 6;
}

static int v5_veh_platform_pose_dvec3(lua_State* L)
{
    require_grant(L, GRANT_VEHICLES, "Vehicles");
    auto& hs = host_state(L);
    (void)check_handle64_any(L, 1, "Vehicles.platform_pose_dvec3");
    lua_pushnumber(L, canon_f64(hs.phys_host.platform_pos[0]));
    lua_pushnumber(L, canon_f64(hs.phys_host.platform_pos[1]));
    lua_pushnumber(L, canon_f64(hs.phys_host.platform_pos[2]));
    lua_pushnumber(L, canon_f64(hs.phys_host.platform_rot[0]));
    lua_pushnumber(L, canon_f64(hs.phys_host.platform_rot[1]));
    lua_pushnumber(L, canon_f64(hs.phys_host.platform_rot[2]));
    lua_pushnumber(L, canon_f64(hs.phys_host.platform_rot[3]));
    return 7;
}

static int v5_veh_set_traffic_tier_pin(lua_State* L)
{
    require_grant(L, GRANT_VEHICLES, "Vehicles");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Vehicles.set_traffic_tier_pin");
    const bool pin = lua_toboolean(L, 2) != 0;
    if (hs.cmd_ring.push(0x2346u, pin ? 1u : 0u, h, 0ULL))
    {
        if (pin) ++hs.phys_host.traffic_tier_pins;
        lua_pushnil(L);
    }
    else
        lua_pushliteral(L, "cmd_ring_full");
    return 1;
}

// SoaTableView of Struct.bind_world_table (the citizen rows of "ws/citizens_hot") and Struct.table (seeker rows). Rows count
// from 0 and are StructRef64 values. The table is a plain Luau table with this metatable.
static constexpr const char* kSoaViewMt = "SapphireSoaTableView";

// Only a table that push_soa_view made is a view: it has this metatable, row0 is row 0 of one of the two tables, and
// count is not above the rows of that table, so a row below count is always inside the arrays of the host.
static uint64_t check_soa_view(lua_State* L, uint32_t& count)
{
    luaL_checktype(L, 1, LUA_TTABLE);
    const bool has_mt = lua_getmetatable(L, 1) != 0;
    luaL_getmetatable(L, kSoaViewMt);
    if (!has_mt || !lua_rawequal(L, -1, -2))
        luaL_error(L, "expected SoaTableView");
    lua_pop(L, 2);
    lua_rawgetfield(L, 1, "row0");
    lua_rawgetfield(L, 1, "count");
    uint64_t row0 = 0;
    const SimJobsHost& jobs = host_state(L).jobs_host;
    const double n = lua_type(L, -1) == LUA_TNUMBER ? lua_tonumber(L, -1) : -1.0;
    if (!read_struct_ref64(L, -2, row0))
        luaL_error(L, "expected SoaTableView");
    if (struct_ref64_table(row0) == SimJobsHost::kWorldTableId)
        require_grant(L, LivingWorldBatchHost::kDistrictGrants, "ws/citizens_hot");
    const uint32_t rows = row0 == pack_struct_ref64(0u, SimJobsHost::kWorldTableId, SimJobsHost::kWorldSchemaId, jobs.l4_gen, 0u)
        ? LivingWorldBatchHost::kNumCitizens
        : row0 == pack_struct_ref64(0u, SimJobsHost::kSimTableId, SimJobsHost::kSimSchemaId, jobs.l4_gen, 0u) ? jobs.l4_count
                                                                                                              : 0u;
    if (!(n >= 0.0 && n <= double(rows)) || n != std::floor(n))
        luaL_error(L, "expected SoaTableView");
    count = uint32_t(n);
    lua_pop(L, 2);
    return row0;
}
static void push_soa_row(lua_State* L, uint64_t row0, uint32_t row)
{
    push_struct_ref64(L, pack_struct_ref64(0u, struct_ref64_table(row0), struct_ref64_schema(row0), struct_ref64_gen(row0), row));
}
static int v5_soa_len(lua_State* L)
{
    uint32_t count = 0;
    (void)check_soa_view(L, count);
    lua_pushunsigned(L, count);
    return 1;
}
static int v5_soa_at(lua_State* L)
{
    uint32_t count = 0;
    const uint64_t row0 = check_soa_view(L, count);
    const double row = luaL_checknumber(L, 2);
    if (row >= 0.0 && row < double(count) && row == std::floor(row))
        push_soa_row(L, row0, uint32_t(row));
    else
        lua_pushnil(L);
    return 1;
}
static int v5_soa_find_by_id(lua_State* L)
{
    uint32_t count = 0;
    const uint64_t row0 = check_soa_view(L, count);
    const double id = luaL_checknumber(L, 2);
    auto& hs = host_state(L);
    const bool citizens = struct_ref64_table(row0) == SimJobsHost::kWorldTableId;
    for (uint32_t row = 0; row < count; ++row)
    {
        const uint32_t row_id = citizens ? handle64_index(hs.lw_host.citizens[row].citizen) : hs.jobs_host.l4_entity_id[row];
        if (double(row_id) == id)
        {
            push_soa_row(L, row0, row);
            return 1;
        }
    }
    lua_pushnil(L);
    return 1;
}
// The row of the running lane. Outside a kernel that is lane 0.
static int v5_soa_lane(lua_State* L)
{
    uint32_t count = 0;
    push_soa_row(L, check_soa_view(L, count), 0u);
    return 1;
}
static void push_soa_view(lua_State* L, uint16_t table_id, uint16_t schema_id, uint32_t count)
{
    lua_createtable(L, 0, 2);
    lua_pushunsigned(L, count);
    lua_setfield(L, -2, "count");
    push_struct_ref64(L, pack_struct_ref64(0u, table_id, schema_id, host_state(L).jobs_host.l4_gen, 0u));
    lua_setfield(L, -2, "row0");
    luaL_getmetatable(L, kSoaViewMt);
    lua_setmetatable(L, -2);
    lua_setreadonly(L, -1, 1);
}

static void open_v53_physics_surface(lua_State* L)
{
    luaL_newmetatable(L, kSoaViewMt);
    lua_createtable(L, 0, 4);
    lua_pushcfunction(L, v5_soa_at, "at");                 lua_setfield(L, -2, "at");
    lua_pushcfunction(L, v5_soa_find_by_id, "find_by_id"); lua_setfield(L, -2, "find_by_id");
    lua_pushcfunction(L, v5_soa_lane, "lane");             lua_setfield(L, -2, "lane");
    lua_pushcfunction(L, v5_soa_len, "len");               lua_setfield(L, -2, "len");
    lua_setreadonly(L, -1, 1);
    lua_setfield(L, -2, "__index");
    lua_setreadonly(L, -1, 1);
    lua_pop(L, 1);

    // CollisionLayer constants (0..15) + CollisionLayer.mask(...)
    lua_createtable(L, 0, 17);
    static const struct { const char* name; int ord; } kLayers[] = {
        {"WORLD_STATIC", 0}, {"TERRAIN", 1}, {"DYNAMIC_PROP", 2}, {"CHARACTER", 3},
        {"PLAYER", 4}, {"VEHICLE", 5}, {"PROJECTILE", 6}, {"SENSOR", 7},
        {"DEBRIS", 8}, {"RAGDOLL", 9}, {"WATER", 10}, {"MOVING_PLATFORM", 11},
        {"DESTRUCTIBLE", 12}, {"GRAPPLE_ANCHOR", 13}, {"INTERACTABLE", 14}, {"CAMERA_BLOCK", 15},
    };
    for (const auto& l : kLayers)
    {
        lua_pushinteger(L, l.ord);
        lua_setfield(L, -2, l.name);
    }
    lua_pushcfunction(L, v5_collision_layer_mask, "mask");
    lua_setfield(L, -2, "mask");
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "CollisionLayer");

    // Physics table + CMD_* & *_STRIDE constants
    static const luaL_Reg kPhysLib[] = {
        {"apply_force", v5_phys_apply_force},
        {"destroy_force_field", v5_phys_destroy_force_field},
        {"destroy_joint", v5_phys_destroy_joint},
        {"determinism_hash", v5_phys_determinism_hash},
        {"impulse", v5_phys_impulse},
        {"pack_cmd", v5_phys_pack_cmd},
        {"pack_handle", v5_phys_pack_handle},
        {"pack_ray", v5_phys_pack_ray},
        {"overlap_batch", v5_phys_overlap_batch},
        {"raycast", v5_phys_raycast},
        {"raycast_batch", v5_phys_raycast_batch},
        {"raycast_fast", v5_phys_raycast_fast},
        {"read_bodies_batch", v5_phys_read_bodies_batch},
        {"read_contacts_batch", v5_phys_read_contacts_batch},
        {"request_force_field", v5_phys_request_force_field},
        {"request_joint", v5_phys_request_joint},
        {"sample_water", v5_phys_sample_water},
        {"set_velocity", v5_phys_set_vel},
        {"submit_batch", v5_phys_submit_batch},
        {"sweep_batch", v5_phys_sweep_batch},
        {"unpack_ray_hit", v5_phys_unpack_ray_hit},
        {"world_stats", v5_phys_world_stats},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 48);
    for (const luaL_Reg* f = kPhysLib; f->name; ++f)
    {
        lua_pushcfunction(L, f->func, f->name);
        lua_setfield(L, -2, f->name);
    }
    static const struct { const char* name; int val; } kPhysConsts[] = {
        {"CMD_IMPULSE", PHYS_CMD_IMPULSE},
        {"CMD_APPLY_FORCE", PHYS_CMD_APPLY_FORCE},
        {"CMD_TORQUE", PHYS_CMD_TORQUE},
        {"CMD_SET_VEL", PHYS_CMD_SET_VEL},
        {"CMD_SET_ANG_VEL", PHYS_CMD_SET_ANG_VEL},
        {"CMD_IMPULSE_AT_PT", PHYS_CMD_IMPULSE_AT_PT_HDR},
        {"CMD_IMPULSE_AT_PT_HDR", PHYS_CMD_IMPULSE_AT_PT_HDR},
        {"CMD_IMPULSE_AT_PT_POINT", PHYS_CMD_IMPULSE_AT_PT_POINT},
        {"CMD_MOVE_KINEMATIC_POS", PHYS_CMD_MOVE_KINEMATIC_POS},
        {"CMD_MOVE_KINEMATIC_ROT", PHYS_CMD_MOVE_KINEMATIC_ROT},
        {"CMD_WAKE", PHYS_CMD_WAKE},
        {"CMD_SLEEP", PHYS_CMD_SLEEP},
        {"CMD_SET_GRAVITY_FACTOR", PHYS_CMD_SET_GRAVITY_FACTOR},
        {"CMD_SET_DAMPING", PHYS_CMD_SET_DAMPING},
        {"CMD_SET_LAYER_MASK_LO", PHYS_CMD_SET_LAYER_MASK_LO},
        {"CMD_SET_JOINT_MOTOR", PHYS_CMD_SET_JOINT_MOTOR},
        {"CMD_SET_ACTUATOR", PHYS_CMD_SET_ACTUATOR},
        {"CMD_CHAR_MOVE_WISH", PHYS_CMD_CHAR_MOVE_WISH},
        {"CMD_CHAR_JUMP", PHYS_CMD_CHAR_JUMP},
        {"CMD_CHAR_IMPULSE", PHYS_CMD_CHAR_IMPULSE},
        {"CMD_VEHICLE_CONTROLS", PHYS_CMD_VEHICLE_CONTROLS},
        {"CMD_DESTRUCTIBLE_DAMAGE", PHYS_CMD_DESTRUCTIBLE_DAMAGE},
        {"RAY_REQ_STRIDE", int(sizeof(RayReq32))},
        {"RAY_HIT_STRIDE", int(sizeof(RayHit32))},
        {"RAY_REQ_EX_STRIDE", int(sizeof(RayReq48))},
        {"RAY_HIT_EX_STRIDE", int(sizeof(RayHit48))},
        {"SWEEP_REQ_STRIDE", int(sizeof(SweepReq48))},
        {"SWEEP_HIT_STRIDE", int(sizeof(SweepHit48))},
        {"ENTITY_XFORM_STRIDE", int(sizeof(EntityXform48))},
        {"PHYS_DEBUG_CMD_STRIDE", int(sizeof(PhysDebugCmd32))},
        {"PHYS_CMD_STRIDE", int(sizeof(PhysCmd32))},
        {"BODY_STATE_STRIDE", int(sizeof(BodyState48))},
        {"WHEEL_CONTACT_STRIDE", int(sizeof(WheelContact32))},
        {"CONTACT_EVENT_STRIDE", int(sizeof(ContactEvent48))},
    };
    for (const auto& c : kPhysConsts)
    {
        lua_pushinteger(L, c.val);
        lua_setfield(L, -2, c.name);
    }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Physics");

    // Character table
    static const luaL_Reg kCharLib[] = {
        {"dash", v5_char_dash},
        {"ground_state", v5_char_ground_state},
        {"ground_state_fast", v5_char_ground_state_fast},
        {"is_grounded", v5_char_is_grounded},
        {"jump", v5_char_jump},
        {"move_batch", v5_char_move_batch},
        {"move_wish", v5_char_move_wish},
        {"set_mode", v5_char_set_mode},
        {"velocity", v5_char_velocity},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 10);
    for (const luaL_Reg* f = kCharLib; f->name; ++f)
    {
        lua_pushcfunction(L, f->func, f->name);
        lua_setfield(L, -2, f->name);
    }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Character");

    // Vehicles table
    static const luaL_Reg kVehLib[] = {
        {"drivetrain_state", v5_veh_drivetrain_state},
        {"platform_pose_dvec3", v5_veh_platform_pose_dvec3},
        {"set_traffic_tier_pin", v5_veh_set_traffic_tier_pin},
        {"set_wheeled_controls", v5_veh_set_wheeled_controls},
        {"wheel_contacts", v5_veh_wheel_contacts},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 6);
    for (const luaL_Reg* f = kVehLib; f->name; ++f)
    {
        lua_pushcfunction(L, f->func, f->name);
        lua_setfield(L, -2, f->name);
    }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Vehicles");

    // SapphireHostApi v5.4 L4 Struct (dom==0) & Jobs (sapphire.flow bit 27!)
    auto sim_struct_ref = [](lua_State* L) -> int {
        require_grant(L, GRANT_RULE, "Struct");
        auto& hs = host_state(L);
        const uint32_t tid = luaL_checkunsigned(L, 1);
        const uint32_t sid = luaL_checkunsigned(L, 2);
        const uint32_t row = luaL_checkunsigned(L, 3);
        push_struct_ref64(L, pack_struct_ref64(0u, uint16_t(tid), uint16_t(sid), hs.jobs_host.l4_gen, row));
        return 1;
    };
    auto sim_struct_read_f32 = [](lua_State* L) -> int {
        require_grant(L, GRANT_RULE, "Struct");
        auto& hs = host_state(L);
        uint64_t ref = 0;
        if (!read_struct_ref64(L, 1, ref))
            luaL_error(L, "Struct.read_f32 expects StructRef64");
        if (struct_ref64_dom(ref) != 0u)
            luaL_error(L, "SAP042: L4 Struct.read_f32 rejects L5 StructRef64 (dom=1)");
        const uint32_t fid = luaL_checkunsigned(L, 2);
        float out = 0.0f;
        if (!hs.jobs_host.read_field_f32(0u, ref, fid, out))
            luaL_error(L, "Struct.read_f32 invalid ref or field");
        lua_pushnumber(L, canon_f64(double(out)));
        return 1;
    };
    auto sim_struct_write_f32 = [](lua_State* L) -> int {
        require_grant(L, GRANT_RULE, "Struct");
        auto& hs = host_state(L);
        uint64_t ref = 0;
        if (!read_struct_ref64(L, 1, ref))
            luaL_error(L, "Struct.write_f32 expects StructRef64");
        if (struct_ref64_dom(ref) != 0u)
            luaL_error(L, "SAP042: L4 Struct.write_f32 rejects L5 StructRef64 (dom=1)");
        const uint32_t fid = luaL_checkunsigned(L, 2);
        const float val = static_cast<float>(luaL_checknumber(L, 3));
        const bool ok = hs.jobs_host.write_field_f32(0u, ref, fid, val);
        return push_field_write_result(L, ok, hs.jobs_host.struct_row_live(0u, ref));
    };
    auto sim_struct_dom = [](lua_State* L) -> int {
        uint64_t ref = 0;
        if (!read_struct_ref64(L, 1, ref))
            luaL_error(L, "Struct.dom expects StructRef64");
        lua_pushunsigned(L, struct_ref64_dom(ref));
        return 1;
    };
    auto sim_struct_row = [](lua_State* L) -> int {
        uint64_t ref = 0;
        if (!read_struct_ref64(L, 1, ref))
            luaL_error(L, "Struct.row expects StructRef64");
        lua_pushunsigned(L, struct_ref64_row(ref));
        return 1;
    };
    auto sim_struct_bind_world_table = [](lua_State* L) -> int {
        require_grant(L, LivingWorldBatchHost::kDistrictGrants, "ws/citizens_hot");
        luaL_argcheck(L, std::strcmp(check_name(L, 1), "ws/citizens_hot") == 0, 1, "unknown world table");
        push_soa_view(L, SimJobsHost::kWorldTableId, SimJobsHost::kWorldSchemaId, LivingWorldBatchHost::kNumCitizens);
        return 1;
    };
    auto sim_struct_table = [](lua_State* L) -> int {
        require_grant(L, GRANT_RULE, "Struct");
        (void)luaL_checkstring(L, 1);
        push_soa_view(L, SimJobsHost::kSimTableId, SimJobsHost::kSimSchemaId, host_state(L).jobs_host.l4_count);
        return 1;
    };

    static const luaL_Reg kStructLib[] = {
        {"at", v5_soa_at},
        {"bind_world_table", sim_struct_bind_world_table},
        {"dom", sim_struct_dom},
        {"find_by_id", v5_soa_find_by_id},
        {"get_f32", sim_struct_read_f32},
        {"len", v5_soa_len},
        {"read_f32", sim_struct_read_f32},
        {"ref_sim", sim_struct_ref},
        {"row", sim_struct_row},
        {"set_f32", sim_struct_write_f32},
        {"table", sim_struct_table},
        {"write_f32", sim_struct_write_f32},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 9);
    for (const luaL_Reg* f = kStructLib; f->name; ++f)
    {
        lua_pushcfunction(L, f->func, f->name);
        lua_setfield(L, -2, f->name);
    }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Struct");

    auto sim_jobs_define = [](lua_State* L) -> int {
        require_grant(L, GRANT_RULE, "Jobs");
        auto& hs = host_state(L);
        // The pilot selects a cooked fixture by key. It has no general Luau-to-SKRN compiler.
        const char* key = check_name(L, 1);
        const bool district = std::strcmp(key, "living/district_morale_step") == 0 ||
                              std::strcmp(key, "living_district_step") == 0;
        check_job_options(L, 2);
        if (district && !lua_isnoneornil(L, 2))
        {
            // This cooked job evaluates one 64-slot selection word per chunk.
            // Every bit can win. The public output buffer has its own atomic limit.
            const auto validate = [&](const char* field, uint32_t upper) {
                lua_rawgetfield(L, 2, field);
                if (!lua_isnil(L, -1))
                {
                    const double n = lua_type(L, -1) == LUA_TNUMBER ? lua_tonumber(L, -1) : -1.0;
                    if (!(n >= 64 && n <= upper && n == uint32_t(n)))
                        luaL_error(L, "SAP040: district job requires %s in 64..%d", field, int(upper));
                }
                lua_pop(L, 1);
            };
            validate("chunk", 64);
            validate("max_cmds_per_chunk_mc", 64);
            validate("max_cmds_per_chunk_da", 128);
        }
        const uint32_t kid = hs.jobs_host.next_kernel_id++;
        push_kernel_handle64(L, pack_kernel_handle64(false, district ? LivingWorldBatchHost::kDistrictSchema : 0x5404u, kid));
        return 1;
    };
    auto sim_jobs_enqueue = [](lua_State* L) -> int {
        require_grant(L, GRANT_RULE, "Jobs");
        auto& hs = host_state(L);
        uint64_t kh = 0;
        if (!read_kernel_handle64(L, 1, kh))
            luaL_error(L, "Jobs.enqueue_s2 expects KernelHandle64");
        if (kernel_handle64_is_stage(kh))
            luaL_error(L, "SAP042: L4 Jobs.enqueue_s2 rejects L5 Stage KernelHandle64");
        if (LivingWorldBatchHost::district_kernel(kh))
            luaL_error(L, "world kernels require Jobs.dispatch_living_batch");
        const float tx = static_cast<float>(luaL_optnumber(L, 2, 0.0));
        const float ty = static_cast<float>(luaL_optnumber(L, 3, 1.0));
        const float tz = static_cast<float>(luaL_optnumber(L, 4, 0.0));
        const float dt = static_cast<float>(luaL_optnumber(L, 5, 1.0 / 60.0));
        const float r2 = static_cast<float>(luaL_optnumber(L, 6, 16.0));
        const float sum_threat = hs.jobs_host.exec_l4_seeker_job(tx, ty, tz, dt, r2);
        lua_pushnumber(L, canon_f64(double(sum_threat)));
        return 1;
    };
    auto sim_jobs_dispatch_living = [](lua_State* L) -> int {
        require_grant(L, LivingWorldBatchHost::kDistrictGrants, "Jobs.dispatch_living_batch");
        auto& hs = host_state(L);
        uint64_t kh = 0;
        if (!read_kernel_handle64(L, 1, kh) || kernel_handle64_is_stage(kh))
            luaL_error(L, "SAP042: Jobs.dispatch_living_batch requires L4 KernelHandle64");
        size_t ulen = 0, olen = 0;
        const auto* ubuf = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &ulen));
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &olen));
        const double max_cmds = luaL_checknumber(L, 4);
        if (kernel_handle64_id(kh) >= hs.jobs_host.next_kernel_id) kh = 0;
        const auto result = hs.lw_host.district_commands(kh, ubuf, ulen, out, olen, max_cmds);
        lua_pushunsigned(L, result.rows);
        if (result.error) lua_pushstring(L, result.error);
        else lua_pushnil(L);
        return 2;
    };
    auto sim_jobs_stats = [](lua_State* L) -> int {
        require_grant(L, GRANT_RULE, "Jobs");
        auto& hs = host_state(L);
        lua_createtable(L, 0, 3);
        lua_pushunsigned(L, uint32_t(hs.jobs_host.l4_job_calls)); lua_setfield(L, -2, "l4_jobs");
        lua_pushunsigned(L, hs.jobs_host.sim_cmd_count);           lua_setfield(L, -2, "sim_cmds");
        lua_pushnumber(L, canon_f64(double(hs.jobs_host.l4_reduce_threat))); lua_setfield(L, -2, "reduce_threat");
        return 1;
    };
    static const luaL_Reg kJobsLib[] = {
        {"define", sim_jobs_define},
        {"dispatch", sim_jobs_enqueue},
        {"dispatch_living_batch", sim_jobs_dispatch_living},
        {"enqueue_s2", sim_jobs_enqueue},
        {"stats", sim_jobs_stats},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 6);
    for (const luaL_Reg* f = kJobsLib; f->name; ++f)
    {
        lua_pushcfunction(L, f->func, f->name);
        lua_setfield(L, -2, f->name);
    }
    static const struct { const char* name; int val; } kJobsConsts[] = {
        {"SIM_CMD_STRIDE", int(sizeof(SimCmd32))}, {"SKERNEL_HEADER_STRIDE", 64},
        {"CMD_DAMAGE", 1}, {"CMD_IMPULSE", 2}, {"CMD_STATUS", 3}, {"CMD_SPAWN_FX", 4}, // SimCmd32.kind
    };
    for (const auto& c : kJobsConsts)
    {
        lua_pushinteger(L, c.val);
        lua_setfield(L, -2, c.name);
    }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Jobs");
}

// <Domain>.submit_batch / Fields.inject_batch: LivingCmd32 rows with the ops that the domain owns.
// The batch applies completely, or not at all with the code of its first bad command.
static int submit_living_cmds(lua_State* L, uint32_t allowed_ops)
{
    auto& hs = host_state(L);
    size_t len = 0;
    const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
    const int count = whole_arg(L, 2);
    const char* err = batch_size_error(count, len, sizeof(LivingCmd32), 512);
    if (!err)
        err = hs.lw_host.living_cmds_error(raw, uint32_t(count), allowed_ops);
    if (err)
        lua_pushstring(L, err);
    else
    {
        (void)hs.lw_host.drain_living_cmds_bytes(raw, uint32_t(count), allowed_ops);
        lua_pushnil(L);
    }
    return 1;
}

// Economy.create_obligation / post_contract (district_id, {amount?, currency?, rate_q8?}, key?): the handle
// comes with Events.Economy.contract_result when a key is given. Without a key there is no event.
static int stage_contract(lua_State* L, uint32_t wire_id)
{
    auto& hs = host_state(L);
    const double district = luaL_checknumber(L, 1);
    luaL_checktype(L, 2, LUA_TTABLE);
    size_t klen = 0;
    const char* key = luaL_optlstring(L, 3, "", &klen);
    const bool has_key = !lua_isnoneornil(L, 3);
    lua_getfield(L, 2, "amount");
    const double amount = luaL_optnumber(L, -1, 0.0);
    lua_getfield(L, 2, "currency");
    (void)luaL_optstring(L, -1, "");
    lua_getfield(L, 2, "rate_q8");
    const double rate = luaL_optnumber(L, -1, 0.0);
    if (!(district >= 0.0 && district <= 65535.0) || district != std::floor(district) ||
        !(amount >= 0.0 && amount <= 4294967295.0) || amount != std::floor(amount) ||
        !(rate >= -32768.0 && rate <= 32767.0) || rate != std::floor(rate) ||
        (has_key && (!host_key_ok(klen) || std::memchr(key, 0, klen))))
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    uint64_t h = 0;
    if (hs.cmd_ring.count >= SapphireCmdRing::kCapacity ||
        (has_key && hs.keyed_result_count >= hs.keyed_results.size()) || !hs.contracts.open(KIND_CONTRACT, h))
    {
        lua_pushliteral(L, "cmd_ring_full");
        return 1;
    }
    hs.cmd_ring.push(wire_id, uint32_t(district), h, (uint64_t(uint16_t(int16_t(rate))) << 32) | uint32_t(amount));
    if (has_key)
        hs.queue_keyed_result("contract_result", "contract", key, klen, h, TAG_OBJECT);
    lua_pushnil(L);
    return 1;
}
static int v5_econ_create_obligation(lua_State* L)
{
    require_grant(L, GRANT_ECONOMY, "Economy");
    return stage_contract(L, 0x21D9u);
}
static int v5_econ_post_contract(lua_State* L)
{
    require_grant(L, GRANT_ECONOMY, "Economy");
    return stage_contract(L, 0x21DEu);
}

static int v5_econ_settle_debt(lua_State* L)
{
    require_grant(L, GRANT_ECONOMY, "Economy");
    auto& hs = host_state(L);
    const uint64_t h = check_handle64_any(L, 1, "Economy.settle_debt");
    luaL_checktype(L, 2, LUA_TTABLE);
    lua_getfield(L, 2, "amount");
    const double amount = luaL_checknumber(L, -1);
    if (!hs.contracts.is_live(KIND_CONTRACT, h))
        lua_pushliteral(L, "stale_handle");
    else if (!(amount > 0.0 && amount <= 4294967295.0) || amount != std::floor(amount))
        lua_pushliteral(L, "invalid_arg");
    else if (!hs.cmd_ring.push(0x21D3u, 0u, h, uint64_t(amount)))
        lua_pushliteral(L, "cmd_ring_full");
    else
        lua_pushnil(L);
    return 1;
}

// ============================================================================
// SapphireHostApi v5.5 Native Sim Living-World Host Surface
// World, Social, Economy, Politics, Living, Fields, Quest (zero-alloc batch/fast!)
// ============================================================================
static void open_v55_living_world_surface(lua_State* L)
{
    // --- World ---
    auto w_cal_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        lua_pushunsigned(L, hs.lw_host.cal_year);
        lua_pushunsigned(L, hs.lw_host.cal_day);
        lua_pushunsigned(L, hs.lw_host.cal_hour);
        lua_pushunsigned(L, hs.lw_host.cal_min);
        lua_pushunsigned(L, hs.lw_host.cal_season);
        lua_pushnumber(L, double(hs.lw_host.cal_tick));
        return 6;
    };
    auto w_weather_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        lua_pushunsigned(L, hs.p2_host.weather_preset); // ordinal in WeatherPreset, as World.set_weather stored it
        lua_pushnumber(L, canon_f64(double(hs.p2_host.weather_intensity)));
        lua_pushnumber(L, 21.5); // temp_c, wind and precipitation are constants of this scene
        lua_pushnumber(L, 3.0);
        lua_pushnumber(L, 0.0);
        return 5;
    };
    auto w_time_skip_checked = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        const int days = luaL_checkinteger(L, 1);
        // This scene has no event cut and no work limit, so each mode skips all `days`.
        const bool known = time_skip_mode_ok(L, 2);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        if (!known || days <= 0 || !hs.lw_host.try_time_skip(uint32_t(days)))
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        lua_pushnil(L);
        return 1;
    };
    auto w_worldforge_info = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        lua_pushunsigned(L, 1u);
        lua_pushunsigned(L, hs.lw_host.cal_year);
        lua_pushunsigned(L, LivingWorldBatchHost::kNumPolities);
        lua_pushunsigned(L, LivingWorldBatchHost::kNumCitizens);
        return 4;
    };
    auto w_gov_budget = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        lua_pushunsigned(L, 56u);    // work_units for one tick (DA)
        lua_pushunsigned(L, 96u);    // operators for one tick (DA)
        lua_pushunsigned(L, 256u);   // causal_events in the ring (DA)
        lua_pushunsigned(L, 65536u); // admitted_flow_q16: 1x
        return 4;
    };
    auto w_pcg_seed_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        lua_pushunsigned(L, hs.procgen_host.pcg_world_seed);
        lua_pushunsigned(L, hs.procgen_host.pcg_epoch);
        lua_pushnumber(L, double(hs.lw_host.cal_tick));
        return 3;
    };
    auto w_set_weather = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        static const char* const kWp[] = {"clear","overcast","rain","storm","blizzard","fog_bank","sandstorm","aurora","mana_storm"};
        const char* ps = check_name(L, 1);
        uint32_t idx = 0u;
        bool matched = false;
        for (uint32_t i = 0; i < 9u; ++i)
        {
            if (std::strcmp(ps, kWp[i]) == 0) { idx = i; matched = true; break; }
        }
        const float inten = canon_f32(static_cast<float>(luaL_checknumber(L, 2)));
        const float trans = lua_isnoneornil(L, 3) ? 0.0f : canon_f32(static_cast<float>(luaL_checknumber(L, 3)));
        if (!matched || !std::isfinite(inten) || inten < 0.0f || inten > 1.0f || !std::isfinite(trans) || trans < 0.0f)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        hs.p2_host.weather_preset = idx;
        hs.p2_host.weather_intensity = inten;
        ++hs.p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto w_trigger_lightning = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        const float* pos = luaL_checkvector(L, 1);
        const float inten = canon_f32(static_cast<float>(luaL_checknumber(L, 2)));
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]) ||
            !std::isfinite(inten) || inten < 0.0f || inten > 1.0f)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        ++hs.p2_host.lightning_strikes;
        ++hs.p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto w_sample_water_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        float px = 0.0f, py = 0.0f, pz = 0.0f;
        if (lua_type(L, 1) == LUA_TVECTOR)
        {
            const float* v = luaL_checkvector(L, 1);
            px = v[0]; py = v[1]; pz = v[2];
        }
        else
        {
            px = static_cast<float>(luaL_checknumber(L, 1));
            pz = static_cast<float>(luaL_checknumber(L, 2));
        }
        if (!std::isfinite(px) || !std::isfinite(pz))
            luaL_error(L, "World.sample_water_fast non-finite coordinates");
        const WaterWindSample32 s = hs.p2_host.eval_water_wind_lane(0u, px, py, pz, false, 0u);
        static const char* const kWs[4] = {"dry", "liquid", "frozen", "unready"};
        const uint16_t st = s.state_shelter_flags & 3u;
        lua_pushstring(L, kWs[st]);
        lua_pushnumber(L, canon_f64(double(s.surf_y_or_wind_mps)));
        lua_pushvector(L, s.nrm_or_vel_xyz[0], s.nrm_or_vel_xyz[1], s.nrm_or_vel_xyz[2]);
        if (st == 1u)
            lua_pushvector(L, 0.25f, 0.0f, 0.15f);
        else
            lua_pushvector(L, 0.0f, 0.0f, 0.0f);
        return 4;
    };
    auto w_sample_water_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int count = row_count_arg(L, 2, 64);
        if (size_t(count) * sizeof(WaterWindSample32) > len)
            luaL_error(L, "World.sample_water_batch buffer too small");
        lua_pushunsigned(L, hs.p2_host.sample_water_wind_batch_bytes(raw, len, uint32_t(count), false));
        return 1;
    };
    auto w_sample_wind_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        const float* pos = luaL_checkvector(L, 1);
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]))
            luaL_error(L, "World.sample_wind_fast non-finite coordinates");
        const WaterWindSample32 s = hs.p2_host.eval_water_wind_lane(0u, pos[0], pos[1], pos[2], true, 0u);
        lua_pushvector(L, s.nrm_or_vel_xyz[0], s.nrm_or_vel_xyz[1], s.nrm_or_vel_xyz[2]);
        lua_pushnumber(L, canon_f64(double(s.surf_y_or_wind_mps)));
        lua_pushnumber(L, canon_f64(0.25));
        return 3;
    };
    auto w_sample_wind_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        auto& hs = host_state(L);
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int count = row_count_arg(L, 2, 64);
        if (size_t(count) * sizeof(WaterWindSample32) > len)
            luaL_error(L, "World.sample_wind_batch buffer too small");
        lua_pushunsigned(L, hs.p2_host.sample_water_wind_batch_bytes(raw, len, uint32_t(count), true));
        return 1;
    };
    auto w_sample_biome_shelter_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        const float* pos = luaL_checkvector(L, 1);
        if (!std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]))
            luaL_error(L, "World.sample_biome_shelter_fast non-finite coordinates");
        const double manhattan = std::fabs(double(pos[0])) + std::fabs(double(pos[2]));
        const double cell = std::floor(manhattan / 64.0);
        const double m8 = cell - (std::floor(cell * 0.125) * 8.0);
        const uint32_t biome = static_cast<uint32_t>(m8) & 7u;
        lua_pushunsigned(L, biome);
        lua_pushliteral(L, "open_sky");
        lua_pushnumber(L, canon_f64(double(host_state(L).p2_host.weather_intensity)));
        lua_pushnumber(L, 18.5);
        return 4;
    };
    auto w_interior_at_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        (void)luaL_checkvector(L, 1);
        lua_pushboolean(L, 0);
        lua_pushunsigned(L, 0u);
        lua_pushliteral(L, "open_sky");
        return 3;
    };
    auto w_set_flight_stream_hint = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        const uint64_t h = check_handle64_any(L, 1, "World.set_flight_stream_hint");
        if (is_stage_only_handle64(h))
        {
            lua_pushliteral(L, "invalid_arg"); // a Stage handle is not an Actor
            return 1;
        }
        const float spd = static_cast<float>(luaL_checknumber(L, 2));
        check_opt_vec3(L, 3);
        if (!std::isfinite(spd) || spd < 0.0f)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto w_is_flight_corridor_ready = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        (void)luaL_checkvector(L, 1);
        (void)luaL_checkvector(L, 2);
        const double la = luaL_checknumber(L, 3);
        lua_pushboolean(L, std::isfinite(la) && la >= 0.0 ? 1 : 0);
        return 1;
    };
    auto w_set_counter = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        size_t kl = 0;
        const char* k = luaL_checklstring(L, 1, &kl);
        const double v = canonical_f64(luaL_checknumber(L, 2));
        V5CounterSlot* s = host_key_ok(kl) ? claim_key_slot(host_state(L).world_counters, k, kl) : nullptr;
        if (s)
        {
            s->val = v;
            lua_pushnil(L);
        }
        else
            lua_pushstring(L, host_key_ok(kl) ? "cmd_ring_full" : "invalid_arg");
        return 1;
    };
    auto w_add_counter = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        size_t kl = 0;
        const char* k = luaL_checklstring(L, 1, &kl);
        const double dv = canonical_f64(luaL_checknumber(L, 2));
        V5CounterSlot* s = host_key_ok(kl) ? claim_key_slot(host_state(L).world_counters, k, kl) : nullptr;
        if (s)
        {
            s->val = canonical_f64(s->val + dv); // a new counter starts at 0
            lua_pushnil(L);
        }
        else
            lua_pushstring(L, host_key_ok(kl) ? "cmd_ring_full" : "invalid_arg");
        return 1;
    };
    auto w_counter = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        size_t kl = 0;
        const char* k = luaL_checklstring(L, 1, &kl);
        const V5CounterSlot* s = find_key_slot(host_state(L).world_counters, k, kl);
        lua_pushnumber(L, s ? s->val : 0.0);
        return 1;
    };
    auto w_set_flag = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        size_t kl = 0;
        const char* k = luaL_checklstring(L, 1, &kl);
        const bool is_b = lua_isboolean(L, 2);
        const bool bv = lua_toboolean(L, 2) != 0;
        const double nv = is_b ? (bv ? 1.0 : 0.0) : canonical_f64(luaL_optnumber(L, 2, 0.0));
        V5FlagSlot* s = host_key_ok(kl) ? claim_key_slot(host_state(L).world_flags, k, kl) : nullptr;
        if (s)
        {
            s->bval = bv;
            s->nval = nv;
            s->is_bool = is_b;
            lua_pushnil(L);
        }
        else
            lua_pushstring(L, host_key_ok(kl) ? "cmd_ring_full" : "invalid_arg");
        return 1;
    };
    auto w_flag = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        size_t kl = 0;
        const char* k = luaL_checklstring(L, 1, &kl);
        const V5FlagSlot* s = find_key_slot(host_state(L).world_flags, k, kl);
        if (s && !s->is_bool)
            lua_pushnumber(L, s->nval);
        else
            lua_pushboolean(L, s && s->bval ? 1 : 0);
        return 1;
    };
    auto w_tick = [](lua_State* L) -> int {
        require_grant(L, GRANT_WORLD, "World");
        lua_pushnumber(L, double(host_state(L).current_tick));
        return 1;
    };
    static const luaL_Reg kWorldLib[] = {
        {"add_counter", w_add_counter},
        {"calendar_fast", w_cal_fast},
        {"counter", w_counter},
        {"flag", w_flag},
        {"governor_budget", w_gov_budget},
        {"interior_at_fast", w_interior_at_fast},
        {"is_flight_corridor_ready", w_is_flight_corridor_ready},
        {"pcg_seed_fast", w_pcg_seed_fast},
        {"sample_biome_shelter_fast", w_sample_biome_shelter_fast},
        {"sample_water_batch", w_sample_water_batch},
        {"sample_water_fast", w_sample_water_fast},
        {"sample_wind_batch", w_sample_wind_batch},
        {"sample_wind_fast", w_sample_wind_fast},
        {"set_counter", w_set_counter},
        {"set_flag", w_set_flag},
        {"set_flight_stream_hint", w_set_flight_stream_hint},
        {"set_weather", w_set_weather},
        {"sim_tick", w_tick},
        {"tick", w_tick},
        {"time_skip_checked", w_time_skip_checked},
        {"trigger_lightning", w_trigger_lightning},
        {"weather_fast", w_weather_fast},
        {"worldforge_info", w_worldforge_info},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 26);
    lua_pushinteger(L, int(sizeof(WaterWindSample32))); lua_setfield(L, -2, "WATER_WIND_SAMPLE_STRIDE");
    for (const luaL_Reg* f = kWorldLib; f->name; ++f) { lua_pushcfunction(L, f->func, f->name); lua_setfield(L, -2, f->name); }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "World");

    // --- Social ---
    auto soc_dyadic_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_SOCIAL, "Social");
        auto& hs = host_state(L);
        const uint64_t ha = check_handle64_any(L, 1, "Social.dyadic_axes_fast");
        (void)check_handle64_any(L, 2, "Social.dyadic_axes_fast");
        const SocialEdge32& e = hs.lw_host.edges[handle64_index(ha) & (LivingWorldBatchHost::kNumCitizens - 1u)];
        lua_pushinteger(L, e.axes_q15[0]);
        lua_pushinteger(L, e.axes_q15[1]);
        lua_pushinteger(L, e.axes_q15[2]);
        lua_pushinteger(L, e.axes_q15[3]);
        lua_pushinteger(L, e.axes_q15[4]);
        lua_pushunsigned(L, e.status_flags_rev);
        return 6;
    };
    auto soc_read_citizens = [](lua_State* L) -> int {
        require_grant(L, GRANT_SOCIAL, "Social");
        auto& hs = host_state(L);
        size_t ilen = 0, olen = 0;
        const auto* ids = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &ilen));
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        const int count = row_count_arg(L, 3, 1024);
        if (size_t(count) * sizeof(uint64_t) > ilen)
            luaL_error(L, "Social.read_citizens_batch id buffer too small");
        if (size_t(count) * sizeof(CitizenState48) > olen)
            luaL_error(L, "Social.read_citizens_batch output buffer too small");
        check_two_buffers(L, count, ids, out, 2);
        lua_pushunsigned(L, hs.lw_host.read_citizens_batch_bytes(ids, out, uint32_t(count)));
        return 1;
    };
    auto soc_read_edges = [](lua_State* L) -> int {
        require_grant(L, GRANT_SOCIAL, "Social");
        auto& hs = host_state(L);
        const uint64_t owner = check_handle64_any(L, 1, "Social.read_edges_batch");
        size_t olen = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        int max_e = luaL_checkinteger(L, 3);
        if (max_e < 0 || size_t(max_e) * sizeof(SocialEdge32) > olen)
            luaL_error(L, "Social.read_edges_batch output buffer too small");
        lua_pushunsigned(L, hs.lw_host.read_edges_batch_bytes(owner, out, uint32_t(max_e)));
        return 1;
    };
    auto soc_pack_cmd = [](lua_State* L) -> int {
        require_grant(L, GRANT_SOCIAL, "Social");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(LivingCmd32) > len)
            luaL_error(L, "Social.pack_cmd index out of range");
        LivingCmd32 cmd{};
        cmd.op = static_cast<uint16_t>(luaL_checkunsigned(L, 3) & 0xFFFFu);
        cmd.flags = static_cast<uint16_t>(luaL_checkunsigned(L, 4) & 0xFFFFu);
        cmd.aux_u32 = luaL_checkunsigned(L, 5);
        cmd.subject = check_handle64_any(L, 6, "Social.pack_cmd");
        cmd.target_or_ref = check_handle64_any(L, 7, "Social.pack_cmd");
        cmd.val0_i32 = luaL_checkinteger(L, 8);
        cmd.val1_i32 = luaL_checkinteger(L, 9);
        std::memcpy(raw + size_t(idx) * sizeof(LivingCmd32), &cmd, sizeof(cmd));
        return 0;
    };
    auto soc_submit_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_SOCIAL, "Social");
        return submit_living_cmds(L, LivingWorldBatchHost::kOpsSocial);
    };
    auto soc_req_fact = [](lua_State* L) -> int {
        require_grant(L, GRANT_SOCIAL, "Social");
        auto& hs = host_state(L);
        (void)check_handle64_any(L, 1, "Social.request_record_fact");
        (void)luaL_checkinteger(L, 2);
        (void)check_handle64_any(L, 3, "Social.request_record_fact");
        (void)luaL_checkinteger(L, 4);
        (void)luaL_checkstring(L, 5);
        ++hs.lw_host.facts_requested;
        lua_pushnil(L);
        return 1;
    };
    auto soc_retract_fact = [](lua_State* L) -> int {
        require_grant(L, GRANT_SOCIAL, "Social");
        auto& hs = host_state(L);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        (void)check_handle64_any(L, 1, "Social.retract_fact_root");
        (void)luaL_checkinteger(L, 2);
        ++hs.lw_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    // out_buf: MemoryEpisodeRow16 {actor Handle64 @0, age_days u16 @8, tag_idx u8 @10, importance u8 @11,
    // valence i8 @12, zero x3 @13}, newest first, at most min(max_rows, 128) rows. Every citizen of this scene
    // has one episode for each of the 16 tags: tag t is t days old and about the citizen t places further.
    auto soc_mem_bloom = [](lua_State* L) -> int {
        require_grant(L, GRANT_SOCIAL, "Social");
        const uint64_t citizen = check_handle64_any(L, 1, "Social.memory_query_bloom");
        const uint32_t tag_mask = luaL_checkunsigned(L, 2);
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &len));
        const int max_rows = luaL_checkinteger(L, 4);
        luaL_argcheck(L, (tag_mask >> 16) == 0u, 2, "memory tag bits 16 and up must be zero");
        luaL_argcheck(L, max_rows >= 0 && size_t(std::min(max_rows, 128)) * 16u <= len, 4, "MemoryEpisodeRow16 buffer too small");
        constexpr uint32_t kN = LivingWorldBatchHost::kNumCitizens;
        const uint32_t slot = handle64_index(citizen);
        uint32_t n = 0;
        if (slot < kN && citizen == pack_handle64(slot, 1u, KIND_CITIZEN))
        {
            for (uint32_t t = 0; t < 16u && n < uint32_t(max_rows); ++t)
            {
                if (((tag_mask >> t) & 1u) == 0u)
                    continue;
                uint8_t row[16]{};
                const uint64_t actor = pack_handle64((slot + t + 1u) & (kN - 1u), 1u, KIND_CITIZEN);
                const uint16_t age = uint16_t(t);
                std::memcpy(row, &actor, 8);
                std::memcpy(row + 8, &age, 2);
                row[10] = uint8_t(t);
                row[11] = uint8_t(63u - t);
                row[12] = uint8_t(int8_t(int32_t(t & 7u) - 4));
                std::memcpy(out + size_t(n++) * 16u, row, 16);
            }
        }
        lua_pushunsigned(L, n);
        return 1;
    };
    lua_createtable(L, 0, 20);
    lua_pushinteger(L, int(sizeof(CitizenState48))); lua_setfield(L, -2, "CITIZEN_STATE_STRIDE");
    lua_pushinteger(L, int(sizeof(SocialEdge32)));   lua_setfield(L, -2, "SOCIAL_EDGE_STRIDE");
    lua_pushinteger(L, int(sizeof(LivingCmd32)));    lua_setfield(L, -2, "LIVING_CMD_STRIDE");
    lua_pushinteger(L, LW_OP_NEED_DELTA);            lua_setfield(L, -2, "LW_OP_NEED_DELTA");
    lua_pushinteger(L, LW_OP_SFDB_DELTA);            lua_setfield(L, -2, "LW_OP_SFDB_DELTA");
    lua_pushinteger(L, LW_OP_RUMOR_QUEUE);           lua_setfield(L, -2, "LW_OP_RUMOR_QUEUE");
    lua_pushinteger(L, LW_OP_SCHEDULE_EXC);          lua_setfield(L, -2, "LW_OP_SCHEDULE_EXC");
    lua_pushinteger(L, LW_OP_POLITY_STRAIN);         lua_setfield(L, -2, "LW_OP_POLITY_STRAIN");
    lua_pushinteger(L, LW_OP_HABITAT_DELTA);         lua_setfield(L, -2, "LW_OP_HABITAT_DELTA");
    lua_pushinteger(L, LW_OP_FIELD_INJECT);          lua_setfield(L, -2, "LW_OP_FIELD_INJECT");
    lua_pushinteger(L, LW_OP_ECON_TARIFF);           lua_setfield(L, -2, "LW_OP_ECON_TARIFF");
    lua_pushcfunction(L, soc_dyadic_fast, "dyadic_axes_fast");       lua_setfield(L, -2, "dyadic_axes_fast");
    lua_pushcfunction(L, soc_mem_bloom, "memory_query_bloom");       lua_setfield(L, -2, "memory_query_bloom");
    lua_pushcfunction(L, soc_pack_cmd, "pack_cmd");                  lua_setfield(L, -2, "pack_cmd");
    lua_pushcfunction(L, soc_read_citizens, "read_citizens_batch");  lua_setfield(L, -2, "read_citizens_batch");
    lua_pushcfunction(L, soc_read_edges, "read_edges_batch");        lua_setfield(L, -2, "read_edges_batch");
    lua_pushcfunction(L, soc_req_fact, "request_record_fact");       lua_setfield(L, -2, "request_record_fact");
    lua_pushcfunction(L, soc_retract_fact, "retract_fact_root");     lua_setfield(L, -2, "retract_fact_root");
    lua_pushcfunction(L, soc_submit_batch, "submit_batch");          lua_setfield(L, -2, "submit_batch");
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Social");

    // --- Economy ---
    auto econ_quote_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_ECONOMY, "Economy");
        auto& hs = host_state(L);
        const uint32_t d = stage_extract_slot(L, 1) & 7u;
        const uint32_t c = luaL_checkunsigned(L, 2) & 7u;
        const uint32_t mint = lua_isnoneornil(L, 3) ? 0u : luaL_checkunsigned(L, 3);
        const MarketRow32 m = mint <= 1u ? hs.lw_host.markets[(d << 3) | c] : MarketRow32{}; // mint 1 only
        lua_pushinteger(L, m.price_q16);
        lua_pushinteger(L, m.target_q16);
        lua_pushunsigned(L, m.supply);
        lua_pushunsigned(L, m.demand);
        lua_pushunsigned(L, m.last_gen);
        return 5;
    };
    auto econ_read_markets = [](lua_State* L) -> int {
        require_grant(L, GRANT_ECONOMY, "Economy");
        auto& hs = host_state(L);
        size_t klen = 0, olen = 0;
        const auto* keys = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &klen)); // {district u16, commodity u8, mint u8}
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        const int count = row_count_arg(L, 3, 1024);
        if (size_t(count) * 4u > klen)
            luaL_error(L, "Economy.read_markets_batch key buffer too small");
        if (size_t(count) * sizeof(MarketRow32) > olen)
            luaL_error(L, "Economy.read_markets_batch output buffer too small");
        check_two_buffers(L, count, keys, out, 2);
        lua_pushunsigned(L, hs.lw_host.read_markets_batch_bytes(keys, out, uint32_t(count)));
        return 1;
    };
    auto econ_pack_order = [](lua_State* L) -> int {
        require_grant(L, GRANT_ECONOMY, "Economy");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(TradeOrder32) > len)
            luaL_error(L, "Economy.pack_trade_order index out of range");
        TradeOrder32 ord{};
        ord.actor_or_ent = check_handle64_any(L, 3, "Economy.pack_trade_order");
        ord.district_id = static_cast<uint16_t>(luaL_checkunsigned(L, 4) & 0xFFFFu);
        const uint32_t commodity = luaL_checkunsigned(L, 5);
        const uint32_t mint = lua_isnoneornil(L, 12) ? 0u : luaL_checkunsigned(L, 12);
        if (commodity > 255u || mint > 16u)
            luaL_error(L, "Economy.pack_trade_order commodity or mint out of range");
        ord.commodity_id = static_cast<uint8_t>(commodity);
        ord.mint_id = static_cast<uint8_t>(mint);
        ord.side_flags = static_cast<uint16_t>(luaL_checkunsigned(L, 6) & 0xFFFFu);
        ord.qty = static_cast<uint16_t>(luaL_checkunsigned(L, 7) & 0xFFFFu);
        ord.limit_price_q16 = luaL_checkinteger(L, 8);
        ord.expected_gen = luaL_checkunsigned(L, 9);
        ord.expiry_rel_ticks = luaL_checkunsigned(L, 10);
        ord.nonce = luaL_checkunsigned(L, 11);
        std::memcpy(raw + size_t(idx) * sizeof(TradeOrder32), &ord, sizeof(ord));
        return 0;
    };
    auto econ_submit_orders = [](lua_State* L) -> int {
        require_grant(L, GRANT_ECONOMY, "Economy");
        auto& hs = host_state(L);
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = whole_arg(L, 2);
        const char* err = batch_size_error(count, len, sizeof(TradeOrder32), 512);
        if (!err)
            err = hs.lw_host.trade_orders_error(raw, uint32_t(count));
        if (err)
        {
            lua_pushstring(L, err);
            return 1;
        }
        (void)hs.lw_host.drain_trade_orders_bytes(raw, uint32_t(count));
        lua_pushnil(L);
        return 1;
    };
    auto econ_submit_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_ECONOMY, "Economy");
        return submit_living_cmds(L, LivingWorldBatchHost::kOpsEconomy);
    };
    lua_createtable(L, 0, 8);
    lua_pushinteger(L, int(sizeof(MarketRow32)));  lua_setfield(L, -2, "MARKET_ROW_STRIDE");
    lua_pushinteger(L, int(sizeof(TradeOrder32))); lua_setfield(L, -2, "TRADE_ORDER_STRIDE");
    lua_pushcfunction(L, v5_econ_create_obligation, "create_obligation"); lua_setfield(L, -2, "create_obligation");
    lua_pushcfunction(L, v5_econ_post_contract, "post_contract"); lua_setfield(L, -2, "post_contract");
    lua_pushcfunction(L, v5_econ_settle_debt, "settle_debt");     lua_setfield(L, -2, "settle_debt");
    lua_pushcfunction(L, econ_quote_fast, "market_quote_fast");     lua_setfield(L, -2, "market_quote_fast");
    lua_pushcfunction(L, econ_pack_order, "pack_trade_order");      lua_setfield(L, -2, "pack_trade_order");
    lua_pushcfunction(L, econ_read_markets, "read_markets_batch");  lua_setfield(L, -2, "read_markets_batch");
    lua_pushcfunction(L, econ_submit_batch, "submit_batch");        lua_setfield(L, -2, "submit_batch");
    lua_pushcfunction(L, econ_submit_orders, "submit_orders_batch");lua_setfield(L, -2, "submit_orders_batch");
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Economy");

    // --- Politics ---
    auto pol_jurisdiction = [](lua_State* L) -> int {
        require_grant(L, GRANT_POLITICS, "Politics");
        auto& hs = host_state(L);
        const uint32_t d = stage_extract_slot(L, 1) & (LivingWorldBatchHost::kNumPolities - 1u);
        const PolityState48& p = hs.lw_host.polities[d];
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(p.polity)), TAG_WORLD);
        lua_pushunsigned(L, p.veto_mask);
        lua_pushunsigned(L, p.tax_bps);
        lua_pushinteger(L, p.strain_i16);
        return 4;
    };
    auto pol_read_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_POLITICS, "Politics");
        auto& hs = host_state(L);
        size_t ilen = 0, olen = 0;
        const auto* ids = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &ilen));
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        const int count = row_count_arg(L, 3, 1024);
        if (size_t(count) * sizeof(uint64_t) > ilen)
            luaL_error(L, "Politics.read_polities_batch id buffer too small");
        if (size_t(count) * sizeof(PolityState48) > olen)
            luaL_error(L, "Politics.read_polities_batch output buffer too small");
        check_two_buffers(L, count, ids, out, 2);
        lua_pushunsigned(L, hs.lw_host.read_polities_batch_bytes(ids, out, uint32_t(count)));
        return 1;
    };
    auto pol_filter_top_k = [](lua_State* L) -> int {
        require_grant(L, GRANT_POLITICS, "Politics");
        const uint32_t k = luaL_optunsigned(L, 2, 4u);
        const uint64_t mask = (k >= 64u) ? ~0ULL : ((1ULL << k) - 1ULL);
        push_bitmask64(L, mask);
        return 1;
    };
    auto pol_eval_deontic = [](lua_State* L) -> int {
        require_grant(L, GRANT_POLITICS, "Politics");
        (void)check_handle64_any(L, 1, "Politics.eval_deontic_law");
        const uint32_t rule_id = luaL_checkunsigned(L, 2);
        (void)check_handle64_any(L, 3, "Politics.eval_deontic_law");
        lua_pushunsigned(L, rule_id & 3u); // modality
        lua_pushunsigned(L, 0u);           // sanction
        return 2;
    };
    auto pol_submit_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_POLITICS, "Politics");
        return submit_living_cmds(L, LivingWorldBatchHost::kOpsPolitics);
    };
    auto pol_submit_gov_hook = [](lua_State* L) -> int {
        require_grant(L, GRANT_POLITICS, "Politics");
        auto& hs = host_state(L);
        (void)check_handle64_any(L, 1, "Politics.submit_gov_hook_result");
        ++hs.lw_host.cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto pol_propose_treaty = [](lua_State* L) -> int {
        require_grant(L, GRANT_POLITICS, "Politics");
        auto& hs = host_state(L);
        (void)check_handle64_any(L, 1, "Politics.propose_treaty");
        (void)check_handle64_any(L, 2, "Politics.propose_treaty");
        (void)luaL_checkstring(L, 3);
        ++hs.lw_host.treaties_active;
        lua_pushnil(L);
        return 1;
    };
    auto pol_break_treaty = [](lua_State* L) -> int {
        require_grant(L, GRANT_POLITICS, "Politics");
        auto& hs = host_state(L);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        (void)check_handle64_any(L, 1, "Politics.break_treaty");
        (void)check_handle64_any(L, 2, "Politics.break_treaty");
        (void)luaL_checkstring(L, 3);
        if (hs.lw_host.treaties_active > 0) --hs.lw_host.treaties_active;
        lua_pushnil(L);
        return 1;
    };
    auto pol_stamp_settlement = [](lua_State* L) -> int {
        require_grant(L, GRANT_POLITICS, "Politics");
        auto& hs = host_state(L);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        const uint64_t pid = check_handle64_any(L, 1, "Politics.stamp_modular_settlement");
        size_t blen = 0;
        (void)luaL_checklstring(L, 2, &blen);
        (void)luaL_checkvector(L, 3);
        const uint32_t seed = luaL_checkunsigned(L, 4);
        if (blen == 0)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        ++hs.procgen_host.settlements_stamped;
        hs.cmd_ring.push(0x0A14u, seed, pid, 0ULL);
        lua_pushnil(L);
        return 1;
    };
    lua_createtable(L, 0, 11);
    lua_pushinteger(L, int(sizeof(PolityState48))); lua_setfield(L, -2, "POLITY_STATE_STRIDE");
    lua_pushcfunction(L, pol_break_treaty, "break_treaty");                lua_setfield(L, -2, "break_treaty");
    lua_pushcfunction(L, pol_eval_deontic, "eval_deontic_law");            lua_setfield(L, -2, "eval_deontic_law");
    lua_pushcfunction(L, pol_filter_top_k, "filter_top_k");                lua_setfield(L, -2, "filter_top_k");
    lua_pushcfunction(L, pol_jurisdiction, "jurisdiction_at_fast");        lua_setfield(L, -2, "jurisdiction_at_fast");
    lua_pushcfunction(L, pol_propose_treaty, "propose_treaty");            lua_setfield(L, -2, "propose_treaty");
    lua_pushcfunction(L, pol_read_batch, "read_polities_batch");           lua_setfield(L, -2, "read_polities_batch");
    lua_pushcfunction(L, pol_stamp_settlement, "stamp_modular_settlement");lua_setfield(L, -2, "stamp_modular_settlement");
    lua_pushcfunction(L, pol_submit_batch, "submit_batch");                lua_setfield(L, -2, "submit_batch");
    lua_pushcfunction(L, pol_submit_gov_hook, "submit_gov_hook_result");   lua_setfield(L, -2, "submit_gov_hook_result");
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Politics");

    // --- Living ---
    auto liv_act_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_LIVING, "Living");
        auto& hs = host_state(L);
        const uint64_t h = check_handle64_any(L, 1, "Living.citizen_activity_fast");
        const ScheduleSlot32& sc = hs.lw_host.schedules[handle64_index(h) & (LivingWorldBatchHost::kNumCitizens - 1u)];
        lua_pushunsigned(L, sc.activity_id);
        push_handle64_kind(L, TAG_ZONE, sc.venue_id, 1u, KIND_VENUE);
        lua_pushunsigned(L, sc.next_due_sec);
        return 3;
    };
    auto liv_read_sched = [](lua_State* L) -> int {
        require_grant(L, GRANT_LIVING, "Living");
        auto& hs = host_state(L);
        size_t ilen = 0, olen = 0;
        const auto* ids = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &ilen));
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        const int count = row_count_arg(L, 3, 1024);
        if (size_t(count) * sizeof(uint64_t) > ilen)
            luaL_error(L, "Living.read_schedules_batch id buffer too small");
        if (size_t(count) * sizeof(ScheduleSlot32) > olen)
            luaL_error(L, "Living.read_schedules_batch output buffer too small");
        check_two_buffers(L, count, ids, out, 2);
        lua_pushunsigned(L, hs.lw_host.read_schedules_batch_bytes(ids, out, uint32_t(count)));
        return 1;
    };
    auto liv_read_hab = [](lua_State* L) -> int {
        require_grant(L, GRANT_LIVING, "Living");
        auto& hs = host_state(L);
        size_t ilen = 0, olen = 0;
        const auto* ids = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &ilen));
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        const int count = row_count_arg(L, 3, 1024);
        if (size_t(count) * sizeof(uint64_t) > ilen)
            luaL_error(L, "Living.read_habitats_batch id buffer too small");
        if (size_t(count) * sizeof(HabitatRow32) > olen)
            luaL_error(L, "Living.read_habitats_batch output buffer too small");
        check_two_buffers(L, count, ids, out, 2);
        lua_pushunsigned(L, hs.lw_host.read_habitats_batch_bytes(ids, out, uint32_t(count)));
        return 1;
    };
    auto liv_submit_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_LIVING, "Living");
        return submit_living_cmds(L, LivingWorldBatchHost::kOpsLiving);
    };
    auto liv_crowd_bias = [](lua_State* L) -> int {
        require_grant(L, GRANT_LIVING, "Living");
        (void)stage_extract_slot(L, 1);
        const float scale = canon_f32(static_cast<float>(luaL_checknumber(L, 2)));
        if (!std::isfinite(scale) || scale < 0.0f)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        host_state(L).p2_host.sim_crowd_density_bias = scale;
        ++host_state(L).lw_host.cmds_processed;
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    lua_createtable(L, 0, 8);
    lua_pushinteger(L, int(sizeof(ScheduleSlot32))); lua_setfield(L, -2, "SCHEDULE_SLOT_STRIDE");
    lua_pushinteger(L, int(sizeof(HabitatRow32)));   lua_setfield(L, -2, "HABITAT_ROW_STRIDE");
    lua_pushcfunction(L, liv_act_fast, "citizen_activity_fast");    lua_setfield(L, -2, "citizen_activity_fast");
    lua_pushcfunction(L, liv_read_hab, "read_habitats_batch");      lua_setfield(L, -2, "read_habitats_batch");
    lua_pushcfunction(L, liv_read_sched, "read_schedules_batch");   lua_setfield(L, -2, "read_schedules_batch");
    lua_pushcfunction(L, liv_crowd_bias, "set_crowd_density_bias"); lua_setfield(L, -2, "set_crowd_density_bias");
    lua_pushcfunction(L, liv_submit_batch, "submit_batch");         lua_setfield(L, -2, "submit_batch");
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Living");

    // --- Fields ---
    auto fld_sample_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_FIELDS, "Fields");
        auto& hs = host_state(L);
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        int count = row_count_arg(L, 2, 1024);
        if (size_t(count) * sizeof(FieldSample32) > len)
            luaL_error(L, "Fields.sample_batch buffer too small");
        luaL_argcheck(L, LivingWorldBatchHost::field_samples_ok(out, uint32_t(count)), 1,
                      "FieldSample32 channel_mask needs 1 to 4 of the bits 0..7");
        lua_pushunsigned(L, hs.lw_host.sample_fields_batch_bytes(out, uint32_t(count)));
        return 1;
    };
    auto fld_inject_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_FIELDS, "Fields");
        return submit_living_cmds(L, LivingWorldBatchHost::kOpsFields);
    };
    auto fld_pack_impulse = [](lua_State* L) -> int {
        require_grant(L, GRANT_FIELDS, "Fields");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(SpellImpulseCmd64) > len)
            luaL_error(L, "Fields.pack_spell_impulse index out of range");
        const float* org = luaL_checkvector(L, 3);
        const float rad = canon_f32(static_cast<float>(luaL_checknumber(L, 4)));
        const float* dir = luaL_checkvector(L, 5);
        const float rad_ns = canon_f32(static_cast<float>(luaL_checknumber(L, 6)));
        const float sw_ns = canon_f32(static_cast<float>(luaL_checknumber(L, 7)));
        const uint8_t falloff = static_cast<uint8_t>(luaL_checkunsigned(L, 8) & 0xFFu);
        const uint16_t ttl = static_cast<uint16_t>(luaL_checkunsigned(L, 9) & 0xFFFFu);
        const uint8_t flags = static_cast<uint8_t>(luaL_optunsigned(L, 10, 0u) & 0xFFu);
        SpellImpulseCmd64 cmd{};
        cmd.origin[0] = canon_f32(org[0]); cmd.origin[1] = canon_f32(org[1]); cmd.origin[2] = canon_f32(org[2]);
        cmd.radius_m = rad;
        cmd.dir_axis[0] = canon_f32(dir[0]); cmd.dir_axis[1] = canon_f32(dir[1]); cmd.dir_axis[2] = canon_f32(dir[2]);
        cmd.radial_ns = rad_ns;
        cmd.swirl_ns = sw_ns;
        cmd.falloff = falloff;
        cmd.flags = flags;
        cmd.ttl_ticks = ttl;
        cmd.realm_epoch = 1u;
        cmd.owner_id = 0u;
        std::memcpy(raw + size_t(idx) * sizeof(SpellImpulseCmd64), &cmd, sizeof(cmd));
        return 0;
    };
    auto fld_submit_impulses = [](lua_State* L) -> int {
        require_grant(L, GRANT_FIELDS, "Fields");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int count = whole_arg(L, 2);
        if (count < 0)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        const char* err = full_pool_as(host_state(L).p2_host.submit_spell_impulses_batch_bytes(raw, len, uint32_t(count)), "capacity_full");
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto fld_carve_sdf_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_FIELDS, "Fields");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int count = whole_arg(L, 2);
        if (count < 0)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        const char* err = full_pool_as(host_state(L).p2_host.carve_sdf_batch_bytes(raw, len, uint32_t(count)), "capacity_full");
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    lua_createtable(L, 0, 8);
    lua_pushinteger(L, int(sizeof(FieldSample32)));     lua_setfield(L, -2, "FIELD_SAMPLE_STRIDE");
    lua_pushinteger(L, int(sizeof(SpellImpulseCmd64))); lua_setfield(L, -2, "SPELL_IMPULSE_CMD_STRIDE");
    lua_pushcfunction(L, fld_carve_sdf_batch, "carve_sdf_batch");             lua_setfield(L, -2, "carve_sdf_batch");
    lua_pushcfunction(L, fld_inject_batch, "inject_batch");                   lua_setfield(L, -2, "inject_batch");
    lua_pushcfunction(L, fld_pack_impulse, "pack_spell_impulse");             lua_setfield(L, -2, "pack_spell_impulse");
    lua_pushcfunction(L, fld_sample_batch, "sample_batch");                   lua_setfield(L, -2, "sample_batch");
    lua_pushcfunction(L, fld_submit_impulses, "submit_spell_impulses_batch"); lua_setfield(L, -2, "submit_spell_impulses_batch");
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Fields");

    // --- Quest ---
    // bindings_buf: QuestBindRow16 {entity Handle64 @0, role_ordinal u16 @8, flags u16 @10 = 0, pad u32 @12 = 0}.
    // The runner has no cooked template, so bind_count is the number of roles: each ordinal comes exactly once.
    auto qst_spawn_emergent = [](lua_State* L) -> int {
        require_grant(L, GRANT_QUEST, "Quest");
        auto& hs = host_state(L);
        size_t tlen = 0, len = 0, klen = 0;
        (void)luaL_checklstring(L, 1, &tlen);
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &len));
        const int count = whole_arg(L, 3);
        (void)luaL_checklstring(L, 4, &klen);
        if (!hs.confirmed_tick)
        {
            lua_pushliteral(L, "unconfirmed_tick");
            return 1;
        }
        bool ok = tlen > 0 && klen > 0 && count >= 0 && count <= 64 && size_t(count) * 16u <= len;
        uint64_t seen = 0;
        for (int i = 0; ok && i < count; ++i)
        {
            uint64_t entity = 0;
            uint16_t role = 0, flags = 0;
            uint32_t pad = 0;
            const uint8_t* p = raw + size_t(i) * 16u;
            std::memcpy(&entity, p, 8);
            std::memcpy(&role, p + 8, 2);
            std::memcpy(&flags, p + 10, 2);
            std::memcpy(&pad, p + 12, 4);
            ok = handle64_gen(entity) != 0u && role < count && ((seen >> (role & 63u)) & 1ULL) == 0ULL && flags == 0 && pad == 0;
            seen |= 1ULL << (role & 63u);
        }
        if (ok)
        {
            ++hs.lw_host.quests_spawned;
            lua_pushnil(L);
        }
        else
            lua_pushliteral(L, "invalid_arg");
        return 1;
    };
    static const luaL_Reg kQuestLib[] = {
        {"spawn_emergent", qst_spawn_emergent},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 2);
    for (const luaL_Reg* f = kQuestLib; f->name; ++f) { lua_pushcfunction(L, f->func, f->name); lua_setfield(L, -2, f->name); }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Quest");
}

// ============================================================================
// SapphireHostApi v5.8 Pillar-02 Sim Surface (Nav, Ai, Mounts, Entity, Events)
// Zero-alloc batch/fastpaths + strict Stage-handle rejection (SAP042/so6_denied).
// ============================================================================
static inline uint64_t check_sim_handle64(lua_State* L, int idx, const char* fn_name)
{
    const uint64_t h = check_handle64_any(L, idx, fn_name);
    if (is_stage_only_handle64(h))
        luaL_error(L, "SAP042: %s rejects Stage-only handle (kind=%u)", fn_name, handle64_kind(h));
    return h;
}

// (subject, target, seat or slot, key) of Mounts.mount, Mounts.dismount and Ai.reserve_affordance (D35 "Contested
// claims"). One key has one claim until its result is delivered. This host accepts every admitted claim.
static int claim_cmd(lua_State* L, const char* name, const char* op, bool affordance)
{
    auto& hs = host_state(L);
    const uint64_t subject = check_sim_handle64(L, 1, name);
    const uint64_t target = check_sim_handle64(L, 2, name);
    const int ordinal = whole_arg(L, 3);
    const char* key = check_name(L, 4);
    const size_t key_len = std::strlen(key);
    if (ordinal < 0 || ordinal > 0xFFFF || key_len == 0 || key_len > KeyedResult::kMaxKey)
    {
        lua_pushliteral(L, "invalid_arg");
        return 1;
    }
    bool busy = false;
    const uint32_t pending = hs.pending_claims(key, busy);
    if (busy)
    {
        lua_pushliteral(L, "cooldown");
        return 1;
    }
    // The 14 durable event credits of a step hold the results.
    if (pending >= 14u || !hs.queue_keyed_result(affordance ? "affordance_result" : "mount_result",
                                                 affordance ? "actor" : "rider", key, key_len, subject,
                                                 lua_lightuserdatatag(L, 1)))
    {
        lua_pushliteral(L, "cmd_ring_full");
        return 1;
    }
    KeyedResult& kr = hs.keyed_results[hs.keyed_result_count - 1u];
    kr.claim_op = op;
    kr.ordinal_field = affordance ? "slot" : "seat";
    kr.target_field = affordance ? "object" : "mount";
    kr.target = target;
    kr.ordinal = ordinal;
    kr.target_tag = lua_lightuserdatatag(L, 2);
    ++hs.p2_host.sim_cmds_processed;
    lua_pushnil(L);
    return 1;
}

static void open_v58_pillar2_sim_surface(lua_State* L)
{
    // --- Nav (GRANT_NAV, 30 IDL functions + 2 strides) ---
    auto nav_nil_read = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        if (!lua_isnoneornil(L, 1))
            (void)check_sim_handle64(L, 1, "Nav");
        lua_pushnil(L);
        return 1;
    };
    auto nav_nil_cmd = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        if (lua_type(L, 1) == LUA_TLIGHTUSERDATA)
            (void)check_sim_handle64(L, 1, "Nav");
        else if (!lua_isnoneornil(L, 1) && lua_type(L, 1) != LUA_TSTRING)
            luaL_error(L, "Nav expected Actor/Handle64 or string key");
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto nav_reachable = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        (void)luaL_checkvector(L, 1);
        (void)luaL_checkvector(L, 2);
        lua_pushboolean(L, 1);
        return 1;
    };
    auto nav_reachable_ex = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const float* a = luaL_checkvector(L, 1);
        const float* b = luaL_checkvector(L, 2);
        if (!std::isfinite(a[0]) || !std::isfinite(a[1]) || !std::isfinite(a[2]) ||
            !std::isfinite(b[0]) || !std::isfinite(b[1]) || !std::isfinite(b[2]))
        {
            lua_pushboolean(L, 0);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        lua_pushboolean(L, 1);
        lua_pushnil(L);
        return 2;
    };
    auto nav_distance = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const float* a = luaL_checkvector(L, 1);
        const float* b = luaL_checkvector(L, 2);
        const float dx = b[0] - a[0], dy = b[1] - a[1], dz = b[2] - a[2];
        const float d2 = (dx * dx) + (dy * dy) + (dz * dz);
        lua_pushnumber(L, canon_f64(std::sqrt(double(d2))));
        return 1;
    };
    auto nav_distance_ex = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const float* a = luaL_checkvector(L, 1);
        const float* b = luaL_checkvector(L, 2);
        if (!std::isfinite(a[0]) || !std::isfinite(a[1]) || !std::isfinite(a[2]) ||
            !std::isfinite(b[0]) || !std::isfinite(b[1]) || !std::isfinite(b[2]))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        const float dx = b[0] - a[0], dy = b[1] - a[1], dz = b[2] - a[2];
        const float d2 = (dx * dx) + (dy * dy) + (dz * dz);
        lua_pushnumber(L, canon_f64(std::sqrt(double(d2))));
        lua_pushnil(L);
        return 2;
    };
    auto nav_spline_sample = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        (void)luaL_checkstring(L, 1);
        const float t = static_cast<float>(luaL_checknumber(L, 2));
        lua_pushvector(L, t, 0.0f, 0.0f);
        return 1;
    };
    auto nav_project_point = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const float* p = luaL_checkvector(L, 1);
        (void)luaL_checknumber(L, 2);
        lua_pushvector(L, p[0], p[1], p[2]);
        lua_pushboolean(L, 1);
        return 2;
    };
    auto nav_raycast = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        (void)luaL_checkvector(L, 1);
        const float* b = luaL_checkvector(L, 2);
        lua_pushboolean(L, 0);
        lua_pushvector(L, b[0], b[1], b[2]);
        return 2;
    };
    auto nav_find_path_buf = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const float* a = luaL_checkvector(L, 1);
        const float* b = luaL_checkvector(L, 2);
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &len));
        const int max_pts = luaL_checkinteger(L, 4);
        if (max_pts <= 0 || sizeof(NavPathPt16) > len)
            luaL_error(L, "Nav.find_path_buf buffer too small");
        const NavPathPt16 pt = host_state(L).p2_host.eval_nav_path_lane(0u, a[0], a[1], a[2], b[0], b[1], b[2], 1u, uint16_t(max_pts));
        std::memcpy(raw, &pt, sizeof(pt));
        lua_pushunsigned(L, 1u);
        return 1;
    };
    auto nav_pack_path_req = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(NavPathReq32) > len)
            luaL_error(L, "Nav.pack_path_req index out of range");
        const float* a = luaL_checkvector(L, 3);
        const float* b = luaL_checkvector(L, 4);
        const float rad = canon_f32(static_cast<float>(luaL_checknumber(L, 5)));
        const uint32_t area = luaL_checkunsigned(L, 6);
        const uint32_t max_pts = luaL_checkunsigned(L, 7);
        NavPathReq32 r{};
        r.from_xyz[0] = canon_f32(a[0]); r.from_xyz[1] = canon_f32(a[1]); r.from_xyz[2] = canon_f32(a[2]);
        r.radius_f16_flags_u16 = uint32_t(encode_f16(rad));
        r.to_xyz[0] = canon_f32(b[0]); r.to_xyz[1] = canon_f32(b[1]); r.to_xyz[2] = canon_f32(b[2]);
        r.area_mask_u16_max_pts_u16 = (area & 0xFFFFu) | ((max_pts & 0xFFFFu) << 16);
        std::memcpy(raw + size_t(idx) * sizeof(NavPathReq32), &r, sizeof(r));
        return 0;
    };
    auto nav_find_paths_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        size_t rlen = 0, plen = 0, clen = 0;
        const auto* rraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
        auto* praw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &plen));
        auto* craw = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &clen));
        const int count = row_count_arg(L, 4, 64);
        luaL_argcheck(L, size_t(count) * sizeof(NavPathReq32) <= rlen && size_t(count) * sizeof(NavPathPt16) <= plen &&
                             size_t(count) * sizeof(uint16_t) <= clen, 4, "buffer too small");
        check_two_buffers(L, count, rraw, praw, 2);
        check_two_buffers(L, count, rraw, craw, 3);
        check_two_buffers(L, count, praw, craw, 3);
        lua_pushunsigned(L, host_state(L).p2_host.find_paths_batch_bytes(rraw, rlen, praw, plen, craw, clen, uint32_t(count)));
        return 1;
    };
    auto nav_request_nav_cut = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const char* shape = check_name(L, 1);
        const bool ok_shape = std::strcmp(shape, "obb") == 0 || std::strcmp(shape, "capsule") == 0 || std::strcmp(shape, "cylinder") == 0;
        const float* pos = luaL_checkvector(L, 2);
        luaL_checktype(L, 3, LUA_TTABLE);
        const float* half = luaL_checkvector(L, 4);
        (void)luaL_checkunsigned(L, 5);
        size_t kl = 0;
        (void)luaL_checklstring(L, 6, &kl);
        if (!ok_shape || kl == 0 || !std::isfinite(pos[0]) || !std::isfinite(pos[1]) || !std::isfinite(pos[2]) ||
            !std::isfinite(half[0]) || !std::isfinite(half[1]) || !std::isfinite(half[2]) ||
            half[0] <= 0.0f || half[1] <= 0.0f || half[2] <= 0.0f)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        auto& p2 = host_state(L).p2_host;
        uint32_t s = 0u, gen = 1u;
        if (!Pillar02BatchHost::alloc_pool_slot(p2.nav_cut_alive, p2.nav_cut_gen, p2.active_nav_cuts, s, gen))
        {
            lua_pushliteral(L, "capacity_full");
            return 1;
        }
        ++p2.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    // Waystones of the demo scene; an engine host looks the key up in the cooked zone.
    auto nav_waystone = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        static const char* const kWaystones[] = {"village_square", "north_gate", "harbor", "old_mill"};
        const char* key = check_name(L, 1);
        for (uint32_t i = 0; i < sizeof(kWaystones) / sizeof(kWaystones[0]); ++i)
        {
            if (std::strcmp(key, kWaystones[i]) == 0)
            {
                push_handle64_kind(L, TAG_ZONE, i + 1u, 1u, KIND_WAYSTONE);
                return 1;
            }
        }
        lua_pushnil(L);
        return 1;
    };
    auto nav_release_nav_cut = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const uint64_t h = check_sim_handle64(L, 1, "Nav.release_nav_cut");
        if (handle64_kind(h) != KIND_NAV_CUT)
        {
            lua_pushliteral(L, "stale_handle");
            return 1;
        }
        auto& p2 = host_state(L).p2_host;
        if (!Pillar02BatchHost::release_pool_slot(p2.nav_cut_alive, p2.nav_cut_gen, p2.active_nav_cuts, h))
        {
            lua_pushliteral(L, "stale_handle");
            return 1;
        }
        ++p2.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto nav_subscribe_flow = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const float* goal = luaL_checkvector(L, 1);
        const float rad = static_cast<float>(luaL_checknumber(L, 2));
        if (!std::isfinite(goal[0]) || !std::isfinite(goal[1]) || !std::isfinite(goal[2]) || !std::isfinite(rad) || rad <= 0.0f)
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        auto& p2 = host_state(L).p2_host;
        uint32_t s = 0u, gen = 1u;
        if (!Pillar02BatchHost::alloc_pool_slot(p2.flow_field_alive, p2.flow_field_gen, p2.active_flow_fields, s, gen))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        p2.flow_goal_xyz[s][0] = canon_f32(goal[0]);
        p2.flow_goal_xyz[s][1] = canon_f32(goal[1]);
        p2.flow_goal_xyz[s][2] = canon_f32(goal[2]);
        ++p2.sim_cmds_processed;
        push_handle64_kind(L, TAG_ZONE, s, gen, KIND_FLOW_FIELD);
        lua_pushnil(L);
        return 2;
    };
    auto nav_sample_flow_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const uint64_t fh = check_sim_handle64(L, 1, "Nav.sample_flow_batch");
        if (handle64_kind(fh) != KIND_FLOW_FIELD)
            luaL_error(L, "Nav.sample_flow_batch expected FlowFieldHandle");
        size_t plen = 0, dlen = 0;
        const auto* praw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &plen));
        auto* draw = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &dlen));
        const int count = row_count_arg(L, 4, 1024);
        if (size_t(count) * 12u > plen || size_t(count) * 12u > dlen)
            luaL_error(L, "Nav.sample_flow_batch buffer too small");
        auto& p2 = host_state(L).p2_host;
        const uint32_t sl = handle64_index(fh);
        if (sl >= Pillar02BatchHost::kMaxPoolSlots || p2.flow_field_alive[sl] == 0u ||
            handle64_gen(fh) != p2.flow_field_gen[sl])
        {
            ++p2.cmds_rejected;
            lua_pushunsigned(L, 0u);
            return 1;
        }
        for (int i = 0; i < count; ++i)
        {
            float p[3]{};
            std::memcpy(p, praw + size_t(i) * 12u, 12u);
            if (!std::isfinite(p[0]) || !std::isfinite(p[1]) || !std::isfinite(p[2]))
            {
                ++p2.cmds_rejected;
                lua_pushunsigned(L, 0u);
                return 1;
            }
        }
        const float gx = p2.flow_goal_xyz[sl][0];
        const float gy = p2.flow_goal_xyz[sl][1];
        const float gz = p2.flow_goal_xyz[sl][2];
        for (int i = 0; i < count; ++i)
        {
            float p[3]{}, d[3]{1.0f, 0.0f, 0.0f};
            std::memcpy(p, praw + size_t(i) * 12u, 12u);
            const float dx = gx - p[0], dy = gy - p[1], dz = gz - p[2];
            const float n2 = dx * dx + dy * dy + dz * dz;
            if (n2 > 1e-12f)
            {
                const float inv = 1.0f / static_cast<float>(std::sqrt(double(n2)));
                d[0] = canon_f32(dx * inv);
                d[1] = canon_f32(dy * inv);
                d[2] = canon_f32(dz * inv);
            }
            std::memcpy(draw + size_t(i) * 12u, d, 12u);
        }
        lua_pushunsigned(L, uint32_t(count));
        return 1;
    };
    auto nav_release_flow = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const uint64_t fh = check_sim_handle64(L, 1, "Nav.release_flow_field");
        if (handle64_kind(fh) != KIND_FLOW_FIELD)
        {
            lua_pushliteral(L, "stale_handle");
            return 1;
        }
        auto& p2 = host_state(L).p2_host;
        if (!Pillar02BatchHost::release_pool_slot(p2.flow_field_alive, p2.flow_field_gen, p2.active_flow_fields, fh))
        {
            lua_pushliteral(L, "stale_handle");
            return 1;
        }
        ++p2.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto nav_set_portal_occlusion = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        (void)check_sim_handle64(L, 1, "Nav.set_portal_occlusion");
        uint64_t mask = 0;
        if (!read_bitmask64(L, 2, mask))
            mask = uint64_t(luaL_checkunsigned(L, 2));
        ++host_state(L).p2_host.sim_cmds_processed;
        (void)mask;
        lua_pushnil(L);
        return 1;
    };
    auto nav_set_offmesh_link = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        (void)luaL_checkstring(L, 1);
        luaL_checktype(L, 2, LUA_TBOOLEAN);
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto nav_travel_waystone_id = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        (void)check_sim_handle64(L, 1, "Nav.travel_waystone_id");
        const uint64_t ws = check_sim_handle64(L, 2, "Nav.travel_waystone_id");
        if (handle64_kind(ws) != KIND_WAYSTONE)
        {
            lua_pushliteral(L, "stale_handle"); // names no live waystone
            return 1;
        }
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto nav_waystone_state_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        const uint64_t ws = check_sim_handle64(L, 1, "Nav.waystone_state_fast");
        lua_pushboolean(L, handle64_kind(ws) == KIND_WAYSTONE ? 1 : 0);
        lua_pushboolean(L, 0);
        lua_pushunsigned(L, 1u);
        return 3;
    };
    auto nav_tile_stats_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_NAV, "Nav");
        (void)luaL_checkvector(L, 1);
        const auto& p2 = host_state(L).p2_host;
        lua_pushliteral(L, "ready");
        lua_pushunsigned(L, p2.active_nav_cuts);
        lua_pushunsigned(L, p2.active_nav_cuts);
        lua_pushunsigned(L, 64u);
        return 4;
    };
    static const luaL_Reg kNavLib[] = {
        {"agent_state", nav_nil_read},
        {"board_carriage", nav_nil_cmd},
        {"carriage_route", nav_nil_read},
        {"clear_nav_cut", nav_nil_cmd},
        {"distance", nav_distance},
        {"distance_ex", nav_distance_ex},
        {"find_path_buf", nav_find_path_buf},
        {"find_paths_batch", nav_find_paths_batch},
        {"pack_path_req", nav_pack_path_req},
        {"project_point", nav_project_point},
        {"push_nav_cut", nav_nil_cmd},
        {"raycast", nav_raycast},
        {"reachable", nav_reachable},
        {"reachable_ex", nav_reachable_ex},
        {"release_flow_field", nav_release_flow},
        {"waystone", nav_waystone},
        {"release_nav_cut", nav_release_nav_cut},
        {"request_nav_cut", nav_request_nav_cut},
        {"sample_flow_batch", nav_sample_flow_batch},
        {"set_agent_goal", nav_nil_cmd},
        {"set_offmesh_link_enabled", nav_set_offmesh_link},
        {"set_portal_lock", nav_nil_cmd},
        {"set_portal_occlusion", nav_set_portal_occlusion},
        {"set_transit_closed", nav_nil_cmd},
        {"spline_sample", nav_spline_sample},
        {"subscribe_flow_field", nav_subscribe_flow},
        {"tile_stats_fast", nav_tile_stats_fast},
        {"travel_waystone", nav_nil_cmd},
        {"travel_waystone_id", nav_travel_waystone_id},
        {"waystone_state", nav_nil_read},
        {"waystone_state_fast", nav_waystone_state_fast},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 34);
    lua_pushinteger(L, int(sizeof(NavPathReq32))); lua_setfield(L, -2, "NAV_PATH_REQ_STRIDE");
    lua_pushinteger(L, int(sizeof(NavPathPt16)));  lua_setfield(L, -2, "NAV_PATH_PT_STRIDE");
    for (const luaL_Reg* f = kNavLib; f->name; ++f) { lua_pushcfunction(L, f->func, f->name); lua_setfield(L, -2, f->name); }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Nav");

    // --- Ai (GRANT_AI, 33 IDL functions + 3 strides) ---
    auto ai_nil_read = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        if (!lua_isnoneornil(L, 1))
            (void)check_sim_handle64(L, 1, "Ai");
        lua_pushnil(L);
        return 1;
    };
    auto ai_num_read = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        if (lua_type(L, 1) == LUA_TLIGHTUSERDATA)
            (void)check_sim_handle64(L, 1, "Ai");
        lua_pushnumber(L, 0.75);
        return 1;
    };
    auto ai_nil_cmd = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        if (lua_type(L, 1) == LUA_TLIGHTUSERDATA)
            (void)check_sim_handle64(L, 1, "Ai");
        else
            (void)luaL_checkany(L, 1);
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto ai_reserve_affordance = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        return claim_cmd(L, "Ai.reserve_affordance", "reserve", true);
    };
    auto ai_eqs_best_point = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        (void)check_sim_handle64(L, 1, "Ai.eqs_best_point");
        (void)luaL_checkstring(L, 2);
        const float* t = luaL_checkvector(L, 3);
        const EqsScorePt16 pt = host_state(L).p2_host.eval_eqs_lane(0u, t[0], t[1], t[2], 8.0f, 1u);
        lua_pushvector(L, pt.pos[0], pt.pos[1], pt.pos[2]);
        return 1;
    };
    auto ai_eqs_query_buf = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        (void)check_sim_handle64(L, 1, "Ai.eqs_query_buf");
        (void)luaL_checkstring(L, 2);
        size_t len = 0;
        auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &len));
        const int max_pts = luaL_checkinteger(L, 4);
        if (max_pts <= 0 || sizeof(EqsScorePt16) > len)
            luaL_error(L, "Ai.eqs_query_buf buffer too small");
        const EqsScorePt16 pt = host_state(L).p2_host.eval_eqs_lane(0u, 0.0f, 0.0f, 0.0f, 8.0f, 1u);
        std::memcpy(out, &pt, sizeof(pt));
        lua_pushunsigned(L, 1u);
        return 1;
    };
    auto ai_eqs_query_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        size_t rlen = 0, olen = 0;
        const auto* rraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
        auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        const int count = row_count_arg(L, 3, 64);
        luaL_argcheck(L, size_t(count) * sizeof(EqsReq32) <= rlen && size_t(count) * sizeof(EqsScorePt16) <= olen, 3, "buffer too small");
        lua_pushunsigned(L, host_state(L).p2_host.eqs_query_batch_bytes(rraw, rlen, oraw, olen, uint32_t(count)));
        return 1;
    };
    auto ai_perception_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        size_t ilen = 0, olen = 0;
        const auto* iraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &ilen));
        auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        const int count = row_count_arg(L, 3, 64);
        luaL_argcheck(L, size_t(count) * sizeof(uint64_t) <= ilen && size_t(count) * sizeof(SensoryReport32) <= olen, 3, "buffer too small");
        check_two_buffers(L, count, iraw, oraw, 2);
        lua_pushunsigned(L, host_state(L).p2_host.perception_batch_bytes(iraw, ilen, oraw, olen, uint32_t(count)));
        return 1;
    };
    auto ai_query_smart_objects_buf = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        (void)luaL_checkvector(L, 1);
        (void)luaL_checknumber(L, 2);
        (void)luaL_checkunsigned(L, 3);
        size_t olen = 0;
        auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 4, &olen));
        const int max_c = luaL_checkinteger(L, 5);
        if (max_c < 0 || size_t(max_c) * sizeof(uint64_t) > olen)
            luaL_error(L, "Ai.query_smart_objects_buf buffer too small");
        const uint32_t n = max_c < 4 ? uint32_t(max_c) : 4u;
        for (uint32_t i = 0; i < n; ++i)
        {
            const uint64_t obj = pack_handle64(300u + i, 1u, KIND_OBJECT);
            std::memcpy(oraw + size_t(i) * sizeof(uint64_t), &obj, sizeof(obj));
        }
        lua_pushunsigned(L, n);
        return 1;
    };
    auto ai_emit_sound_band = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        (void)luaL_checkvector(L, 1);
        const float rad = static_cast<float>(luaL_checknumber(L, 2));
        (void)luaL_checkstring(L, 3);
        if (!lua_isnoneornil(L, 4))
            (void)check_sim_handle64(L, 4, "Ai.emit_sound_band");
        if (!std::isfinite(rad) || rad < 0.0f)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto ai_request_attack_token = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        const uint64_t attacker = check_sim_handle64(L, 1, "Ai.request_attack_token");
        const uint64_t target = check_sim_handle64(L, 2, "Ai.request_attack_token");
        (void)luaL_optinteger(L, 3, 0);
        lua_pushboolean(L, host_state(L).attack_tokens.request(attacker, target));
        return 1;
    };
    auto ai_release_attack_token = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        const uint64_t attacker = check_sim_handle64(L, 1, "Ai.release_attack_token");
        const uint64_t target = check_sim_handle64(L, 2, "Ai.release_attack_token");
        host_state(L).attack_tokens.release(attacker, target);
        return 0;
    };
    auto ai_attack_token_owner = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        const uint64_t target = check_sim_handle64(L, 1, "Ai.attack_token_owner");
        if (const uint64_t owner = host_state(L).attack_tokens.owner(target))
            lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(owner)), TAG_ENTITY); // Actor
        else
            lua_pushnil(L);
        return 1;
    };
    auto ai_set_alert_level = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        (void)check_sim_handle64(L, 1, "Ai.set_alert_level");
        const char* lv = check_name(L, 2);
        const bool ok = std::strcmp(lv, "unaware") == 0 || std::strcmp(lv, "suspicious") == 0 ||
                        std::strcmp(lv, "alert") == 0 || std::strcmp(lv, "combat") == 0;
        if (!ok)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto ai_statetree_state_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        (void)check_sim_handle64(L, 1, "Ai.statetree_state_fast");
        lua_pushunsigned(L, 0x51A7u);
        lua_pushunsigned(L, 12u);
        lua_pushliteral(L, "alert");
        lua_pushunsigned(L, 4u);
        return 4;
    };
    auto ai_light_gem_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_AI, "Ai");
        (void)check_sim_handle64(L, 1, "Ai.light_gem_fast");
        lua_pushnumber(L, 0.75);
        lua_pushliteral(L, "open_sky");
        return 2;
    };
    static const luaL_Reg kAiLib[] = {
        {"attack_token_owner", ai_attack_token_owner},
        {"audibility", ai_num_read},
        {"brain_target", ai_nil_read},
        {"bt_interrupt", ai_nil_cmd},
        {"bt_set_blackboard_f32", ai_nil_cmd},
        {"bt_set_blackboard_i32", ai_nil_cmd},
        {"director_directive", ai_nil_cmd},
        {"director_tension", ai_num_read},
        {"emit_scent", ai_nil_cmd},
        {"emit_sound", ai_nil_cmd},
        {"emit_sound_band", ai_emit_sound_band},
        {"eqs_best_point", ai_eqs_best_point},
        {"eqs_query", ai_eqs_query_buf},
        {"eqs_query_batch", ai_eqs_query_batch},
        {"eqs_query_buf", ai_eqs_query_buf},
        {"give_brain", ai_nil_cmd},
        {"light_gem_fast", ai_light_gem_fast},
        {"npc_need", ai_num_read},
        {"npc_pad", ai_nil_read},
        {"perception_batch", ai_perception_batch},
        {"propose_npc_intent", ai_nil_cmd},
        {"query_smart_objects_buf", ai_query_smart_objects_buf},
        {"release_attack_token", ai_release_attack_token},
        {"request_attack_token", ai_request_attack_token},
        {"reserve_affordance", ai_reserve_affordance},
        {"sense_visibility", ai_num_read},
        {"set_alert_level", ai_set_alert_level},
        {"set_brain", ai_nil_cmd},
        {"set_var", ai_nil_cmd},
        {"smart_object_owner", ai_nil_read},
        {"statetree_send_event", ai_nil_cmd},
        {"statetree_state_fast", ai_statetree_state_fast},
        {"statetree_var", ai_nil_read},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 38);
    lua_pushinteger(L, int(sizeof(EqsReq32)));        lua_setfield(L, -2, "EQS_REQ_STRIDE");
    lua_pushinteger(L, int(sizeof(EqsScorePt16)));    lua_setfield(L, -2, "EQS_SCORE_PT_STRIDE");
    lua_pushinteger(L, int(sizeof(SensoryReport32))); lua_setfield(L, -2, "SENSORY_REPORT_STRIDE");
    for (const luaL_Reg* f = kAiLib; f->name; ++f) { lua_pushcfunction(L, f->func, f->name); lua_setfield(L, -2, f->name); }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Ai");

    // --- Mounts (GRANT_MOUNTS, 23 IDL functions + 2 strides, ML=300 boid cap & SO6 0x8000 guard!) ---
    auto mnt_nil_read = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        if (lua_type(L, 1) == LUA_TLIGHTUSERDATA)
            (void)check_sim_handle64(L, 1, "Mounts");
        lua_pushnil(L);
        return 1;
    };
    auto mnt_nil_cmd = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        if (lua_type(L, 1) == LUA_TLIGHTUSERDATA)
            (void)check_sim_handle64(L, 1, "Mounts");
        if (lua_type(L, 2) == LUA_TLIGHTUSERDATA)
            (void)check_sim_handle64(L, 2, "Mounts");
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto mnt_mount = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        return claim_cmd(L, "Mounts.mount", "mount", false);
    };
    auto mnt_dismount = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        return claim_cmd(L, "Mounts.dismount", "dismount", false);
    };
    auto mnt_bond_action = [](lua_State* L) -> int { // (rider, mount, action), under seal_2_contact
        require_grant(L, GRANT_MOUNTS, "Mounts");
        if (lua_type(L, 1) == LUA_TLIGHTUSERDATA)
            (void)check_sim_handle64(L, 1, "Mounts.bond_action");
        if (lua_type(L, 2) == LUA_TLIGHTUSERDATA)
            (void)check_sim_handle64(L, 2, "Mounts.bond_action");
        if (contact_sealed_arg(L, 1) || contact_sealed_arg(L, 2))
        {
            ++host_state(L).p2_host.cmds_rejected;
            lua_pushliteral(L, "so6_denied");
            return 1;
        }
        ++host_state(L).p2_host.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto mnt_tame_progress = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        (void)check_sim_handle64(L, 1, "Mounts.tame_progress");
        lua_pushnumber(L, 1.0);
        return 1;
    };
    auto mnt_spawn_swarm = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        size_t kl = 0;
        (void)luaL_checklstring(L, 1, &kl);
        const float* org = luaL_checkvector(L, 2);
        const int cnt = luaL_checkinteger(L, 3);
        if (!lua_isnoneornil(L, 4) && is_stage_only_handle64(check_handle64_any(L, 4, "Mounts.spawn_swarm")))
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg"); // a Stage handle is not an Actor
            return 2;
        }
        auto& p2 = host_state(L).p2_host;
        if (kl == 0 || !std::isfinite(org[0]) || !std::isfinite(org[1]) || !std::isfinite(org[2]) || cnt <= 0)
        {
            lua_pushnil(L);
            lua_pushliteral(L, "invalid_arg");
            return 2;
        }
        uint32_t active_boids = 0u;
        for (uint32_t s = 0u; s < Pillar02BatchHost::kMaxPoolSlots; ++s)
        {
            if (p2.swarm_alive[s] != 0u)
                active_boids += p2.swarm_boids[s];
        }
        const uint32_t ucnt = uint32_t(cnt);
        if (p2.active_tier <= 1u &&
            (active_boids >= Pillar02BatchHost::kMlBoidCap || ucnt > (Pillar02BatchHost::kMlBoidCap - active_boids)))
        {
            ++p2.cmds_rejected;
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        uint32_t sl = 0u, gen = 1u;
        if (!Pillar02BatchHost::alloc_pool_slot(p2.swarm_alive, p2.swarm_gen, p2.active_swarms, sl, gen))
        {
            ++p2.cmds_rejected;
            lua_pushnil(L);
            lua_pushliteral(L, "pool_exhausted");
            return 2;
        }
        const uint64_t sh = pack_handle64(sl, gen, KIND_SWARM);
        p2.swarm_boids[sl] = ucnt;
        p2.swarms[sl] = SwarmState32{};
        p2.swarms[sl].swarm_h64 = sh;
        p2.swarms[sl].centroid_xyz[0] = canon_f32(org[0]);
        p2.swarms[sl].centroid_xyz[1] = canon_f32(org[1]);
        p2.swarms[sl].centroid_xyz[2] = canon_f32(org[2]);
        p2.swarms[sl].radius_m = 6.0f;
        p2.swarms[sl].alive_count = static_cast<uint16_t>(cnt > 65535 ? 65535 : cnt);
        p2.swarms[sl].cohesion_q15 = 24576u;
        p2.swarms[sl].cmd_kind_flags = 0u;
        p2.swarms[sl].threat_q15 = 8192u;
        ++p2.sim_cmds_processed;
        push_handle64_kind(L, TAG_ACTOR, sl, gen, KIND_SWARM);
        lua_pushnil(L);
        return 2;
    };
    auto mnt_despawn_swarm = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        const uint64_t sh = check_sim_handle64(L, 1, "Mounts.despawn_swarm");
        if (handle64_kind(sh) != KIND_SWARM)
        {
            lua_pushliteral(L, "stale_handle");
            return 1;
        }
        auto& p2 = host_state(L).p2_host;
        const uint32_t sl = handle64_index(sh);
        if (!Pillar02BatchHost::release_pool_slot(p2.swarm_alive, p2.swarm_gen, p2.active_swarms, sh))
        {
            lua_pushliteral(L, "stale_handle");
            return 1;
        }
        p2.swarm_boids[sl] = 0u;
        p2.swarms[sl].alive_count = 0u;
        ++p2.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    auto mnt_read_swarms_batch = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        size_t hlen = 0, olen = 0;
        const auto* hraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &hlen));
        auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
        const int count = row_count_arg(L, 3, 64);
        luaL_argcheck(L, size_t(count) * sizeof(uint64_t) <= hlen && size_t(count) * sizeof(SwarmState32) <= olen, 3, "buffer too small");
        check_two_buffers(L, count, hraw, oraw, 2);
        lua_pushunsigned(L, host_state(L).p2_host.read_swarms_batch_bytes(hraw, hlen, oraw, olen, uint32_t(count)));
        return 1;
    };
    auto mnt_pack_swarm_cmd = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        size_t len = 0;
        auto* raw = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int idx = luaL_checkinteger(L, 2);
        if (idx < 0 || (size_t(idx) + 1u) * sizeof(SwarmCmd32) > len)
            luaL_error(L, "Mounts.pack_swarm_cmd index out of range");
        const uint64_t sh = check_sim_handle64(L, 3, "Mounts.pack_swarm_cmd");
        uint16_t cmdk = 0u;
        if (lua_type(L, 4) == LUA_TSTRING)
        {
            const char* cs = check_name(L, 4);
            if (std::strcmp(cs, "attack_target") == 0) cmdk = 1u;
            else if (std::strcmp(cs, "scatter") == 0) cmdk = 2u;
            else if (std::strcmp(cs, "orbit") == 0) cmdk = 3u;
            else if (std::strcmp(cs, "regroup") == 0) cmdk = 4u;
            else if (std::strcmp(cs, "retreat") == 0) cmdk = 5u;
            else luaL_argcheck(L, std::strcmp(cs, "move_to") == 0, 4, "unknown SwarmCmdKind");
        }
        else
        {
            cmdk = static_cast<uint16_t>(luaL_checkunsigned(L, 4) & 0xFFFFu);
        }
        const float* dest = luaL_checkvector(L, 5);
        uint64_t tgt = 0ULL;
        if (!lua_isnoneornil(L, 6))
            tgt = check_sim_handle64(L, 6, "Mounts.pack_swarm_cmd");
        const float spd = static_cast<float>(luaL_optnumber(L, 7, 12.0));
        const uint32_t spd_q8 = std::isfinite(spd) && spd >= 0.0f ? (uint32_t(spd * 4.0f) & 0xFFu) : 0u;
        SwarmCmd32 cmd{};
        cmd.swarm_h64 = sh;
        cmd.target_h64 = tgt;
        cmd.dest_xyz[0] = canon_f32(dest[0]);
        cmd.dest_xyz[1] = canon_f32(dest[1]);
        cmd.dest_xyz[2] = canon_f32(dest[2]);
        cmd.cmd_kind = cmdk;
        cmd.speed_flags = static_cast<uint16_t>(spd_q8);
        std::memcpy(raw + size_t(idx) * sizeof(SwarmCmd32), &cmd, sizeof(cmd));
        return 0;
    };
    auto mnt_submit_swarm_cmds = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        size_t len = 0;
        const auto* raw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &len));
        const int count = whole_arg(L, 2);
        if (count < 0)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        const char* err = host_state(L).p2_host.submit_swarm_cmds_batch_bytes(raw, len, uint32_t(count));
        if (err) lua_pushstring(L, err); else lua_pushnil(L);
        return 1;
    };
    auto mnt_set_flight_inputs = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        const uint64_t mh = check_sim_handle64(L, 1, "Mounts.set_flight_inputs");
        const float pitch = canon_f32(static_cast<float>(luaL_checknumber(L, 2)));
        (void)luaL_checknumber(L, 3);
        (void)luaL_checknumber(L, 4);
        const float thr = canon_f32(static_cast<float>(luaL_checknumber(L, 5)));
        luaL_checktype(L, 6, LUA_TBOOLEAN);
        if (!std::isfinite(pitch) || !std::isfinite(thr))
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        auto& p2 = host_state(L).p2_host;
        const uint32_t lane = handle64_index(mh) & (Pillar02BatchHost::kLanes - 1u);
        p2.flight_pitch[lane] = pitch;
        p2.flight_throttle[lane] = thr;
        p2.flight_airspeed[lane] = canon_f32(12.0f + thr * 28.0f);
        lua_pushnil(L);
        return 1;
    };
    auto mnt_flight_state_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        const uint64_t mh = check_sim_handle64(L, 1, "Mounts.flight_state_fast");
        const auto& p2 = host_state(L).p2_host;
        const uint32_t lane = handle64_index(mh) & (Pillar02BatchHost::kLanes - 1u);
        lua_pushliteral(L, "flap");
        lua_pushnumber(L, canon_f64(double(p2.flight_airspeed[lane])));
        lua_pushnumber(L, canon_f64(double(p2.flight_pitch[lane])));
        lua_pushnumber(L, 42.0);
        lua_pushboolean(L, 0);
        lua_pushnumber(L, canon_f64(double(p2.flight_throttle[lane])));
        return 6;
    };
    auto mnt_mount_state_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        const uint64_t rider = check_sim_handle64(L, 1, "Mounts.mount_state_fast");
        push_handle64_kind(L, TAG_ENTITY, (handle64_index(rider) + 1u), 1u, KIND_ACTOR);
        lua_pushunsigned(L, 0u);
        lua_pushnumber(L, 0.85);
        return 3;
    };
    auto mnt_anatomy_zone_fast = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        const uint64_t cr = check_sim_handle64(L, 1, "Mounts.anatomy_zone_fast");
        const uint32_t zid = luaL_checkunsigned(L, 2);
        const auto& p2 = host_state(L).p2_host;
        const uint32_t lane = (handle64_index(cr) + zid) & (Pillar02BatchHost::kLanes - 1u);
        lua_pushnumber(L, canon_f64(double(p2.anatomy_hp[lane])));
        lua_pushnumber(L, 120.0);
        lua_pushboolean(L, p2.anatomy_broken[lane] != 0u ? 1 : 0);
        return 3;
    };
    auto mnt_damage_anatomy_zone = [](lua_State* L) -> int {
        require_grant(L, GRANT_MOUNTS, "Mounts");
        const uint64_t cr = check_sim_handle64(L, 1, "Mounts.damage_anatomy_zone");
        const uint32_t zid = luaL_checkunsigned(L, 2);
        const float dmg = canon_f32(static_cast<float>(luaL_checknumber(L, 3)));
        if (!lua_isnoneornil(L, 4))
            (void)check_sim_handle64(L, 4, "Mounts.damage_anatomy_zone");
        if (!std::isfinite(dmg) || dmg < 0.0f)
        {
            lua_pushliteral(L, "invalid_arg");
            return 1;
        }
        auto& p2 = host_state(L).p2_host;
        const uint32_t lane = (handle64_index(cr) + zid) & (Pillar02BatchHost::kLanes - 1u);
        const float rem = canon_f32(p2.anatomy_hp[lane] - dmg);
        p2.anatomy_hp[lane] = rem > 0.0f ? rem : 0.0f;
        if (p2.anatomy_hp[lane] <= 0.0f)
            p2.anatomy_broken[lane] = 1u;
        ++p2.sim_cmds_processed;
        lua_pushnil(L);
        return 1;
    };
    static const luaL_Reg kMountsLib[] = {
        {"adopt_pet", mnt_nil_cmd},
        {"anatomy_zone_fast", mnt_anatomy_zone_fast},
        {"bond_action", mnt_bond_action},
        {"bond_action_v2", mnt_bond_action},
        {"command_pet", mnt_nil_cmd},
        {"command_swarm", mnt_nil_cmd},
        {"damage_anatomy_zone", mnt_damage_anatomy_zone},
        {"despawn_swarm", mnt_despawn_swarm},
        {"dismount", mnt_dismount},
        {"flight_state_fast", mnt_flight_state_fast},
        {"mount", mnt_mount},
        {"mount_state", mnt_nil_read},
        {"mount_state_fast", mnt_mount_state_fast},
        {"pack_swarm_cmd", mnt_pack_swarm_cmd},
        {"pet_state", mnt_nil_read},
        {"read_swarms_batch", mnt_read_swarms_batch},
        {"set_flight_inputs", mnt_set_flight_inputs},
        {"set_pet_stance", mnt_nil_cmd},
        {"spawn_swarm", mnt_spawn_swarm},
        {"submit_swarm_cmds_batch", mnt_submit_swarm_cmds},
        {"swarm_state", mnt_nil_read},
        {"tame_progress", mnt_tame_progress},
        {"wyvern_flight", mnt_nil_cmd},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 26);
    lua_pushinteger(L, int(sizeof(SwarmState32))); lua_setfield(L, -2, "SWARM_STATE_STRIDE");
    lua_pushinteger(L, int(sizeof(SwarmCmd32)));   lua_setfield(L, -2, "SWARM_CMD_STRIDE");
    for (const luaL_Reg* f = kMountsLib; f->name; ++f) { lua_pushcfunction(L, f->func, f->name); lua_setfield(L, -2, f->name); }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Mounts");

    // --- Entity (GRANT_ENTITY) ---
    auto ent_pos = [](lua_State* L) -> int {
        require_grant(L, GRANT_ENTITY, "Entity");
        const uint64_t h = check_sim_handle64(L, 1, "Entity.pos");
        const uint32_t sl = handle64_index(h);
        lua_pushvector(L, 16.0f + float(sl & 15u), 0.0f, 12.0f + float((sl >> 4) & 15u));
        return 1;
    };
    auto ent_vel = [](lua_State* L) -> int {
        require_grant(L, GRANT_ENTITY, "Entity");
        (void)check_sim_handle64(L, 1, "Entity.vel");
        lua_pushvector(L, 0.0f, 0.0f, 0.0f);
        return 1;
    };
    auto ent_fwd = [](lua_State* L) -> int {
        require_grant(L, GRANT_ENTITY, "Entity");
        (void)check_sim_handle64(L, 1, "Entity.forward");
        lua_pushvector(L, 0.0f, 0.0f, 1.0f);
        return 1;
    };
    auto ent_nil_cmd = [](lua_State* L) -> int {
        require_grant(L, GRANT_ENTITY, "Entity");
        if (lua_type(L, 1) == LUA_TLIGHTUSERDATA)
            (void)check_sim_handle64(L, 1, "Entity");
        lua_pushnil(L);
        return 1;
    };
    auto ent_false = [](lua_State* L) -> int {
        require_grant(L, GRANT_ENTITY, "Entity");
        (void)check_sim_handle64(L, 1, "Entity");
        lua_pushboolean(L, 0);
        return 1;
    };
    static const luaL_Reg kEntityLib[] = {
        {"add_tag", ent_nil_cmd},
        {"despawn", ent_nil_cmd},
        {"forward", ent_fwd},
        {"has_tag", ent_false},
        {"pos", ent_pos},
        {"remove_tag", ent_nil_cmd},
        {"spawn", ent_nil_cmd},
        {"vel", ent_vel},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 10);
    for (const luaL_Reg* f = kEntityLib; f->name; ++f) { lua_pushcfunction(L, f->func, f->name); lua_setfield(L, -2, f->name); }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Entity");

    // --- Events (domain-grouped Events.{World,Nav,Ai,Mounts,Stealth,...} + flat signals) ---
    auto ev_is_sub = [](lua_State* L) -> int {
        require_grant(L, GRANT_EVENTS, "Events");
        size_t sl = 0;
        const char* s = luaL_checklstring(L, 1, &sl);
        const auto& rules = host_state(L).rules;
        bool sub = false;
        for (const auto& r : rules)
        {
            if (r.signal.size() == sl && std::memcmp(r.signal.data(), s, sl) == 0) { sub = true; break; }
        }
        lua_pushboolean(L, sub ? 1 : 0);
        return 1;
    };
    auto ev_rem_ticks = [](lua_State* L) -> int {
        require_grant(L, GRANT_EVENTS, "Events");
        (void)luaL_checkstring(L, 1);
        lua_pushunsigned(L, 0u);
        return 1;
    };
    auto ev_emit = [](lua_State* L) -> int {
        require_grant(L, GRANT_EVENTS, "Events");
        (void)luaL_checkunsigned(L, 1);
        lua_pushnil(L);
        return 1;
    };
    auto ev_timer_noop = [](lua_State* L) -> int {
        require_grant(L, GRANT_EVENTS, "Events");
        luaL_checkunsigned(L, 1);
        luaL_checktype(L, 2, LUA_TFUNCTION);
        push_handle64_kind(L, TAG_RESOURCE, ++host_state(L).next_stage_handle_id, 1u, KIND_ASSET);
        return 1;
    };
    lua_createtable(L, 0, 40);
    lua_pushcfunction(L, ev_timer_noop, "after");           lua_setfield(L, -2, "after");
    lua_pushcfunction(L, ev_emit, "emit");                  lua_setfield(L, -2, "emit");
    lua_pushcfunction(L, ev_timer_noop, "every");           lua_setfield(L, -2, "every");
    lua_pushcfunction(L, ev_is_sub, "is_subscribed");       lua_setfield(L, -2, "is_subscribed");
    lua_pushcfunction(L, ev_timer_noop, "once");            lua_setfield(L, -2, "once");
    lua_pushcfunction(L, ev_rem_ticks, "remaining_ticks");  lua_setfield(L, -2, "remaining_ticks");

    struct DomainEvGroup { const char* domain; const char* const* names; size_t n; };
    static const char* const kEvWorld[]    = {"beat","day_tick","season_change","weather_change","portal_crossed","rollback","time_skip_complete","worldforge_epoch","lightning_strike"};
    static const char* const kEvEntity[]   = {"item_transferred","sdf_carved","document_published","manual_carry_changed"};
    static const char* const kEvActor[]    = {"breakthrough","evolution","condition_changed","thermoreg_band","anim_window"};
    static const char* const kEvPhysics[]  = {"fracture","sensor_enter","sensor_exit","joint_break","weld_broken","ice_breakthrough","joint_result","pre_step","post_step","contact_enter","contact_stay","contact_exit","sensor_stay","destructible_damaged","character_landed","body_result","sensor_result","force_field_result"};
    static const char* const kEvNav[]      = {"road_ambush","nav_cut_result","goal_reached","tile_rebuilt"};
    static const char* const kEvAi[]       = {"actor_spotted","sound_heard","affordance_claimed","affordance_result","director_beat","perception_alert"};
    static const char* const kEvFields[]   = {"field_reaction","barrier_break","circuit_triggered","sensor_witness"};
    static const char* const kEvEconomy[]  = {"trade_closed","convoy_arrived","contract_settled","shift_complete","service_ticket_ordered","harvest","price_shock","market_cleared","tariff_changed","enterprise_status","contract_result"};
    static const char* const kEvLiving[]   = {"outbreak","storylet_fired","festival_event","vignette_event","lair_invader_escaped","biosphere_shift","migration_wave","routine_changed","governor_lod_changed"};
    static const char* const kEvSocial[]   = {"social_act","fact_learned","milestone","citizen_born","citizen_died","offer_received","dispatch_arrived","tether_broken","fact_result","rumor_spread","edge_threshold","memory_formed","household_changed","fact_retracted"};
    static const char* const kEvPolitics[] = {"docket_enacted","kuran_cascade","crisis_escalated","war_declared","district_flipped","mandate_issued","spy_caught","coup_triggered","warrant_issued","evidence_verdict","trial_verdict","org_vote","treaty_changed","law_enacted","election_resolved","rebellion_started","settlement_stamped"};
    static const char* const kEvCombat[]   = {"phase","move","hit","defeat","move_window","projectile_hit","parry_deflect","parry_clash","guard_break","status_changed","threat_leader_changed","boss_phase","squad_rout","turn_start"};
    static const char* const kEvCraft[]    = {"dungeon_floor_ready","item_synthesized","loot_rolled","fish_hooked","contraption_state","wfc_solve_ready"};
    static const char* const kEvNarr[]     = {"dialogue_start","dialogue_choice","skill_check_rolled","dialogue_end"};
    static const char* const kEvQuest[]    = {"quest_started","objective_changed","quest_completed","quest_failed","emergent_spawned","emergent_result"};
    static const char* const kEvStealth[]  = {"anomaly_spotted","disguise_blown","stealth_spotted","trespass","trap_triggered","heist_alert_changed"};
    static const char* const kEvArcane[]   = {"time_volume_thaw","summon_rebelled","scry_detected","curse_triggered","threat_stage_changed","circle_scuffed","anomaly_triggered","patron_edict"};
    static const char* const kEvMounts[]   = {"mount_change","mount_result","pet_event","tame_complete","swarm_event","anatomy_broken"};
    static const char* const kEvVehicles[] = {"vehicle_enter","vehicle_exit","vehicle_impact","hitch_broken","platform_board","platform_leave","water_entry","traversal_chain","wheel_skid","submerged_changed"};
    static const char* const kEvCoop[]     = {"coop_action_rpc","coop_vote_started","coop_vote_resolved","coop_ping","coop_resync","coop_roster_changed","action_pressed","calendar_vote_started","calendar_vote_resolved","permission_epoch_changed"};
    static const char* const kEvSave[]     = {"checkpoint_completed","migration_applied"};
    static const char* const kEvLiveOps[]  = {"schedule_transition"};
    static const char* const kEvUgc[]      = {"ugc_pawn_hired","ugc_pawn_returned","ugc_blueprint_imported","ugc_book_imported"};
    static const char* const kEvInv[]      = {"item_added","item_removed","item_equipped","inventory_full"};
    static const DomainEvGroup kEvGroups[] = {
        {"World", kEvWorld, sizeof(kEvWorld) / sizeof(kEvWorld[0])},
        {"Entity", kEvEntity, sizeof(kEvEntity) / sizeof(kEvEntity[0])},
        {"Actor", kEvActor, sizeof(kEvActor) / sizeof(kEvActor[0])},
        {"Physics", kEvPhysics, sizeof(kEvPhysics) / sizeof(kEvPhysics[0])},
        {"Nav", kEvNav, sizeof(kEvNav) / sizeof(kEvNav[0])},
        {"Ai", kEvAi, sizeof(kEvAi) / sizeof(kEvAi[0])},
        {"Fields", kEvFields, sizeof(kEvFields) / sizeof(kEvFields[0])},
        {"Economy", kEvEconomy, sizeof(kEvEconomy) / sizeof(kEvEconomy[0])},
        {"Living", kEvLiving, sizeof(kEvLiving) / sizeof(kEvLiving[0])},
        {"Social", kEvSocial, sizeof(kEvSocial) / sizeof(kEvSocial[0])},
        {"Politics", kEvPolitics, sizeof(kEvPolitics) / sizeof(kEvPolitics[0])},
        {"Combat", kEvCombat, sizeof(kEvCombat) / sizeof(kEvCombat[0])},
        {"Craft", kEvCraft, sizeof(kEvCraft) / sizeof(kEvCraft[0])},
        {"Narrative", kEvNarr, sizeof(kEvNarr) / sizeof(kEvNarr[0])},
        {"Quest", kEvQuest, sizeof(kEvQuest) / sizeof(kEvQuest[0])},
        {"Stealth", kEvStealth, sizeof(kEvStealth) / sizeof(kEvStealth[0])},
        {"Arcane", kEvArcane, sizeof(kEvArcane) / sizeof(kEvArcane[0])},
        {"Mounts", kEvMounts, sizeof(kEvMounts) / sizeof(kEvMounts[0])},
        {"Vehicles", kEvVehicles, sizeof(kEvVehicles) / sizeof(kEvVehicles[0])},
        {"Coop", kEvCoop, sizeof(kEvCoop) / sizeof(kEvCoop[0])},
        {"Save", kEvSave, sizeof(kEvSave) / sizeof(kEvSave[0])},
        {"LiveOps", kEvLiveOps, sizeof(kEvLiveOps) / sizeof(kEvLiveOps[0])},
        {"Ugc", kEvUgc, sizeof(kEvUgc) / sizeof(kEvUgc[0])},
        {"Inventory", kEvInv, sizeof(kEvInv) / sizeof(kEvInv[0])},
    };
    for (const auto& g : kEvGroups)
    {
        lua_createtable(L, 0, int(g.n));
        for (size_t i = 0; i < g.n; ++i)
        {
            lua_pushstring(L, g.names[i]);
            lua_setfield(L, -2, g.names[i]);
        }
        lua_setreadonly(L, -1, 1);
        lua_setfield(L, -2, g.domain);
        for (size_t i = 0; i < g.n; ++i)
        {
            lua_pushstring(L, g.names[i]);
            lua_setfield(L, -2, g.names[i]);
        }
    }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "Events");

    // --- SensoryOcclusionBit (global read-only bit table + mask(...) -> BitMask64) ---
    auto sob_mask = [](lua_State* L) -> int {
        uint64_t m = 0;
        const int n = lua_gettop(L);
        for (int i = 1; i <= n; ++i)
        {
            const int bit = luaL_checkinteger(L, i);
            luaL_argcheck(L, bit >= 0 && bit < 64, i, "SensoryOcclusionBit bit out of range");
            m |= (1ULL << bit);
        }
        push_bitmask64(L, m);
        return 1;
    };
    struct BitDef { const char* name; int bit; };
    static const BitDef kSobBits[] = {
        {"BLOCKS_PHYSICS", 0}, {"BLOCKS_WEATHER", 1}, {"BLOCKS_SIGHT", 2},
        {"BLOCKS_SOUND", 3}, {"BLOCKS_SCENT", 4},
    };
    lua_createtable(L, 0, 6);
    for (const auto& b : kSobBits)
    {
        lua_pushinteger(L, b.bit);
        lua_setfield(L, -2, b.name);
    }
    lua_pushcfunction(L, sob_mask, "mask");
    lua_setfield(L, -2, "mask");
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "SensoryOcclusionBit");
}

static void register_table(lua_State* L, const char* name, const luaL_Reg* funcs)
{
    int count = 0;
    for (const luaL_Reg* f = funcs; f->name; ++f)
        ++count;
    lua_createtable(L, 0, count);
    for (const luaL_Reg* f = funcs; f->name; ++f)
    {
        lua_pushcfunction(L, f->func, f->name);
        lua_setfield(L, -2, f->name);
    }
    lua_setglobal(L, name);
}

static void open_v5_minimal_stdlib(lua_State* L, bool is_stage)
{
    for (const luaL_Reg* f = kV5SimBaseLib; f->name; ++f)
    {
        lua_pushcfunction(L, f->func, f->name);
        lua_setglobal(L, f->name);
    }
    // Cached ipairs closure (0 B GC alloc per loop!).
    lua_pushcfunction(L, v5_ipairs_aux, "ipairs_aux");
    lua_pushcclosure(L, v5_base_ipairs_cached, "ipairs", 1);
    lua_setglobal(L, "ipairs");

    // SAP002: pairs, next, pcall, string.format are strictly omitted from v5-sim!
    if (is_stage)
    {
        lua_pushcfunction(L, v5_base_next, "next");
        lua_pushvalue(L, -1);
        lua_setglobal(L, "next");
        lua_pushcclosure(L, v5_base_pairs_cached, "pairs", 1);
        lua_setglobal(L, "pairs");
        lua_pushcfunction(L, v5_base_pcall, "pcall");
        lua_setglobal(L, "pcall");
    }

    register_table(L, "math", is_stage ? kV5StageMathLib : kV5SimMathLib);
    lua_getglobal(L, "math");
    lua_pushnumber(L, HUGE_VAL);
    lua_setfield(L, -2, "huge");
    lua_pushnumber(L, 3.14159265358979323846);
    lua_setfield(L, -2, "pi");
    lua_pop(L, 1);

    register_table(L, "bit32", kV5Bit32Lib);
    register_table(L, "table", kV5TableLib);
    register_table(L, "buffer", kV5BufferLib);
    register_table(L, "string", is_stage ? kV5StageStringLib : kV5SimStringLib);
    register_table(L, "vector", kV5VectorLib);
    lua_getglobal(L, "vector");
    lua_pushvector(L, 0.0f, 0.0f, 0.0f);
    lua_setfield(L, -2, "zero");
    lua_pushvector(L, 1.0f, 1.0f, 1.0f);
    lua_setfield(L, -2, "one");
    lua_pop(L, 1);
    if (is_stage)
    {
        lua_pushcfunction(L, luaopen_utf8, LUA_UTF8LIBNAME);
        lua_pushstring(L, LUA_UTF8LIBNAME);
        lua_call(L, 1, 0);
    }
}

// A call of an API function that this runner does not implement. Upvalue 1 is the full name.
static int v5_not_implemented(lua_State* L)
{
    luaL_error(L, "SAP000: %s is not implemented in luau_runner", lua_tostring(L, lua_upvalueindex(1)));
}

// __index of every domain table: only a missing key comes here. A name of the API gives a function that
// raises SAP000; any other name stays nil.
static int v5_api_missing(lua_State* L)
{
    const auto& hs = host_state(L);
    const void* t = lua_topointer(L, 1);
    const char* key = lua_type(L, 2) == LUA_TSTRING ? lua_tostring(L, 2) : nullptr;
    for (uint32_t d = 0; key && d < hs.api_domain_count; ++d)
    {
        if (hs.api_domains[d].table != t)
            continue;
        const char* domain = kApiNames[hs.api_domains[d].first].domain;
        for (size_t i = hs.api_domains[d].first; i < kApiNameCount && std::strcmp(kApiNames[i].domain, domain) == 0; ++i)
        {
            if (std::strcmp(kApiNames[i].member, key) != 0)
                continue;
            lua_pushfstring(L, "%s.%s", domain, key);
            lua_pushcclosure(L, v5_not_implemented, "not_implemented", 1);
            return 1;
        }
    }
    lua_pushnil(L);
    return 1;
}

// Pushes the table of a domain ("World" or "Stage.ui"); nil when it does not exist.
static void push_api_domain(lua_State* L, const char* domain)
{
    const char* dot = std::strchr(domain, '.');
    if (!dot)
    {
        lua_getglobal(L, domain);
        return;
    }
    lua_getglobal(L, "Stage");
    if (!lua_istable(L, -1))
        return; // nil: no Stage in this mode
    lua_rawgetfield(L, -1, dot + 1);
    lua_remove(L, -2);
}

// Gives each domain table of the open modes the SAP000 fallback, and creates the domains that are missing.
static void open_api_fallback(lua_State* L, V5HostState& hs, uint8_t modes)
{
    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, v5_api_missing, "api_missing");
    lua_setfield(L, -2, "__index");
    lua_setreadonly(L, -1, 1);
    const int mt = lua_gettop(L);
    hs.api_domain_count = 0;
    for (size_t i = 0; i < kApiNameCount; ++i)
    {
        const char* domain = kApiNames[i].domain;
        if ((i > 0 && std::strcmp(kApiNames[i - 1].domain, domain) == 0) || (kApiNames[i].modes & modes) == 0 ||
            hs.api_domain_count >= hs.api_domains.size())
            continue;
        push_api_domain(L, domain);
        if (lua_isnil(L, -1))
        {
            lua_pop(L, 1);
            lua_createtable(L, 0, 0);
            lua_pushvalue(L, -1);
            if (const char* dot = std::strchr(domain, '.'))
            {
                lua_getglobal(L, "Stage");
                lua_insert(L, -2);
                lua_setreadonly(L, -2, 0);
                lua_setfield(L, -2, dot + 1);
                lua_setreadonly(L, -1, 1);
                lua_pop(L, 1);
            }
            else
                lua_setglobal(L, domain);
        }
        if (lua_istable(L, -1))
        {
            lua_setreadonly(L, -1, 0);
            lua_pushvalue(L, mt);
            lua_setmetatable(L, -2);
            lua_setreadonly(L, -1, 1);
            hs.api_domains[hs.api_domain_count++] = {lua_topointer(L, -1), uint32_t(i)};
        }
        lua_pop(L, 1);
    }
    lua_pop(L, 1);
}

// For --stats: how many API functions of the open domains this runner implements.
static void count_api_names(lua_State* L, const V5HostState& hs, uint32_t& total, uint32_t& implemented)
{
    total = implemented = 0;
    for (uint32_t d = 0; d < hs.api_domain_count; ++d)
    {
        const char* domain = kApiNames[hs.api_domains[d].first].domain;
        push_api_domain(L, domain);
        for (size_t i = hs.api_domains[d].first; i < kApiNameCount && std::strcmp(kApiNames[i].domain, domain) == 0; ++i)
        {
            ++total;
            if (lua_istable(L, -1))
            {
                lua_rawgetfield(L, -1, kApiNames[i].member);
                implemented += lua_isnil(L, -1) ? 0u : 1u;
                lua_pop(L, 1);
            }
        }
        lua_pop(L, 1);
    }
}

static void open_v5_host_surface(lua_State* L, V5HostState& hs)
{
    register_handle64_tags(L);
    // Pre-intern all kind-disambiguated typeof() strings off-step so steady hooks allocate 0 B.
    static const char* const kPinnedTypeNames[] = {
        "Entity", "Actor", "CitizenId", "RigidBody", "Vehicle", "MovingPlatform",
        "SquadId", "DestructibleHandle", "ArmyCohort", "PatronId", "UgcPawnId",
        "ObjectId", "JointHandle", "WeldGraph", "Contraption", "EvidenceSession",
        "DocumentId", "ContractId", "ServiceTicketId", "PropertyUnitId", "WarrantId", "BlueprintId",
        "FactId", "ZoneHandle", "SensorVolume", "ForceFieldHandle", "ActiveWar",
        "DistrictId", "VenueId", "PortalHandle", "AnchorId", "WildCamp", "ParlorSession", "WaystoneId",
        "NavCutHandle", "FlowFieldHandle", "SwarmHandle",
        "QuestId", "AudioHandle", "FxHandle", "DecalHandle", "LightHandle",
        "MaterialInstHandle", "MeshBatchHandle", "FluidStrandHandle", "ClothPinHandle",
        "UiWidgetHandle", "MotionGraphHandle", "AudioBusHandle", "SoundPatchHandle",
        "A11yNodeHandle", "StudioPanelHandle", "StudioTxHandle",
        "DynamicMeshHandle", "DynamicTexHandle", "CustomPassHandle", "ComputeKernelHandle", "WfcSessionHandle",
        "RibbonHandle", "CinemaTrackHandle", "StageSequence", "WindVolumeHandle",
        "Resource", "QueryBuffer64", "AnimHandle", "RigHandle", "MontageHandle",
        "WorldHandle", "PolityId", "OrgId", "HouseholdId", "EnterpriseId", "MandateSlot",
        "GovernanceDocket", "DiplomaticCrisis", "CovertScheme", "VoteHandle",
        "BitMask64", "StructRef64", "KernelHandle64",
    };
    lua_createtable(L, int(sizeof(kPinnedTypeNames) / sizeof(kPinnedTypeNames[0])), 0);
    for (int i = 0; i < int(sizeof(kPinnedTypeNames) / sizeof(kPinnedTypeNames[0])); ++i)
    {
        lua_pushstring(L, kPinnedTypeNames[i]);
        lua_rawseti(L, -2, i + 1);
    }
    lua_setfield(L, LUA_REGISTRYINDEX, "_sapphire_pinned_typenames");

    register_table(L, "Handle64", hs.strict_sandbox ? kV5HandleLibStrict : kV5HandleLib);

    // Cross-mode BitMask utilities (Sim & Stage).
    auto bm_empty = [](lua_State* L2) -> int { push_bitmask64(L2, 0ULL); return 1; };
    auto bm_count = [](lua_State* L2) -> int {
        uint64_t m = 0;
        if (!read_bitmask64(L2, 1, m)) luaL_error(L2, "expected BitMask64");
        lua_pushinteger(L2, popcount64(m));
        return 1;
    };
    auto bm_is_empty = [](lua_State* L2) -> int {
        uint64_t m = 0;
        if (!read_bitmask64(L2, 1, m)) luaL_error(L2, "expected BitMask64");
        lua_pushboolean(L2, m == 0ULL ? 1 : 0);
        return 1;
    };
    auto bm_contains = [](lua_State* L2) -> int {
        uint64_t m = 0;
        if (!read_bitmask64(L2, 1, m)) luaL_error(L2, "expected BitMask64");
        uint64_t sub = 0;
        if (read_bitmask64(L2, 2, sub))
        {
            lua_pushboolean(L2, (sub != 0ULL && (m & sub) == sub) ? 1 : 0);
            return 1;
        }
        const int bit = luaL_checkinteger(L2, 2);
        lua_pushboolean(L2, (bit >= 0 && bit < 64 && ((m >> bit) & 1ULL) != 0ULL) ? 1 : 0);
        return 1;
    };
    auto bm_band = [](lua_State* L2) -> int {
        uint64_t a = 0, b = 0;
        if (!read_bitmask64(L2, 1, a) || !read_bitmask64(L2, 2, b)) luaL_error(L2, "expected BitMask64");
        push_bitmask64(L2, a & b);
        return 1;
    };
    auto bm_bor = [](lua_State* L2) -> int {
        uint64_t a = 0, b = 0;
        if (!read_bitmask64(L2, 1, a) || !read_bitmask64(L2, 2, b)) luaL_error(L2, "expected BitMask64");
        push_bitmask64(L2, a | b);
        return 1;
    };
    const luaL_Reg kBitMaskLib[] = {
        {"band", bm_band},
        {"bor", bm_bor},
        {"contains", bm_contains},
        {"count", bm_count},
        {"empty", bm_empty},
        {"is_empty", bm_is_empty},
        {nullptr, nullptr},
    };
    lua_createtable(L, 0, 6);
    for (const luaL_Reg* f = kBitMaskLib; f->name; ++f) { lua_pushcfunction(L, f->func, f->name); lua_setfield(L, -2, f->name); }
    lua_setreadonly(L, -1, 1);
    lua_setglobal(L, "BitMask");

    static const luaL_Reg kProbeLib[] = {
        {"begin_hook_probe", v5_probe_begin},
        {"cinema_state", v5_probe_cinema_state},
        {"emit_stage_event", v5_probe_emit_stage_event},
        {"end_hook_probe", v5_probe_end},
        {"fp_deterministic", v5_probe_fp_ok},
        {"l4_wfc_digest", v5_probe_l4_wfc_digest},
        {"lookup_disclosure", v5_probe_lookup_disclosure},
        {"make_actor", v5_probe_make_actor},
        {"make_cinema_seq", v5_probe_make_cinema_seq},
        {"make_citizen", v5_probe_make_citizen},
        {"make_district", v5_probe_make_district},
        {"make_fact", v5_probe_make_fact},
        {"make_polity", v5_probe_make_polity},
        {"make_portal", v5_probe_make_portal},
        {"make_ribbon", v5_probe_make_ribbon},
        {"make_waystone", v5_probe_make_waystone},
        {"make_wfc_session", v5_probe_make_wfc_session},
        {"mat_param_at", v5_probe_mat_param_at},
        {"set_active_tier", v5_probe_set_active_tier},
        {"set_confirmed_tick", v5_probe_set_confirmed_tick},
        {"set_contact_seal", v5_probe_set_contact_seal},
        {"set_dev_mode", v5_probe_set_dev_mode},
        {"set_grants", v5_probe_set_grants},
        {"set_haptic_seal", v5_probe_set_haptic_seal},
        {"set_strict_sandbox", v5_probe_set_strict_sandbox},
        {"staged_cmds", v5_probe_staged_cmds},
        {nullptr, nullptr},
    };
    register_table(L, "SapphireV5", kProbeLib);

    // SAP001 strict --@stage isolation: when strict_sandbox is enabled in v5-stage,
    // omit ALL L4 Sim mutators (Combat, Physics, Character, Vehicles, Query, Rule, Define,
    // Struct, Jobs, World, Social, Politics, Economy, Living, Fields, Quest, Actor)!
    if (!hs.is_stage || !hs.strict_sandbox)
    {
        init_pinned_batch_view(L, hs);

        auto q_batch_citizens = [](lua_State* L) -> int {
            require_grant(L, GRANT_QUERY, "Query");
            auto& hs = host_state(L);
            const uint64_t district = check_handle64_any(L, 1, "Query.batch_citizens_in_district");
            size_t len = 0;
            auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &len));
            int max_c = luaL_checkinteger(L, 3);
            if (max_c < 0 || size_t(max_c) * sizeof(CitizenState48) > len)
                luaL_error(L, "Query.batch_citizens_in_district buffer too small");
            lua_pushunsigned(L, hs.lw_host.read_citizens_in_district_bytes(district, out, uint32_t(max_c)));
            return 1;
        };
        auto q_batch_polities = [](lua_State* L) -> int {
            require_grant(L, GRANT_QUERY, "Query");
            auto& hs = host_state(L);
            size_t len = 0;
            auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 1, &len));
            int max_c = luaL_checkinteger(L, 2);
            if (max_c < 0 || size_t(max_c) * sizeof(PolityState48) > len)
                luaL_error(L, "Query.batch_polities buffer too small");
            lua_pushunsigned(L, copy_all_polities(hs.lw_host, out, uint32_t(max_c)));
            return 1;
        };
        auto q_batch_markets = [](lua_State* L) -> int {
            require_grant(L, GRANT_QUERY, "Query");
            auto& hs = host_state(L);
            const int buf_idx = lua_isbuffer(L, 1) ? 1 : 2; // Query.batch_markets(out, max) = every district
            const uint64_t district =
                buf_idx == 2 && !lua_isnoneornil(L, 1) ? check_handle64_any(L, 1, "Query.batch_markets") : 0ULL;
            size_t len = 0;
            auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, buf_idx, &len));
            int max_c = luaL_checkinteger(L, buf_idx + 1);
            if (max_c < 0 || size_t(max_c) * sizeof(MarketRow32) > len)
                luaL_error(L, "Query.batch_markets buffer too small");
            lua_pushunsigned(L, copy_district_markets(hs.lw_host, district, out, uint32_t(max_c)));
            return 1;
        };
        static const luaL_Reg kQueryLib[] = {
            {"batch_actors_near", v5_query_batch_actors_near},
            {"batch_citizens_in_district", q_batch_citizens},
            {"batch_markets", q_batch_markets},
            {"batch_polities", q_batch_polities},
            {"batch_view", v5_query_batch_view},
            {nullptr, nullptr},
        };
        register_table(L, "Query", kQueryLib);

        static const luaL_Reg kQbufLib[] = {
            {"actor_at", v5_qbuf_actor_at},
            {"count", v5_qbuf_count},
            {"hp_at", v5_qbuf_hp_at},
            {"to_mask64", v5_qbuf_to_mask64},
            {nullptr, nullptr},
        };
        register_table(L, "QueryBuffer64", kQbufLib);

        // Reconcile Actor.hp & Actor.health to the same canonical host binding!
        static const luaL_Reg kActorLib[] = {
            {"health", v5_actor_hp},
            {"hp", v5_actor_hp},
            {nullptr, nullptr},
        };
        register_table(L, "Actor", kActorLib);

        static const luaL_Reg kCombatLib[] = {
            {"aoe_apply_batch", v5_combat_aoe_damage_and_gauge},
            {"aoe_damage_and_gauge", v5_combat_aoe_damage_and_gauge},
            {nullptr, nullptr},
        };
        register_table(L, "Combat", kCombatLib);

        register_rule_builder_mt(L);
        static const luaL_Reg kRuleLib[] = {
            {"emit", v5_rule_emit},
            {"on", v5_rule_on},
            {"set_tick", v5_rule_set_tick},
            {"when", v5_rule_when},
            {nullptr, nullptr},
        };
        register_table(L, "Rule", kRuleLib);

        auto define_value_struct = [](lua_State* L) -> int {
            require_grant(L, GRANT_DEFINE, "Define");
            auto& hs = host_state(L);
            (void)luaL_checkstring(L, 1);
            luaL_checktype(L, 2, LUA_TTABLE);
            lua_pushunsigned(L, ++hs.jobs_host.structs_defined);
            return 1;
        };
        auto define_soa_table = [](lua_State* L) -> int {
            require_grant(L, GRANT_DEFINE, "Define");
            auto& hs = host_state(L);
            (void)luaL_checkstring(L, 1);
            if (lua_istable(L, 2))
                check_job_options(L, 2);
            else
                (void)luaL_checkstring(L, 2);
            lua_pushunsigned(L, ++hs.jobs_host.structs_defined);
            return 1;
        };
        auto define_lw_spec = [](lua_State* L) -> int {
            require_grant(L, GRANT_DEFINE, "Define");
            luaL_checktype(L, 1, LUA_TTABLE);
            auto& hs = host_state(L);
            ++hs.jobs_host.structs_defined;
            return 0;
        };
        auto define_keyed_pcg_spec = [](lua_State* L) -> int {
            require_grant(L, GRANT_DEFINE, "Define");
            (void)luaL_checkstring(L, 1);
            luaL_checktype(L, 2, LUA_TTABLE);
            ++host_state(L).jobs_host.structs_defined;
            return 0;
        };
        static const luaL_Reg kDefineLib[] = {
            {"action", v5_define_action},
            {"biome", define_lw_spec},
            {"commodity", define_lw_spec},
            {"coop_policy", define_lw_spec},
            {"deontic_rule", define_lw_spec},
            {"emergent_quest", define_lw_spec},
            {"erosion_pass", define_keyed_pcg_spec},
            {"field_channel", define_lw_spec},
            {"grammar_rule", define_keyed_pcg_spec},
            {"liveops_schedule", define_lw_spec},
            {"market", define_lw_spec},
            {"mount_profile", define_keyed_pcg_spec},
            {"routine", define_lw_spec},
            {"save_schema", define_lw_spec},
            {"scatter_rule", define_keyed_pcg_spec},
            {"soa_table", define_soa_table},
            {"society", define_lw_spec},
            {"species", define_lw_spec},
            {"swarm_archetype", define_keyed_pcg_spec},
            {"terrain_graph", define_keyed_pcg_spec},
            {"treaty_template", define_lw_spec},
            {"value_struct", define_value_struct},
            {"wfc_ruleset", define_keyed_pcg_spec},
            {"worldforge_preset", define_lw_spec},
            {nullptr, nullptr},
        };
        register_table(L, "Define", kDefineLib);

        open_v53_physics_surface(L);
        open_v55_living_world_surface(L);
        open_v56_pillar5_sim_surface(L);
        open_v58_pillar2_sim_surface(L);

        // SapphireHostApi v5.7 Sim Craft WFC surface (sapphire.craft bit 23!)
        auto craft_solve_wfc = [](lua_State* L) -> int {
            require_grant(L, kGrantSimCraft, "Craft");
            auto& hs = host_state(L);
            size_t klen = 0;
            (void)luaL_checklstring(L, 1, &klen);
            const uint32_t seed = luaL_checkunsigned(L, 2);
            const float* dims = luaL_checkvector(L, 3);
            const int lead = luaL_optinteger(L, 4, 4);
            if (klen == 0 || dims[0] < 1.0f || dims[1] < 1.0f || dims[2] < 1.0f || lead < 1)
            {
                lua_pushnil(L);
                lua_pushliteral(L, "invalid_arg");
                return 2;
            }
            // The owner row serves one operation at a time. It is free again when that operation is delivered.
            for (const auto& session : hs.procgen_host.wfc_sessions)
            {
                if (session.gen != 0u && hs.procgen_host.current_tick < session.commit_tick)
                {
                    lua_pushnil(L);
                    lua_pushliteral(L, "floor_pending");
                    return 2;
                }
            }
            uint64_t h64 = 0;
            if (const char* err = hs.procgen_host.solve_wfc(seed, hs.current_tick + uint64_t(lead), h64))
            {
                lua_pushnil(L);
                lua_pushstring(L, err);
                return 2;
            }
            lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(h64)), TAG_RESOURCE);
            lua_pushnil(L);
            return 2;
        };
        auto craft_wfc_result_buf = [](lua_State* L) -> int {
            require_grant(L, kGrantSimCraft, "Craft");
            auto& hs = host_state(L);
            const uint64_t h64 = check_handle64_any(L, 1, "Craft.wfc_result_buf");
            size_t olen = 0;
            auto* out = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
            const int max_c = luaL_checkinteger(L, 3);
            if (max_c < 0 || size_t(max_c) * sizeof(WfcCellOut16) > olen)
                luaL_error(L, "Craft.wfc_result_buf buffer too small");
            lua_pushunsigned(L, hs.procgen_host.read_wfc_result_buf_bytes(h64, out, olen, uint32_t(max_c)));
            return 1;
        };
        auto craft_wfc_status_fast = [](lua_State* L) -> int {
            require_grant(L, kGrantSimCraft, "Craft");
            auto& hs = host_state(L);
            const uint64_t h64 = check_handle64_any(L, 1, "Craft.wfc_status_fast");
            static const char* const kStat[4] = {"pending", "ready", "contradiction_exhausted", "stale"};
            const auto* session = hs.procgen_host.wfc_session(h64);
            lua_pushstring(L, kStat[hs.procgen_host.wfc_status(h64) & 3u]);
            lua_pushunsigned(L, session ? ProcGenBatchHost::kWfcCells : 0u);
            lua_pushnumber(L, session ? double(session->commit_tick) : 0.0);
            return 3;
        };
        lua_createtable(L, 0, 5);
        lua_pushinteger(L, int(sizeof(WfcCellOut16))); lua_setfield(L, -2, "WFC_CELL_STRIDE");
        lua_pushcfunction(L, craft_solve_wfc, "solve_wfc");            lua_setfield(L, -2, "solve_wfc");
        lua_pushcfunction(L, craft_wfc_result_buf, "wfc_result_buf");  lua_setfield(L, -2, "wfc_result_buf");
        lua_pushcfunction(L, craft_wfc_status_fast, "wfc_status_fast");lua_setfield(L, -2, "wfc_status_fast");
        lua_setreadonly(L, -1, 1);
        lua_setglobal(L, "Craft");
    }

    // SapphireHostApi v5.7 Cross-Mode Pure-Integer KernelMath.noise_* (0 L4 state, 0 FMA, 0 libm, 0 GC!)
    {
        auto km_hash2 = [](lua_State* L) -> int {
            lua_pushunsigned(L, philox_hash2_u32(luaL_checkunsigned(L, 1), luaL_checkinteger(L, 2), luaL_checkinteger(L, 3)));
            return 1;
        };
        auto km_val2 = [](lua_State* L) -> int {
            lua_pushinteger(L, noise_value2_q16(luaL_checkunsigned(L, 1), luaL_checkinteger(L, 2), luaL_checkinteger(L, 3)));
            return 1;
        };
        auto km_grad2 = [](lua_State* L) -> int {
            lua_pushinteger(L, noise_grad2_q16(luaL_checkunsigned(L, 1), luaL_checkinteger(L, 2), luaL_checkinteger(L, 3)));
            return 1;
        };
        auto km_grad3 = [](lua_State* L) -> int {
            lua_pushinteger(L, noise_grad3_q16(luaL_checkunsigned(L, 1), luaL_checkinteger(L, 2), luaL_checkinteger(L, 3), luaL_checkinteger(L, 4)));
            return 1;
        };
        auto km_worley2 = [](lua_State* L) -> int {
            uint8_t metric = 0u;
            if (lua_isstring(L, 4))
            {
                const char* m = check_name(L, 4);
                if (std::strcmp(m, "manhattan") == 0) metric = 1u;
                else if (std::strcmp(m, "chebyshev") == 0) metric = 2u;
            }
            else if (lua_isnumber(L, 4))
            {
                metric = uint8_t(lua_tointeger(L, 4) & 3);
            }
            int32_t f1 = 0, f2 = 0;
            noise_worley2_q16(luaL_checkunsigned(L, 1), luaL_checkinteger(L, 2), luaL_checkinteger(L, 3), metric, f1, f2);
            lua_pushinteger(L, f1);
            lua_pushinteger(L, f2);
            return 2;
        };
        auto km_fbm2 = [](lua_State* L) -> int {
            const uint32_t seed = luaL_checkunsigned(L, 1);
            const int32_t xq = luaL_checkinteger(L, 2);
            const int32_t yq = luaL_checkinteger(L, 3);
            const int oct = luaL_checkinteger(L, 4);
            const int32_t lac = luaL_checkinteger(L, 5);
            const int32_t gain_q16 = luaL_checkinteger(L, 6);
            const bool ridged = lua_toboolean(L, 7) != 0;
            lua_pushinteger(L, noise_fbm2_q16(seed, xq, yq, uint8_t(oct < 1 ? 1 : (oct > 8 ? 8 : oct)), lac, gain_q16 >> 1, ridged));
            return 1;
        };
        auto km_curl3_buf = [](lua_State* L) -> int {
            const uint32_t seed = luaL_checkunsigned(L, 1);
            size_t ilen = 0, olen = 0;
            const auto* in_xyz = static_cast<const uint8_t*>(luaL_checkbuffer(L, 2, &ilen));
            auto* out_v3 = static_cast<uint8_t*>(luaL_checkbuffer(L, 3, &olen));
            const int count = row_count_arg(L, 4, 1024);
            luaL_argcheck(L, size_t(count) * 12u <= ilen && size_t(count) * 12u <= olen, 4, "buffer too small");
            const int32_t freq_q16 = luaL_checkinteger(L, 5);
            lua_pushunsigned(L, noise_curl3_buf_bytes(seed, in_xyz, ilen, out_v3, olen, uint32_t(count), freq_q16));
            return 1;
        };
        auto km_fill_tile_buf = [](lua_State* L) -> int {
            size_t rlen = 0, olen = 0;
            const auto* rraw = static_cast<const uint8_t*>(luaL_checkbuffer(L, 1, &rlen));
            auto* oraw = static_cast<uint8_t*>(luaL_checkbuffer(L, 2, &olen));
            const int tc = row_count_arg(L, 3, 64);
            luaL_argcheck(L, size_t(tc) * sizeof(NoiseTileReq32) <= rlen, 3, "buffer too small");
            lua_pushunsigned(L, noise_fill_tile_buf_bytes(rraw, rlen, oraw, olen, uint32_t(tc)));
            return 1;
        };
        lua_createtable(L, 0, 10);
        lua_pushinteger(L, int(sizeof(NoiseTileReq32))); lua_setfield(L, -2, "NOISE_TILE_REQ_STRIDE");
        lua_pushcfunction(L, km_hash2, "noise_hash2_u32");             lua_setfield(L, -2, "noise_hash2_u32");
        lua_pushcfunction(L, km_val2, "noise_value2_q16");             lua_setfield(L, -2, "noise_value2_q16");
        lua_pushcfunction(L, km_grad2, "noise_grad2_q16");             lua_setfield(L, -2, "noise_grad2_q16");
        lua_pushcfunction(L, km_grad3, "noise_grad3_q16");             lua_setfield(L, -2, "noise_grad3_q16");
        lua_pushcfunction(L, km_worley2, "noise_worley2_q16");         lua_setfield(L, -2, "noise_worley2_q16");
        lua_pushcfunction(L, km_fbm2, "noise_fbm2_q16");               lua_setfield(L, -2, "noise_fbm2_q16");
        lua_pushcfunction(L, km_curl3_buf, "noise_curl3_buf");         lua_setfield(L, -2, "noise_curl3_buf");
        lua_pushcfunction(L, km_fill_tile_buf, "noise_fill_tile_buf"); lua_setfield(L, -2, "noise_fill_tile_buf");
        lua_setreadonly(L, -1, 1);
        lua_setglobal(L, "KernelMath");
    }

    if (hs.is_stage)
        open_v5_stage_surface(L);

    // Strict v5-stage opens no Sim surface, so its Sim names stay nil.
    open_api_fallback(L, hs, !hs.is_stage ? kApiModeSim : hs.strict_sandbox ? kApiModeStage : (kApiModeSim | kApiModeStage));
}

static Luau::CompileOptions make_v5_compile_opts()
{
    // Disable non-deterministic, host-libm-varying, and FMA/platform-divergent
    // fastcall builtins (including LBF_VECTOR_NORMALIZE, vector.angle, math.lerp,
    // math.fmod, math.round, math.min, math.max, math.clamp, math.sign), and those whose stock fastcall
    // differs from the function that this runner registers (tonumber, tostring, vector.create).
    // The second block is every compiler builtin that no v5 mode registers: without it a direct call would
    // still run as a FASTCALL or be folded, although the name is nil as a value. test_m7_luau_v5_native.py
    // reads the compiler's builtins and requires each one to be registered or in this list.
    static const char* const kDisabledBuiltins[] = {
        "typeof",
        "math.random", "math.randomseed", "math.noise",
        "math.sin", "math.cos", "math.tan", "math.asin", "math.acos", "math.atan", "math.atan2",
        "math.sinh", "math.cosh", "math.tanh", "math.exp", "math.log", "math.log10", "math.pow",
        "math.abs", "math.floor", "math.ceil", "math.sqrt",
        "math.lerp", "math.fmod", "math.round", "math.min", "math.max", "math.clamp", "math.sign",
        "vector.normalize", "vector.angle", "vector.magnitude", "vector.dot",
        "buffer.readf32", "buffer.writef32", "buffer.readf64", "buffer.writef64",
        "os.clock", "os.date", "os.time", "os.difftime",
        "tonumber", "tostring", "vector.create",
        // Not registered in v5-sim or v5-stage:
        "rawset", "rawget", "rawequal", "rawlen", "unpack", "getmetatable", "setmetatable",
        "math.deg", "math.frexp", "math.ldexp", "math.modf", "math.rad", "math.isnan", "math.isinf", "math.isfinite",
        "bit32.arshift", "bit32.extract", "bit32.lrotate", "bit32.replace", "bit32.rrotate",
        "bit32.countlz", "bit32.countrz", "bit32.byteswap",
        "string.char", "table.insert", "table.unpack",
        "buffer.readi8", "buffer.writei8", "buffer.readi16", "buffer.writei16", "buffer.readinteger", "buffer.writeinteger",
        "vector.cross", "vector.floor", "vector.ceil", "vector.abs", "vector.sign",
        "vector.clamp", "vector.min", "vector.max", "vector.lerp",
        "integer.add", "integer.sub", "integer.mod", "integer.mul", "integer.div", "integer.idiv", "integer.udiv",
        "integer.rem", "integer.urem", "integer.min", "integer.max", "integer.neg", "integer.create", "integer.clamp",
        "integer.band", "integer.bor", "integer.bxor", "integer.bnot", "integer.btest", "integer.bswap",
        "integer.lt", "integer.le", "integer.ult", "integer.ule", "integer.gt", "integer.ge", "integer.ugt", "integer.uge",
        "integer.lshift", "integer.rshift", "integer.arshift", "integer.lrotate", "integer.rrotate",
        "integer.countrz", "integer.countlz", "integer.extract", "integer.tonumber",
        nullptr,
    };
    Luau::CompileOptions opts;
    opts.optimizationLevel = 2;
    opts.debugLevel = 0;
    opts.disabledBuiltins = kDisabledBuiltins;
    return opts;
}

// SAP002 for v5-sim: a generic for must iterate ipairs(...). Any other iterator walks a hash table, whose
// order follows memory addresses, so two peers could see two orders. Rebinding ipairs is refused too.
// A source that does not parse passes here; the compiler reports it.
struct SimLoopCheck final : Luau::AstVisitor
{
    const char* problem = nullptr;
    unsigned line = 0;

    void found(const char* what, const Luau::AstNode* node)
    {
        if (problem)
            return;
        problem = what;
        line = node->location.begin.line + 1;
    }
    static bool is_global_ipairs(Luau::AstExpr* e)
    {
        const auto* g = e->as<Luau::AstExprGlobal>();
        return g && g->name == "ipairs";
    }
    bool visit(Luau::AstStatForIn* node) override
    {
        auto* call = node->values.size == 1 ? node->values.data[0]->as<Luau::AstExprCall>() : nullptr;
        if (!call || call->self || !is_global_ipairs(call->func))
            found("SAP002: generic for in Sim must iterate ipairs(...)", node);
        return true;
    }
    bool visit(Luau::AstStatAssign* node) override
    {
        for (Luau::AstExpr* v : node->vars)
            if (is_global_ipairs(v))
                found("SAP002: Sim code must not rebind ipairs", node);
        return true;
    }
    bool visit(Luau::AstStatFunction* node) override
    {
        if (is_global_ipairs(node->name))
            found("SAP002: Sim code must not rebind ipairs", node);
        return true;
    }
};

static std::string check_sim_loops(const std::string& script_name, const std::string& source)
{
    Luau::Allocator allocator;
    Luau::AstNameTable names(allocator);
    const Luau::ParseResult parsed = Luau::Parser::parse(source.c_str(), source.size(), names, allocator);
    if (!parsed.errors.empty())
        return {};
    SimLoopCheck check;
    parsed.root->visit(&check);
    return check.problem ? script_name + ":" + std::to_string(check.line) + ": " + check.problem + "\n" : std::string();
}

// Watchdog. The VM calls it at every loop back edge and call, and also while it collects garbage (gc >= 0).
// The limit is a count, not a time, so a script stops at the same instruction on every machine.
static constexpr uint64_t kFuelLimit = 50'000'000;
static void v5_fuel_interrupt(lua_State* L, int gc)
{
    if (gc < 0 && ++host_state(L).fuel_used > kFuelLimit)
        luaL_error(L, "SAP_FUEL_EXHAUSTED: more than 50000000 loop iterations and calls");
}

static std::string format_v5_stats(const std::string& mode, size_t base_state_bytes,
                                   size_t stdlib_delta_bytes, size_t boot_total_bytes,
                                   const SapphireVmSlab& slab, const V5HostState& hs,
                                   uint32_t api_total, uint32_t api_implemented)
{
    char buf[1024];
    std::snprintf(
        buf, sizeof(buf),
        "{\"mode\":\"%s\",\"fp_deterministic\":%s,\"base_state_bytes\":%zu,"
        "\"stdlib_bytes\":%zu,\"boot_total_bytes\":%zu,\"slab_capacity\":%zu,"
        "\"slab_peak_bytes\":%zu,\"os_allocs\":%zu,\"hook_ext_allocs\":%zu,"
        "\"hook_onallocate_events\":%zu,\"hook_onallocate_bytes\":%zu,"
        "\"rules_registered\":%zu,\"actions_defined\":%zu,\"batch_aoe_calls\":%llu,"
        "\"batch_targets_applied\":%llu,\"total_damage_applied\":%llu,"
        "\"total_gauge_applied\":%llu,\"staged_cmds\":%u,\"grant_denials\":%llu,"
        "\"stage_cmds_processed\":%llu,\"strobe_clamped\":%s,"
        "\"api_functions\":%u,\"api_implemented\":%u}\n",
        mode.c_str(),
        ScopedDeterministicFpMode::is_deterministic() ? "true" : "false",
        base_state_bytes,
        stdlib_delta_bytes,
        boot_total_bytes,
        slab.capacity,
        slab.peak_bytes,
        slab.os_allocs,
        slab.hook_ext_allocs,
        slab.hook_onallocate_events,
        slab.hook_onallocate_bytes,
        hs.rules.size(),
        hs.actions.size(),
        (unsigned long long)hs.batch_aoe_calls,
        (unsigned long long)hs.batch_targets_applied,
        (unsigned long long)hs.total_damage_applied,
        (unsigned long long)hs.total_gauge_applied,
        hs.cmd_ring.count,
        (unsigned long long)hs.grant_denials,
        (unsigned long long)hs.stage_ring.cmds_processed,
        (hs.st8_guard.strobe_clamped || hs.stage_ring.st8.strobe_clamped) ? "true" : "false",
        api_total,
        api_implemented);
    return std::string(buf);
}

static int run_v5_single(const std::string& mode, const std::string& script_name, const std::string& source,
                         bool print_stats, std::string* out_stdout, std::string* out_stderr,
                         SapphireVmSlab* reuse_slab = nullptr, SlabBootSnapshot* reuse_snap = nullptr,
                         V5HostState* reuse_hs = nullptr, size_t* cached_base = nullptr,
                         size_t* cached_stdlib = nullptr, size_t* cached_boot = nullptr,
                         bool strict_sandbox = false, bool is_dev = true, bool allow_test_probes = false)
{
    ScopedDeterministicFpMode fp_guard;
    const bool is_stage = (mode == "v5-stage");
    if (!is_stage)
    {
        const std::string problem = check_sim_loops(script_name, source);
        if (!problem.empty())
        {
            if (out_stderr) out_stderr->append(problem);
            else std::cerr << problem;
            return 1;
        }
    }
    const std::string bytecode = Luau::compile(source, make_v5_compile_opts());

    SapphireVmSlab local_slab(reuse_slab ? 0 : SapphireVmSlab::kDefaultCapacity);
    SapphireVmSlab& slab = reuse_slab ? *reuse_slab : local_slab;

    V5HostState local_hs;
    V5HostState& hs = reuse_hs ? *reuse_hs : local_hs;
    hs.reset_runtime();
    hs.slab = &slab;
    hs.is_stage = is_stage;
    hs.is_dev = is_dev;
    hs.p5_host.is_dev = is_dev;
    hs.strict_sandbox = strict_sandbox;
    hs.allow_test_probes = allow_test_probes;
    hs.captured_stdout = out_stdout;

    lua_State* L = nullptr;
    size_t base_state_bytes = 0, stdlib_delta_bytes = 0, boot_total_bytes = 0;

    if (reuse_slab && reuse_snap && reuse_snap->valid)
    {
        L = slab.restore_boot_snapshot(*reuse_snap);
        if (L)
        {
            lua_callbacks(L)->userdata = &hs;
            base_state_bytes = cached_base ? *cached_base : 0;
            stdlib_delta_bytes = cached_stdlib ? *cached_stdlib : 0;
            boot_total_bytes = cached_boot ? *cached_boot : 0;
        }
    }

    if (!L)
    {
        slab.reset_arena();
        L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
        if (!L)
        {
            std::string msg = script_name + ": cannot create v5 Luau state\n";
            if (out_stderr) out_stderr->append(msg);
            else std::cerr << msg;
            return 1;
        }
        SapphireVmSlab::attach_callbacks(L);
        lua_callbacks(L)->userdata = &hs;

        base_state_bytes = lua_totalbytes(L, -1);
        open_v5_minimal_stdlib(L, is_stage);
        const size_t after_stdlib_bytes = lua_totalbytes(L, -1);
        stdlib_delta_bytes = after_stdlib_bytes > base_state_bytes ? (after_stdlib_bytes - base_state_bytes) : 0;

        open_v5_host_surface(L, hs);
        luaL_sandbox(L);
        luaL_sandboxthread(L);
        lua_rawcheckstack(L, 256);
        boot_total_bytes = lua_totalbytes(L, -1);

        if (reuse_slab && reuse_snap && !reuse_snap->valid)
        {
            *reuse_snap = slab.capture_boot_snapshot(L);
            if (cached_base) *cached_base = base_state_bytes;
            if (cached_stdlib) *cached_stdlib = stdlib_delta_bytes;
            if (cached_boot) *cached_boot = boot_total_bytes;
        }
    }

    lua_callbacks(L)->interrupt = v5_fuel_interrupt; // a restored boot snapshot has no callbacks
    const std::string chunk = std::string("@") + script_name;
    int status = luau_load(L, chunk.c_str(), bytecode.data(), bytecode.size(), 0);
    if (status == 0)
        status = lua_pcall(L, 0, 0, 0);
    if (status != 0)
    {
        size_t length = 0;
        const char* error = lua_tolstring(L, -1, &length);
        const std::string message = error ? std::string(error, length) : "non-string Luau error";
        std::string full;
        if (message.find(script_name + ":") != 0)
            full = script_name + ": ";
        full += message;
        full.push_back('\n');
        if (out_stderr) out_stderr->append(full);
        else std::cerr << full;
    }

    if (print_stats && status == 0)
    {
        uint32_t api_total = 0, api_implemented = 0;
        count_api_names(L, hs, api_total, api_implemented);
        std::string stats = format_v5_stats(mode, base_state_bytes, stdlib_delta_bytes, boot_total_bytes, slab, hs,
                                            api_total, api_implemented);
        if (out_stdout) out_stdout->append(stats);
        else std::cout << stats;
    }

    if (!reuse_slab)
        lua_close(L);
    return status == 0 ? 0 : 1;
}

// Capture print() in v4 batch mode without extra processes.
static int v4_captured_print(lua_State* L)
{
    auto* out = static_cast<std::string*>(lua_touserdata(L, lua_upvalueindex(1)));
    int n = lua_gettop(L);
    for (int i = 1; i <= n; ++i)
    {
        size_t len = 0;
        const char* s = v5_tolstring(L, i, &len);
        if (i > 1)
            out->push_back('\t');
        if (s)
            out->append(s, len);
        lua_pop(L, 1);
    }
    out->push_back('\n');
    return 0;
}

static int run_v4_single(const std::string& mode, const std::string& script_name, const std::string& source,
                         std::string* out_stdout, std::string* out_stderr)
{
    const std::string name = std::string("@") + script_name;
    const std::string bytecode = Luau::compile(source);
    lua_State* L = luaL_newstate();
    if (!L)
    {
        std::string msg = script_name + ": cannot create Luau state\n";
        if (out_stderr) out_stderr->append(msg);
        else std::cerr << msg;
        return 1;
    }
    luaL_openlibs(L);
    if (out_stdout)
    {
        lua_pushlightuserdata(L, out_stdout);
        lua_pushcclosure(L, v4_captured_print, "print", 1);
        lua_setglobal(L, "print");
    }
    if (mode == "pilot")
    {
        lua_pushnil(L);
        lua_setglobal(L, "os");
        lua_getglobal(L, "math");
        for (const char* key : {"random", "randomseed", "noise"})
        {
            lua_pushnil(L);
            lua_setfield(L, -2, key);
        }
        lua_pop(L, 1);
    }
    luaL_sandbox(L);
    luaL_sandboxthread(L);

    int status = luau_load(L, name.c_str(), bytecode.data(), bytecode.size(), 0);
    if (status == 0 && mode != "compile")
        status = lua_pcall(L, 0, 0, 0);
    if (status != 0)
    {
        size_t length = 0;
        const char* error = lua_tolstring(L, -1, &length);
        const std::string message = error ? std::string(error, length) : "non-string Luau error";
        std::string full;
        if (message.find(script_name + ":") != 0)
            full = script_name + ": ";
        full += message;
        full.push_back('\n');
        if (out_stderr) out_stderr->append(full);
        else std::cerr << full;
    }
    lua_close(L);
    return status == 0 ? 0 : 1;
}

// ============================================================================
// Framed Batch Runner: reads `<name_len> <src_len>\n<name><src>` until EOF
// and writes `<rc> <out_len> <err_len>\n<stdout><stderr>` per script.
// ============================================================================
static int run_batch_mode(const std::string& mode, bool print_stats, bool strict_sandbox = false, bool is_dev = true,
                          bool allow_test_probes = false)
{
    const bool is_v5 = (mode == "v5-sim" || mode == "v5-stage");
    SapphireVmSlab pool_slab(is_v5 ? SapphireVmSlab::kDefaultCapacity : 0);
    SlabBootSnapshot pool_snap;
    V5HostState pool_hs;
    size_t c_base = 0, c_stdlib = 0, c_boot = 0;

    std::string header;
    while (std::getline(std::cin, header))
    {
        if (header.empty())
            continue;
        size_t name_len = 0, src_len = 0;
        if (std::sscanf(header.c_str(), "%zu %zu", &name_len, &src_len) != 2)
        {
            std::cerr << "invalid batch frame header\n";
            return 2;
        }
        if (name_len > (1u << 20) || src_len > (64u << 20))
        {
            std::cerr << "batch frame exceeds safety limit\n";
            return 2;
        }
        std::string name(name_len, '\0');
        std::string source(src_len, '\0');
        if (name_len > 0)
            std::cin.read(&name[0], std::streamsize(name_len));
        if (src_len > 0)
            std::cin.read(&source[0], std::streamsize(src_len));
        if (!std::cin)
        {
            std::cerr << "truncated batch frame payload\n";
            return 2;
        }

        std::string out_buf, err_buf;
        int rc = 0;
        if (source.find('\0') != std::string::npos || name.find('\0') != std::string::npos)
        {
            err_buf = name + ": embedded NUL in source\n";
            rc = 1;
        }
        else if (is_v5)
        {
            rc = run_v5_single(mode, name, source, print_stats, &out_buf, &err_buf,
                               &pool_slab, &pool_snap, &pool_hs, &c_base, &c_stdlib, &c_boot,
                               strict_sandbox, is_dev, allow_test_probes);
        }
        else
        {
            rc = run_v4_single(mode, name, source, &out_buf, &err_buf);
        }

        std::cout << rc << ' ' << out_buf.size() << ' ' << err_buf.size() << '\n';
        if (!out_buf.empty())
            std::cout.write(out_buf.data(), std::streamsize(out_buf.size()));
        if (!err_buf.empty())
            std::cout.write(err_buf.data(), std::streamsize(err_buf.size()));
    }
    std::cout.flush();
    return 0;
}

} // namespace

int main(int argc, char** argv)
{
    if (argc < 3 || argc > 8)
        return 2;

    // Fast --batch mode: luau_runner --batch <mode> [--stats] [--strict-sandbox] [--test-probes] [--dev-mode=false|--shipping]
    if (std::strcmp(argv[1], "--batch") == 0)
    {
        const std::string mode = argv[2];
        bool print_stats = false;
        bool strict_sandbox = false;
        bool allow_test_probes = false;
        bool is_dev = true;
        for (int i = 3; i < argc; ++i)
        {
            if (std::strcmp(argv[i], "--stats") == 0 && (mode == "v5-sim" || mode == "v5-stage"))
                print_stats = true;
            else if (std::strcmp(argv[i], "--strict-sandbox") == 0 && (mode == "v5-sim" || mode == "v5-stage"))
                strict_sandbox = true;
            else if (std::strcmp(argv[i], "--test-probes") == 0 && (mode == "v5-sim" || mode == "v5-stage"))
                allow_test_probes = true;
            else if ((std::strcmp(argv[i], "--dev-mode=false") == 0 || std::strcmp(argv[i], "--shipping") == 0) &&
                     (mode == "v5-sim" || mode == "v5-stage"))
                is_dev = false;
            else if (std::strcmp(argv[i], "--dev-mode=true") == 0 && (mode == "v5-sim" || mode == "v5-stage"))
                is_dev = true;
            else
                return 2;
        }
        if (mode != "compile" && mode != "run" && mode != "pilot" && mode != "v5-sim" && mode != "v5-stage")
            return 2;
        return run_batch_mode(mode, print_stats, strict_sandbox, is_dev, allow_test_probes);
    }

    const std::string mode = argv[1];
    bool print_stats = false;
    bool strict_sandbox = false;
    bool allow_test_probes = false;
    bool is_dev = true;
    std::string script_name;

    if (mode == "run" || mode == "pilot" || mode == "compile")
    {
        if (argc != 3)
            return 2;
        script_name = argv[2];
    }
    else if (mode == "v5-sim" || mode == "v5-stage")
    {
        for (int i = 2; i < argc; ++i)
        {
            if (std::strcmp(argv[i], "--stats") == 0)
                print_stats = true;
            else if (std::strcmp(argv[i], "--strict-sandbox") == 0)
                strict_sandbox = true;
            else if (std::strcmp(argv[i], "--test-probes") == 0)
                allow_test_probes = true;
            else if (std::strcmp(argv[i], "--dev-mode=false") == 0 || std::strcmp(argv[i], "--shipping") == 0)
                is_dev = false;
            else if (std::strcmp(argv[i], "--dev-mode=true") == 0)
                is_dev = true;
            else if (script_name.empty())
                script_name = argv[i];
            else
                return 2;
        }
        if (script_name.empty())
            return 2;
    }
    else
    {
        return 2;
    }

    std::string source;
    char block[8192];
    do
    {
        std::cin.read(block, sizeof(block));
        source.append(block, size_t(std::cin.gcount()));
    } while (std::cin);
    if (!std::cin.eof() || std::cin.bad() || source.find('\0') != std::string::npos)
    {
        std::cerr << script_name << ": incomplete input or embedded NUL\n";
        return 1;
    }

    if (mode == "v5-sim" || mode == "v5-stage")
        return run_v5_single(mode, script_name, source, print_stats, nullptr, nullptr,
                             nullptr, nullptr, nullptr, nullptr, nullptr, nullptr,
                             strict_sandbox, is_dev, allow_test_probes);

    return run_v4_single(mode, script_name, source, nullptr, nullptr);
}
