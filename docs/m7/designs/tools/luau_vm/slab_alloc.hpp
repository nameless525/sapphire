// Sapphire Luau host kernels for IDL v5.9 — Zero-OS-Alloc Pre-Committed VM Slab, Boot Snapshot,
// Deterministic FP Guard & Canonical Float Helpers, Canonical LUTAG 0..=10 Handle64
// (incl. Physics 4..9/24, ActiveWar 30, EvidenceSession 32, Zone 33, ForceField 34,
// Destructible 35, Stage 132/133/139..142),
// Canonical IDL 32-Bit Sim & Stage Grant Masks, QueryBuffer64, BatchViewSoA,
// SapphireCmdRing, Stage v5.2 Packed Batch ABI, v5.3 Frozen Physics Wire Structs
// (RayReq32/RayHit32/RayReq48/RayHit48/SweepReq48/SweepHit48/PhysCmd32/BodyState48/
// WheelContact32/ContactEvent48/EntityXform48/PhysDebugCmd32) & PhysicsBatchHost,
// HeroLightRig16 (oct24+weight_u8+RGB9E5), ST8 Strobe Guard & SIMD TValue Zeroing.
// Header-only C++17 utility shared by luau_runner.cpp, luau_vm/v5_bench.cpp,
// and vm_alloc/onallocate_probe.cpp.
#pragma once

#include <lua.h>

#include <array>
#include <atomic>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <limits>
#include <vector>

#if defined(_WIN32)
#include <malloc.h>
#endif

#if defined(__ARM_NEON)
#include <arm_neon.h>
#endif

#if defined(__x86_64__) || defined(_M_X64)
#include <immintrin.h>
#include <xmmintrin.h>
#endif

namespace sapphire_v5 {

// ============================================================================
// 1. Deterministic FP Guard (ARM64 FPCR: FZ=0, DN=1, RNE; x86-64 MXCSR: FTZ=0, DAZ=0, RNE)
//    DN=1 makes every ARM64 NaN result the one default quiet NaN, as wasmtime's
//    canonical NaN does; x86-64 has no such bit, so its NaNs are canonicalized in software.
//    Includes compiler memory barriers ("memory" clobber / signal fence) so
//    FP operations cannot be hoisted/sunk across the guard, preserves x86
//    MXCSR sticky/reserved bits, and skips redundant serializing writes.
// ============================================================================
struct ScopedDeterministicFpMode
{
#if defined(__aarch64__)
    uint64_t saved_fpcr = 0;
    bool changed = false;

    ScopedDeterministicFpMode() noexcept
    {
        uint64_t fpcr = 0;
        __asm__ __volatile__("mrs %0, fpcr" : "=r"(fpcr) : : "memory");
        saved_fpcr = fpcr;
        // Clear FZ (bit 24), FZ16 (bit 19), RMode (bits 23:22 -> 00 RNE); set DN (bit 25).
        constexpr uint64_t kClearMask = (1ULL << 24) | (3ULL << 22) | (1ULL << 19);
        uint64_t clean = (fpcr & ~kClearMask) | (1ULL << 25);
        changed = (clean != fpcr);
        if (changed)
            __asm__ __volatile__("msr fpcr, %0" : : "r"(clean) : "memory");
    }
    ~ScopedDeterministicFpMode() noexcept
    {
        if (changed)
            __asm__ __volatile__("msr fpcr, %0" : : "r"(saved_fpcr) : "memory");
        else
            std::atomic_signal_fence(std::memory_order_seq_cst);
    }
    static uint64_t current_control_word() noexcept
    {
        uint64_t fpcr = 0;
        __asm__ __volatile__("mrs %0, fpcr" : "=r"(fpcr) : : "memory");
        return fpcr;
    }
    static bool is_deterministic() noexcept
    {
        constexpr uint64_t kCheckMask = (1ULL << 25) | (1ULL << 24) | (3ULL << 22) | (1ULL << 19);
        return (current_control_word() & kCheckMask) == (1ULL << 25);
    }
#elif defined(__x86_64__) || defined(_M_X64)
    unsigned int saved_mxcsr = 0;
    bool changed = false;

    ScopedDeterministicFpMode() noexcept
    {
        std::atomic_signal_fence(std::memory_order_seq_cst);
        saved_mxcsr = _mm_getcsr();
        // Clear FTZ (bit 15), RMode (bits 14:13 -> 00 RNE), DAZ (bit 6),
        // mask FP exceptions (bits 12:7 = 0x1F80), while preserving sticky
        // status flags (bits 5:0) and any reserved upper bits.
        constexpr unsigned int kClearMask = (1u << 15) | (3u << 13) | (1u << 6);
        constexpr unsigned int kExceptionMask = 0x1F80u;
        unsigned int desired = (saved_mxcsr & ~kClearMask) | kExceptionMask;
        changed = (desired != saved_mxcsr);
        if (changed)
            _mm_setcsr(desired);
        std::atomic_signal_fence(std::memory_order_seq_cst);
    }
    ~ScopedDeterministicFpMode() noexcept
    {
        std::atomic_signal_fence(std::memory_order_seq_cst);
        if (changed)
            _mm_setcsr(saved_mxcsr);
        std::atomic_signal_fence(std::memory_order_seq_cst);
    }
    static uint64_t current_control_word() noexcept
    {
        std::atomic_signal_fence(std::memory_order_seq_cst);
        return static_cast<uint64_t>(_mm_getcsr());
    }
    static bool is_deterministic() noexcept
    {
        // RMode (bits 14:13 == 0), FTZ (bit 15 == 0), DAZ (bit 6 == 0).
        constexpr unsigned int kCheckMask = (1u << 15) | (3u << 13) | (1u << 6);
        return (static_cast<unsigned int>(current_control_word()) & kCheckMask) == 0;
    }
#else
    ScopedDeterministicFpMode() noexcept = default;
    ~ScopedDeterministicFpMode() noexcept = default;
    static uint64_t current_control_word() noexcept { return 0; }
    static bool is_deterministic() noexcept { return false; }
#endif
    ScopedDeterministicFpMode(const ScopedDeterministicFpMode&) = delete;
    ScopedDeterministicFpMode& operator=(const ScopedDeterministicFpMode&) = delete;
};

// Deterministic canonical IEEE-754 float helpers (0 FMA, -0.0 -> +0.0, NaN -> +qNaN).
// A script number as an int: -1, which every count, size and offset check refuses, for a value that is not a
// whole number of the int32 range (a fraction, NaN, an infinity).
inline int whole_i32(double v) noexcept
{
    return v >= -2147483648.0 && v <= 2147483647.0 && v == std::trunc(v) ? static_cast<int>(v) : -1;
}

// Size of a command batch, checked before a record is read: "invalid_arg" for a negative count or a buffer that is
// too short, then "batch_overflow" for more than `cap` records.
inline const char* batch_size_error(int64_t count, size_t len, size_t stride, int64_t cap) noexcept
{
    if (count < 0 || static_cast<uint64_t>(count) > len / stride)
        return "invalid_arg";
    return count > cap ? "batch_overflow" : nullptr;
}

inline float canon_f32(float v) noexcept
{
    if (v == 0.0f)
        return 0.0f;
    if (v != v)
    {
        constexpr uint32_t kQNaN = 0x7FC00000u;
        float q = 0.0f;
        std::memcpy(&q, &kQNaN, sizeof(q));
        return q;
    }
    return v;
}

inline double canon_f64(double v) noexcept
{
    if (v == 0.0)
        return 0.0;
    if (v != v)
    {
        constexpr uint64_t kQNaN = 0x7FF8000000000000ULL;
        double q = 0.0;
        std::memcpy(&q, &kQNaN, sizeof(q));
        return q;
    }
    return v;
}

// Canonical D35 / luau_api_idl.toml Sim 32-bit capability grant bank (bits 0..31):
static constexpr uint64_t kGrantSimWorld       = 1ULL << 0;
static constexpr uint64_t kGrantSimEntity      = 1ULL << 1;
static constexpr uint64_t kGrantSimActor       = 1ULL << 2;
static constexpr uint64_t kGrantSimPhysics     = 1ULL << 3;
static constexpr uint64_t kGrantSimNav         = 1ULL << 4;
static constexpr uint64_t kGrantSimAi          = 1ULL << 5;
static constexpr uint64_t kGrantSimCombat      = 1ULL << 6;
static constexpr uint64_t kGrantSimFields      = 1ULL << 7;
static constexpr uint64_t kGrantSimEconomy     = 1ULL << 8;
static constexpr uint64_t kGrantSimSocial      = 1ULL << 9;
static constexpr uint64_t kGrantSimPolitics    = 1ULL << 10;
static constexpr uint64_t kGrantSimLiving      = 1ULL << 11;
static constexpr uint64_t kGrantSimQuery       = 1ULL << 12;
static constexpr uint64_t kGrantSimSave        = 1ULL << 13;
static constexpr uint64_t kGrantSimRng         = 1ULL << 14;
static constexpr uint64_t kGrantSimEvents      = 1ULL << 15;
static constexpr uint64_t kGrantSimDefine      = 1ULL << 16;
static constexpr uint64_t kGrantSimTest        = 1ULL << 17;
static constexpr uint64_t kGrantSimNarrative   = 1ULL << 19;
static constexpr uint64_t kGrantSimQuest       = 1ULL << 20;
static constexpr uint64_t kGrantSimStealth     = 1ULL << 21;
static constexpr uint64_t kGrantSimArcane      = 1ULL << 22;
static constexpr uint64_t kGrantSimCraft       = 1ULL << 23;
static constexpr uint64_t kGrantSimMounts      = 1ULL << 24;
static constexpr uint64_t kGrantSimCoop        = 1ULL << 25;
static constexpr uint64_t kGrantSimCodex       = 1ULL << 26;
static constexpr uint64_t kGrantSimFlow        = 1ULL << 27;
static constexpr uint64_t kGrantSimVehicles    = 1ULL << 28;
static constexpr uint64_t kGrantSimProgression = 1ULL << 29;
static constexpr uint64_t kGrantSimUgc         = 1ULL << 30;
static constexpr uint64_t kGrantSimInventory   = 1ULL << 31;
// Canonical Stage Living-World / Pillar 05 / Dev grant bank (bits 32 + stage_bit):
static constexpr uint64_t kGrantStageSimRead   = 1ULL << (32 + 0);
static constexpr uint64_t kGrantStageInput     = 1ULL << (32 + 1);
static constexpr uint64_t kGrantStageCamera    = 1ULL << (32 + 2);
static constexpr uint64_t kGrantStageAnim      = 1ULL << (32 + 3);
static constexpr uint64_t kGrantStageAudio     = 1ULL << (32 + 4);
static constexpr uint64_t kGrantStageUi        = 1ULL << (32 + 5);
static constexpr uint64_t kGrantStageVfx       = 1ULL << (32 + 6);
static constexpr uint64_t kGrantStageRender    = 1ULL << (32 + 7);
static constexpr uint64_t kGrantStageDebug     = 1ULL << (32 + 8);
static constexpr uint64_t kGrantStageEvents    = 1ULL << (32 + 9);
static constexpr uint64_t kGrantStageDefine    = 1ULL << (32 + 10);
static constexpr uint64_t kGrantStageFoley     = 1ULL << (32 + 13);
static constexpr uint64_t kGrantStageMaterial  = 1ULL << (32 + 14);
static constexpr uint64_t kGrantStageLoc       = 1ULL << (32 + 15);
static constexpr uint64_t kGrantStageCinema    = 1ULL << (32 + 16);
static constexpr uint64_t kGrantStagePlatform  = 1ULL << (32 + 17);
static constexpr uint64_t kGrantStageMap       = 1ULL << (32 + 18);
static constexpr uint64_t kGrantStageProfiler  = 1ULL << (32 + 19);
static constexpr uint64_t kGrantStageLight     = 1ULL << (32 + 20);
static constexpr uint64_t kGrantStagePost      = 1ULL << (32 + 21);
static constexpr uint64_t kGrantStageMesh      = 1ULL << (32 + 22);
static constexpr uint64_t kGrantStageDecal     = 1ULL << (32 + 23);
static constexpr uint64_t kGrantAll            = ~0ULL;

// SapphireHostApi v5.4 UGC Header bit 61 (has_sim_kernel) & SAP-MOD06 forbidden mask
static constexpr uint64_t kUgcCapHasSimKernel    = 1ULL << 61;
static constexpr uint64_t kSapMod06ForbiddenMask = 0xC008050000070000ULL;
// No payload kind of .sapphireugc v2 holds a kernel, so the kind allowlist refuses bit 61 on every channel, also
// where this mask (Desktop and engineering builds) does not. Kernels ship in .smod v2.
static_assert((kSapMod06ForbiddenMask >> 62) == 3ULL,
              "SAP-MOD06 mask must reject reserved bits 62..63");

// ============================================================================
// 2. Canonical LUTAG 0..=10 Tagged 64-Bit Handles (ADR-M7-R6 SSOT)
//    Bit layout: [kind:8 (63..56) | gen:24 (55..32) | slot:32 (31..0)]
//    FactToken64: [kind:8 (63..56) | zero:8 (55..48) | gen:35 (47..13) | slot:13 (12..0)]
// ============================================================================
enum LightUserdataTag : int
{
    TAG_ENTITY    = 0, // Entity / Actor / CitizenId (disambiguated by kind:8)
    TAG_ACTOR     = 0,
    TAG_CITIZEN   = 0,
    TAG_OBJECT    = 1, // Object / Item (ObjectHandle)
    TAG_FACT      = 2, // Fact (FactToken64)
    TAG_SCENE     = 3, // Scene / Zone / Session (ZoneHandle)
    TAG_ZONE      = 3,
    TAG_RESOURCE  = 4, // Quest / Audio / Fx / Asset (disambiguated by kind:8)
    TAG_QUEST     = 4,
    TAG_QUERY_BUF = 5, // QueryBuffer64 raw cursor (never a BatchView) — STRICTLY REJECTED by Handle64.index/gen!
    TAG_ANIM      = 6, // AnimHandle / RigHandle / MontageHandle
    TAG_WORLD           = 7,  // World / Reserved
    TAG_BITMASK64       = 8,  // Single-value 64-bit mask — STRICTLY REJECTED by Handle64.index/gen!
    TAG_STRUCT_REF64    = 9,  // v5.4 StructRef64 [dom:1|table:15|schema:12|gen:12|row:24] — REJECTED by Handle64!
    TAG_KERNEL_HANDLE64 = 10, // v5.4 KernelHandle64 [is_stage:1|rsv:7|schema:24|id:32] — REJECTED by Handle64!
};

enum HandleKind : uint8_t
{
    // Canonical D35 §1.1 & §5.1 / v5.3 / v5.5 handle kind IDs (preserving frozen Layout A 0..32!)
    KIND_ENTITY              = 1,
    KIND_ACTOR               = 2,
    KIND_OBJECT_HANDLE       = 3,
    KIND_RIGID_BODY          = 4,   // D35:158 RigidBody
    KIND_JOINT               = 5,   // D35:158 Constraint / JointHandle
    KIND_SENSOR_VOLUME       = 6,   // D35:158 SensorVolume
    KIND_VEHICLE             = 7,   // D35:158 Vehicle
    KIND_MOVING_PLATFORM     = 8,   // D35:158 MovingPlatform
    KIND_WELD_GRAPH          = 9,   // D35:158 WeldGraph
    // Layout A 10=Projectile preserved untouched!
    KIND_SQUAD               = 11,  // v5.5 SquadId (TAG_ENTITY)
    KIND_DIALOGUE_SESSION    = 13,  // DialogueSession (TAG_ZONE)
    KIND_CONTRAPTION         = 24,  // D35:158 Contraption
    KIND_ACTIVE_WAR          = 30,  // D35:158 ActiveWar
    KIND_EVIDENCE_SESSION    = 32,  // v5.5 EvidenceSession (TAG_OBJECT)
    // Reserved Sim Handle64-only range 33..=127:
    KIND_ZONE                = 33,  // ZoneHandle (non-colliding!)
    KIND_FORCE_FIELD         = 34,  // v5.3 ForceFieldHandle
    KIND_DESTRUCTIBLE        = 35,  // v5.3 DestructibleHandle
    KIND_ARMY_COHORT         = 36,  // v5.5 ArmyCohort (TAG_ENTITY)
    KIND_PATRON              = 37,  // v5.5 PatronId (TAG_ENTITY)
    KIND_UGC_PAWN            = 38,  // v5.5 UgcPawnId (TAG_ENTITY)
    KIND_AUDIO               = 41,
    KIND_FX                  = 42,
    KIND_ASSET               = 43,
    KIND_DOCUMENT            = 44,  // v5.5 DocumentId (TAG_OBJECT)
    KIND_CONTRACT            = 45,  // v5.5 ContractId (TAG_OBJECT)
    KIND_SERVICE_TICKET      = 46,  // v5.5 ServiceTicketId (TAG_OBJECT)
    KIND_PROPERTY_UNIT       = 47,  // v5.5 PropertyUnitId (TAG_OBJECT)
    KIND_WARRANT             = 48,  // v5.5 WarrantId (TAG_OBJECT)
    KIND_BLUEPRINT           = 49,  // v5.5 BlueprintId (TAG_OBJECT)
    KIND_DISTRICT            = 50,  // v5.5 DistrictId (TAG_ZONE)
    KIND_VENUE               = 51,  // v5.5 VenueId (TAG_ZONE)
    KIND_PORTAL              = 52,  // v5.5 PortalHandle (TAG_ZONE)
    KIND_ANCHOR              = 53,  // v5.5 AnchorId (TAG_ZONE)
    KIND_WILD_CAMP           = 54,  // v5.5 WildCamp (TAG_ZONE)
    KIND_PARLOR_SESSION      = 55,  // v5.5 ParlorSession (TAG_ZONE)
    KIND_WAYSTONE            = 56,  // v5.5/v5.8 WaystoneId (TAG_ZONE)
    KIND_NAV_CUT             = 57,  // v5.8 NavCutHandle (TAG_ZONE)
    KIND_FLOW_FIELD          = 58,  // v5.8 FlowFieldHandle (TAG_ZONE)
    KIND_SWARM               = 59,  // v5.8 SwarmHandle (TAG_ENTITY)
    KIND_ANIM                = 60,
    KIND_RIG                 = 61,
    KIND_MONTAGE             = 62,
    KIND_WORLD               = 70,
    KIND_POLITY              = 71,  // v5.5 PolityId (TAG_WORLD)
    KIND_ORG                 = 72,  // v5.5 OrgId (TAG_WORLD)
    KIND_HOUSEHOLD           = 73,  // v5.5 HouseholdId (TAG_WORLD)
    KIND_ENTERPRISE          = 74,  // v5.5 EnterpriseId (TAG_WORLD)
    KIND_MANDATE             = 75,  // v5.5 MandateSlot (TAG_WORLD)
    KIND_DOCKET              = 76,  // v5.5 GovernanceDocket (TAG_WORLD)
    KIND_CRISIS              = 77,  // v5.5 DiplomaticCrisis (TAG_WORLD)
    KIND_COVERT_SCHEME       = 78,  // v5.5 CovertScheme (TAG_WORLD)
    KIND_VOTE                = 79,  // v5.5 VoteHandle (TAG_WORLD)
    // Phase 5 v5.2/v5.3/v5.6 Stage Handle64 resource kinds (under TAG_RESOURCE, LUTAG = 4)
    KIND_STAGE_DECAL         = 132,
    KIND_STAGE_LIGHT         = 133,
    KIND_STAGE_SEQUENCE      = 137, // StageSequence (TAG_ZONE)
    KIND_STAGE_MATERIAL_INST = 139,
    KIND_STAGE_MESH_BATCH    = 140,
    KIND_FLUID_STRAND        = 141,
    KIND_CLOTH_PIN           = 142,
    // Pillar 05 v5.6 Stage-only resource HandleKinds (143..=149, strictly >= 128, +0 LUTAGs)
    KIND_UI_WIDGET           = 143,
    KIND_MOTION_GRAPH        = 144,
    KIND_AUDIO_BUS           = 145,
    KIND_SOUND_PATCH         = 146,
    KIND_A11Y_NODE           = 147,
    KIND_STUDIO_PANEL        = 148,
    KIND_STUDIO_TX           = 149,
    // Procedural Graphics & Luau PCG v5.7 HandleKinds (150..=154, LUTAG 4 TAG_RESOURCE, +0 LUTAGs)
    KIND_DYNAMIC_MESH        = 150,
    KIND_DYNAMIC_TEX         = 151,
    KIND_CUSTOM_PASS         = 152,
    KIND_COMPUTE_KERNEL      = 153,
    KIND_WFC_SESSION         = 154,
    // Pillar 02 v5.8 Stage-only resource HandleKinds (155..=157, LUTAG 4 TAG_RESOURCE, +0 LUTAGs)
    KIND_RIBBON              = 155,
    KIND_CINEMA_TRACK        = 156,
    KIND_WIND_VOLUME         = 157,
    KIND_CITIZEN             = 192,
    KIND_OBJECT              = 193,
    KIND_QUEST               = 201,
    KIND_FACT                = 203,
};

inline bool is_valid_handle64_tag(int tag) noexcept
{
    // Of the tags 0..=10, a Handle64 uses 0..=4, 6 and 7. TAG_QUERY_BUF (5), TAG_BITMASK64 (8),
    // TAG_STRUCT_REF64 (9) and TAG_KERNEL_HANDLE64 (10) are strictly rejected to prevent
    // ASLR pointer leaks or bitmask misinterpretation in deterministic --@sim.
    return tag >= 0 && tag <= 7 && tag != TAG_QUERY_BUF;
}

inline void register_handle64_tags(lua_State* L)
{
    // Register each distinct tag once (Luau asserts !lightuserdataname[tag]).
    lua_setlightuserdataname(L, TAG_ENTITY,    "Entity");
    lua_setlightuserdataname(L, TAG_OBJECT,    "ObjectId");
    lua_setlightuserdataname(L, TAG_FACT,      "FactId");
    lua_setlightuserdataname(L, TAG_ZONE,      "ZoneHandle");
    lua_setlightuserdataname(L, TAG_RESOURCE,  "Resource");
    lua_setlightuserdataname(L, TAG_QUERY_BUF, "QueryBuffer64");
    lua_setlightuserdataname(L, TAG_ANIM,      "AnimHandle");
    lua_setlightuserdataname(L, TAG_WORLD,           "WorldHandle");
    lua_setlightuserdataname(L, TAG_BITMASK64,       "BitMask64");
    lua_setlightuserdataname(L, TAG_STRUCT_REF64,    "StructRef64");
    lua_setlightuserdataname(L, TAG_KERNEL_HANDLE64, "KernelHandle64");
}

// Canonical D35 §5.1 bit layout: [kind:8 (63..56) | gen:24 (55..32) | slot:32 (31..0)]
inline uint64_t pack_handle64(uint32_t idx, uint32_t gen24, uint8_t kind) noexcept
{
    return (uint64_t(kind) << 56) | (uint64_t(gen24 & 0xFFFFFFu) << 32) | uint64_t(idx);
}

inline uint32_t handle64_index(uint64_t h) noexcept { return uint32_t(h & 0xFFFFFFFFu); }
inline uint32_t handle64_gen(uint64_t h) noexcept   { return uint32_t((h >> 32) & 0xFFFFFFu); }
inline uint8_t  handle64_kind(uint64_t h) noexcept  { return uint8_t(h >> 56); }

// True when two byte ranges share a byte. A batch that reads ids or requests from one range and writes rows to
// another refuses ranges that overlap: the first row would overwrite the ids of the later rows.
inline bool ranges_overlap(const void* a, size_t a_len, const void* b, size_t b_len) noexcept
{
    const uintptr_t pa = reinterpret_cast<uintptr_t>(a), pb = reinterpret_cast<uintptr_t>(b);
    return a_len != 0u && b_len != 0u && (pa < pb ? pb - pa < a_len : pa - pb < b_len);
}

// Canonical FactToken64: [kind:8 (63..56) | zero:8 (55..48) | gen:35 (47..13) | slot:13 (12..0)]
inline uint64_t pack_fact_token64(uint16_t slot13, uint64_t gen35, uint8_t kind = KIND_FACT) noexcept
{
    return (uint64_t(kind) << 56) | ((gen35 & ((1ULL << 35) - 1ULL)) << 13) | uint64_t(slot13 & 0x1FFFu);
}

inline uint16_t fact_token64_slot(uint64_t h) noexcept { return uint16_t(h & 0x1FFFu); }
inline uint64_t fact_token64_gen(uint64_t h) noexcept  { return (h >> 13) & ((1ULL << 35) - 1ULL); }

inline const char* handle64_type_name(int tag, uint64_t packed) noexcept
{
    const uint8_t k = handle64_kind(packed);
    switch (tag)
    {
    case TAG_ENTITY:
        if (k == KIND_ACTOR) return "Actor";
        if (k == KIND_CITIZEN) return "CitizenId";
        if (k == KIND_RIGID_BODY) return "RigidBody";
        if (k == KIND_VEHICLE) return "Vehicle";
        if (k == KIND_MOVING_PLATFORM) return "MovingPlatform";
        if (k == KIND_SQUAD) return "SquadId";
        if (k == KIND_DESTRUCTIBLE) return "DestructibleHandle";
        if (k == KIND_ARMY_COHORT) return "ArmyCohort";
        if (k == KIND_PATRON) return "PatronId";
        if (k == KIND_UGC_PAWN) return "UgcPawnId";
        if (k == KIND_SWARM) return "SwarmHandle";
        return "Entity";
    case TAG_OBJECT:
        if (k == KIND_JOINT) return "JointHandle";
        if (k == KIND_WELD_GRAPH) return "WeldGraph";
        if (k == KIND_CONTRAPTION) return "Contraption";
        if (k == KIND_EVIDENCE_SESSION) return "EvidenceSession";
        if (k == KIND_DOCUMENT) return "DocumentId";
        if (k == KIND_CONTRACT) return "ContractId";
        if (k == KIND_SERVICE_TICKET) return "ServiceTicketId";
        if (k == KIND_PROPERTY_UNIT) return "PropertyUnitId";
        if (k == KIND_WARRANT) return "WarrantId";
        if (k == KIND_BLUEPRINT) return "BlueprintId";
        return "ObjectId";
    case TAG_FACT:
        return "FactId";
    case TAG_ZONE:
        if (k == KIND_SENSOR_VOLUME) return "SensorVolume";
        if (k == KIND_FORCE_FIELD) return "ForceFieldHandle";
        if (k == KIND_ACTIVE_WAR) return "ActiveWar";
        if (k == KIND_DISTRICT) return "DistrictId";
        if (k == KIND_VENUE) return "VenueId";
        if (k == KIND_PORTAL) return "PortalHandle";
        if (k == KIND_ANCHOR) return "AnchorId";
        if (k == KIND_WILD_CAMP) return "WildCamp";
        if (k == KIND_PARLOR_SESSION) return "ParlorSession";
        if (k == KIND_WAYSTONE) return "WaystoneId";
        if (k == KIND_NAV_CUT) return "NavCutHandle";
        if (k == KIND_FLOW_FIELD) return "FlowFieldHandle";
        if (k == KIND_DIALOGUE_SESSION) return "DialogueSession";
        if (k == KIND_STAGE_SEQUENCE) return "StageSequence";
        return "ZoneHandle";
    case TAG_RESOURCE:
        if (k == KIND_QUEST) return "QuestId";
        if (k == KIND_AUDIO) return "AudioHandle";
        if (k == KIND_FX) return "FxHandle";
        if (k == KIND_STAGE_DECAL) return "DecalHandle";
        if (k == KIND_STAGE_LIGHT) return "LightHandle";
        if (k == KIND_STAGE_MATERIAL_INST) return "MaterialInstHandle";
        if (k == KIND_STAGE_MESH_BATCH) return "MeshBatchHandle";
        if (k == KIND_FLUID_STRAND) return "FluidStrandHandle";
        if (k == KIND_CLOTH_PIN) return "ClothPinHandle";
        if (k == KIND_UI_WIDGET) return "UiWidgetHandle";
        if (k == KIND_MOTION_GRAPH) return "MotionGraphHandle";
        if (k == KIND_AUDIO_BUS) return "AudioBusHandle";
        if (k == KIND_SOUND_PATCH) return "SoundPatchHandle";
        if (k == KIND_A11Y_NODE) return "A11yNodeHandle";
        if (k == KIND_STUDIO_PANEL) return "StudioPanelHandle";
        if (k == KIND_STUDIO_TX) return "StudioTxHandle";
        if (k == KIND_DYNAMIC_MESH) return "DynamicMeshHandle";
        if (k == KIND_DYNAMIC_TEX) return "DynamicTexHandle";
        if (k == KIND_CUSTOM_PASS) return "CustomPassHandle";
        if (k == KIND_COMPUTE_KERNEL) return "ComputeKernelHandle";
        if (k == KIND_WFC_SESSION) return "WfcSessionHandle";
        if (k == KIND_RIBBON) return "RibbonHandle";
        if (k == KIND_CINEMA_TRACK) return "CinemaTrackHandle";
        if (k == KIND_WIND_VOLUME) return "WindVolumeHandle";
        return "Resource";
    case TAG_QUERY_BUF:
        return "QueryBuffer64";
    case TAG_ANIM:
        if (k == KIND_RIG) return "RigHandle";
        if (k == KIND_MONTAGE) return "MontageHandle";
        return "AnimHandle";
    case TAG_WORLD:
        if (k == KIND_POLITY) return "PolityId";
        if (k == KIND_ORG) return "OrgId";
        if (k == KIND_HOUSEHOLD) return "HouseholdId";
        if (k == KIND_ENTERPRISE) return "EnterpriseId";
        if (k == KIND_MANDATE) return "MandateSlot";
        if (k == KIND_DOCKET) return "GovernanceDocket";
        if (k == KIND_CRISIS) return "DiplomaticCrisis";
        if (k == KIND_COVERT_SCHEME) return "CovertScheme";
        if (k == KIND_VOTE) return "VoteHandle";
        return "WorldHandle";
    case TAG_BITMASK64:
        return "BitMask64";
    case TAG_STRUCT_REF64:
        return "StructRef64";
    case TAG_KERNEL_HANDLE64:
        return "KernelHandle64";
    default:
        return "userdata";
    }
}

inline void push_handle64_kind(lua_State* L, int tag, uint32_t idx, uint32_t gen24, uint8_t kind)
{
    uint64_t packed = pack_handle64(idx, gen24, kind);
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(packed)), tag);
}

inline void push_handle64(lua_State* L, int tag, uint32_t idx, uint32_t gen24)
{
    uint8_t default_kind = KIND_ENTITY;
    switch (tag)
    {
    case TAG_ENTITY:   default_kind = KIND_ENTITY; break;
    case TAG_OBJECT:   default_kind = KIND_OBJECT; break;
    case TAG_FACT:     default_kind = KIND_FACT; break;
    case TAG_ZONE:     default_kind = KIND_ZONE; break;
    case TAG_RESOURCE: default_kind = KIND_QUEST; break;
    case TAG_ANIM:     default_kind = KIND_ANIM; break;
    case TAG_WORLD:    default_kind = KIND_WORLD; break;
    default:           default_kind = static_cast<uint8_t>(tag); break;
    }
    push_handle64_kind(L, tag, idx, gen24, default_kind);
}

inline void push_bitmask64(lua_State* L, uint64_t bits)
{
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(bits)), TAG_BITMASK64);
}

inline bool read_bitmask64(lua_State* L, int idx, uint64_t& out)
{
    if (lua_type(L, idx) != LUA_TLIGHTUSERDATA || lua_lightuserdatatag(L, idx) != TAG_BITMASK64)
        return false;
    out = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdatatagged(L, idx, TAG_BITMASK64)));
    return true;
}

// SapphireHostApi v5.4 StructRef64 (LUTAG 9) & KernelHandle64 (LUTAG 10) codecs
// StructRef64: [dom:1 (63) | table_id:15 (62..48) | schema_id:12 (47..36) | gen:12 (35..24) | row_idx:24 (23..0)]
inline uint64_t pack_struct_ref64(uint8_t dom1, uint16_t table15, uint16_t schema12, uint16_t gen12, uint32_t row24) noexcept
{
    return (uint64_t(dom1 & 1u) << 63) | (uint64_t(table15 & 0x7FFFu) << 48) |
           (uint64_t(schema12 & 0xFFFu) << 36) | (uint64_t(gen12 & 0xFFFu) << 24) |
           uint64_t(row24 & 0xFFFFFFu);
}
inline uint8_t  struct_ref64_dom(uint64_t r) noexcept    { return uint8_t((r >> 63) & 1ULL); }
inline uint16_t struct_ref64_table(uint64_t r) noexcept  { return uint16_t((r >> 48) & 0x7FFFu); }
inline uint16_t struct_ref64_schema(uint64_t r) noexcept { return uint16_t((r >> 36) & 0xFFFu); }
inline uint16_t struct_ref64_gen(uint64_t r) noexcept    { return uint16_t((r >> 24) & 0xFFFu); }
inline uint32_t struct_ref64_row(uint64_t r) noexcept    { return uint32_t(r & 0xFFFFFFu); }

inline void push_struct_ref64(lua_State* L, uint64_t ref)
{
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(ref)), TAG_STRUCT_REF64);
}
inline bool read_struct_ref64(lua_State* L, int idx, uint64_t& out) noexcept
{
    if (lua_type(L, idx) != LUA_TLIGHTUSERDATA || lua_lightuserdatatag(L, idx) != TAG_STRUCT_REF64)
        return false;
    out = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdatatagged(L, idx, TAG_STRUCT_REF64)));
    return true;
}

// KernelHandle64: [is_stage:1 (63) | reserved:7 (62..56) | schema_hash:24 (55..32) | kernel_id:32 (31..0)]
inline uint64_t pack_kernel_handle64(bool is_stage, uint32_t schema_hash24, uint32_t kernel_id) noexcept
{
    return (uint64_t(is_stage ? 1u : 0u) << 63) | (uint64_t(schema_hash24 & 0xFFFFFFu) << 32) | uint64_t(kernel_id);
}
inline bool     kernel_handle64_is_stage(uint64_t k) noexcept { return ((k >> 63) & 1ULL) != 0ULL; }
inline uint32_t kernel_handle64_id(uint64_t k) noexcept       { return uint32_t(k & 0xFFFFFFFFu); }

inline void push_kernel_handle64(lua_State* L, uint64_t kh)
{
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(kh)), TAG_KERNEL_HANDLE64);
}
inline bool read_kernel_handle64(lua_State* L, int idx, uint64_t& out) noexcept
{
    if (lua_type(L, idx) != LUA_TLIGHTUSERDATA || lua_lightuserdatatag(L, idx) != TAG_KERNEL_HANDLE64)
        return false;
    out = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(lua_tolightuserdatatagged(L, idx, TAG_KERNEL_HANDLE64)));
    return true;
}

// Branchless 2-cycle u64 capability grant check (O5).
inline bool check_grant_branchless(uint64_t vm_grants, uint64_t req_mask) noexcept
{
    return ((vm_grants & req_mask) ^ req_mask) == 0ULL;
}

// ============================================================================
// 3. QueryBuffer64 (3,136 B legacy compat), BatchViewSoA (up to 1,024 entities,
//    int32 HP, read-only snapshot) & SapphireCmdRing (separate S3 write staging)
// ============================================================================
struct alignas(64) QueryBuffer64
{
    // 64 B header
    uint32_t count = 0;
    uint32_t flags = 0;
    uint64_t survivor_mask = 0;
    uint64_t reserved[6] = {};

    // 3,072 B SoA actor projection (64 * 48 B)
    uint64_t handle64[64] = {};       // 512 B
    int32_t pos_q10_x[64] = {};       // 256 B
    int32_t pos_q10_y[64] = {};       // 256 B
    int32_t pos_q10_z[64] = {};       // 256 B
    int32_t soa_hp[64] = {};          // 256 B (full 32-bit current HP; max HP is in BatchViewSoA)
    uint32_t flags_faction[64] = {};  // 256 B
    uint32_t dist_sq_q8[64] = {};     // 256 B
    uint32_t reserved_ro[128] = {};   // 512 B (always 0: this page is read-only, writes go to SapphireCmdRing)
    uint32_t pad_soa[128] = {};       // 512 B
};
static_assert(sizeof(QueryBuffer64) == 3136, "QueryBuffer64 must match SharedHostPage[960..4096)");

// Read-only v5.1 BatchView SoA projection (up to 1,024 entities, widened int32 HP).
struct alignas(64) BatchViewSoA
{
    static constexpr uint32_t kMaxEntities = 1024;
    uint32_t count = 0;
    uint32_t flags = 0;
    uint64_t survivor_mask_lo = 0; // first 64 entities fast bitmask
    alignas(64) uint64_t handle64[kMaxEntities] = {};
    alignas(64) float    pos_x[kMaxEntities] = {};
    alignas(64) float    pos_y[kMaxEntities] = {};
    alignas(64) float    pos_z[kMaxEntities] = {};
    alignas(64) float    vel_xyz[kMaxEntities * 3] = {};
    alignas(64) int32_t  hp[kMaxEntities] = {};
    alignas(64) int32_t  max_hp[kMaxEntities] = {};
    alignas(64) int32_t  poise[kMaxEntities] = {};
    alignas(64) uint32_t dist_sq_q8[kMaxEntities] = {};
    alignas(64) uint32_t entity_flags[kMaxEntities] = {};
};
// The host copy that fills the pinned columns of the VM (49,152 B). It stays, so its size counts as host memory.
static_assert(sizeof(BatchViewSoA) == 53312, "BatchViewSoA is charged at 53,312 B");

// Separate mutable S3 command staging ring (keeps read-only SharedHostPage immutable).
// Prototype-private layout; the wire record is WorldScriptCommand (D35 §5.6).
struct alignas(8) StagedCmd24
{
    uint32_t cmd_id = 0;
    uint32_t arg0 = 0;
    uint64_t target_h64 = 0;
    uint64_t payload = 0;
};
static_assert(sizeof(StagedCmd24) == 24 && alignof(StagedCmd24) == 8, "StagedCmd24 must stay 24 bytes");

struct alignas(64) SapphireCmdRing
{
    static constexpr uint32_t kCapacity = 2048;
    uint32_t count = 0;
    uint32_t dropped = 0;
    StagedCmd24 cmds[kCapacity]{};

    void clear() noexcept
    {
        count = 0;
        dropped = 0;
    }

    inline bool push(uint32_t cmd_id, uint32_t arg0, uint64_t target_h64, uint64_t payload) noexcept
    {
        if (count >= kCapacity)
        {
            ++dropped;
            return false;
        }
        cmds[count++] = {cmd_id, arg0, target_h64, payload};
        return true;
    }
};

// ============================================================================
// 3b. Phase 5 v5.2 Stage Packed Render Batch ABI, HeroLightRig16 & ST8 Guard
//     All 5 packed buffer wire structs are strictly little-endian, alignas(16).
// ============================================================================
struct alignas(16) RenderCmd16
{
    uint16_t wire_cmd_id;    // [0..2)  Batch-eligible Stage wire ID (0x87xx/0x8Exx/0x94xx/0x95xx/0x96xx/0x97xx)
    uint16_t sub_arg;        // [2..4)  mat_slot / param_id / enum ordinal / flags
    uint32_t target_or_a0;   // [4..8)  Handle slot_lo or u32 arg0 (e.g. ColorRgba32)
    float    val0;           // [8..12) f32 payload 0
    float    val1;           // [12..16) f32 payload 1 (clamped to valid PBR/ST8 domain in host drain)
};
static_assert(sizeof(RenderCmd16) == 16 && alignof(RenderCmd16) == 16, "RenderCmd16 ABI mismatch");

struct alignas(16) MatParamCmd16
{
    uint64_t target_h64;     // [0..8)   Full lossless Handle64 [kind:8 | gen:24 | slot:32]
    uint16_t mat_slot;       // [8..10)  Mesh material slot (0..65534) or 0xFFFF for MaterialInstHandle direct
    uint8_t  param_id;       // [10..11) 0..=27 matching MaterialParamBlock128 verbatim; >=28 rejected!
    uint8_t  flags;          // [11..12) bit0=rgba8_color, bit1=pbr_clamp
    union
    {
        float    f32_val;    // [12..16) Scalar float value
        uint32_t rgba8_val;  // [12..16) Packed RGBA8 when flags & 1
    };
};
static_assert(sizeof(MatParamCmd16) == 16 && alignof(MatParamCmd16) == 16, "MatParamCmd16 ABI mismatch");

struct alignas(16) LightCmd32
{
    float    pos_x, pos_y, pos_z;   // [0..12)  World position (Meters)
    float    radius_m;              // [12..16) Attenuation radius (Meters, > 0)
    uint32_t color_rgb9e5;          // [16..20) Canonical RGB9E5 linear HDR color
    uint32_t dir_oct16_cones;       // [20..24) Spot dir oct16 (hi16) | inner/outer cos u8x2 (lo16)
    uint16_t intensity_f16;         // [24..26) IEEE-754 half intensity (ST8 strobe-clamped on drain)
    uint8_t  light_kind;            // [26..27) 0=point, 1=spot, 2=rect_area
    uint8_t  flags;                 // [27..28) bit0=cast_shadow, bit1=volumetric_beam, bit2=combat_priority
    uint32_t stable_source_id;      // [28..32) Stable lamp identity across frames
};
static_assert(sizeof(LightCmd32) == 32 && alignof(LightCmd32) == 16, "LightCmd32 ABI mismatch");

struct alignas(16) InstanceXform48
{
    float row0[4]; // [0..16)  m00, m01, m02, tx
    float row1[4]; // [16..32) m10, m11, m12, ty
    float row2[4]; // [32..48) m20, m21, m22, tz
};
static_assert(sizeof(InstanceXform48) == 48 && alignof(InstanceXform48) == 16, "InstanceXform48 ABI mismatch");

struct alignas(16) DecalCmd48
{
    float    cx, cy, cz;            // [0..12)  Center world position (Meters)
    uint32_t priority_atlas_id;     // [12..16) u16 priority | u16 cooked_atlas_entry_id
    float    qx, qy, qz, qw;        // [16..32) Unit orientation quaternion
    float    hx, hy, hz;            // [32..44) Positive half-extents (Meters)
    uint32_t opacity_fade_blend;    // [44..48) u8 opacity | u8 fade_q4 | u8 DecalBlend | u8 flags
};
static_assert(sizeof(DecalCmd48) == 48 && alignof(DecalCmd48) == 16, "DecalCmd48 ABI mismatch");

// Exact zero-FMA IEEE-754 binary16 (f16) -> binary32 (f32) decoder (handles normals, subnormals, Inf, NaN).
inline float decode_f16(uint16_t h) noexcept
{
    const uint32_t sign = uint32_t(h >> 15) << 31;
    const uint32_t exp  = (h >> 10) & 0x1Fu;
    const uint32_t mant = h & 0x3FFu;
    uint32_t f32_bits = 0;
    if (exp == 0)
    {
        if (mant == 0)
        {
            f32_bits = sign;
        }
        else
        {
            // Subnormal binary16: value = (-1)^sign * 2^-14 * (mant / 1024)
            float val = static_cast<float>(mant) * (1.0f / 16777216.0f);
            if (sign) val = -val;
            return val;
        }
    }
    else if (exp == 31)
    {
        // Inf (mant == 0) or quiet NaN (mant != 0)
        f32_bits = sign | 0x7F800000u | (mant ? (0x00400000u | (mant << 13)) : 0u);
    }
    else
    {
        f32_bits = sign | ((exp + 112u) << 23) | (mant << 13);
    }
    float out = 0.0f;
    std::memcpy(&out, &f32_bits, sizeof(out));
    return out;
}

// Pure-integer zero-FMA IEEE-754 binary32 (f32) -> binary16 (f16) encoder (RNE, +0.0 & +qNaN canonical).
inline uint16_t encode_f16(float v) noexcept
{
    v = canon_f32(v);
    uint32_t bits = 0;
    std::memcpy(&bits, &v, sizeof(bits));
    const uint32_t sign = (bits >> 16) & 0x8000u;
    const uint32_t exp  = (bits >> 23) & 0xFFu;
    const uint32_t mant = bits & 0x7FFFFFu;
    if (exp == 0xFFu)
    {
        if (mant != 0u)
            return static_cast<uint16_t>(0x7E00u | (mant >> 13));
        return static_cast<uint16_t>(sign | 0x7C00u);
    }
    const int32_t unbiased = static_cast<int32_t>(exp) - 127;
    if (unbiased > 15)
        return static_cast<uint16_t>(sign | 0x7BFFu); // clamp to max finite f16 (65504)
    if (unbiased < -24)
        return static_cast<uint16_t>(sign);
    if (unbiased < -14)
    {
        const uint32_t m = mant | 0x800000u;
        const int shift = -14 - unbiased;
        uint32_t rounded = m >> (13 + shift);
        const uint32_t rem_mask = (1u << (13 + shift)) - 1u;
        const uint32_t rem = m & rem_mask;
        const uint32_t half = 1u << (12 + shift);
        if (rem > half || (rem == half && (rounded & 1u) != 0u))
            ++rounded;
        return static_cast<uint16_t>(sign | rounded);
    }
    uint32_t h_exp = static_cast<uint32_t>(unbiased + 15);
    uint32_t h_mant = mant >> 13;
    const uint32_t rem = mant & 0x1FFFu;
    if (rem > 0x1000u || (rem == 0x1000u && (h_mant & 1u) != 0u))
    {
        ++h_mant;
        if (h_mant == 0x400u)
        {
            h_mant = 0u;
            ++h_exp;
            if (h_exp >= 31u)
                return static_cast<uint16_t>(sign | 0x7BFFu);
        }
    }
    return static_cast<uint16_t>(sign | (h_exp << 10) | h_mant);
}

inline bool is_stage_only_handle64(uint64_t h) noexcept
{
    const uint8_t k = handle64_kind(h);
    return k >= 128u && k < 192u;
}

// Canonical RGB9E5 shared-exponent linear HDR codec (range [0, 65408], max rel err <= 0.00098, 0 libm, 0 FMA).
inline uint32_t pack_rgb9e5(float r, float g, float b) noexcept
{
    constexpr float kMaxVal = 65408.0f;
    auto clamp_hdr = [](float v) noexcept -> float {
        if (!std::isfinite(v) || v <= 0.0f) return 0.0f;
        return v > kMaxVal ? kMaxVal : v;
    };
    r = clamp_hdr(r);
    g = clamp_hdr(g);
    b = clamp_hdr(b);
    const float max_c = (r > g ? (r > b ? r : b) : (g > b ? g : b));
    if (max_c <= 0.0f)
        return 0u;
    uint32_t bits = 0u;
    std::memcpy(&bits, &max_c, sizeof(bits));
    const int exp_bits = static_cast<int>((bits >> 23) & 0xFFu) - 127;
    int exp_shared = exp_bits + 16;
    if (exp_shared < 0) exp_shared = 0;
    if (exp_shared > 31) exp_shared = 31;
    auto make_pow2 = [](int e) noexcept -> float {
        // Exact IEEE-754 scale = 2^(24 - e) = 1 / 2^(e - 15 - 9); exponent in [120..151].
        const uint32_t b = static_cast<uint32_t>(127 + (24 - e)) << 23;
        float f = 0.0f;
        std::memcpy(&f, &b, sizeof(f));
        return f;
    };
    float scale = make_pow2(exp_shared);
    const int max_m = static_cast<int>(std::floor((max_c * scale) + 0.5f));
    if (max_m == 512 && exp_shared < 31)
    {
        ++exp_shared;
        scale = make_pow2(exp_shared);
    }
    auto quant9 = [scale](float v) noexcept -> uint32_t {
        int q = static_cast<int>(std::floor((v * scale) + 0.5f));
        if (q < 0) q = 0;
        if (q > 511) q = 511;
        return static_cast<uint32_t>(q);
    };
    return quant9(r) | (quant9(g) << 9) | (quant9(b) << 18) | (static_cast<uint32_t>(exp_shared & 31) << 27);
}

inline void unpack_rgb9e5(uint32_t packed, float& r, float& g, float& b) noexcept
{
    const int exp_shared = static_cast<int>((packed >> 27) & 31u);
    const uint32_t bits = static_cast<uint32_t>(127 + (exp_shared - 24)) << 23;
    float scale = 0.0f;
    std::memcpy(&scale, &bits, sizeof(scale));
    r = static_cast<float>(packed & 511u) * scale;
    g = static_cast<float>((packed >> 9) & 511u) * scale;
    b = static_cast<float>((packed >> 18) & 511u) * scale;
}

// Canonical HeroLightRig16 (16 B, alignas(16)): oct24 (2x snorm12) + weight_u8 + RGB9E5 + styling controls.
struct alignas(16) HeroLightRig16
{
    uint32_t w0 = 0; // oct_x:i12 [0..12) | oct_y:i12 [12..24) | weight_u8 [24..32)
    uint32_t w1 = 0; // key_tint_rgb9e5:u32 (linear HDR [0..65408])
    uint32_t w2 = 0; // sss_u8 [0..8) | warm_rim_u8 [8..16) | cool_rim_u8 [16..24) | rim_tint_rg_u4x2 [24..32)
    uint32_t w3 = 0; // yaw_clamp_u8 [0..8) | angel_u8 [8..16) | bangs_shadow_u8 [16..24) | catchlight_u7 [24..31) | active_u1 [31]

    static inline uint32_t pack_oct24_weight(float dx, float dy, float dz, float weight01) noexcept
    {
        if (!std::isfinite(dx) || !std::isfinite(dy) || !std::isfinite(dz))
        {
            dx = 0.0f; dy = 1.0f; dz = 0.0f;
        }
        const float l1 = std::fabs(dx) + std::fabs(dy) + std::fabs(dz);
        if (!(l1 > 1e-12f))
        {
            dx = 0.0f; dy = 1.0f; dz = 0.0f;
        }
        else
        {
            dx /= l1; dy /= l1; dz /= l1;
        }
        float ox = dx, oy = dy;
        if (dz < 0.0f)
        {
            const float tx = (1.0f - std::fabs(oy)) * (ox >= 0.0f ? 1.0f : -1.0f);
            const float ty = (1.0f - std::fabs(ox)) * (oy >= 0.0f ? 1.0f : -1.0f);
            ox = tx;
            oy = ty;
        }
        // Cigolle 4-corner optimal oct24 encoder minimizing chord dist^2 (avoids f32 dot cancellation!).
        const float nlen = std::sqrt(dx * dx + dy * dy + dz * dz);
        const float ndx = dx / nlen, ndy = dy / nlen, ndz = dz / nlen;
        const int fx = static_cast<int>(std::floor(ox * 2047.0f));
        const int fy = static_cast<int>(std::floor(oy * 2047.0f));
        int best_qx = 0, best_qy = 0;
        float best_d2 = 1e9f;
        for (int ix = fx; ix <= fx + 1; ++ix)
        {
            const int cx = ix < -2047 ? -2047 : (ix > 2047 ? 2047 : ix);
            for (int iy = fy; iy <= fy + 1; ++iy)
            {
                const int cy = iy < -2047 ? -2047 : (iy > 2047 ? 2047 : iy);
                float ux = static_cast<float>(cx) / 2047.0f;
                float uy = static_cast<float>(cy) / 2047.0f;
                float uz = 1.0f - std::fabs(ux) - std::fabs(uy);
                if (uz < 0.0f)
                {
                    const float tx = (1.0f - std::fabs(uy)) * (ux >= 0.0f ? 1.0f : -1.0f);
                    const float ty = (1.0f - std::fabs(ux)) * (uy >= 0.0f ? 1.0f : -1.0f);
                    ux = tx;
                    uy = ty;
                }
                const float ul = std::sqrt(ux * ux + uy * uy + uz * uz);
                const float inv_ul = (ul > 1e-12f) ? (1.0f / ul) : 1.0f;
                ux *= inv_ul; uy *= inv_ul; uz *= inv_ul;
                const float ex = ndx - ux, ey = ndy - uy, ez = ndz - uz;
                const float d2 = ex * ex + ey * ey + ez * ez;
                if (d2 < best_d2)
                {
                    best_d2 = d2;
                    best_qx = cx;
                    best_qy = cy;
                }
            }
        }
        float w = (std::isfinite(weight01) ? weight01 : 0.0f);
        if (w < 0.0f) w = 0.0f;
        if (w > 1.0f) w = 1.0f;
        const uint32_t wu8 = static_cast<uint32_t>(std::floor(w * 255.0f + 0.5f)) & 0xFFu;
        return (static_cast<uint32_t>(best_qx) & 0xFFFu)
             | ((static_cast<uint32_t>(best_qy) & 0xFFFu) << 12)
             | (wu8 << 24);
    }

    static inline void unpack_oct24_weight(uint32_t w0_in, float& dx, float& dy, float& dz, float& weight01) noexcept
    {
        const int32_t ix = static_cast<int32_t>(w0_in << 20) >> 20;
        const int32_t iy = static_cast<int32_t>((w0_in >> 12) << 20) >> 20;
        float ox = static_cast<float>(ix) / 2047.0f;
        float oy = static_cast<float>(iy) / 2047.0f;
        if (ox < -1.0f) ox = -1.0f;
        if (ox > 1.0f) ox = 1.0f;
        if (oy < -1.0f) oy = -1.0f;
        if (oy > 1.0f) oy = 1.0f;
        float z = 1.0f - std::fabs(ox) - std::fabs(oy);
        if (z < 0.0f)
        {
            const float tx = (1.0f - std::fabs(oy)) * (ox >= 0.0f ? 1.0f : -1.0f);
            const float ty = (1.0f - std::fabs(ox)) * (oy >= 0.0f ? 1.0f : -1.0f);
            ox = tx;
            oy = ty;
        }
        const float len = std::sqrt(ox * ox + oy * oy + z * z);
        if (len > 1e-12f)
        {
            dx = ox / len; dy = oy / len; dz = z / len;
        }
        else
        {
            dx = 0.0f; dy = 1.0f; dz = 0.0f;
        }
        weight01 = static_cast<float>((w0_in >> 24) & 0xFFu) / 255.0f;
    }

    static inline uint32_t q8(float v01) noexcept
    {
        if (!std::isfinite(v01) || v01 <= 0.0f) return 0u;
        if (v01 >= 1.0f) return 255u;
        return static_cast<uint32_t>(std::floor(v01 * 255.0f + 0.5f));
    }

    static inline HeroLightRig16 pack(float dx, float dy, float dz, float weight01,
                                      float tint_r, float tint_g, float tint_b,
                                      float sss01 = 0.35f, float warm_rim01 = 0.5f, float cool_rim01 = 0.25f,
                                      float rim_tint_r01 = 1.0f, float rim_tint_g01 = 0.85f,
                                      float yaw_clamp_deg = 45.0f, float angel01 = 0.2f,
                                      float bangs_shadow01 = 0.4f, float catchlight01 = 0.8f,
                                      bool active = true) noexcept
    {
        HeroLightRig16 rig{};
        rig.w0 = pack_oct24_weight(dx, dy, dz, weight01);
        rig.w1 = pack_rgb9e5(tint_r, tint_g, tint_b);
        auto q4 = [](float v) noexcept -> uint32_t {
            if (!std::isfinite(v) || v <= 0.0f) return 0u;
            if (v >= 1.0f) return 15u;
            return static_cast<uint32_t>(std::floor(v * 15.0f + 0.5f));
        };
        rig.w2 = q8(sss01) | (q8(warm_rim01) << 8) | (q8(cool_rim01) << 16)
               | (q4(rim_tint_r01) << 24) | (q4(rim_tint_g01) << 28);
        const float yaw_norm = std::isfinite(yaw_clamp_deg) ? (yaw_clamp_deg / 90.0f) : 0.5f;
        float cl = std::isfinite(catchlight01) ? catchlight01 : 0.0f;
        if (cl < 0.0f) cl = 0.0f;
        if (cl > 1.0f) cl = 1.0f;
        const uint32_t cl7 = static_cast<uint32_t>(std::floor(cl * 127.0f + 0.5f)) & 0x7Fu;
        rig.w3 = q8(yaw_norm) | (q8(angel01) << 8) | (q8(bangs_shadow01) << 16)
               | (cl7 << 24) | (active ? (1u << 31) : 0u);
        return rig;
    }

    inline bool is_active() const noexcept { return (w3 >> 31) != 0u; }
};
static_assert(sizeof(HeroLightRig16) == 16 && alignof(HeroLightRig16) == 16, "HeroLightRig16 ABI mismatch");

// ST8 Photosensitivity / Strobe Guard — Strictly One-Way Tightening!
// Scripts may tighten constraints (e.g. enable strict mode), NEVER loosen a latched user setting.
struct St8StrobeGuard
{
    bool     strict_latched      = false;
    uint32_t max_flashes_per_sec = 3;
    uint32_t flashes_in_window   = 0;
    float    max_luma_delta      = 0.20f;
    float    max_light_intensity = 100.0f;
    bool     strobe_clamped      = false;
    uint32_t clamp_events        = 0;

    void reset_for_vm() noexcept
    {
        strict_latched = false;
        max_flashes_per_sec = 3;
        flashes_in_window = 0;
        max_luma_delta = 0.20f;
        max_light_intensity = 100.0f;
        strobe_clamped = false;
        clamp_events = 0;
    }

    // One-way tightening: once strict_latched is true, set_strict(false) is ignored.
    // Returns true if the requested mode is in effect, false if a loosening attempt was blocked.
    bool set_strict(bool strict) noexcept
    {
        if (strict)
        {
            strict_latched = true;
            max_flashes_per_sec = 1;
            max_luma_delta = 0.05f;
            max_light_intensity = 12.0f;
            return true;
        }
        return !strict_latched;
    }

    // Tightening-only threshold setter: values looser than current ceiling are clamped to current ceiling.
    void tighten_limits(uint32_t flashes_per_sec, float luma_delta, float light_intensity) noexcept
    {
        if (flashes_per_sec > 0 && flashes_per_sec < max_flashes_per_sec)
            max_flashes_per_sec = flashes_per_sec;
        if (std::isfinite(luma_delta) && luma_delta > 0.0f && luma_delta < max_luma_delta)
            max_luma_delta = luma_delta;
        if (std::isfinite(light_intensity) && light_intensity > 0.0f && light_intensity < max_light_intensity)
            max_light_intensity = light_intensity;
    }

    inline float clamp_light_intensity(float v) noexcept
    {
        if (!std::isfinite(v) || v < 0.0f)
        {
            strobe_clamped = true;
            ++clamp_events;
            return 0.0f;
        }
        if (v > max_light_intensity)
        {
            strobe_clamped = true;
            ++clamp_events;
            return max_light_intensity;
        }
        return v;
    }

    inline bool trigger_flash(float requested_luma_delta, float& applied_delta_out) noexcept
    {
        if (!std::isfinite(requested_luma_delta) || requested_luma_delta < 0.0f)
            requested_luma_delta = 0.0f;
        if (flashes_in_window >= max_flashes_per_sec)
        {
            strobe_clamped = true;
            ++clamp_events;
            applied_delta_out = 0.0f;
            return false;
        }
        ++flashes_in_window;
        if (requested_luma_delta > max_luma_delta)
        {
            strobe_clamped = true;
            ++clamp_events;
            applied_delta_out = max_luma_delta;
            return false;
        }
        applied_delta_out = requested_luma_delta;
        return true;
    }

    inline uint32_t budget_remaining() const noexcept
    {
        return max_flashes_per_sec > flashes_in_window ? (max_flashes_per_sec - flashes_in_window) : 0u;
    }
};

// MaterialParamBlock128 scalar clamping (exact D17:114 / MaterialParam 0..=27 indices):
//   0..3: BASE_COLOR_RGBA, 4..6: EMISSIVE_RGB (HDR), 7: ALPHA_CUTOFF, 8: METALLIC,
//   9: ROUGHNESS (>= 0.045), 10: NORMAL_SCALE, 11: AO_STRENGTH, 12: DIELECTRIC_F0,
//   13: CLEARCOAT or HAIR SHIFT ([-1, 1]), 14: CLEARCOAT_ROUGH (>= 0.045), 15: ANISOTROPY, 16..17: ANISO_COS/SIN,
//   18: SSS_WRAP, 19: CEL_STEP, 20..22: TINT_RGB (shared by SSS, cel rim and hair), 23: RIM_INTENSITY ([0, 4]),
//   24: TRANSMISSION, 25: THICKNESS, 26: UV_SCALE_DISSOLVE, 27: CEL_RAMP_ROW.
inline float clamp_material_param_f32(uint8_t param_id, float val) noexcept
{
    if (!std::isfinite(val))
        return (param_id == 9 || param_id == 14) ? 0.045f : 0.0f;
    // Roughness (9) and ClearcoatRoughness (14) MUST stay in [0.045, 1.0] (GGX singularity floor).
    if (param_id == 9 || param_id == 14)
        return val < 0.045f ? 0.045f : (val > 1.0f ? 1.0f : val);
    // HDR emissive (4..6) and thickness (25): [0.0, 65408.0]
    if ((param_id >= 4 && param_id <= 6) || param_id == 25)
        return val < 0.0f ? 0.0f : (val > 65408.0f ? 65408.0f : val);
    // Normal scale (10): [0.0, 2.0]; rim intensity (23): [0.0, 4.0]
    if (param_id == 10)
        return val < 0.0f ? 0.0f : (val > 2.0f ? 2.0f : val);
    if (param_id == 23)
        return val < 0.0f ? 0.0f : (val > 4.0f ? 4.0f : val);
    // Cel ramp row (27): 0..15, the 16 rows of the ramp texture
    if (param_id == 27)
        return val < 0.0f ? 0.0f : (val > 15.0f ? 15.0f : val);
    // Hair shift stored in the clearcoat slot (13) and anisotropy direction cosine/sine (16..17): [-1.0, 1.0]
    if (param_id == 13 || param_id == 16 || param_id == 17)
        return val < -1.0f ? -1.0f : (val > 1.0f ? 1.0f : val);
    // Standard normalized scalar channels: [0.0, 1.0]
    return val < 0.0f ? 0.0f : (val > 1.0f ? 1.0f : val);
}

// Live-light slots with generations. `cluster_stats` is the one source of the five numbers of
// Stage.light.cluster_stats and cluster_stats_fast, for the fastcall and for the C functions.
struct LightSlotPool
{
    static constexpr uint32_t kCap = 512;
    static constexpr uint32_t kShadowTilesCap = 64;
    uint32_t gen[kCap]{};
    uint8_t  alive[kCap]{};
    uint32_t active = 0;
    uint32_t refused = 0;

    void clear() noexcept
    {
        std::memset(gen, 0, sizeof(gen));
        std::memset(alive, 0, sizeof(alive));
        active = 0;
        refused = 0;
    }
    // Takes the lowest free slot. A light above the cap is refused and counted.
    bool spawn(uint64_t& h64) noexcept
    {
        h64 = 0;
        for (uint32_t i = 0; i < kCap; ++i)
        {
            if (alive[i])
                continue;
            alive[i] = 1u;
            gen[i] = (gen[i] + 1u) & 0x00FFFFFFu;
            if (gen[i] == 0u)
                gen[i] = 1u;
            ++active;
            h64 = pack_handle64(i, gen[i], KIND_STAGE_LIGHT);
            return true;
        }
        ++refused;
        return false;
    }
    bool is_live(uint64_t h64) const noexcept
    {
        const uint32_t i = handle64_index(h64);
        return handle64_kind(h64) == KIND_STAGE_LIGHT && i < kCap && alive[i] && gen[i] == handle64_gen(h64);
    }
    // Only a live light handle frees a slot; every other handle leaves the counter alone.
    bool remove(uint64_t h64) noexcept
    {
        if (!is_live(h64))
            return false;
        alive[handle64_index(h64)] = 0u;
        --active;
        return true;
    }
    // active_lights, tier_cap, shadow_tiles_used, shadow_tiles_cap, refused_count (IDL order).
    void cluster_stats(uint32_t out[5]) const noexcept
    {
        out[0] = active;
        out[1] = kCap;
        out[2] = 0u; // this host allocates no shadow tiles
        out[3] = kShadowTilesCap;
        out[4] = refused;
    }
};

// ST8 state a script can change. `strobe_clamped` and `clamp_events` are reports about refused
// requests, like `cmds_rejected`, so they stay out: a refused call must leave a digest unchanged.
template<class Mix>
inline void mix_st8_state(Mix&& mix, const St8StrobeGuard& g) noexcept
{
    const uint8_t strict = g.strict_latched ? 1u : 0u;
    mix(&strict, sizeof(strict));
    mix(&g.max_flashes_per_sec, sizeof(g.max_flashes_per_sec));
    mix(&g.flashes_in_window, sizeof(g.flashes_in_window));
    mix(&g.max_luma_delta, sizeof(g.max_luma_delta));
    mix(&g.max_light_intensity, sizeof(g.max_light_intensity));
}

// StageRenderCmdRing: zero-alloc Stage v5.2 render command drain & deterministic state table.
struct alignas(64) StageRenderCmdRing
{
    // Canonical Stage v5.2 wire IDs for heterogeneous RenderCmd16 batching (matching luau_api_idl.toml)
    static constexpr uint16_t kWireMatSetScalar = 0x8E02u;
    static constexpr uint16_t kWireLightUpdate  = 0x9408u;
    static constexpr uint16_t kWireMeshSetVis   = 0x9605u;
    static constexpr uint16_t kWireMeshSetLod   = 0x9607u;
    static constexpr uint16_t kWireRenderBatch  = 0x870Fu;

    // Grant bit masks matching the Stage domains of luau_api_idl.toml (32 + domain bit)
    static constexpr uint64_t kGrantStageRender   = 1ULL << (32 + 7);
    static constexpr uint64_t kGrantStageMaterial = 1ULL << (32 + 14);
    static constexpr uint64_t kGrantStageLight    = 1ULL << (32 + 20);
    static constexpr uint64_t kGrantStagePost     = 1ULL << (32 + 21);
    static constexpr uint64_t kGrantStageMesh     = 1ULL << (32 + 22);
    static constexpr uint64_t kGrantStageDecal    = 1ULL << (32 + 23);

    static constexpr uint32_t kHostMagic = 0x53524352u; // "SRCR"
    uint32_t host_magic     = kHostMagic;
    uint32_t host_magic_pad = 0;

    uint64_t grant_mask     = ~0ULL;
    uint64_t fastcall_hits  = 0;
    uint64_t batch_calls    = 0;
    uint64_t single_calls   = 0;
    uint64_t cmds_processed = 0;
    uint64_t cmds_rejected  = 0;

    St8StrobeGuard st8{};
    HeroLightRig16 hero_rig{};
    uint32_t tonemap_mode = 0;
    float    exposure_ev  = 0.0f;
    uint32_t decal_count  = 0;
    uint32_t instance_count = 0;

    // Material instances have their own slots 0..255 with 28 parameters each. Mesh sections are a
    // separate key; they are never added to the material slot.
    static constexpr uint32_t kMaterialSlots  = 256;
    static constexpr uint32_t kMaterialParams = 28;
    static constexpr float    kWetFilmRoughness = 0.15f; // M6 wet-film roughness
    alignas(64) float   mat_params[kMaterialSlots][kMaterialParams]{};
    float    mat_base_roughness[kMaterialSlots]{}; // last roughness written, before the wet film
    float    mat_wetness[kMaterialSlots]{};
    uint32_t mat_gen[kMaterialSlots]{};
    uint8_t  mat_alive[kMaterialSlots]{};
    LightSlotPool lights{};
    alignas(64) float   light_intensity[LightSlotPool::kCap]{};
    alignas(64) float   light_radius[LightSlotPool::kCap]{};
    alignas(64) float   mesh_lod_bias[128]{};
    alignas(64) uint8_t mesh_visible[128]{};

    void clear_state() noexcept
    {
        fastcall_hits = 0;
        batch_calls = 0;
        single_calls = 0;
        cmds_processed = 0;
        cmds_rejected = 0;
        grant_mask = ~0ULL;
        st8.reset_for_vm();
        hero_rig = HeroLightRig16{};
        tonemap_mode = 0;
        exposure_ev = 0.0f;
        decal_count = 0;
        instance_count = 0;
        std::memset(mat_params, 0, sizeof(mat_params));
        std::memset(mat_base_roughness, 0, sizeof(mat_base_roughness));
        std::memset(mat_wetness, 0, sizeof(mat_wetness));
        std::memset(mat_gen, 0, sizeof(mat_gen));
        std::memset(mat_alive, 0, sizeof(mat_alive));
        lights.clear();
        std::memset(light_intensity, 0, sizeof(light_intensity));
        std::memset(light_radius, 0, sizeof(light_radius));
        std::memset(mesh_lod_bias, 0, sizeof(mesh_lod_bias));
        std::memset(mesh_visible, 0, sizeof(mesh_visible));
    }

    // Takes the lowest free material slot; false when all 256 are in use.
    bool alloc_material(uint64_t& h64) noexcept
    {
        h64 = 0;
        for (uint32_t s = 0; s < kMaterialSlots; ++s)
        {
            if (mat_alive[s])
                continue;
            mat_alive[s] = 1u;
            mat_gen[s] = (mat_gen[s] + 1u) & 0x00FFFFFFu;
            if (mat_gen[s] == 0u)
                mat_gen[s] = 1u;
            for (uint32_t p = 0; p < kMaterialParams; ++p)
                mat_params[s][p] = clamp_material_param_f32(static_cast<uint8_t>(p), 0.0f);
            mat_base_roughness[s] = mat_params[s][9];
            mat_wetness[s] = 0.0f;
            h64 = pack_handle64(s, mat_gen[s], KIND_STAGE_MATERIAL_INST);
            return true;
        }
        return false;
    }
    bool material_slot_live(uint32_t slot) const noexcept
    {
        return slot < kMaterialSlots && mat_alive[slot] != 0u;
    }
    bool material_live(uint64_t h64) const noexcept
    {
        const uint32_t s = handle64_index(h64);
        return handle64_kind(h64) == KIND_STAGE_MATERIAL_INST && material_slot_live(s) && mat_gen[s] == handle64_gen(h64);
    }
    bool free_material(uint64_t h64) noexcept
    {
        if (!material_live(h64))
            return false;
        mat_alive[handle64_index(h64)] = 0u;
        return true;
    }

    // Writes one parameter of a live slot. False (and one rejection) for an unknown parameter or an
    // unallocated slot: nothing is masked, so no other material can be hit.
    inline bool apply_mat_scalar(uint32_t slot, uint8_t param_id, float val) noexcept
    {
        if (param_id >= kMaterialParams || !material_slot_live(slot))
        {
            ++cmds_rejected;
            return false;
        }
        const float v = clamp_material_param_f32(param_id, val);
        if (param_id == 9u)
        {
            mat_base_roughness[slot] = v;
            refresh_wet_roughness(slot);
        }
        else
            mat_params[slot][param_id] = v;
        ++cmds_processed;
        return true;
    }

    // Wet film: roughness = base + (min(base, 0.15) - base) * wetness. Wetness 0 gives the base back exactly.
    inline bool apply_mat_wetness(uint32_t slot, float wetness) noexcept
    {
        if (!material_slot_live(slot))
        {
            ++cmds_rejected;
            return false;
        }
        mat_wetness[slot] = std::isfinite(wetness) ? (wetness < 0.0f ? 0.0f : (wetness > 1.0f ? 1.0f : wetness)) : 0.0f;
        refresh_wet_roughness(slot);
        ++cmds_processed;
        return true;
    }
    inline void refresh_wet_roughness(uint32_t slot) noexcept
    {
        const float base = mat_base_roughness[slot];
        const float wet = base < kWetFilmRoughness ? base : kWetFilmRoughness;
        mat_params[slot][9] = base + (wet - base) * mat_wetness[slot];
    }
    void cluster_stats(uint32_t out[5]) const noexcept { lights.cluster_stats(out); }

    inline void apply_light_update(uint32_t slot, float intensity, float radius_m) noexcept
    {
        const uint32_t idx = slot & (LightSlotPool::kCap - 1u);
        light_intensity[idx] = st8.clamp_light_intensity(intensity);
        float r = std::isfinite(radius_m) ? radius_m : 0.1f;
        if (r < 0.05f) r = 0.05f;
        if (r > 512.0f) r = 512.0f;
        light_radius[idx] = r;
        ++cmds_processed;
    }

    // Why a LightCmd32 batch is refused, or null: every record names a live light by its slot and holds a finite
    // position, a radius above 0, an intensity of 0 or more, a kind of 0..2 and no undefined flag. Nothing is written.
    inline const char* light_cmds_error(const uint8_t* raw, uint32_t count) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            LightCmd32 c;
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            const float intensity = decode_f16(c.intensity_f16);
            if (c.stable_source_id >= LightSlotPool::kCap || !lights.alive[c.stable_source_id] ||
                !std::isfinite(c.pos_x) || !std::isfinite(c.pos_y) || !std::isfinite(c.pos_z) ||
                !std::isfinite(c.radius_m) || c.radius_m <= 0.0f || !std::isfinite(intensity) || intensity < 0.0f ||
                c.light_kind > 2u || (c.flags & ~7u) != 0u)
                return "invalid_arg";
        }
        return nullptr;
    }

    inline void apply_mesh_lod_vis(uint32_t slot, float lod_bias, float visible_f) noexcept
    {
        const uint32_t idx = slot & 127u;
        float lb = std::isfinite(lod_bias) ? lod_bias : 0.0f;
        if (lb < -2.0f) lb = -2.0f;
        if (lb > 2.0f) lb = 2.0f;
        mesh_lod_bias[idx] = lb;
        mesh_visible[idx] = (visible_f >= 0.5f) ? 1u : 0u;
        ++cmds_processed;
    }

    // Read-only check of a whole RenderCmd16 batch, done before drain_render_batch_bytes. Each record needs
    // the grant of its own domain. Null when all of it may be applied, else the error; nothing is written.
    inline const char* validate_render_batch(const uint8_t* raw, uint32_t count, uint64_t grants) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            RenderCmd16 c;
            std::memcpy(&c, raw + static_cast<size_t>(i) * sizeof(RenderCmd16), sizeof(RenderCmd16));
            switch (c.wire_cmd_id)
            {
            case kWireMatSetScalar:
                if (!check_grant_branchless(grants, kGrantStageMaterial) || c.sub_arg >= kMaterialParams)
                    return "invalid_arg";
                if (!material_slot_live(c.target_or_a0))
                    return "stale_handle";
                break;
            case kWireLightUpdate:
                if (!check_grant_branchless(grants, kGrantStageLight) || c.target_or_a0 >= LightSlotPool::kCap)
                    return "invalid_arg";
                if (!lights.alive[c.target_or_a0])
                    return "stale_handle";
                break;
            case kWireMeshSetLod:
            case kWireMeshSetVis:
                if (!check_grant_branchless(grants, kGrantStageMesh) || c.target_or_a0 >= 128u)
                    return "invalid_arg";
                break;
            default:
                return "invalid_arg";
            }
        }
        return nullptr;
    }

    // Alignment-safe byte-buffer drain (Luau Buffer::data is 8B-aligned; memcpy compiles to 1 load!).
    inline uint32_t drain_render_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        uint32_t ok = 0;
        for (uint32_t i = 0; i < count; ++i)
        {
            RenderCmd16 c;
            std::memcpy(&c, raw + static_cast<size_t>(i) * sizeof(RenderCmd16), sizeof(RenderCmd16));
            switch (c.wire_cmd_id)
            {
            case kWireMatSetScalar:
                // Range-check all 16 bits before narrowing, so 0x0108 is not taken for parameter 8.
                if (c.sub_arg >= kMaterialParams)
                    ++cmds_rejected;
                else if (apply_mat_scalar(c.target_or_a0, static_cast<uint8_t>(c.sub_arg), c.val0))
                    ++ok;
                break;
            case kWireLightUpdate:
                apply_light_update(c.target_or_a0, c.val0, c.val1);
                ++ok;
                break;
            case kWireMeshSetLod:
                apply_mesh_lod_vis(c.target_or_a0, c.val0, c.val1);
                ++ok;
                break;
            case kWireMeshSetVis:
                mesh_visible[c.target_or_a0 & 127u] = (c.val0 >= 0.5f) ? 1u : 0u;
                ++cmds_processed;
                ++ok;
                break;
            default:
                ++cmds_rejected;
                break;
            }
        }
        return ok;
    }

    // Drain N packed RenderCmd16 records in one contiguous loop (0 allocations!).
    inline uint32_t drain_render_batch(const RenderCmd16* cmds, uint32_t count) noexcept
    {
        return drain_render_batch_bytes(reinterpret_cast<const uint8_t*>(cmds), count);
    }

    // Canonical FNV-1a 64-bit digest of all Stage state a script can change (call and rejection counters
    // are not state), for bit-exact Arm A == Arm B verification.
    inline uint64_t state_digest() const noexcept
    {
        uint64_t h = 14695981039346656037ULL;
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i)
            {
                h ^= b[i];
                h *= 1099511628211ULL;
            }
        };
        mix(mat_params, sizeof(mat_params));
        mix(mat_base_roughness, sizeof(mat_base_roughness));
        mix(mat_wetness, sizeof(mat_wetness));
        mix(mat_gen, sizeof(mat_gen));
        mix(mat_alive, sizeof(mat_alive));
        mix(lights.gen, sizeof(lights.gen));
        mix(lights.alive, sizeof(lights.alive));
        mix(light_intensity, sizeof(light_intensity));
        mix(light_radius, sizeof(light_radius));
        mix(mesh_lod_bias, sizeof(mesh_lod_bias));
        mix(mesh_visible, sizeof(mesh_visible));
        mix(&hero_rig, sizeof(hero_rig));
        mix(&tonemap_mode, sizeof(tonemap_mode));
        mix(&exposure_ev, sizeof(exposure_ev));
        mix(&decal_count, sizeof(decal_count));
        mix(&instance_count, sizeof(instance_count));
        mix_st8_state(mix, st8);
        return h;
    }
};

// ============================================================================
// 3c. SapphireHostApi v5.3 Frozen Physics Binary Wire ABI (#[repr(C, align(16))])
//     & Deterministic 3D AABB-BVH PhysicsBatchHost Kernel (0 FMA, 0 Heap Allocs)
// ============================================================================
struct alignas(16) RayReq32
{
    float    ox, oy, oz;          // [ 0..12) world-relative origin (Meters)
    float    dx, dy, dz;          // [12..24) dir * max_dist (Jolt RRayCast native layout)
    uint64_t layer_mask_u64;      // [24..32) full 64-bit CollisionMask (OBJECT_LAYER_BITS=64)
};
static_assert(sizeof(RayReq32) == 32 && alignof(RayReq32) == 16, "RayReq32 ABI mismatch");
static_assert(offsetof(RayReq32, ox) == 0 && offsetof(RayReq32, dx) == 12 && offsetof(RayReq32, layer_mask_u64) == 24);

struct alignas(16) RayHit32
{
    uint64_t entity;              // [ 0.. 8) Handle64 (0 = miss)
    float    distance_m;          // [ 8..12) meters >= 0.0; -1.0 = miss
    float    nx, ny, nz;          // [12..24) unit surface normal
    uint32_t subshape_id;         // [24..28) Jolt SubShapeID / chunk index
    uint16_t material_id;         // [28..30) cooked PhysicsMaterial ID
    uint16_t hit_flags;           // [30..32) bit0=HIT, bit1=SENSOR, bit2=WATER, bit3=BACKFACE, bit4=START_PEN
};
static_assert(sizeof(RayHit32) == 32 && alignof(RayHit32) == 16, "RayHit32 ABI mismatch");
static_assert(offsetof(RayHit32, entity) == 0 && offsetof(RayHit32, distance_m) == 8 &&
              offsetof(RayHit32, nx) == 12 && offsetof(RayHit32, subshape_id) == 24 &&
              offsetof(RayHit32, material_id) == 28 && offsetof(RayHit32, hit_flags) == 30);

struct alignas(16) RayReq48
{
    RayReq32 base;                // [ 0..32)
    uint64_t ignore_entity;       // [32..40) Handle64 (0 = none)
    uint32_t query_flags;         // [40..44) bit0=HIT_TRIGGERS, bit1=BACKFACE, bit2=HIT_WATER, bit3=IGNORE_SENSORS
    uint32_t reserved;            // [44..48) must be 0
};
static_assert(sizeof(RayReq48) == 48 && alignof(RayReq48) == 16, "RayReq48 ABI mismatch");
static_assert(offsetof(RayReq48, ignore_entity) == 32 && offsetof(RayReq48, query_flags) == 40);

struct alignas(16) RayHit48
{
    RayHit32 base;                // [ 0..32)
    float    hx, hy, hz;          // [32..44) world-relative contact position
    uint16_t layer_id;            // [44..46) 0..63 CollisionLayer ordinal
    uint16_t reserved;            // [46..48) 0
};
static_assert(sizeof(RayHit48) == 48 && alignof(RayHit48) == 16, "RayHit48 ABI mismatch");
static_assert(offsetof(RayHit48, hx) == 32 && offsetof(RayHit48, layer_id) == 44);

struct alignas(16) SweepReq48
{
    float    ox, oy, oz;          // [ 0..12) shape center at t=0
    float    dx, dy, dz;          // [12..24) sweep displacement vector
    float    dim_x, dim_y, dim_z; // [24..36) sphere:{r,0,0}, box:{hx,hy,hz}, capsule:{r,half_h,0}
    uint32_t layer_mask_lo;       // [36..40) low 32 bits of 64-bit CollisionMask (little-endian)
    uint32_t layer_mask_hi;       // [40..44) high 32 bits of 64-bit CollisionMask
    uint16_t shape_kind;          // [44..46) 0=sphere, 1=box, 2=capsule, 3=cylinder
    uint16_t query_flags;         // [46..48) bit0=HIT_TRIGGERS, bit1=BACKFACE, bit2=HIT_WATER
    inline uint64_t layer_mask() const noexcept
    {
        return uint64_t(layer_mask_lo) | (uint64_t(layer_mask_hi) << 32);
    }
    inline void set_layer_mask(uint64_t m) noexcept
    {
        layer_mask_lo = uint32_t(m & 0xFFFFFFFFu);
        layer_mask_hi = uint32_t(m >> 32);
    }
};
static_assert(sizeof(SweepReq48) == 48 && alignof(SweepReq48) == 16, "SweepReq48 ABI mismatch");
static_assert(offsetof(SweepReq48, dim_x) == 24 && offsetof(SweepReq48, layer_mask_lo) == 36 &&
              offsetof(SweepReq48, shape_kind) == 44 && offsetof(SweepReq48, query_flags) == 46);

struct alignas(16) SweepHit48
{
    uint64_t entity;              // [ 0.. 8) Handle64 (0 = miss)
    float    cx, cy, cz;          // [ 8..20) contact_point
    float    nx, ny, nz;          // [20..32) contact_normal
    float    fraction;            // [32..36) 0.0..=1.0; -1.0 = miss
    float    penetration_m;       // [36..40) >0 if initially overlapping
    uint32_t subshape_id;         // [40..44)
    uint16_t material_id;         // [44..46)
    uint16_t hit_flags;           // [46..48)
};
static_assert(sizeof(SweepHit48) == 48 && alignof(SweepHit48) == 16, "SweepHit48 ABI mismatch");
static_assert(offsetof(SweepHit48, cx) == 8 && offsetof(SweepHit48, nx) == 20 &&
              offsetof(SweepHit48, fraction) == 32 && offsetof(SweepHit48, hit_flags) == 46);

enum PhysCmdOp : uint16_t
{
    PHYS_CMD_IMPULSE            = 1,
    PHYS_CMD_APPLY_FORCE        = 2,
    PHYS_CMD_TORQUE             = 3,
    PHYS_CMD_SET_VEL            = 4,
    PHYS_CMD_SET_ANG_VEL        = 5,
    PHYS_CMD_IMPULSE_AT_PT_HDR  = 6,
    PHYS_CMD_MOVE_KINEMATIC_POS = 7,
    PHYS_CMD_MOVE_KINEMATIC_ROT = 8,
    PHYS_CMD_WAKE               = 9,
    PHYS_CMD_SLEEP              = 10,
    PHYS_CMD_SET_GRAVITY_FACTOR = 11,
    PHYS_CMD_SET_DAMPING        = 12,
    PHYS_CMD_SET_LAYER_MASK_LO  = 13,
    PHYS_CMD_SET_JOINT_MOTOR    = 14,
    PHYS_CMD_SET_ACTUATOR       = 15,
    PHYS_CMD_CHAR_MOVE_WISH     = 16,
    PHYS_CMD_CHAR_JUMP          = 17,
    PHYS_CMD_CHAR_IMPULSE       = 18,
    PHYS_CMD_VEHICLE_CONTROLS   = 19,
    PHYS_CMD_DESTRUCTIBLE_DAMAGE= 20,
    // Second record of op 6: v0 is the world-space point. Valid only directly after an op 6 record.
    PHYS_CMD_IMPULSE_AT_PT_POINT = 0x8006,
};
// Operands of the ops that store a value (v0 = vx, vy, vz):
//    8 MOVE_KINEMATIC_ROT: v0 and s0 = quaternion x, y, z, w
//   12 SET_DAMPING:        v0.x = linear, v0.y = angular (values below 0 store 0)
//   13 SET_LAYER_MASK_LO:  aux_u32 = bits 0..31 of the collision mask; bits 32..63 keep their value
//                          (Physics.set_collision_filter sets all 64)
//   14 SET_JOINT_MOTOR:    aux_u32 = joint axis, v0 = target velocity, s0 = force or torque limit
//   15 SET_ACTUATOR:       aux_u32 = actuator index, s0 = power

struct alignas(16) PhysCmd32
{
    uint16_t op;                  // [ 0.. 2) PhysCmdOp 1..20, or 0x8006 after op 6
    uint16_t flags;               // [ 2.. 4) bit0=WAKE_BODY, bit1=LOCAL_SPACE, bit2=ADDITIVE
    uint32_t aux_u32;             // [ 4.. 8) subshape/joint_axis/layer_id/seat_id/ticks
    uint64_t target;              // [ 8..16) Handle64
    float    vx, vy, vz;          // [16..28) impulse/force/torque/vel/pos/wish_vel
    float    s0;                  // [28..32) scalar param
};
static_assert(sizeof(PhysCmd32) == 32 && alignof(PhysCmd32) == 16, "PhysCmd32 ABI mismatch");
static_assert(offsetof(PhysCmd32, op) == 0 && offsetof(PhysCmd32, flags) == 2 &&
              offsetof(PhysCmd32, aux_u32) == 4 && offsetof(PhysCmd32, target) == 8 &&
              offsetof(PhysCmd32, vx) == 16 && offsetof(PhysCmd32, s0) == 28);

struct alignas(16) BodyState48
{
    uint64_t entity;              // [ 0.. 8) Handle64
    float    px, py, pz;          // [ 8..20) world-relative position (Meters)
    float    vx, vy, vz;          // [20..32) linear velocity (m/s)
    float    wx, wy, wz;          // [32..44) angular velocity (rad/s)
    uint16_t flags;               // [44..46) bit0=VALID, bit1=AWAKE, bit2=DYNAMIC, bit3=KINEMATIC, bit4=CCD...
    uint16_t layer_id;            // [46..48) 0..63 CollisionLayer ordinal
};
static_assert(sizeof(BodyState48) == 48 && alignof(BodyState48) == 16, "BodyState48 ABI mismatch");
static_assert(offsetof(BodyState48, px) == 8 && offsetof(BodyState48, vx) == 20 &&
              offsetof(BodyState48, wx) == 32 && offsetof(BodyState48, flags) == 44 &&
              offsetof(BodyState48, layer_id) == 46);

struct alignas(16) WheelContact32
{
    float    cx, cy, cz;          // [ 0..12) world-relative hit point
    float    compression;         // [12..16) 0.0=extended .. 1.0=bump-stop
    float    normal_load_n;       // [16..20) tire vertical load in Newtons
    float    long_slip;           // [20..24) longitudinal slip ratio
    float    lat_slip_rad;        // [24..28) lateral slip angle (rad)
    uint16_t surface_mat_id;      // [28..30) cooked PhysicsMaterial ID
    uint16_t wheel_flags;         // [30..32) bit0=IN_CONTACT, bit1=SKIDDING, bit2=IN_WATER, bit3=AIRBORNE, bit4=HANDBRAKE
};
static_assert(sizeof(WheelContact32) == 32 && alignof(WheelContact32) == 16, "WheelContact32 ABI mismatch");
static_assert(offsetof(WheelContact32, compression) == 12 && offsetof(WheelContact32, normal_load_n) == 16 &&
              offsetof(WheelContact32, long_slip) == 20 && offsetof(WheelContact32, lat_slip_rad) == 24 &&
              offsetof(WheelContact32, surface_mat_id) == 28 && offsetof(WheelContact32, wheel_flags) == 30);

struct alignas(16) ContactEvent48
{
    uint64_t body_a;              // [ 0.. 8) Handle64
    uint64_t body_b;              // [ 8..16) Handle64
    float    cx, cy, cz;          // [16..28) contact_pos
    float    impulse_ns;          // [28..32) normal impulse magnitude (N*s)
    float    nx, ny, nz;          // [32..44) unit normal pointing B -> A
    uint8_t  mat_a;               // [44..45) 8 bits hold every cooked PhysicsMaterial id: at most 256 may be cooked
    uint8_t  mat_b;               // [45..46)
    uint16_t phase_flags;         // [46..48) bits 0..1: 0=ENTER, 1=STAY, 2=EXIT; bit8=SENSOR; bit9=WATER
};
static_assert(sizeof(ContactEvent48) == 48 && alignof(ContactEvent48) == 16, "ContactEvent48 ABI mismatch");
static_assert(offsetof(ContactEvent48, body_b) == 8 && offsetof(ContactEvent48, cx) == 16 &&
              offsetof(ContactEvent48, impulse_ns) == 28 && offsetof(ContactEvent48, nx) == 32 &&
              offsetof(ContactEvent48, mat_a) == 44 && offsetof(ContactEvent48, phase_flags) == 46);

struct alignas(16) EntityXform48
{
    uint64_t target;              // [ 0.. 8) Handle64
    float    px, py, pz;          // [ 8..20)
    float    qx, qy, qz, qw;      // [20..36)
    float    sx, sy, sz;          // [36..48)
};
static_assert(sizeof(EntityXform48) == 48 && alignof(EntityXform48) == 16, "EntityXform48 ABI mismatch");
static_assert(offsetof(EntityXform48, px) == 8 && offsetof(EntityXform48, qx) == 20 && offsetof(EntityXform48, sx) == 36);

struct alignas(16) PhysDebugCmd32
{
    uint16_t prim_op;             // [ 0.. 2) 1=LINE..9=FRUSTUM
    uint16_t flags;               // [ 2.. 4) bit0=DEPTH_TEST, bit1=SOLID, bit2=WIREFRAME
    uint32_t rgba32;              // [ 4.. 8) ColorRgba32
    float    p0x, p0y, p0z;       // [ 8..20)
    float    p1x, p1y, p1z;       // [20..32)
};
static_assert(sizeof(PhysDebugCmd32) == 32 && alignof(PhysDebugCmd32) == 16, "PhysDebugCmd32 ABI mismatch");
static_assert(offsetof(PhysDebugCmd32, rgba32) == 4 && offsetof(PhysDebugCmd32, p0x) == 8 && offsetof(PhysDebugCmd32, p1x) == 20);

// Deterministic 3D 4-wide QBVH4 (4x4x4 = 64 leaves x 4 bodies = 256 bodies) +
// 256-body rigidbody & one 16-wheel vehicle host kernel.
// Zero FMA, zero per-tick allocations, bit-exact canonical tie-breaks for luau_runner.cpp & Gate 10.
struct alignas(64) PhysicsBatchHost
{
    static constexpr uint32_t kNumBodies        = 256;
    static constexpr uint32_t kNumVehicles      = 1;
    static constexpr uint32_t kWheelsPerVehicle = 16;
    static constexpr uint32_t kNumWheels        = kNumVehicles * kWheelsPerVehicle; // 16

    struct Body
    {
        float    min_p[3]{};
        float    max_p[3]{};
        float    pos[3]{};
        float    half[3]{};
        float    rot[4] = {0.0f, 0.0f, 0.0f, 1.0f};
        float    lin_vel[3]{};
        float    ang_vel[3]{};
        float    inv_mass = 0.1f;
        float    gravity_factor = 1.0f;
        float    lin_damping = 0.0f;
        float    ang_damping = 0.0f;
        float    motor_vel[3]{};
        float    motor_limit = 0.0f;
        uint32_t motor_axis = 0;
        float    actuator_power = 0.0f;
        uint32_t actuator_index = 0;
        uint64_t layer_bit = 1ULL;
        uint64_t collision_mask = ~0ULL;
        uint64_t handle = 0;
        uint16_t flags = 0;
        uint16_t mat_id = 1;
        uint16_t layer_id = 0;
        uint16_t pad = 0;
    };

    // 4-wide SoA QBVH4 node (128 B = 1 ARM64 / 2 x86-64 cache lines, 0 FMA SIMD slab culling)
    struct alignas(16) QbvhNode4
    {
        alignas(16) float    min_x[4]{};
        alignas(16) float    min_y[4]{};
        alignas(16) float    min_z[4]{};
        alignas(16) float    max_x[4]{};
        alignas(16) float    max_y[4]{};
        alignas(16) float    max_z[4]{};
        uint64_t             layer_union[4]{};

        void reset_bounds() noexcept
        {
            for (int c = 0; c < 4; ++c)
            {
                min_x[c] = min_y[c] = min_z[c] = 1e30f;
                max_x[c] = max_y[c] = max_z[c] = -1e30f;
                layer_union[c] = 0ULL;
            }
        }
        // Child c becomes exactly the union of the four children of `n`.
        inline void set_to_union(uint32_t c, const QbvhNode4& n) noexcept
        {
            min_x[c] = min_y[c] = min_z[c] = 1e30f;
            max_x[c] = max_y[c] = max_z[c] = -1e30f;
            layer_union[c] = 0ULL;
            for (int k = 0; k < 4; ++k)
            {
                const float bmin[3] = {n.min_x[k], n.min_y[k], n.min_z[k]};
                const float bmax[3] = {n.max_x[k], n.max_y[k], n.max_z[k]};
                grow(c, bmin, bmax, n.layer_union[k]);
            }
        }
        inline void grow(uint32_t c, const float bmin[3], const float bmax[3], uint64_t lbits) noexcept
        {
            if (bmin[0] < min_x[c]) min_x[c] = bmin[0];
            if (bmin[1] < min_y[c]) min_y[c] = bmin[1];
            if (bmin[2] < min_z[c]) min_z[c] = bmin[2];
            if (bmax[0] > max_x[c]) max_x[c] = bmax[0];
            if (bmax[1] > max_y[c]) max_y[c] = bmax[1];
            if (bmax[2] > max_z[c]) max_z[c] = bmax[2];
            layer_union[c] |= lbits;
        }
    };

    // First member: a fastcall reads it before it trusts the userdata to be this struct.
    static constexpr uint32_t kHostMagic = 0x53504858u; // "SPHX"
    uint32_t host_magic     = kHostMagic;
    uint32_t host_magic_pad = 0;

    uint64_t grant_mask     = kGrantAll;
    uint64_t fastcall_hits  = 0;
    uint64_t batch_calls    = 0;
    uint64_t single_calls   = 0;
    uint64_t rays_traced    = 0;
    uint64_t cmds_processed = 0;
    uint64_t cmds_rejected  = 0;
    uint64_t wheels_read    = 0;

    Body           bodies[kNumBodies]{};
    QbvhNode4      q_root{};          // Level 0: 4 X-groups (0..3)
    QbvhNode4      q_lvl1[4]{};       // Level 1: 4x4 = 16 Y-subgroups
    QbvhNode4      q_lvl2[16]{};      // Level 2: 16x4 = 64 Z-leaves
    QbvhNode4      q_leaf[64]{};      // Leaves:  64x4 = 256 bodies
    WheelContact32 wheels[kNumWheels]{};
    RayHit32       last_hits[kNumBodies]{};
    ContactEvent48 contacts[16]{};
    uint32_t       contact_count = 0;
    uint32_t       last_hit_count = 0;
    uint32_t       next_joint_id = 1;
    uint32_t       traffic_tier_pins = 0;
    uint32_t       static_bp_epoch = 1;
    // Box that holds every body, for the early rejection in raycast_3d, and whether each body still
    // lies in the grid cell of its leaf, which the same-cell shortcut there needs.
    float          world_min[3] = {0.0f, 0.0f, 0.0f};
    float          world_max[3] = {128.0f, 40.0f, 40.0f};
    bool           bodies_in_cells = true;

    // Platform f64 pose (demonstrates +/-50 km large-world precision for Vehicles.platform_pose_dvec3)
    double platform_pos[3] = {49812.375, 12.5, -49901.125};
    double platform_rot[4] = {0.0, 0.0, 0.0, 1.0};

    void init_scene() noexcept
    {
        grant_mask = kGrantAll;
        fastcall_hits = 0;
        batch_calls = 0;
        single_calls = 0;
        rays_traced = 0;
        cmds_processed = 0;
        cmds_rejected = 0;
        wheels_read = 0;
        last_hit_count = 0;
        next_joint_id = 1;
        traffic_tier_pins = 0;
        static_bp_epoch = 1;
        world_min[0] = world_min[1] = world_min[2] = 0.0f;
        world_max[0] = 128.0f; world_max[1] = 40.0f; world_max[2] = 40.0f;
        bodies_in_cells = true;
        std::memset(last_hits, 0, sizeof(last_hits));

        q_root.reset_bounds();
        for (uint32_t i = 0; i < 4; ++i) q_lvl1[i].reset_bounds();
        for (uint32_t i = 0; i < 16; ++i) q_lvl2[i].reset_bounds();
        for (uint32_t i = 0; i < 64; ++i) q_leaf[i].reset_bounds();

        // 4 X-groups x 4 Y-subgroups x 4 Z-leaves x 4 bodies = 256 bodies in exact QBVH4 hierarchy
        for (uint32_t i = 0; i < kNumBodies; ++i)
        {
            const uint32_t g0 = i >> 6;         // 0..3
            const uint32_t g1 = (i >> 4) & 3u;  // 0..3
            const uint32_t g2 = (i >> 2) & 3u;  // 0..3
            const uint32_t g3 = i & 3u;         // 0..3

            Body& bd = bodies[i];
            bd = Body{};
            const float cx = float(g0) * 32.0f + 4.0f + float(g3) * 2.5f;
            const float cy = float(g1) * 10.0f + 2.0f + float(g3 & 1u) * 1.5f;
            const float cz = float(g2) * 10.0f + 2.0f + float((g3 >> 1) & 1u) * 1.5f;
            const float hx = 0.85f + float(g3) * 0.1f;
            const float hy = 0.80f + float(g2) * 0.08f;
            const float hz = 0.90f;

            bd.pos[0] = cx; bd.pos[1] = cy; bd.pos[2] = cz;
            bd.half[0] = hx; bd.half[1] = hy; bd.half[2] = hz;
            bd.min_p[0] = cx - hx; bd.min_p[1] = cy - hy; bd.min_p[2] = cz - hz;
            bd.max_p[0] = cx + hx; bd.max_p[1] = cy + hy; bd.max_p[2] = cz + hz;
            bd.lin_vel[0] = 0.0f; bd.lin_vel[1] = 0.0f; bd.lin_vel[2] = 0.0f;
            bd.ang_vel[0] = 0.0f; bd.ang_vel[1] = 0.0f; bd.ang_vel[2] = 0.0f;
            bd.inv_mass = (i >= 96u && i < 128u) ? 0.0f : (1.0f / (8.0f + float(i & 15u) * 2.0f));
            bd.gravity_factor = 1.0f;
            bd.layer_id = uint16_t(i & 7u);
            bd.layer_bit = 1ULL << bd.layer_id;
            bd.handle = pack_handle64(i, 1u, KIND_RIGID_BODY);
            bd.mat_id = uint16_t(1u + (i & 15u));
            bd.flags = (i >= 96u && i < 128u) ? uint16_t(0x008Bu) : uint16_t(0x0087u);

            const uint32_t leaf_idx = (g0 << 4) | (g1 << 2) | g2;
            const uint32_t lvl2_idx = (g0 << 2) | g1;
            q_leaf[leaf_idx].grow(g3, bd.min_p, bd.max_p, bd.layer_bit);
            q_lvl2[lvl2_idx].grow(g2, bd.min_p, bd.max_p, bd.layer_bit);
            q_lvl1[g0].grow(g1, bd.min_p, bd.max_p, bd.layer_bit);
            q_root.grow(g0, bd.min_p, bd.max_p, bd.layer_bit);
        }

        // One heavy vehicle: 8 axles x 2 wheels of deterministic wheel telemetry
        for (uint32_t w = 0; w < kNumWheels; ++w)
        {
            const uint32_t axle = w >> 1;
            const uint32_t side = w & 1u;
            WheelContact32& wc = wheels[w];
            wc.cx = side ? 0.9f : -0.9f;
            wc.cy = 0.0f;
            wc.cz = canon_f32(5.25f - float(axle) * 1.5f);
            wc.compression = canon_f32(0.25f + float(w & 3u) * 0.125f);
            wc.normal_load_n = canon_f32(3400.0f + float(axle) * 55.0f + float(side) * 85.0f);
            wc.long_slip = canon_f32(0.04f + float(w & 3u) * 0.015f);
            wc.lat_slip_rad = canon_f32(0.02f * float(int(w & 3u) - 1));
            wc.surface_mat_id = 2u;
            wc.wheel_flags = uint16_t(0x0001u | (((w & 3u) == 2u) ? 0x0002u : 0u));
        }

        contact_count = 2;
        for (uint32_t c = 0; c < contact_count; ++c)
        {
            ContactEvent48& ce = contacts[c];
            ce.body_a = bodies[c * 2u].handle;
            ce.body_b = bodies[c * 2u + 1u].handle;
            ce.cx = bodies[c * 2u].pos[0];
            ce.cy = bodies[c * 2u].pos[1];
            ce.cz = bodies[c * 2u].pos[2];
            ce.impulse_ns = canon_f32(45.0f + float(c) * 12.5f);
            ce.nx = 0.0f; ce.ny = 1.0f; ce.nz = 0.0f;
            ce.mat_a = 1u; ce.mat_b = 2u;
            ce.phase_flags = 0u; // ENTER
        }
    }

    static inline bool slab_aabb_intersect(const float o[3], const float inv_d[3],
                                           const bool has_axis[3],
                                           const float bmin[3], const float bmax[3],
                                           float t_max_limit, float& t_out,
                                           int& axis_out, float& sign_out) noexcept
    {
        float tmin = 0.0f;
        float tmax = t_max_limit;
        int hit_axis = 0;
        float hit_sign = -1.0f;
        for (int a = 0; a < 3; ++a)
        {
            if (!has_axis[a])
            {
                if (o[a] < bmin[a] || o[a] > bmax[a])
                    return false;
            }
            else
            {
                const float inv = inv_d[a];
                float t0 = (bmin[a] - o[a]) * inv;
                float t1 = (bmax[a] - o[a]) * inv;
                float s = -1.0f;
                if (t0 > t1)
                {
                    const float tmp = t0;
                    t0 = t1;
                    t1 = tmp;
                    s = 1.0f;
                }
                if (t0 > tmin)
                {
                    tmin = t0;
                    hit_axis = a;
                    hit_sign = s;
                }
                if (t1 < tmax)
                    tmax = t1;
                if (tmin > tmax)
                    return false;
            }
        }
        t_out = tmin;
        axis_out = hit_axis;
        sign_out = hit_sign;
        return true;
    }

    static inline uint32_t qbvh_mask4(const QbvhNode4& n, const float o[3], const float inv_d[3],
                                      const bool has_axis[3], float best_t, uint64_t layer_mask) noexcept
    {
        uint32_t lmask = 0;
        if (n.layer_union[0] & layer_mask) lmask |= 1u;
        if (n.layer_union[1] & layer_mask) lmask |= 2u;
        if (n.layer_union[2] & layer_mask) lmask |= 4u;
        if (n.layer_union[3] & layer_mask) lmask |= 8u;
        if (lmask == 0)
            return 0u;

#if defined(__ARM_NEON)
        if (has_axis[0] && has_axis[1] && has_axis[2])
        {
            const float32x4_t vox = vdupq_n_f32(o[0]);
            const float32x4_t voy = vdupq_n_f32(o[1]);
            const float32x4_t voz = vdupq_n_f32(o[2]);
            const float32x4_t vix = vdupq_n_f32(inv_d[0]);
            const float32x4_t viy = vdupq_n_f32(inv_d[1]);
            const float32x4_t viz = vdupq_n_f32(inv_d[2]);
            const float32x4_t tx0 = vmulq_f32(vsubq_f32(vld1q_f32(n.min_x), vox), vix);
            const float32x4_t tx1 = vmulq_f32(vsubq_f32(vld1q_f32(n.max_x), vox), vix);
            const float32x4_t ty0 = vmulq_f32(vsubq_f32(vld1q_f32(n.min_y), voy), viy);
            const float32x4_t ty1 = vmulq_f32(vsubq_f32(vld1q_f32(n.max_y), voy), viy);
            const float32x4_t tz0 = vmulq_f32(vsubq_f32(vld1q_f32(n.min_z), voz), viz);
            const float32x4_t tz1 = vmulq_f32(vsubq_f32(vld1q_f32(n.max_z), voz), viz);
            const float32x4_t tmin = vmaxq_f32(vdupq_n_f32(0.0f), vmaxq_f32(vminq_f32(tx0, tx1), vmaxq_f32(vminq_f32(ty0, ty1), vminq_f32(tz0, tz1))));
            const float32x4_t tmax = vminq_f32(vdupq_n_f32(best_t), vminq_f32(vmaxq_f32(tx0, tx1), vminq_f32(vmaxq_f32(ty0, ty1), vmaxq_f32(tz0, tz1))));
            static constexpr uint32_t kLaneBits[4] = {1u, 2u, 4u, 8u};
            const uint32_t hit = vaddvq_u32(vandq_u32(vcleq_f32(tmin, tmax), vld1q_u32(kLaneBits)));
            return hit & lmask;
        }
#elif defined(__x86_64__) || defined(_M_X64) || defined(__SSE2__)
        if (has_axis[0] && has_axis[1] && has_axis[2])
        {
            const __m128 vox = _mm_set1_ps(o[0]);
            const __m128 voy = _mm_set1_ps(o[1]);
            const __m128 voz = _mm_set1_ps(o[2]);
            const __m128 vix = _mm_set1_ps(inv_d[0]);
            const __m128 viy = _mm_set1_ps(inv_d[1]);
            const __m128 viz = _mm_set1_ps(inv_d[2]);
            const __m128 tx0 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(n.min_x), vox), vix);
            const __m128 tx1 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(n.max_x), vox), vix);
            const __m128 ty0 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(n.min_y), voy), viy);
            const __m128 ty1 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(n.max_y), voy), viy);
            const __m128 tz0 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(n.min_z), voz), viz);
            const __m128 tz1 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(n.max_z), voz), viz);
            const __m128 tmin = _mm_max_ps(_mm_setzero_ps(), _mm_max_ps(_mm_min_ps(tx0, tx1), _mm_max_ps(_mm_min_ps(ty0, ty1), _mm_min_ps(tz0, tz1))));
            const __m128 tmax = _mm_min_ps(_mm_set1_ps(best_t), _mm_min_ps(_mm_max_ps(tx0, tx1), _mm_min_ps(_mm_max_ps(ty0, ty1), _mm_max_ps(tz0, tz1))));
            const uint32_t hit = uint32_t(_mm_movemask_ps(_mm_cmple_ps(tmin, tmax)));
            return hit & lmask;
        }
#endif
        uint32_t hit = 0;
        for (uint32_t c = 0; c < 4; ++c)
        {
            if ((lmask & (1u << c)) == 0) continue;
            const float bmin[3] = {n.min_x[c], n.min_y[c], n.min_z[c]};
            const float bmax[3] = {n.max_x[c], n.max_y[c], n.max_z[c]};
            float t_tmp = 0.0f; int ax = 0; float sg = 0.0f;
            if (slab_aabb_intersect(o, inv_d, has_axis, bmin, bmax, best_t, t_tmp, ax, sg))
                hit |= (1u << c);
        }
        return hit;
    }

    // Deterministic 3D QBVH4 raycast (0 FMA, 4-wide SIMD per level, canonical (distance, slot) tie-break).
    // Shared identically by both scalar (Arm A) and batched (Arm B) calls!
    inline RayHit32 raycast_3d(float ox, float oy, float oz,
                               float dx_len, float dy_len, float dz_len,
                               uint64_t layer_mask) noexcept
    {
        RayHit32 res{};
        res.entity = 0;
        res.distance_m = -1.0f;
        res.nx = 0.0f; res.ny = 0.0f; res.nz = 0.0f;
        res.subshape_id = 0;
        res.material_id = 0;
        res.hit_flags = 0;
        ++rays_traced;

        // Single branchless IEEE-754 finiteness check across all 6 floats (Inf*0 = NaN, NaN+x = NaN)
        if (!((ox * 0.0f + oy * 0.0f + oz * 0.0f + dx_len * 0.0f + dy_len * 0.0f + dz_len * 0.0f) == 0.0f))
            return res;

        const float len_sq = dx_len * dx_len + dy_len * dy_len + dz_len * dz_len;
        if (!(len_sq > 1e-12f) || !std::isfinite(len_sq))
            return res;

        const float o[3] = {ox, oy, oz};
        const float d[3] = {dx_len, dy_len, dz_len};
        const float e[3] = {ox + dx_len, oy + dy_len, oz + dz_len};

        // Fast exact world-AABB rejection (every body lies inside world_min..world_max)
        if ((ox < world_min[0] && e[0] < world_min[0]) || (ox > world_max[0] && e[0] > world_max[0]) ||
            (oy < world_min[1] && e[1] < world_min[1]) || (oy > world_max[1] && e[1] > world_max[1]) ||
            (oz < world_min[2] && e[2] < world_min[2]) || (oz > world_max[2] && e[2] > world_max[2]))
            return res;

        const bool has_axis[3] = {
            std::fabs(d[0]) >= 1e-12f,
            std::fabs(d[1]) >= 1e-12f,
            std::fabs(d[2]) >= 1e-12f,
        };
        const float inv_d[3] = {
            has_axis[0] ? (1.0f / d[0]) : 0.0f,
            has_axis[1] ? (1.0f / d[1]) : 0.0f,
            has_axis[2] ? (1.0f / d[2]) : 0.0f,
        };
        float best_t = 1.000001f;
        uint32_t best_idx = UINT32_MAX;
        int best_axis = 1;
        float best_sign = 1.0f;

        auto test_leaf = [&](uint32_t leaf_idx) noexcept {
            const QbvhNode4& lf = q_leaf[leaf_idx];
#if defined(__ARM_NEON)
            if (has_axis[0] && has_axis[1] && has_axis[2])
            {
                uint32_t lmask = 0;
                if (lf.layer_union[0] & layer_mask) lmask |= 1u;
                if (lf.layer_union[1] & layer_mask) lmask |= 2u;
                if (lf.layer_union[2] & layer_mask) lmask |= 4u;
                if (lf.layer_union[3] & layer_mask) lmask |= 8u;
                if (lmask == 0)
                    return;
                const float32x4_t vox = vdupq_n_f32(o[0]);
                const float32x4_t voy = vdupq_n_f32(o[1]);
                const float32x4_t voz = vdupq_n_f32(o[2]);
                const float32x4_t vix = vdupq_n_f32(inv_d[0]);
                const float32x4_t viy = vdupq_n_f32(inv_d[1]);
                const float32x4_t viz = vdupq_n_f32(inv_d[2]);
                const float32x4_t tx0 = vmulq_f32(vsubq_f32(vld1q_f32(lf.min_x), vox), vix);
                const float32x4_t tx1 = vmulq_f32(vsubq_f32(vld1q_f32(lf.max_x), vox), vix);
                const float32x4_t ty0 = vmulq_f32(vsubq_f32(vld1q_f32(lf.min_y), voy), viy);
                const float32x4_t ty1 = vmulq_f32(vsubq_f32(vld1q_f32(lf.max_y), voy), viy);
                const float32x4_t tz0 = vmulq_f32(vsubq_f32(vld1q_f32(lf.min_z), voz), viz);
                const float32x4_t tz1 = vmulq_f32(vsubq_f32(vld1q_f32(lf.max_z), voz), viz);
                const float32x4_t txl = vminq_f32(tx0, tx1);
                const float32x4_t tyl = vminq_f32(ty0, ty1);
                const float32x4_t tzl = vminq_f32(tz0, tz1);
                const float32x4_t tmin_v = vmaxq_f32(vdupq_n_f32(0.0f), vmaxq_f32(txl, vmaxq_f32(tyl, tzl)));
                const float32x4_t tmax_v = vminq_f32(vdupq_n_f32(best_t), vminq_f32(vmaxq_f32(tx0, tx1), vminq_f32(vmaxq_f32(ty0, ty1), vmaxq_f32(tz0, tz1))));
                static constexpr uint32_t kLaneBits[4] = {1u, 2u, 4u, 8u};
                uint32_t m3 = vaddvq_u32(vandq_u32(vcleq_f32(tmin_v, tmax_v), vld1q_u32(kLaneBits))) & lmask;
                if (m3 == 0)
                    return;
                alignas(16) float t_arr[4], tx_arr[4], ty_arr[4], tz_arr[4];
                vst1q_f32(t_arr, tmin_v);
                vst1q_f32(tx_arr, txl);
                vst1q_f32(ty_arr, tyl);
                vst1q_f32(tz_arr, tzl);
                while (m3)
                {
                    const uint32_t g3 = uint32_t(__builtin_ctz(m3));
                    m3 &= m3 - 1u;
                    const uint32_t idx = (leaf_idx << 2) | g3;
                    const float t_hit = t_arr[g3];
                    if (t_hit <= 1.0f && (t_hit < best_t || (t_hit == best_t && idx < best_idx)))
                    {
                        best_t = t_hit;
                        best_idx = idx;
                        // Exact same axis priority as scalar slab_aabb_intersect (strict > in axis order 0,1,2)
                        int ax = 0;
                        float tm = 0.0f;
                        float sg = -1.0f;
                        if (tx_arr[g3] > tm) { tm = tx_arr[g3]; ax = 0; sg = (inv_d[0] < 0.0f) ? 1.0f : -1.0f; }
                        if (ty_arr[g3] > tm) { tm = ty_arr[g3]; ax = 1; sg = (inv_d[1] < 0.0f) ? 1.0f : -1.0f; }
                        if (tz_arr[g3] > tm) { ax = 2; sg = (inv_d[2] < 0.0f) ? 1.0f : -1.0f; }
                        best_axis = ax;
                        best_sign = sg;
                    }
                }
                return;
            }
#elif defined(__x86_64__) || defined(_M_X64) || defined(__SSE2__)
            if (has_axis[0] && has_axis[1] && has_axis[2])
            {
                uint32_t lmask = 0;
                if (lf.layer_union[0] & layer_mask) lmask |= 1u;
                if (lf.layer_union[1] & layer_mask) lmask |= 2u;
                if (lf.layer_union[2] & layer_mask) lmask |= 4u;
                if (lf.layer_union[3] & layer_mask) lmask |= 8u;
                if (lmask == 0)
                    return;
                const __m128 vox = _mm_set1_ps(o[0]);
                const __m128 voy = _mm_set1_ps(o[1]);
                const __m128 voz = _mm_set1_ps(o[2]);
                const __m128 vix = _mm_set1_ps(inv_d[0]);
                const __m128 viy = _mm_set1_ps(inv_d[1]);
                const __m128 viz = _mm_set1_ps(inv_d[2]);
                const __m128 tx0 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(lf.min_x), vox), vix);
                const __m128 tx1 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(lf.max_x), vox), vix);
                const __m128 ty0 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(lf.min_y), voy), viy);
                const __m128 ty1 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(lf.max_y), voy), viy);
                const __m128 tz0 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(lf.min_z), voz), viz);
                const __m128 tz1 = _mm_mul_ps(_mm_sub_ps(_mm_load_ps(lf.max_z), voz), viz);
                const __m128 txl = _mm_min_ps(tx0, tx1);
                const __m128 tyl = _mm_min_ps(ty0, ty1);
                const __m128 tzl = _mm_min_ps(tz0, tz1);
                const __m128 tmin_v = _mm_max_ps(_mm_setzero_ps(), _mm_max_ps(txl, _mm_max_ps(tyl, tzl)));
                const __m128 tmax_v = _mm_min_ps(_mm_set1_ps(best_t), _mm_min_ps(_mm_max_ps(tx0, tx1), _mm_min_ps(_mm_max_ps(ty0, ty1), _mm_max_ps(tz0, tz1))));
                uint32_t m3 = uint32_t(_mm_movemask_ps(_mm_cmple_ps(tmin_v, tmax_v))) & lmask;
                if (m3 == 0)
                    return;
                alignas(16) float t_arr[4], tx_arr[4], ty_arr[4], tz_arr[4];
                _mm_store_ps(t_arr, tmin_v);
                _mm_store_ps(tx_arr, txl);
                _mm_store_ps(ty_arr, tyl);
                _mm_store_ps(tz_arr, tzl);
                while (m3)
                {
                    const uint32_t g3 = uint32_t(__builtin_ctz(m3));
                    m3 &= m3 - 1u;
                    const uint32_t idx = (leaf_idx << 2) | g3;
                    const float t_hit = t_arr[g3];
                    if (t_hit <= 1.0f && (t_hit < best_t || (t_hit == best_t && idx < best_idx)))
                    {
                        best_t = t_hit;
                        best_idx = idx;
                        int ax = 0;
                        float tm = 0.0f;
                        float sg = -1.0f;
                        if (tx_arr[g3] > tm) { tm = tx_arr[g3]; ax = 0; sg = (inv_d[0] < 0.0f) ? 1.0f : -1.0f; }
                        if (ty_arr[g3] > tm) { tm = ty_arr[g3]; ax = 1; sg = (inv_d[1] < 0.0f) ? 1.0f : -1.0f; }
                        if (tz_arr[g3] > tm) { ax = 2; sg = (inv_d[2] < 0.0f) ? 1.0f : -1.0f; }
                        best_axis = ax;
                        best_sign = sg;
                    }
                }
                return;
            }
#endif
            uint32_t m3 = qbvh_mask4(lf, o, inv_d, has_axis, best_t, layer_mask);
            while (m3)
            {
                const uint32_t g3 = uint32_t(__builtin_ctz(m3));
                m3 &= m3 - 1u;
                const uint32_t idx = (leaf_idx << 2) | g3;
                const Body& bd = bodies[idx];
                float t_hit = 0.0f;
                int ax = 0;
                float sg = 0.0f;
                if (slab_aabb_intersect(o, inv_d, has_axis, bd.min_p, bd.max_p, best_t, t_hit, ax, sg))
                {
                    if (t_hit <= 1.0f && (t_hit < best_t || (t_hit == best_t && idx < best_idx)))
                    {
                        best_t = t_hit;
                        best_idx = idx;
                        best_axis = ax;
                        best_sign = sg;
                    }
                }
            }
        };

        // Sound convex-cell fast path: every leaf (g0,g1,g2) is strictly contained in
        // [g0*32, (g0+1)*32) x [g1*10, (g1+1)*10) x [g2*10, (g2+1)*10). If both ray endpoints
        // lie inside the same cell, the entire segment is strictly inside that leaf!
        // This stops holding once a kinematic move takes a body out of its cell.
        if (bodies_in_cells && ox >= 0.0f && ox < 128.0f && e[0] >= 0.0f && e[0] < 128.0f &&
            oy >= 0.0f && oy < 40.0f  && e[1] >= 0.0f && e[1] < 40.0f  &&
            oz >= 0.0f && oz < 40.0f  && e[2] >= 0.0f && e[2] < 40.0f)
        {
            const uint32_t sx = uint32_t(ox * (1.0f / 32.0f));
            const uint32_t ex = uint32_t(e[0] * (1.0f / 32.0f));
            const uint32_t sy = uint32_t(oy * 0.1f);
            const uint32_t ey = uint32_t(e[1] * 0.1f);
            const uint32_t sz = uint32_t(oz * 0.1f);
            const uint32_t ez = uint32_t(e[2] * 0.1f);
            if (sx == ex && sy == ey && sz == ez)
            {
                test_leaf((sx << 4) | (sy << 2) | sz);
                if (best_idx != UINT32_MAX)
                {
                    const float max_dist = std::sqrt(len_sq);
                    const Body& bd = bodies[best_idx];
                    res.entity = bd.handle;
                    res.distance_m = canon_f32(best_t * max_dist);
                    res.nx = (best_axis == 0) ? canon_f32(best_sign) : 0.0f;
                    res.ny = (best_axis == 1) ? canon_f32(best_sign) : 0.0f;
                    res.nz = (best_axis == 2) ? canon_f32(best_sign) : 0.0f;
                    res.subshape_id = best_idx;
                    res.material_id = bd.mat_id;
                    res.hit_flags = 1u;
                }
                return res;
            }
        }

        uint32_t m0 = qbvh_mask4(q_root, o, inv_d, has_axis, best_t, layer_mask);
        while (m0)
        {
            const uint32_t g0 = uint32_t(__builtin_ctz(m0));
            m0 &= m0 - 1u;
            uint32_t m1 = qbvh_mask4(q_lvl1[g0], o, inv_d, has_axis, best_t, layer_mask);
            while (m1)
            {
                const uint32_t g1 = uint32_t(__builtin_ctz(m1));
                m1 &= m1 - 1u;
                const uint32_t lvl2_idx = (g0 << 2) | g1;
                uint32_t m2 = qbvh_mask4(q_lvl2[lvl2_idx], o, inv_d, has_axis, best_t, layer_mask);
                while (m2)
                {
                    const uint32_t g2 = uint32_t(__builtin_ctz(m2));
                    m2 &= m2 - 1u;
                    test_leaf((lvl2_idx << 2) | g2);
                }
            }
        }

        if (best_idx != UINT32_MAX)
        {
            const float max_dist = std::sqrt(len_sq);
            const Body& bd = bodies[best_idx];
            res.entity = bd.handle;
            res.distance_m = canon_f32(best_t * max_dist);
            res.nx = (best_axis == 0) ? canon_f32(best_sign) : 0.0f;
            res.ny = (best_axis == 1) ? canon_f32(best_sign) : 0.0f;
            res.nz = (best_axis == 2) ? canon_f32(best_sign) : 0.0f;
            res.subshape_id = best_idx;
            res.material_id = bd.mat_id;
            res.hit_flags = 1u; // HIT
        }
        return res;
    }

    inline uint32_t raycast_batch_bytes(const uint8_t* req_raw, uint8_t* out_raw, uint32_t count) noexcept
    {
        ++batch_calls;
        const uint32_t n = count > 1024u ? 1024u : count;
        for (uint32_t i = 0; i < n; ++i)
        {
            RayReq32 req{};
            std::memcpy(&req, req_raw + size_t(i) * sizeof(RayReq32), sizeof(RayReq32));
            const RayHit32 hit = raycast_3d(req.ox, req.oy, req.oz, req.dx, req.dy, req.dz, req.layer_mask_u64);
            std::memcpy(out_raw + size_t(i) * sizeof(RayHit32), &hit, sizeof(RayHit32));
        }
        last_hit_count = n < kNumBodies ? n : kNumBodies;
        if (last_hit_count > 0)
            std::memcpy(last_hits, out_raw, size_t(last_hit_count) * sizeof(RayHit32));
        return n;
    }

    // Slot of the body a handle names, or UINT32_MAX. Actor slot n and vehicle slot n are bound to body n
    // and share its generation. Nothing is masked: a null, stale or foreign handle names no body.
    inline uint32_t body_index(uint64_t h) const noexcept
    {
        const uint32_t idx = handle64_index(h);
        if (idx >= kNumBodies)
            return UINT32_MAX;
        const uint64_t own = bodies[idx].handle;
        if (h == own)
            return idx;
        const uint8_t k = handle64_kind(h);
        const bool bound = k == KIND_ACTOR || (k == KIND_VEHICLE && idx < kNumVehicles);
        return (bound && h == pack_handle64(idx, handle64_gen(own), k)) ? idx : UINT32_MAX;
    }

    // Read-only check of a whole PhysCmd32 batch: known op, finite floats, a live body, and each op 6
    // record followed by its 0x8006 point record for the same body. When it returns true every command applies.
    inline bool validate_phys_batch(const uint8_t* raw, uint32_t count) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            PhysCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(PhysCmd32), sizeof(PhysCmd32));
            if (c.op < PHYS_CMD_IMPULSE || c.op > PHYS_CMD_DESTRUCTIBLE_DAMAGE || !cmd_operands_ok(c))
                return false;
            if (c.op == PHYS_CMD_IMPULSE_AT_PT_HDR)
            {
                if (++i >= count)
                    return false;
                PhysCmd32 p{};
                std::memcpy(&p, raw + size_t(i) * sizeof(PhysCmd32), sizeof(PhysCmd32));
                if (p.op != PHYS_CMD_IMPULSE_AT_PT_POINT || p.target != c.target || !cmd_operands_ok(p))
                    return false;
            }
        }
        return true;
    }
    inline bool cmd_operands_ok(const PhysCmd32& c) const noexcept
    {
        return std::isfinite(c.vx) && std::isfinite(c.vy) && std::isfinite(c.vz) && std::isfinite(c.s0) &&
               body_index(c.target) != UINT32_MAX;
    }

    // New bounds after a move: the leaf child, its three ancestors, the world box and the cell flag.
    inline void refit_body(uint32_t idx) noexcept
    {
        Body& b = bodies[idx];
        const uint32_t leaf = idx >> 2, lvl2 = idx >> 4, g0 = idx >> 6, c = idx & 3u;
        for (int a = 0; a < 3; ++a)
        {
            b.min_p[a] = b.pos[a] - b.half[a];
            b.max_p[a] = b.pos[a] + b.half[a];
        }
        QbvhNode4& lf = q_leaf[leaf];
        lf.min_x[c] = b.min_p[0]; lf.min_y[c] = b.min_p[1]; lf.min_z[c] = b.min_p[2];
        lf.max_x[c] = b.max_p[0]; lf.max_y[c] = b.max_p[1]; lf.max_z[c] = b.max_p[2];
        q_lvl2[lvl2].set_to_union(leaf & 3u, lf);
        q_lvl1[g0].set_to_union(lvl2 & 3u, q_lvl2[lvl2]);
        q_root.set_to_union(g0, q_lvl1[g0]);
        const float cell_min[3] = {float(g0) * 32.0f, float(lvl2 & 3u) * 10.0f, float(leaf & 3u) * 10.0f};
        const float cell_size[3] = {32.0f, 10.0f, 10.0f};
        for (int a = 0; a < 3; ++a)
        {
            if (b.min_p[a] < world_min[a]) world_min[a] = b.min_p[a];
            if (b.max_p[a] > world_max[a]) world_max[a] = b.max_p[a];
            if (!(b.min_p[a] >= cell_min[a] && b.max_p[a] < cell_min[a] + cell_size[a]))
                bodies_in_cells = false;
        }
    }

    // One command. Op 6 needs its second record, so it only comes through drain_phys_batch_bytes or
    // apply_impulse_at_point.
    inline bool apply_phys_cmd(uint16_t op, uint16_t flags, uint32_t aux_u32,
                               uint64_t target_h, float vx, float vy, float vz, float s0) noexcept
    {
        const uint32_t idx = body_index(target_h);
        if (idx == UINT32_MAX || !std::isfinite(vx) || !std::isfinite(vy) || !std::isfinite(vz) || !std::isfinite(s0))
        {
            ++cmds_rejected;
            return false;
        }
        Body& b = bodies[idx];
        switch (op)
        {
        case PHYS_CMD_IMPULSE:
            b.lin_vel[0] = canon_f32(b.lin_vel[0] + vx * b.inv_mass);
            b.lin_vel[1] = canon_f32(b.lin_vel[1] + vy * b.inv_mass);
            b.lin_vel[2] = canon_f32(b.lin_vel[2] + vz * b.inv_mass);
            if (flags & 1u)
                b.flags |= 2u;
            break;
        case PHYS_CMD_APPLY_FORCE: {
            const float dt = (s0 > 0.0f) ? s0 : (1.0f / 60.0f);
            b.lin_vel[0] = canon_f32(b.lin_vel[0] + (vx * dt) * b.inv_mass);
            b.lin_vel[1] = canon_f32(b.lin_vel[1] + (vy * dt) * b.inv_mass);
            b.lin_vel[2] = canon_f32(b.lin_vel[2] + (vz * dt) * b.inv_mass);
            if (flags & 1u)
                b.flags |= 2u;
            break;
        }
        case PHYS_CMD_TORQUE:
            b.ang_vel[0] = canon_f32(b.ang_vel[0] + vx * b.inv_mass);
            b.ang_vel[1] = canon_f32(b.ang_vel[1] + vy * b.inv_mass);
            b.ang_vel[2] = canon_f32(b.ang_vel[2] + vz * b.inv_mass);
            break;
        case PHYS_CMD_SET_VEL:
            b.lin_vel[0] = canon_f32(vx);
            b.lin_vel[1] = canon_f32(vy);
            b.lin_vel[2] = canon_f32(vz);
            if (flags & 1u)
                b.flags |= 2u;
            break;
        case PHYS_CMD_SET_ANG_VEL:
            b.ang_vel[0] = canon_f32(vx);
            b.ang_vel[1] = canon_f32(vy);
            b.ang_vel[2] = canon_f32(vz);
            break;
        case PHYS_CMD_MOVE_KINEMATIC_POS: {
            const float dx = vx - b.pos[0];
            const float dy = vy - b.pos[1];
            const float dz = vz - b.pos[2];
            b.pos[0] = canon_f32(vx);
            b.pos[1] = canon_f32(vy);
            b.pos[2] = canon_f32(vz);
            b.lin_vel[0] = canon_f32(dx * 60.0f);
            b.lin_vel[1] = canon_f32(dy * 60.0f);
            b.lin_vel[2] = canon_f32(dz * 60.0f);
            b.flags |= 2u;
            refit_body(idx);
            break;
        }
        case PHYS_CMD_MOVE_KINEMATIC_ROT: // the bounds stay: they are the box of the unrotated shape
            b.rot[0] = canon_f32(vx);
            b.rot[1] = canon_f32(vy);
            b.rot[2] = canon_f32(vz);
            b.rot[3] = canon_f32(s0);
            b.flags |= 2u;
            break;
        case PHYS_CMD_SET_DAMPING:
            b.lin_damping = vx > 0.0f ? vx : 0.0f;
            b.ang_damping = vy > 0.0f ? vy : 0.0f;
            break;
        case PHYS_CMD_SET_LAYER_MASK_LO:
            b.collision_mask = (b.collision_mask & 0xFFFFFFFF00000000ULL) | uint64_t(aux_u32);
            break;
        case PHYS_CMD_SET_JOINT_MOTOR:
            b.motor_axis = aux_u32;
            b.motor_vel[0] = canon_f32(vx);
            b.motor_vel[1] = canon_f32(vy);
            b.motor_vel[2] = canon_f32(vz);
            b.motor_limit = canon_f32(s0);
            break;
        case PHYS_CMD_SET_ACTUATOR:
            b.actuator_index = aux_u32;
            b.actuator_power = canon_f32(s0);
            break;
        case PHYS_CMD_WAKE:
            b.flags |= 2u;
            break;
        case PHYS_CMD_SLEEP:
            b.flags &= ~uint16_t(2u);
            break;
        case PHYS_CMD_SET_GRAVITY_FACTOR:
            b.gravity_factor = canon_f32(s0);
            break;
        case PHYS_CMD_CHAR_MOVE_WISH:
            b.lin_vel[0] = canon_f32(vx);
            b.lin_vel[2] = canon_f32(vz);
            b.flags |= 2u;
            break;
        case PHYS_CMD_CHAR_JUMP:
            b.lin_vel[1] = canon_f32(vy > 0.0f ? vy : 6.5f);
            b.flags |= 2u;
            break;
        case PHYS_CMD_CHAR_IMPULSE:
            b.lin_vel[0] = canon_f32(b.lin_vel[0] + vx);
            b.lin_vel[1] = canon_f32(b.lin_vel[1] + vy);
            b.lin_vel[2] = canon_f32(b.lin_vel[2] + vz);
            b.flags |= 2u;
            break;
        case PHYS_CMD_VEHICLE_CONTROLS:
            b.lin_vel[0] = canon_f32(b.lin_vel[0] + vx * 0.5f);
            b.lin_vel[2] = canon_f32(b.lin_vel[2] + vy * 0.25f);
            b.flags |= 2u;
            break;
        case PHYS_CMD_DESTRUCTIBLE_DAMAGE:
            b.flags |= 0x0100u;
            break;
        default:
            ++cmds_rejected;
            return false;
        }
        ++cmds_processed;
        return true;
    }

    // Op 6: the impulse changes linear velocity, and its moment about the body origin angular velocity.
    inline bool apply_impulse_at_point(uint16_t flags, uint64_t target_h, const float j[3], const float p[3]) noexcept
    {
        const uint32_t idx = body_index(target_h);
        bool finite = true;
        for (int a = 0; a < 3; ++a)
            finite = finite && std::isfinite(j[a]) && std::isfinite(p[a]);
        if (idx == UINT32_MAX || !finite)
        {
            ++cmds_rejected;
            return false;
        }
        Body& b = bodies[idx];
        const float r[3] = {p[0] - b.pos[0], p[1] - b.pos[1], p[2] - b.pos[2]};
        for (int a = 0; a < 3; ++a)
        {
            const int m = (a + 1) % 3, n = (a + 2) % 3;
            b.lin_vel[a] = canon_f32(b.lin_vel[a] + j[a] * b.inv_mass);
            b.ang_vel[a] = canon_f32(b.ang_vel[a] + (r[m] * j[n] - r[n] * j[m]) * b.inv_mass);
        }
        if (flags & 1u)
            b.flags |= 2u;
        ++cmds_processed;
        return true;
    }

    // All or nothing. Returns `count`, or 0 with one rejection when validate_phys_batch refuses the batch.
    inline uint32_t drain_phys_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        if (!validate_phys_batch(raw, count))
        {
            ++batch_calls;
            ++cmds_rejected;
            return 0;
        }
        return apply_validated_phys_batch(raw, count);
    }

    // For a caller that has just called validate_phys_batch on the same bytes (the fastcall).
    inline uint32_t apply_validated_phys_batch(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        for (uint32_t i = 0; i < count; ++i)
        {
            PhysCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(PhysCmd32), sizeof(PhysCmd32));
            if (c.op == PHYS_CMD_IMPULSE_AT_PT_HDR)
            {
                PhysCmd32 pt{};
                std::memcpy(&pt, raw + size_t(++i) * sizeof(PhysCmd32), sizeof(PhysCmd32));
                const float j[3] = {c.vx, c.vy, c.vz}, p[3] = {pt.vx, pt.vy, pt.vz};
                (void)apply_impulse_at_point(c.flags, c.target, j, p);
            }
            else
                (void)apply_phys_cmd(c.op, c.flags, c.aux_u32, c.target, c.vx, c.vy, c.vz, c.s0);
        }
        return count;
    }

    // Wheels of the vehicle a handle names; 0 and no write for any other handle.
    inline uint32_t read_wheel_contacts(uint64_t veh_h64, uint8_t* out_raw, uint32_t max_wheels) noexcept
    {
        ++batch_calls;
        if (handle64_kind(veh_h64) != KIND_VEHICLE || body_index(veh_h64) == UINT32_MAX)
            return 0;
        const uint32_t start = handle64_index(veh_h64) * kWheelsPerVehicle;
        const uint32_t n = max_wheels < kWheelsPerVehicle ? max_wheels : kWheelsPerVehicle;
        if (n > 0)
            std::memcpy(out_raw, &wheels[start], size_t(n) * sizeof(WheelContact32));
        wheels_read += n;
        return n;
    }

    // Row i is the body handles[i] names, or a zero row when it names none. Returns `count`, or 0 with no row
    // written when the handles and the rows overlap.
    inline uint32_t read_bodies_batch_bytes(const uint8_t* handles_raw, uint8_t* out_raw, uint32_t count) noexcept
    {
        ++batch_calls;
        if (ranges_overlap(handles_raw, size_t(count) * sizeof(uint64_t), out_raw, size_t(count) * sizeof(BodyState48)))
        {
            ++cmds_rejected;
            return 0u;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            uint64_t h = 0;
            std::memcpy(&h, handles_raw + size_t(i) * sizeof(uint64_t), sizeof(uint64_t));
            BodyState48 st{};
            const uint32_t idx = body_index(h);
            if (idx != UINT32_MAX)
            {
                const Body& b = bodies[idx];
                st.entity = b.handle;
                st.px = b.pos[0]; st.py = b.pos[1]; st.pz = b.pos[2];
                st.vx = b.lin_vel[0]; st.vy = b.lin_vel[1]; st.vz = b.lin_vel[2];
                st.wx = b.ang_vel[0]; st.wy = b.ang_vel[1]; st.wz = b.ang_vel[2];
                st.flags = b.flags;
                st.layer_id = b.layer_id;
            }
            std::memcpy(out_raw + size_t(i) * sizeof(BodyState48), &st, sizeof(BodyState48));
        }
        return count;
    }

    // Canonical FNV-1a 64-bit digest over all body, joint, contact and wheel state plus last_hits
    // (not the call and rejection counters) for Arm A == Arm B verification.
    inline uint64_t state_digest() const noexcept
    {
        uint64_t h = 14695981039346656037ULL;
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i)
            {
                h ^= b[i];
                h *= 1099511628211ULL;
            }
        };
        for (uint32_t i = 0; i < kNumBodies; ++i)
        {
            const Body& bd = bodies[i];
            float p[3] = {canon_f32(bd.pos[0]), canon_f32(bd.pos[1]), canon_f32(bd.pos[2])};
            float v[3] = {canon_f32(bd.lin_vel[0]), canon_f32(bd.lin_vel[1]), canon_f32(bd.lin_vel[2])};
            float w[3] = {canon_f32(bd.ang_vel[0]), canon_f32(bd.ang_vel[1]), canon_f32(bd.ang_vel[2])};
            mix(p, sizeof(p));
            mix(v, sizeof(v));
            mix(w, sizeof(w));
            mix(&bd.flags, sizeof(bd.flags));
            mix(bd.rot, sizeof(bd.rot));
            const float tuning[8] = {bd.gravity_factor, bd.lin_damping, bd.ang_damping, bd.motor_vel[0],
                                     bd.motor_vel[1], bd.motor_vel[2], bd.motor_limit, bd.actuator_power};
            mix(tuning, sizeof(tuning));
            mix(&bd.motor_axis, sizeof(bd.motor_axis));
            mix(&bd.actuator_index, sizeof(bd.actuator_index));
            mix(&bd.collision_mask, sizeof(bd.collision_mask));
        }
        mix(&contact_count, sizeof(contact_count));
        mix(contacts, sizeof(contacts));
        mix(&next_joint_id, sizeof(next_joint_id));
        mix(&traffic_tier_pins, sizeof(traffic_tier_pins));
        mix(&static_bp_epoch, sizeof(static_bp_epoch));
        for (uint32_t i = 0; i < last_hit_count; ++i)
        {
            const RayHit32& rh = last_hits[i];
            mix(&rh.entity, sizeof(rh.entity));
            float d = canon_f32(rh.distance_m);
            float nrm[3] = {canon_f32(rh.nx), canon_f32(rh.ny), canon_f32(rh.nz)};
            mix(&d, sizeof(d));
            mix(nrm, sizeof(nrm));
            mix(&rh.subshape_id, sizeof(rh.subshape_id));
            mix(&rh.material_id, sizeof(rh.material_id));
            mix(&rh.hit_flags, sizeof(rh.hit_flags));
        }
        mix(wheels, sizeof(wheels));
        return h;
    }
};

// ============================================================================
// 3d. SapphireHostApi v5.4 Compute Kernels, Zero-GC Value Types & L4/L5 Parallel Jobs
//     Exact byte-verified SkernelHeader64 (64B), LoopFrame16 (16B), KernelOp8 (8B),
//     SimCmd32 (32B), StageCmd32 (32B), SeekerState48 (48B) & SimJobsHost!
// ============================================================================
struct alignas(8) SkernelHeader64
{
    uint8_t  magic[4];                    // [ 0.. 4) "SKRN"
    uint16_t version;                     // [ 4.. 6) 1
    uint16_t flags;                       // [ 6.. 8) bit0=HAS_AOT_SYM .. bit4=IS_STAGE_L5 .. bit6=OVERFLOW_FAIL_DET
    uint64_t kernel_id_hash;              // [ 8..16)
    uint64_t schema_bundle_hash;          // [16..24)
    uint32_t required_grants_mask;        // [24..28) --@sim if !IS_STAGE_L5, --@stage if IS_STAGE_L5
    uint32_t static_worst_fuel_per_chunk; // [28..32)
    uint32_t chunk_fuel_cap;              // [32..36) == static_worst_fuel_per_chunk on in-place RW
    uint32_t aot_fn_id;                   // [36..40)
    uint64_t code_blake3_prefix;          // [40..48)
    uint16_t op_count;                    // [48..50) <= 2048
    uint16_t bb_count;                    // [50..52)
    uint16_t max_cmds_per_chunk_mc;       // [52..54)
    uint16_t max_cmds_per_chunk_da;       // [54..56)
    uint8_t  table_slot_count;            // [56..57) <= 8
    uint8_t  uniform_count;               // [57..58) <= 32
    uint8_t  reduce_slot_count;           // [58..59) <= 8
    uint8_t  max_loop_depth;              // [59..60) <= 4
    uint8_t  max_probe_ops_per_chunk;     // [60..61) <= 64 (0 if IS_STAGE_L5)
    uint8_t  max_vregs_used;              // [61..62) <= 32
    uint8_t  max_mregs_used;              // [62..63) <= 8
    uint8_t  reserved_zero;               // [63..64) == 0
};
static_assert(sizeof(SkernelHeader64) == 64 && alignof(SkernelHeader64) == 8, "SkernelHeader64 ABI mismatch");
static_assert(offsetof(SkernelHeader64, kernel_id_hash) == 8 && offsetof(SkernelHeader64, required_grants_mask) == 24 &&
              offsetof(SkernelHeader64, code_blake3_prefix) == 40 && offsetof(SkernelHeader64, op_count) == 48 &&
              offsetof(SkernelHeader64, table_slot_count) == 56 && offsetof(SkernelHeader64, reserved_zero) == 63);

struct alignas(8) LoopFrame16
{
    uint16_t start_pc;     // [ 0.. 2)
    uint16_t end_pc;       // [ 2.. 4)
    uint16_t remaining;    // [ 4.. 6)
    uint16_t frame_id;     // [ 6.. 8)
    uint64_t saved_active; // [ 8..16)
};
static_assert(sizeof(LoopFrame16) == 16 && alignof(LoopFrame16) == 8, "LoopFrame16 ABI mismatch");

struct alignas(4) KernelOp8
{
    uint8_t  op;           // [ 0.. 1) 0x00..=0x3F
    uint8_t  dst;          // [ 1.. 2)
    uint8_t  a;            // [ 2.. 3)
    uint8_t  b;            // [ 3.. 4)
    uint32_t imm32;        // [ 4.. 8)
};
static_assert(sizeof(KernelOp8) == 8 && alignof(KernelOp8) == 4, "KernelOp8 ABI mismatch");

struct alignas(16) SimCmd32
{
    uint32_t target_id;    // [ 0.. 4)
    uint16_t src_chunk;    // [ 4.. 6)
    uint16_t lane_seq;     // [ 6.. 8) (lane:6 << 10) | local_seq:10
    uint16_t kind;         // [ 8..10) strict SF4 Phase 4a allowlist (1=DAMAGE, 2=IMPULSE, ...)
    uint16_t flags;        // [10..12)
    float    val0;         // [12..16)
    float    val1;         // [16..20)
    float    px, py, pz;   // [20..32)
};
static_assert(sizeof(SimCmd32) == 32 && alignof(SimCmd32) == 16, "SimCmd32 ABI mismatch");
static_assert(offsetof(SimCmd32, target_id) == 0 && offsetof(SimCmd32, src_chunk) == 4 &&
              offsetof(SimCmd32, lane_seq) == 6 && offsetof(SimCmd32, kind) == 8 &&
              offsetof(SimCmd32, val0) == 12 && offsetof(SimCmd32, px) == 20);

enum StageCmdOp : uint16_t
{
    STG_MESH_INSTANCE     = 0x01,
    STG_MESH_VIS_LOD      = 0x02,
    STG_VFX_SPAWN_PARTICLE= 0x03,
    STG_VFX_PARAM_SET     = 0x04,
    STG_DECAL_SPAWN       = 0x05,
    STG_LIGHT_UPDATE      = 0x06,
    STG_MAT_PARAM         = 0x07,
    STG_DEBUG_PRIM        = 0x08,
};

struct alignas(16) StageCmd32
{
    uint16_t op;           // [ 0.. 2) closed 8-op allowlist 0x01..=0x08
    uint16_t flags;        // [ 2.. 4) bit0=ST8_CHECKED, bit1=DEV_ONLY
    uint32_t target_id;    // [ 4.. 8)
    uint32_t sort_key;     // [ 8..12) (chunk << 6) | lane
    float    px, py, pz;   // [12..24)
    uint32_t aux0;         // [24..28)
    uint32_t aux1;         // [28..32)
};
static_assert(sizeof(StageCmd32) == 32 && alignof(StageCmd32) == 16, "StageCmd32 ABI mismatch");
static_assert(offsetof(StageCmd32, op) == 0 && offsetof(StageCmd32, flags) == 2 &&
              offsetof(StageCmd32, target_id) == 4 && offsetof(StageCmd32, sort_key) == 8 &&
              offsetof(StageCmd32, px) == 12 && offsetof(StageCmd32, aux0) == 24 &&
              offsetof(StageCmd32, aux1) == 28);

struct alignas(16) SeekerState48
{
    float    px, py, pz;   // [ 0..12)
    float    vx, vy, vz;   // [12..24)
    float    hp;           // [24..28)
    float    armor;        // [28..32)
    float    penetration;  // [32..36)
    float    speed_limit;  // [36..40)
    float    threat_acc;   // [40..44)
    uint32_t entity_id;    // [44..48) row key
};
static_assert(sizeof(SeekerState48) == 48 && alignof(SeekerState48) == 16, "SeekerState48 ABI mismatch");
static_assert(offsetof(SeekerState48, vx) == 12 && offsetof(SeekerState48, hp) == 24 &&
              offsetof(SeekerState48, armor) == 28 && offsetof(SeekerState48, penetration) == 32 &&
              offsetof(SeekerState48, speed_limit) == 36 && offsetof(SeekerState48, threat_acc) == 40 &&
              offsetof(SeekerState48, entity_id) == 44);

// Deterministic L4 (dom==0) + L5 (dom==1) Zero-GC Value-Struct SoA & Chunk-Vector Jobs Host.
// Zero FMA, strict L4/L5 domain separation, ST8 strobe clamp on L5 lights, shared by luau_runner & Gate 11.
struct alignas(64) SimJobsHost
{
    static constexpr uint32_t kSimCount    = 512; // 8 ChunkSoA64 chunks x 64 lanes
    static constexpr uint32_t kStageCount  = 512; // 8 StageSoa chunks x 64 lanes
    static constexpr uint32_t kChunkLanes  = 64;
    static constexpr uint16_t kSimTableId  = 1;
    static constexpr uint16_t kStgTableId  = 2;
    static constexpr uint16_t kSimSchemaId = 1;
    static constexpr uint16_t kStgSchemaId = 2;
    // A row of the world table "ws/citizens_hot". No package table gets these numbers.
    static constexpr uint16_t kWorldTableId  = 0x4000;
    static constexpr uint16_t kWorldSchemaId = 0x800;

    static constexpr uint32_t kHostMagic = 0x534A4F42u; // "SJOB"
    uint32_t host_magic     = kHostMagic;
    uint32_t host_magic_pad = 0;

    uint64_t grant_mask     = kGrantAll;
    uint64_t fastcall_hits  = 0;
    uint64_t l4_job_calls   = 0;
    uint64_t l5_job_calls   = 0;
    uint64_t l4_struct_ops  = 0;
    uint64_t l5_struct_ops  = 0;
    uint64_t scalar_calls   = 0;
    uint32_t l4_count       = kSimCount;
    uint32_t l5_count       = kStageCount;
    uint16_t l4_gen         = 1;
    uint16_t l5_gen         = 1;
    uint32_t next_kernel_id = 1;
    uint32_t structs_defined = 0;

    // L4 Sim SoA columns (dom == 0, 64B-aligned ChunkSoA64)
    alignas(64) float    l4_px[kSimCount]{};
    alignas(64) float    l4_py[kSimCount]{};
    alignas(64) float    l4_pz[kSimCount]{};
    alignas(64) float    l4_vx[kSimCount]{};
    alignas(64) float    l4_vy[kSimCount]{};
    alignas(64) float    l4_vz[kSimCount]{};
    alignas(64) float    l4_hp[kSimCount]{};
    alignas(64) float    l4_armor[kSimCount]{};
    alignas(64) float    l4_penetration[kSimCount]{};
    alignas(64) float    l4_speed_limit[kSimCount]{};
    alignas(64) float    l4_threat_acc[kSimCount]{};
    alignas(64) uint32_t l4_entity_id[kSimCount]{};
    // State of the step of this host, not lanes of SeekerState48: when a seeker may hit again, and whom.
    alignas(64) float    l4_hit_timer[kSimCount]{};
    alignas(64) uint32_t l4_hit_target[kSimCount]{};
    SimCmd32             sim_cmds[kSimCount]{};
    uint32_t             sim_cmd_count = 0;
    float                l4_reduce_threat = 0.0f;

    // L5 Stage visual flock SoA columns (dom == 1, 64B-aligned StageSoaArena)
    alignas(64) float    l5_px[kStageCount]{};
    alignas(64) float    l5_py[kStageCount]{};
    alignas(64) float    l5_pz[kStageCount]{};
    alignas(64) float    l5_vx[kStageCount]{};
    alignas(64) float    l5_vy[kStageCount]{};
    alignas(64) float    l5_vz[kStageCount]{};
    alignas(64) float    l5_glow[kStageCount]{};
    alignas(64) uint32_t l5_id[kStageCount]{};
    StageCmd32           stage_cmds[kStageCount]{};
    uint32_t             stage_cmd_count = 0;
    St8StrobeGuard       st8{};

    void init_scene() noexcept
    {
        fastcall_hits = 0;
        l4_job_calls = 0;
        l5_job_calls = 0;
        l4_struct_ops = 0;
        l5_struct_ops = 0;
        scalar_calls = 0;
        sim_cmd_count = 0;
        stage_cmd_count = 0;
        l4_reduce_threat = 0.0f;
        next_kernel_id = 1;
        structs_defined = 0;
        l4_count = kSimCount;
        l5_count = kStageCount;
        l4_gen = 1;
        l5_gen = 1;
        st8.reset_for_vm();
        st8.set_strict(true); // Enforce strict ST8 12.0 intensity ceiling on L5 lights!

        for (uint32_t i = 0; i < kSimCount; ++i)
        {
            const float a = float(i & 31u) * 0.5f - 8.0f;
            const float b = float(i >> 5) * 0.75f - 6.0f;
            l4_px[i] = canon_f32(a);
            l4_py[i] = canon_f32(1.0f + float(i & 7u) * 0.25f);
            l4_pz[i] = canon_f32(b);
            l4_vx[i] = canon_f32(0.25f * float(int(i & 3u) - 1));
            l4_vy[i] = 0.0f;
            l4_vz[i] = canon_f32(-0.25f * float(int((i >> 2) & 3u) - 1));
            l4_hp[i] = canon_f32(100.0f + float(i & 15u) * 5.0f);
            l4_armor[i] = canon_f32(float(i & 3u) * 2.0f);
            l4_penetration[i] = 1.0f;
            l4_speed_limit[i] = 12.0f;
            l4_threat_acc[i] = canon_f32(1.0f + float(i & 7u) * 0.125f);
            l4_entity_id[i] = 1000u + i;
            l4_hit_timer[i] = ((i & 3u) == 0u) ? 0.0f : 0.25f;
            l4_hit_target[i] = 9000u + (i & 7u);
        }
        for (uint32_t i = 0; i < kStageCount; ++i)
        {
            l5_px[i] = canon_f32(float(i & 31u) * 0.4f - 6.0f);
            l5_py[i] = canon_f32(3.0f + float(i & 7u) * 0.5f);
            l5_pz[i] = canon_f32(float(i >> 5) * 0.5f - 4.0f);
            l5_vx[i] = canon_f32(0.5f);
            l5_vy[i] = canon_f32(0.125f);
            l5_vz[i] = canon_f32(-0.25f);
            l5_glow[i] = canon_f32(10.0f + float(i & 7u) * 1.5f); // exceeds strict 12.0 -> proves ST8 clamp!
            l5_id[i] = 5000u + i;
        }
        std::memset(sim_cmds, 0, sizeof(sim_cmds));
        std::memset(stage_cmds, 0, sizeof(stage_cmds));
    }

    // True when the reference names a live row of its domain.
    inline bool struct_row_live(uint8_t dom, uint64_t ref64) const noexcept
    {
        const uint32_t row = struct_ref64_row(ref64);
        return dom == 0 ? struct_ref64_gen(ref64) == l4_gen && row < l4_count
                        : struct_ref64_gen(ref64) == l5_gen && row < l5_count;
    }

    // Strict domain-checked StructRef64 field access (dom==0 L4 Sim, dom==1 L5 Stage). field_id is a lane of
    // SeekerState48 or of the boid. The u32 row key is no f32 field, and a world table has no f32 column.
    inline bool read_field_f32(uint8_t expected_dom, uint64_t ref64, uint32_t field_id, float& out) noexcept
    {
        if (struct_ref64_dom(ref64) != expected_dom)
            return false;
        const uint32_t row = struct_ref64_row(ref64);
        if (expected_dom == 0)
        {
            if (!struct_row_live(0u, ref64) || struct_ref64_table(ref64) == kWorldTableId)
                return false;
            ++l4_struct_ops;
            switch (field_id)
            {
            case 0: out = l4_px[row]; return true;
            case 1: out = l4_py[row]; return true;
            case 2: out = l4_pz[row]; return true;
            case 3: out = l4_vx[row]; return true;
            case 4: out = l4_vy[row]; return true;
            case 5: out = l4_vz[row]; return true;
            case 6: out = l4_hp[row]; return true;
            case 7: out = l4_armor[row]; return true;
            case 8: out = l4_penetration[row]; return true;
            case 9: out = l4_speed_limit[row]; return true;
            case 10: out = l4_threat_acc[row]; return true;
            default: return false;
            }
        }
        else
        {
            if (!struct_row_live(1u, ref64))
                return false;
            ++l5_struct_ops;
            switch (field_id)
            {
            case 0: out = l5_px[row]; return true;
            case 1: out = l5_py[row]; return true;
            case 2: out = l5_pz[row]; return true;
            case 3: out = l5_vx[row]; return true;
            case 4: out = l5_vy[row]; return true;
            case 5: out = l5_vz[row]; return true;
            case 6: out = l5_glow[row]; return true;
            default: return false;
            }
        }
    }

    inline bool write_field_f32(uint8_t expected_dom, uint64_t ref64, uint32_t field_id, float val) noexcept
    {
        if (struct_ref64_dom(ref64) != expected_dom || !std::isfinite(val))
            return false;
        const float cv = canon_f32(val);
        const uint32_t row = struct_ref64_row(ref64);
        if (expected_dom == 0)
        {
            if (!struct_row_live(0u, ref64) || struct_ref64_table(ref64) == kWorldTableId)
                return false;
            ++l4_struct_ops;
            switch (field_id)
            {
            case 0: l4_px[row] = cv; return true;
            case 1: l4_py[row] = cv; return true;
            case 2: l4_pz[row] = cv; return true;
            case 3: l4_vx[row] = cv; return true;
            case 4: l4_vy[row] = cv; return true;
            case 5: l4_vz[row] = cv; return true;
            case 6: l4_hp[row] = cv; return true;
            case 7: l4_armor[row] = cv; return true;
            case 8: l4_penetration[row] = cv; return true;
            case 9: l4_speed_limit[row] = cv; return true;
            case 10: l4_threat_acc[row] = cv; return true;
            default: return false;
            }
        }
        else
        {
            if (!struct_row_live(1u, ref64))
                return false;
            ++l5_struct_ops;
            switch (field_id)
            {
            case 0: l5_px[row] = cv; return true;
            case 1: l5_py[row] = cv; return true;
            case 2: l5_pz[row] = cv; return true;
            case 3: l5_vx[row] = cv; return true;
            case 4: l5_vy[row] = cv; return true;
            case 5: l5_vz[row] = cv; return true;
            case 6: l5_glow[row] = st8.clamp_light_intensity(cv); return true;
            default: return false;
            }
        }
    }

    // Exact single-lane deterministic zero-FMA f32 L4 seeker step (shared by scalar & chunk-vector!)
    inline float step_l4_lane(uint32_t i, float tx, float ty, float tz, float dt, float dmg_r2) noexcept
    {
        const float dx = tx - l4_px[i];
        const float dy = ty - l4_py[i];
        const float dz = tz - l4_pz[i];
        const float d2 = ((dx * dx) + (dy * dy)) + (dz * dz) + 0.0001f;
        const float inv_d = 1.0f / std::sqrt(d2);
        const float acc_scale = (2.5f * dt) * inv_d;
        const float nvx = canon_f32((l4_vx[i] * 0.95f) + (dx * acc_scale));
        const float nvy = canon_f32((l4_vy[i] * 0.95f) + (dy * acc_scale));
        const float nvz = canon_f32((l4_vz[i] * 0.95f) + (dz * acc_scale));
        const float npx = canon_f32(l4_px[i] + (nvx * dt));
        const float npy = canon_f32(l4_py[i] + (nvy * dt));
        const float npz = canon_f32(l4_pz[i] + (nvz * dt));
        const float nthreat = canon_f32(l4_threat_acc[i] + (dt * 0.5f));
        l4_vx[i] = nvx; l4_vy[i] = nvy; l4_vz[i] = nvz;
        l4_px[i] = npx; l4_py[i] = npy; l4_pz[i] = npz;
        l4_threat_acc[i] = nthreat;
        if (d2 < dmg_r2 && l4_hit_timer[i] <= 0.0f)
        {
            if (sim_cmd_count < kSimCount)
            {
                SimCmd32& cmd = sim_cmds[sim_cmd_count++];
                cmd.target_id = l4_hit_target[i];
                cmd.src_chunk = uint16_t(i >> 6);
                cmd.lane_seq  = uint16_t((i & 63u) << 10);
                cmd.kind      = 1u; // DAMAGE (Phase 4a allowlist)
                cmd.flags     = 0u;
                cmd.val0      = 12.5f;
                cmd.val1      = nthreat;
                cmd.px        = npx;
                cmd.py        = npy;
                cmd.pz        = npz;
            }
            l4_hit_timer[i] = 1.0f;
        }
        else
        {
            const float rem = l4_hit_timer[i] - dt;
            l4_hit_timer[i] = rem > 0.0f ? canon_f32(rem) : 0.0f;
        }
        return nthreat;
    }

    // Deterministic 6-level intra-chunk + fixed (2k, 2k+1) inter-chunk reduction over L4 seekers!
    inline float exec_l4_seeker_job(float tx, float ty, float tz, float dt, float dmg_r2) noexcept
    {
        ++l4_job_calls;
        sim_cmd_count = 0;
        constexpr uint32_t kNumChunks = kSimCount / kChunkLanes;
        float chunk_sums[kNumChunks]{};
        for (uint32_t c = 0; c < kNumChunks; ++c)
        {
            const uint32_t base = c * kChunkLanes;
            float lane_e[kChunkLanes];
            for (uint32_t l = 0; l < kChunkLanes; ++l)
                lane_e[l] = step_l4_lane(base + l, tx, ty, tz, dt, dmg_r2);
            // Fixed 6-level binary tree (64->32->16->8->4->2->1)
            for (uint32_t step = 32; step >= 1; step >>= 1)
                for (uint32_t k = 0; k < step; ++k)
                    lane_e[k] = canon_f32(lane_e[2 * k] + lane_e[2 * k + 1]);
            chunk_sums[c] = lane_e[0];
        }
        for (uint32_t step = kNumChunks >> 1; step >= 1; step >>= 1)
            for (uint32_t k = 0; k < step; ++k)
                chunk_sums[k] = canon_f32(chunk_sums[2 * k] + chunk_sums[2 * k + 1]);
        l4_reduce_threat = chunk_sums[0];
        return l4_reduce_threat;
    }

    // Exact single-lane deterministic L5 visual flock step (0 L4 mutation, mandatory ST8 light clamp!)
    inline float step_l5_lane(uint32_t i, float cx, float cy, float cz, float dt) noexcept
    {
        const float dx = cx - l5_px[i];
        const float dy = cy - l5_py[i];
        const float dz = cz - l5_pz[i];
        const float d2 = ((dx * dx) + (dy * dy)) + (dz * dz) + 0.25f;
        const float inv_d = 1.0f / std::sqrt(d2);
        const float nvx = canon_f32((l5_vx[i] * 0.96f) + (dx * (1.5f * dt) * inv_d));
        const float nvy = canon_f32((l5_vy[i] * 0.96f) + (dy * (1.5f * dt) * inv_d));
        const float nvz = canon_f32((l5_vz[i] * 0.96f) + (dz * (1.5f * dt) * inv_d));
        const float npx = canon_f32(l5_px[i] + (nvx * dt));
        const float npy = canon_f32(l5_py[i] + (nvy * dt));
        const float npz = canon_f32(l5_pz[i] + (nvz * dt));
        const float nglow = st8.clamp_light_intensity(canon_f32(l5_glow[i] + (inv_d * 4.0f)));
        l5_vx[i] = nvx; l5_vy[i] = nvy; l5_vz[i] = nvz;
        l5_px[i] = npx; l5_py[i] = npy; l5_pz[i] = npz;
        l5_glow[i] = nglow;
        if (stage_cmd_count < kStageCount)
        {
            StageCmd32& sc = stage_cmds[stage_cmd_count++];
            const bool is_light = ((i & 15u) == 0u);
            sc.op        = is_light ? STG_LIGHT_UPDATE : STG_MESH_INSTANCE;
            sc.flags     = is_light ? 1u : 0u; // bit0 = ST8_CHECKED
            sc.target_id = l5_id[i];
            sc.sort_key  = i;
            sc.px        = npx;
            sc.py        = npy;
            sc.pz        = npz;
            uint32_t gbits = 0;
            std::memcpy(&gbits, &nglow, sizeof(gbits));
            sc.aux0 = gbits;
            sc.aux1 = 0u;
        }
        return nglow;
    }

    inline uint32_t exec_l5_flock_job(float cx, float cy, float cz, float dt) noexcept
    {
        ++l5_job_calls;
        stage_cmd_count = 0;
        for (uint32_t i = 0; i < l5_count; ++i)
            (void)step_l5_lane(i, cx, cy, cz, dt);
        return stage_cmd_count;
    }

    // All state a script can change. l4_reduce_threat is left out: it is the return value of the last job.
    inline uint64_t state_digest() const noexcept
    {
        uint64_t h = 14695981039346656037ULL;
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i)
            {
                h ^= b[i];
                h *= 1099511628211ULL;
            }
        };
        mix(l4_px, sizeof(l4_px));
        mix(l4_py, sizeof(l4_py));
        mix(l4_pz, sizeof(l4_pz));
        mix(l4_vx, sizeof(l4_vx));
        mix(l4_vy, sizeof(l4_vy));
        mix(l4_vz, sizeof(l4_vz));
        mix(l4_threat_acc, sizeof(l4_threat_acc));
        mix(l4_hit_timer, sizeof(l4_hit_timer));
        mix(&sim_cmd_count, sizeof(sim_cmd_count));
        if (sim_cmd_count > 0)
            mix(sim_cmds, size_t(sim_cmd_count) * sizeof(SimCmd32));
        mix(l4_hp, sizeof(l4_hp));
        mix(l4_entity_id, sizeof(l4_entity_id));
        mix(l4_hit_target, sizeof(l4_hit_target));
        mix(l4_armor, sizeof(l4_armor));
        mix(l4_penetration, sizeof(l4_penetration));
        mix(l4_speed_limit, sizeof(l4_speed_limit));
        mix(l5_px, sizeof(l5_px));
        mix(l5_py, sizeof(l5_py));
        mix(l5_pz, sizeof(l5_pz));
        mix(l5_vx, sizeof(l5_vx));
        mix(l5_vy, sizeof(l5_vy));
        mix(l5_vz, sizeof(l5_vz));
        mix(l5_glow, sizeof(l5_glow));
        mix(l5_id, sizeof(l5_id));
        mix(&stage_cmd_count, sizeof(stage_cmd_count));
        if (stage_cmd_count > 0)
            mix(stage_cmds, size_t(stage_cmd_count) * sizeof(StageCmd32));
        const uint32_t words[6] = {l4_count, l5_count, l4_gen, l5_gen, next_kernel_id, structs_defined};
        mix(words, sizeof(words));
        mix_st8_state(mix, st8);
        return h;
    }
};
static_assert(offsetof(StageRenderCmdRing, host_magic) == 0, "StageRenderCmdRing::host_magic must be at offset 0");
static_assert(offsetof(SimJobsHost, host_magic) == 0, "SimJobsHost::host_magic must be at offset 0");

// ============================================================================
// 3e. SapphireHostApi v5.5 Living-World Frozen Wire Structs & LivingWorldBatchHost
//     10 zero-alloc alignas(16) LE wire structs, SO6-guarded LivingCmd32 (op >= 0x8000
//     unconditionally rejected), pure integer K11_sat SIGN_47 Q16 clearing,
//     constant-time 4-slot Disclosure allowlist, and zero-FMA field/habitat batching.
// ============================================================================
struct alignas(16) CitizenState48
{
    uint64_t citizen;           // [0..8)
    uint64_t needs_wealth_u64;  // [8..16)  low 32b: 4x u8 needs (hunger/energy/social/safety), hi 32b: wealth_u32
    uint32_t pad_flags;         // [16..20)
    uint32_t district_venue;    // [20..24) low 16b district_id | hi 16b venue_id
    uint32_t household_id;      // [24..28)
    uint32_t workplace_id;      // [28..32)
    uint32_t schedule_state;    // [32..36)
    uint32_t life_state;        // [36..40)
    uint32_t age_days;          // [40..44)
    uint32_t polity_lod_act;    // [44..48) low 16b polity_id | 8b lod | 8b activity
};
static_assert(sizeof(CitizenState48) == 48 && alignof(CitizenState48) == 16 &&
              offsetof(CitizenState48, needs_wealth_u64) == 8 && offsetof(CitizenState48, polity_lod_act) == 44,
              "CitizenState48 ABI mismatch");

struct alignas(16) SocialEdge32
{
    uint64_t target;            // [0..8)
    int16_t  axes_q15[8];       // [8..24)  affinity, trust, respect, fear, familiarity, romance, rivalry, commitment
    uint32_t last_edit_sec;     // [24..28)
    uint16_t status_flags_rev;  // [28..30)
    int16_t  jealousy_q15;      // [30..32)
};
static_assert(sizeof(SocialEdge32) == 32 && alignof(SocialEdge32) == 16 &&
              offsetof(SocialEdge32, axes_q15) == 8 && offsetof(SocialEdge32, jealousy_q15) == 30,
              "SocialEdge32 ABI mismatch");

struct alignas(16) MarketRow32
{
    int32_t  price_q16;         // [0..4)
    int32_t  target_q16;        // [4..8)
    uint32_t supply;            // [8..12)
    uint32_t demand;            // [12..16)
    uint16_t district_id;       // [16..18)
    uint16_t commodity_id;      // [18..20)
    uint16_t tariff_bps;        // [20..22)
    uint16_t mint_flags;        // [22..24)
    uint32_t last_gen;          // [24..28)
    int32_t  ema_delta_q16;     // [28..32)
};
static_assert(sizeof(MarketRow32) == 32 && alignof(MarketRow32) == 16 &&
              offsetof(MarketRow32, district_id) == 16 && offsetof(MarketRow32, ema_delta_q16) == 28,
              "MarketRow32 ABI mismatch");

struct alignas(16) TradeOrder32
{
    uint64_t actor_or_ent;      // [0..8)
    uint16_t district_id;       // [8..10)
    uint8_t  commodity_id;      // [10..11)
    uint8_t  mint_id;           // [11..12) 0 = the district's currency
    uint16_t side_flags;        // [12..14) 0=buy, 1=sell, 2=convoy, 3=price_cap
    uint16_t qty;               // [14..16)
    int32_t  limit_price_q16;   // [16..20)
    uint32_t expected_gen;      // [20..24)
    uint32_t expiry_rel_ticks;  // [24..28)
    uint32_t nonce;             // [28..32)
};
static_assert(sizeof(TradeOrder32) == 32 && alignof(TradeOrder32) == 16 &&
              offsetof(TradeOrder32, limit_price_q16) == 16 && offsetof(TradeOrder32, nonce) == 28,
              "TradeOrder32 ABI mismatch");

struct alignas(16) PolityState48
{
    uint64_t polity;                   // [0..8)
    uint32_t veto_mask;                // [8..12)
    uint32_t dissent_mask;             // [12..16)
    int64_t  treasury_q16;             // [16..24)
    uint16_t legitimacy_q16;           // [24..26)
    uint16_t coercion_q16;             // [26..28)
    uint16_t kuran_slack_q16;          // [28..30)
    uint16_t coalition_margin_q16;     // [30..32)
    int16_t  strain_i16;               // [32..34)
    uint16_t uncertainty_u16;          // [34..36)
    uint16_t tax_bps;                  // [36..38)
    uint16_t tariff_bps;               // [38..40)
    uint16_t districts;                // [40..42)
    uint16_t active_wars;              // [42..44)
    uint8_t  loyalty_org_bloc_form[4]; // [44..48)
};
static_assert(sizeof(PolityState48) == 48 && alignof(PolityState48) == 16 &&
              offsetof(PolityState48, treasury_q16) == 16 && offsetof(PolityState48, loyalty_org_bloc_form) == 44,
              "PolityState48 ABI mismatch");

struct alignas(16) ScheduleSlot32
{
    uint64_t citizen;           // [0..8)
    uint32_t venue_id;          // [8..12)
    uint32_t next_due_sec;      // [12..16)
    uint16_t activity_id;       // [16..18)
    uint16_t pattern_id;        // [18..20)
    uint16_t district_id;       // [20..22)
    uint16_t flags;             // [22..24)
    uint32_t ticket_lo;         // [24..28)
    uint32_t priority_q16;      // [28..32)
};
static_assert(sizeof(ScheduleSlot32) == 32 && alignof(ScheduleSlot32) == 16 &&
              offsetof(ScheduleSlot32, activity_id) == 16 && offsetof(ScheduleSlot32, priority_q16) == 28,
              "ScheduleSlot32 ABI mismatch");

struct alignas(16) HabitatRow32
{
    uint64_t zone;              // [0..8)
    uint16_t species_id;        // [8..10)
    uint16_t biome_id;          // [10..12)
    int32_t  biomass_q16;       // [12..16)
    int32_t  carrying_cap_q16;  // [16..20)
    int32_t  growth_q16;        // [20..24)
    uint16_t outbreak_q8;       // [24..26)
    uint16_t harvest_q8;        // [26..28)
    uint32_t flags;             // [28..32)
};
static_assert(sizeof(HabitatRow32) == 32 && alignof(HabitatRow32) == 16 &&
              offsetof(HabitatRow32, biomass_q16) == 12 && offsetof(HabitatRow32, flags) == 28,
              "HabitatRow32 ABI mismatch");

struct alignas(16) FieldSample32
{
    float    px, py, pz;        // [0..12)
    uint32_t channel_mask;      // [12..16)
    float    vals[4];           // [16..32)
};
static_assert(sizeof(FieldSample32) == 32 && alignof(FieldSample32) == 16 &&
              offsetof(FieldSample32, channel_mask) == 12 && offsetof(FieldSample32, vals) == 16,
              "FieldSample32 ABI mismatch");

struct alignas(16) LivingCmd32
{
    uint16_t op;                // [0..2)  1..=8 valid; op == 0 || op >= 0x8000 rejected (SO6-sealed!)
    uint16_t flags;             // [2..4)  0
    uint32_t aux_u32;           // [4..8)
    uint64_t subject;           // [8..16)
    uint64_t target_or_ref;     // [16..24)
    int32_t  val0_i32;          // [24..28)
    int32_t  val1_i32;          // [28..32)
};
static_assert(sizeof(LivingCmd32) == 32 && alignof(LivingCmd32) == 16 &&
              offsetof(LivingCmd32, subject) == 8 && offsetof(LivingCmd32, val1_i32) == 28,
              "LivingCmd32 ABI mismatch");

struct alignas(16) MapPinCmd32
{
    float    px, py, pz;        // [0..12)
    uint32_t rgba32;            // [12..16)
    uint32_t icon_kind_id;      // [16..20)
    uint32_t polity_or_district;// [20..24)
    uint32_t scale_q16;         // [24..28)
    uint32_t flags;             // [28..32)
};
static_assert(sizeof(MapPinCmd32) == 32 && alignof(MapPinCmd32) == 16 &&
              offsetof(MapPinCmd32, rgba32) == 12 && offsetof(MapPinCmd32, flags) == 28,
              "MapPinCmd32 ABI mismatch");

enum LivingCmdOp : uint16_t
{
    LW_OP_NEED_DELTA    = 1,
    LW_OP_SFDB_DELTA    = 2,
    LW_OP_RUMOR_QUEUE   = 3,
    LW_OP_SCHEDULE_EXC  = 4,
    LW_OP_POLITY_STRAIN = 5,
    LW_OP_HABITAT_DELTA = 6,
    LW_OP_FIELD_INJECT  = 7,
    LW_OP_ECON_TARIFF   = 8,
    LW_OP_SO6_SEALED    = 0x8000u,
};

// Pure integer K11_sat SIGN_47 Q16 fixed-point multiply-shift: exact cross-ISA, 0 FP, 0 UB!
inline int32_t k11_sat_mul_q16(int32_t a_q16, int32_t b_q16) noexcept
{
    const uint64_t prod = static_cast<uint64_t>(static_cast<int64_t>(a_q16) * static_cast<int64_t>(b_q16));
    const int64_t shifted = static_cast<int64_t>(((prod >> 16) ^ 0x0000800000000000ULL) - 0x0000800000000000ULL);
    if (shifted < 16384LL)
        return 16384;
    if (shifted > 268435456LL)
        return 268435456;
    return static_cast<int32_t>(shifted);
}

inline int16_t clamp_q15(int64_t v) noexcept
{
    if (v < -32768) return -32768;
    if (v > 32767) return 32767;
    return static_cast<int16_t>(v);
}

struct alignas(64) LivingWorldBatchHost
{
    static constexpr uint32_t kHostMagic       = 0x534C5748u; // "SLWH"
    static constexpr uint32_t kNumCitizens     = 256;
    static constexpr uint32_t kNumMarkets      = 64;
    static constexpr uint32_t kNumPolities     = 32;
    static constexpr uint32_t kNumHabitats     = 64;
    static constexpr uint32_t kNumFields       = 64;
    static constexpr uint32_t kDisclosureSlots = 4;

    uint32_t host_magic     = kHostMagic;
    uint32_t host_magic_pad = 0;

    uint64_t grant_mask        = kGrantAll;
    uint64_t fastcall_hits     = 0;
    uint64_t batch_calls       = 0;
    uint64_t scalar_calls      = 0;
    uint64_t cmds_processed    = 0;
    uint64_t cmds_rejected     = 0;
    uint64_t disclosure_probes = 0;

    bool     confirmed_tick = true;
    uint32_t cal_year       = 1;
    uint32_t cal_day        = 1;
    uint32_t cal_hour       = 8;
    uint32_t cal_min        = 0;
    uint32_t cal_season     = 0;
    uint64_t cal_tick       = 100;

    uint64_t living_overlay_flags = 0;
    uint32_t map_pins_count       = 0;
    uint32_t territory_districts  = 0;
    uint32_t rumors_queued        = 0;
    uint32_t facts_requested      = 0;
    uint32_t quests_spawned       = 0;
    uint32_t treaties_active      = 0;

    alignas(64) CitizenState48 citizens[kNumCitizens]{};
    alignas(64) SocialEdge32   edges[kNumCitizens]{};
    alignas(64) ScheduleSlot32 schedules[kNumCitizens]{};
    alignas(64) MarketRow32    markets[kNumMarkets]{};
    alignas(64) PolityState48  polities[kNumPolities]{};
    alignas(64) HabitatRow32   habitats[kNumHabitats]{};
    alignas(64) FieldSample32  fields[kNumFields]{};

    // Constant-time 4-slot DisclosureMapV2 allowlist (strictly fixed 4 probes, 0 early exit!)
    uint64_t disclosure_allow[kDisclosureSlots]{};
    uint32_t disclosure_vals[kDisclosureSlots]{};

    void init_scene() noexcept
    {
        grant_mask = kGrantAll;
        fastcall_hits = 0;
        batch_calls = 0;
        scalar_calls = 0;
        cmds_processed = 0;
        cmds_rejected = 0;
        disclosure_probes = 0;
        confirmed_tick = true;
        cal_year = 1;
        cal_day = 1;
        cal_hour = 8;
        cal_min = 0;
        cal_season = 0;
        cal_tick = 100;
        living_overlay_flags = 0;
        map_pins_count = 0;
        territory_districts = 0;
        rumors_queued = 0;
        facts_requested = 0;
        quests_spawned = 0;
        treaties_active = 4;

        for (uint32_t i = 0; i < kNumCitizens; ++i)
        {
            const uint32_t dist = i & 7u;
            const uint32_t pol  = i & 31u;
            const uint32_t hunger = 180u - (i & 31u);
            const uint32_t energy = 200u - ((i * 3u) & 31u);
            const uint32_t social = 150u + (i & 15u);
            const uint32_t safety = 210u;
            const uint32_t wealth = 1000u + i * 25u;
            CitizenState48& c = citizens[i];
            c.citizen = pack_handle64(i, 1u, KIND_CITIZEN);
            c.needs_wealth_u64 = (uint64_t(wealth) << 32) |
                                 (hunger & 0xFFu) | ((energy & 0xFFu) << 8) |
                                 ((social & 0xFFu) << 16) | ((safety & 0xFFu) << 24);
            c.pad_flags = ((i & 3u) << 16) | 0x0001u;
            c.district_venue = (dist & 0xFFFFu) | (((i & 15u) + 1u) << 16);
            c.household_id = (i >> 2) + 1u;
            c.workplace_id = (i >> 3) + 1u;
            c.schedule_state = (i % 6u);
            c.life_state = 1u;
            c.age_days = 7300u + i * 37u;
            c.polity_lod_act = (pol & 0xFFFFu) | ((i < 64 ? 0u : 1u) << 16) | ((i % 6u) << 24);

            SocialEdge32& e = edges[i];
            e.target = pack_handle64((i + 1u) & (kNumCitizens - 1u), 1u, KIND_CITIZEN);
            e.axes_q15[0] = static_cast<int16_t>(4000 + int32_t((i * 137u) & 4095u));  // affinity
            e.axes_q15[1] = static_cast<int16_t>(3000 + int32_t((i * 89u) & 2047u));   // trust
            e.axes_q15[2] = static_cast<int16_t>(2000 + int32_t((i * 53u) & 1023u));   // respect
            e.axes_q15[3] = static_cast<int16_t>(500);                                  // fear
            e.axes_q15[4] = static_cast<int16_t>(6000);                                 // familiarity
            e.axes_q15[5] = static_cast<int16_t>(0);                                    // romance
            e.axes_q15[6] = static_cast<int16_t>(250);                                  // rivalry
            e.axes_q15[7] = static_cast<int16_t>(1000);                                 // commitment
            e.last_edit_sec = 3600u + i * 10u;
            e.status_flags_rev = 0x0102u;
            e.jealousy_q15 = 128;

            ScheduleSlot32& sc = schedules[i];
            sc.citizen = c.citizen;
            sc.venue_id = (i & 15u) + 1u;
            sc.next_due_sec = 7200u + i * 15u;
            sc.activity_id = static_cast<uint16_t>(i % 6u);
            sc.pattern_id = static_cast<uint16_t>(i & 3u);
            sc.district_id = static_cast<uint16_t>(dist);
            sc.flags = 1u;
            sc.ticket_lo = i + 1u;
            sc.priority_q16 = 65536u;
        }

        for (uint32_t i = 0; i < kNumMarkets; ++i)
        {
            MarketRow32& m = markets[i];
            m.price_q16 = static_cast<int32_t>((100 + int32_t((i * 11u) & 63u)) << 16);
            m.target_q16 = m.price_q16;
            m.supply = 500u + (i * 17u);
            m.demand = 480u + (i * 19u);
            m.district_id = static_cast<uint16_t>(i >> 3);
            m.commodity_id = static_cast<uint16_t>(i & 7u);
            m.tariff_bps = static_cast<uint16_t>(250u + (i & 7u) * 50u);
            m.mint_flags = 1u;
            m.last_gen = 1u;
            m.ema_delta_q16 = 0;
        }

        for (uint32_t i = 0; i < kNumPolities; ++i)
        {
            PolityState48& p = polities[i];
            p.polity = pack_handle64(i, 1u, KIND_POLITY);
            p.veto_mask = (i & 3u) ? 0x05u : 0x01u;
            p.dissent_mask = (i & 7u) << 1;
            p.treasury_q16 = static_cast<int64_t>(50000 + i * 2500) << 16;
            p.legitimacy_q16 = static_cast<uint16_t>(48000u - (i * 200u));
            p.coercion_q16 = static_cast<uint16_t>(16000u + (i * 150u));
            p.kuran_slack_q16 = 12000u;
            p.coalition_margin_q16 = 8000u;
            p.strain_i16 = static_cast<int16_t>(120 + int32_t(i * 15u));
            p.uncertainty_u16 = 4096u;
            p.tax_bps = static_cast<uint16_t>(800u + (i & 7u) * 100u);
            p.tariff_bps = static_cast<uint16_t>(300u + (i & 3u) * 50u);
            p.districts = static_cast<uint16_t>(1u + (i & 3u));
            p.active_wars = (i & 15u) == 0u ? 1u : 0u;
            p.loyalty_org_bloc_form[0] = 200u;
            p.loyalty_org_bloc_form[1] = 3u;
            p.loyalty_org_bloc_form[2] = 4u;
            p.loyalty_org_bloc_form[3] = static_cast<uint8_t>(i % 12u);
        }

        for (uint32_t i = 0; i < kNumHabitats; ++i)
        {
            HabitatRow32& h = habitats[i];
            h.zone = pack_handle64(i, 1u, KIND_ZONE);
            h.species_id = static_cast<uint16_t>(i & 15u);
            h.biome_id = static_cast<uint16_t>(i >> 4);
            h.biomass_q16 = static_cast<int32_t>((400 + int32_t(i * 7u)) << 16);
            h.carrying_cap_q16 = static_cast<int32_t>(1000 << 16);
            h.growth_q16 = static_cast<int32_t>(3276 + int32_t((i & 7u) * 512u));
            h.outbreak_q8 = static_cast<uint16_t>(i & 7u);
            h.harvest_q8 = static_cast<uint16_t>(4u + (i & 3u));
            h.flags = 1u;
        }

        for (uint32_t i = 0; i < kNumFields; ++i)
        {
            FieldSample32& f = fields[i];
            f.px = canon_f32(float(i & 7u) * 32.0f);
            f.py = 0.0f;
            f.pz = canon_f32(float(i >> 3) * 32.0f);
            f.channel_mask = 0x0Fu;
            f.vals[0] = canon_f32(20.0f + float(i & 7u) * 0.5f); // thermal
            f.vals[1] = canon_f32(0.45f + float(i >> 3) * 0.04f); // moisture
            f.vals[2] = canon_f32(0.15f); // aether
            f.vals[3] = canon_f32(0.02f); // toxin
        }

        for (uint32_t i = 0; i < kDisclosureSlots; ++i)
        {
            disclosure_allow[i] = pack_fact_token64(static_cast<uint16_t>(100u + i), 1u, KIND_FACT);
            disclosure_vals[i] = 0xD15C0001u + i;
        }
    }

    // Constant-time 4-slot DisclosureMapV2 lookup (NO early exit; always 4 probes!)
    inline uint32_t lookup_disclosure_ct(uint64_t fact_token, uint32_t& probes_out) noexcept
    {
        uint32_t out = 0u;
        for (uint32_t i = 0; i < kDisclosureSlots; ++i)
        {
            const uint32_t eq = (disclosure_allow[i] == fact_token) ? 0xFFFFFFFFu : 0u;
            out |= (disclosure_vals[i] & eq);
            ++probes_out;
        }
        disclosure_probes += kDisclosureSlots;
        return out;
    }

    inline bool try_time_skip(uint32_t days) noexcept
    {
        if (!confirmed_tick || days == 0u || days > 36500u)
            return false;
        cal_day += days;
        while (cal_day > 360u)
        {
            cal_day -= 360u;
            ++cal_year;
        }
        cal_season = ((cal_day - 1u) / 90u) & 3u;
        cal_tick += uint64_t(days) * 86400ULL;
        ++cmds_processed;
        return true;
    }

    // --- Shared Deterministic Lane Operators (identical for scalar Arm A & batch/kernel Arm B!) ---
    static inline uint32_t apply_hunger_delta(CitizenState48& c, int32_t need_delta) noexcept
    {
        int64_t hunger = static_cast<int64_t>(c.needs_wealth_u64 & 0xFFu) + need_delta;
        if (hunger < 0) hunger = 0;
        if (hunger > 255) hunger = 255;
        c.needs_wealth_u64 = (c.needs_wealth_u64 & ~uint64_t(0xFFu)) | uint64_t(hunger);
        return static_cast<uint32_t>(hunger);
    }

    // The private benchmark advances a day. A public need delta changes only hunger.
    inline uint32_t step_citizen_lane(uint32_t idx, int32_t need_delta) noexcept
    {
        CitizenState48& c = citizens[idx & (kNumCitizens - 1u)];
        const uint32_t hunger = apply_hunger_delta(c, need_delta);
        int32_t energy = static_cast<int32_t>((c.needs_wealth_u64 >> 8) & 0xFFu) - 1;
        if (energy < 0) energy = 0;
        c.needs_wealth_u64 = (c.needs_wealth_u64 & ~uint64_t(0xFF00u)) | (uint64_t(energy) << 8);
        c.age_days += 1u;
        return hunger + uint32_t(energy);
    }

    inline int32_t step_edge_lane(uint32_t idx, int32_t aff_delta, int32_t trust_delta) noexcept
    {
        SocialEdge32& e = edges[idx & (kNumCitizens - 1u)];
        e.axes_q15[0] = clamp_q15(int64_t(e.axes_q15[0]) + aff_delta);
        e.axes_q15[1] = clamp_q15(int64_t(e.axes_q15[1]) + trust_delta);
        e.last_edit_sec += 60u;
        return int32_t(e.axes_q15[0]) + int32_t(e.axes_q15[1]);
    }

    inline int32_t step_market_order(uint32_t m_idx, uint16_t side_flags, uint16_t qty, int32_t limit_q16) noexcept
    {
        MarketRow32& m = markets[m_idx & (kNumMarkets - 1u)];
        const bool is_buy = ((side_flags & 3u) == 0u);
        if (is_buy && m.price_q16 <= limit_q16)
        {
            m.demand += qty;
            if (m.supply > qty) m.supply -= qty; else m.supply = 1u;
        }
        else if (!is_buy && m.price_q16 >= limit_q16)
        {
            m.supply += qty;
        }
        // Pure integer K11_sat SIGN_47 Q16 price clearing step (0 FP, 0 FMA!). The ratio is capped at 16,
        // and every step is 64-bit, so no supply or demand value can overflow it.
        uint64_t ratio = (uint64_t(m.demand) + 1u) << 16;
        ratio /= uint64_t(m.supply) + 1u;
        if (ratio > (16u << 16))
            ratio = 16u << 16;
        const int32_t ratio_q16 = static_cast<int32_t>(ratio);
        const int32_t next_p = k11_sat_mul_q16(m.price_q16, static_cast<int32_t>((int64_t(65536) * 3 + ratio_q16) >> 2));
        m.ema_delta_q16 = next_p - m.price_q16;
        m.price_q16 = next_p;
        ++m.last_gen;
        return m.price_q16;
    }

    inline int32_t step_polity_lane(uint32_t p_idx, int32_t strain_delta, int32_t tax_delta_bps) noexcept
    {
        PolityState48& p = polities[p_idx & (kNumPolities - 1u)];
        int64_t st = int64_t(p.strain_i16) + strain_delta;
        if (st < -32768) st = -32768;
        if (st > 32767) st = 32767;
        p.strain_i16 = static_cast<int16_t>(st);
        int64_t tb = int64_t(p.tax_bps) + tax_delta_bps;
        if (tb < 0) tb = 0;
        if (tb > 10000) tb = 10000;
        p.tax_bps = static_cast<uint16_t>(tb);
        p.treasury_q16 += int64_t(p.districts) * int64_t(p.tax_bps) * 64LL;
        return int32_t(p.strain_i16);
    }

    inline int32_t step_habitat_lane(uint32_t h_idx, int32_t bio_delta_q16) noexcept
    {
        HabitatRow32& h = habitats[h_idx & (kNumHabitats - 1u)];
        int64_t nb = int64_t(h.biomass_q16) + int64_t(h.growth_q16) + int64_t(bio_delta_q16);
        if (nb < 0) nb = 0;
        if (nb > h.carrying_cap_q16) nb = h.carrying_cap_q16;
        h.biomass_q16 = static_cast<int32_t>(nb);
        return h.biomass_q16;
    }

    inline float step_field_lane(uint32_t f_idx, float thermal_delta, float moisture_delta) noexcept
    {
        FieldSample32& f = fields[f_idx & (kNumFields - 1u)];
        const float nt = canon_f32(f.vals[0] + canon_f32(thermal_delta));
        const float nm = canon_f32(f.vals[1] + canon_f32(moisture_delta));
        f.vals[0] = nt < -50.0f ? -50.0f : (nt > 80.0f ? 80.0f : nt);
        f.vals[1] = nm < 0.0f ? 0.0f : (nm > 1.0f ? 1.0f : nm);
        return canon_f32(f.vals[0] + f.vals[1]);
    }

    // SO6-guarded LivingCmd32 dispatcher: op == 0 || op >= 0x8000 unconditionally rejected!
    inline bool apply_living_cmd(const LivingCmd32& cmd) noexcept
    {
        if (cmd.op == 0u || cmd.op >= LW_OP_SO6_SEALED)
        {
            ++cmds_rejected;
            return false;
        }
        const uint32_t slot = handle64_index(cmd.subject);
        switch (cmd.op)
        {
        case LW_OP_NEED_DELTA:
            if (slot >= kNumCitizens || cmd.subject != citizens[slot].citizen)
                return false;
            (void)apply_hunger_delta(citizens[slot], cmd.val0_i32);
            break;
        case LW_OP_SFDB_DELTA:
            (void)step_edge_lane(slot, cmd.val0_i32, cmd.val1_i32);
            break;
        case LW_OP_RUMOR_QUEUE:
            ++rumors_queued;
            break;
        case LW_OP_SCHEDULE_EXC:
            schedules[slot & (kNumCitizens - 1u)].activity_id = static_cast<uint16_t>(cmd.val0_i32);
            break;
        case LW_OP_POLITY_STRAIN:
            (void)step_polity_lane(slot, cmd.val0_i32, cmd.val1_i32);
            break;
        case LW_OP_HABITAT_DELTA:
            (void)step_habitat_lane(slot, cmd.val0_i32);
            break;
        case LW_OP_FIELD_INJECT: {
            float td = 0.0f, md = 0.0f;
            std::memcpy(&td, &cmd.val0_i32, sizeof(td));
            std::memcpy(&md, &cmd.val1_i32, sizeof(md));
            (void)step_field_lane(slot, td, md);
            break;
        }
        case LW_OP_ECON_TARIFF: {
            MarketRow32& m = markets[slot & (kNumMarkets - 1u)];
            int64_t t = int64_t(m.tariff_bps) + cmd.val0_i32;
            if (t < 0) t = 0;
            if (t > 10000) t = 10000;
            m.tariff_bps = static_cast<uint16_t>(t);
            break;
        }
        default:
            ++cmds_rejected;
            return false;
        }
        ++cmds_processed;
        return true;
    }

    // Ops a domain may submit: bit n = LivingCmdOp n.
    static constexpr uint32_t kOpsSocial   = (1u << LW_OP_NEED_DELTA) | (1u << LW_OP_SFDB_DELTA) | (1u << LW_OP_RUMOR_QUEUE);
    static constexpr uint32_t kOpsLiving   = (1u << LW_OP_SCHEDULE_EXC) | (1u << LW_OP_HABITAT_DELTA);
    static constexpr uint32_t kOpsPolitics = 1u << LW_OP_POLITY_STRAIN;
    static constexpr uint32_t kOpsFields   = 1u << LW_OP_FIELD_INJECT;
    static constexpr uint32_t kOpsEconomy  = 1u << LW_OP_ECON_TARIFF;
    static constexpr uint32_t ops_for_grant(uint64_t grant) noexcept
    {
        return grant == kGrantSimSocial   ? kOpsSocial
             : grant == kGrantSimLiving   ? kOpsLiving
             : grant == kGrantSimPolitics ? kOpsPolitics
             : grant == kGrantSimFields   ? kOpsFields
             : grant == kGrantSimEconomy  ? kOpsEconomy
                                          : 0u;
    }

    // True when the subject of a LivingCmd32 names a row of the table that its op changes: a citizen for ops 1..4,
    // a polity for 5, a zone for 6. For op 7 it has kind ZoneId and its index is the field cell. For op 8 it has kind
    // DistrictId and its index is the market row, district_id * 8 + commodity_id. Every row of this scene is generation 1.
    static inline bool living_subject_ok(uint16_t op, uint64_t subject) noexcept
    {
        uint32_t rows = 0u;
        uint8_t kind = 0u;
        switch (op)
        {
        case LW_OP_NEED_DELTA:
        case LW_OP_SFDB_DELTA:
        case LW_OP_RUMOR_QUEUE:
        case LW_OP_SCHEDULE_EXC:  rows = kNumCitizens; kind = KIND_CITIZEN;  break;
        case LW_OP_POLITY_STRAIN: rows = kNumPolities; kind = KIND_POLITY;   break;
        case LW_OP_HABITAT_DELTA: rows = kNumHabitats; kind = KIND_ZONE;     break;
        case LW_OP_FIELD_INJECT:  rows = kNumFields;   kind = KIND_ZONE;     break;
        case LW_OP_ECON_TARIFF:   rows = kNumMarkets;  kind = KIND_DISTRICT; break;
        default: return false;
        }
        const uint32_t slot = handle64_index(subject);
        return slot < rows && subject == pack_handle64(slot, 1u, kind);
    }

    // Why a batch is refused, by its first bad command: "so6_denied" for a sealed op (op >= 0x8000),
    // "invalid_arg" for an op outside `allowed_mask`, a flag, a subject that names no row of the op's table, a
    // non-finite FIELD_INJECT delta or a SCHEDULE_EXC activity above 65535. A delta may have any value: the row clamps its sum.
    // nullptr = accepted.
    inline const char* living_cmds_error(const uint8_t* raw, uint32_t count, uint32_t allowed_mask) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            LivingCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(LivingCmd32), sizeof(LivingCmd32));
            if (cmd.op >= LW_OP_SO6_SEALED)
                return "so6_denied";
            if (cmd.op == 0u || cmd.op > LW_OP_ECON_TARIFF || ((allowed_mask >> cmd.op) & 1u) == 0u || cmd.flags != 0u ||
                !living_subject_ok(cmd.op, cmd.subject) ||
                (cmd.op == LW_OP_NEED_DELTA && cmd.subject != citizens[handle64_index(cmd.subject)].citizen) ||
                (cmd.op == LW_OP_SCHEDULE_EXC && (cmd.val0_i32 < 0 || cmd.val0_i32 > 0xFFFF)))
                return "invalid_arg";
            if (cmd.op == LW_OP_FIELD_INJECT)
            {
                float td = 0.0f, md = 0.0f;
                std::memcpy(&td, &cmd.val0_i32, sizeof(td));
                std::memcpy(&md, &cmd.val1_i32, sizeof(md));
                if (!std::isfinite(td) || !std::isfinite(md))
                    return "invalid_arg";
            }
        }
        return nullptr;
    }
    inline bool validate_living_cmds_bytes(const uint8_t* raw, uint32_t count, uint32_t allowed_mask) const noexcept
    {
        return living_cmds_error(raw, count, allowed_mask) == nullptr;
    }

    // Atomic batch drain: one refused command refuses the ENTIRE batch with ZERO mutations
    // (no partial apply, no fastcall-fallback double-apply!). Returns `count`, or 0 for a refused batch.
    inline uint32_t drain_living_cmds_bytes(const uint8_t* raw, uint32_t count, uint32_t allowed_mask) noexcept
    {
        ++batch_calls;
        if (!validate_living_cmds_bytes(raw, count, allowed_mask))
        {
            ++cmds_rejected;
            return 0u;
        }
        uint32_t ok = 0u;
        for (uint32_t i = 0; i < count; ++i)
        {
            LivingCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(LivingCmd32), sizeof(LivingCmd32));
            if (apply_living_cmd(cmd))
                ++ok;
        }
        return ok;
    }

    // The trader of an order: a citizen row of this scene, or an entity, an actor or an enterprise with a
    // generation (this host has no table of those three).
    static inline bool trader_ok(uint64_t h) noexcept
    {
        const uint32_t slot = handle64_index(h);
        const uint8_t kind = handle64_kind(h);
        if (kind == KIND_CITIZEN)
            return slot < kNumCitizens && h == pack_handle64(slot, 1u, KIND_CITIZEN);
        return (kind == KIND_ENTITY || kind == KIND_ACTOR || kind == KIND_ENTERPRISE) && handle64_gen(h) != 0u;
    }

    // "invalid_arg" when an order names no market (district, commodity, mint), an undefined side or no trader, or
    // was made for another generation of its market. Every order is compared with the market as it is before the
    // batch. nullptr = accepted; nothing is written.
    inline const char* trade_orders_error(const uint8_t* raw, uint32_t count) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            TradeOrder32 ord{};
            std::memcpy(&ord, raw + size_t(i) * sizeof(TradeOrder32), sizeof(TradeOrder32));
            if (ord.district_id > 7u || ord.commodity_id > 7u || ord.mint_id > 1u || // this host has mint 1 only
                ord.side_flags > 3u || !trader_ok(ord.actor_or_ent) ||
                ord.expected_gen != markets[(uint32_t(ord.district_id) << 3) | ord.commodity_id].last_gen)
                return "invalid_arg";
        }
        return nullptr;
    }

    // Returns `count`, or 0 for a refused batch, which changes no market.
    inline uint32_t drain_trade_orders_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        if (trade_orders_error(raw, count))
        {
            ++cmds_rejected;
            return 0u;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            TradeOrder32 ord{};
            std::memcpy(&ord, raw + size_t(i) * sizeof(TradeOrder32), sizeof(TradeOrder32));
            ++cmds_processed;
            const uint32_t m_idx = (uint32_t(ord.district_id) << 3) | ord.commodity_id;
            (void)step_market_order(m_idx, ord.side_flags, ord.qty, ord.limit_price_q16);
        }
        return count;
    }

    // Shared by Stage.map.submit_pins_batch and Stage.debug.draw_living_batch: finite positions, and flags 0,
    // because no flag bit is defined.
    static inline const char* map_pins_error(const uint8_t* raw, uint32_t count) noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            MapPinCmd32 pin{};
            std::memcpy(&pin, raw + size_t(i) * sizeof(pin), sizeof(pin));
            if (!std::isfinite(pin.px) || !std::isfinite(pin.py) || !std::isfinite(pin.pz) || pin.flags != 0u)
                return "invalid_arg";
        }
        return nullptr;
    }

    // --- Batch reads. Row i is the row that id i names; an id of the wrong kind, range or generation gives a
    // zero row. Each returns `count`, or 0 with no row written when the ids and the rows overlap. ---
    template<typename Row>
    inline uint32_t read_rows_by_handle(const Row* rows, uint32_t num_rows, uint8_t kind,
                                        const uint8_t* ids, uint8_t* out, uint32_t count) noexcept
    {
        if (ranges_overlap(ids, size_t(count) * sizeof(uint64_t), out, size_t(count) * sizeof(Row)))
        {
            ++cmds_rejected;
            return 0u;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            uint64_t h = 0;
            std::memcpy(&h, ids + size_t(i) * sizeof(h), sizeof(h));
            const uint32_t slot = handle64_index(h);
            Row row{};
            if (slot < num_rows && h == pack_handle64(slot, 1u, kind)) // every row of this scene is generation 1
                row = rows[slot];
            std::memcpy(out + size_t(i) * sizeof(Row), &row, sizeof(Row));
        }
        return count;
    }

    inline uint32_t read_citizens_batch_bytes(const uint8_t* ids, uint8_t* out, uint32_t count) noexcept
    {
        ++batch_calls;
        return read_rows_by_handle(citizens, kNumCitizens, KIND_CITIZEN, ids, out, count);
    }

    // Citizens of one district in slot order, at most max_count; returns the number written. 0 for a bad handle.
    inline uint32_t read_citizens_in_district_bytes(uint64_t district, uint8_t* out, uint32_t max_count) noexcept
    {
        ++batch_calls;
        uint32_t n = 0;
        if (handle64_kind(district) != KIND_DISTRICT)
            return 0;
        const uint32_t want = handle64_index(district);
        for (uint32_t i = 0; i < kNumCitizens && n < max_count; ++i)
            if ((citizens[i].district_venue & 0xFFFFu) == want)
                std::memcpy(out + size_t(n++) * sizeof(CitizenState48), &citizens[i], sizeof(CitizenState48));
        return n;
    }

    // This scene links the citizens in a ring with one edge record each: row k is the record k places after
    // the owner's own. Returns the number of rows written: at most the ring, and 0 for a bad owner.
    inline uint32_t read_edges_batch_bytes(uint64_t owner, uint8_t* out, uint32_t count) noexcept
    {
        ++batch_calls;
        const uint32_t slot = handle64_index(owner);
        const bool ok = slot < kNumCitizens && owner == pack_handle64(slot, 1u, KIND_CITIZEN);
        const uint32_t rows = !ok ? 0u : count < kNumCitizens ? count : kNumCitizens;
        for (uint32_t k = 0; k < rows; ++k)
            std::memcpy(out + size_t(k) * sizeof(SocialEdge32), &edges[(slot + k) & (kNumCitizens - 1u)], sizeof(SocialEdge32));
        return rows;
    }

    // Keys are 4 bytes each: district_id u16, commodity_id u8, mint_id u8 (0 = the district's currency).
    inline uint32_t read_markets_batch_bytes(const uint8_t* keys, uint8_t* out, uint32_t count) noexcept
    {
        ++batch_calls;
        if (ranges_overlap(keys, size_t(count) * 4u, out, size_t(count) * sizeof(MarketRow32)))
        {
            ++cmds_rejected;
            return 0u;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            uint16_t district = 0;
            std::memcpy(&district, keys + size_t(i) * 4u, sizeof(district));
            const uint8_t commodity = keys[size_t(i) * 4u + 2u], mint = keys[size_t(i) * 4u + 3u];
            const MarketRow32 row = (district < 8u && commodity < 8u && mint <= 1u) // this host has mint 1 only
                ? markets[(uint32_t(district) << 3) | commodity] : MarketRow32{};
            std::memcpy(out + size_t(i) * sizeof(MarketRow32), &row, sizeof(MarketRow32));
        }
        return count;
    }

    inline uint32_t read_polities_batch_bytes(const uint8_t* ids, uint8_t* out, uint32_t count) noexcept
    {
        ++batch_calls;
        return read_rows_by_handle(polities, kNumPolities, KIND_POLITY, ids, out, count);
    }

    inline uint32_t read_schedules_batch_bytes(const uint8_t* ids, uint8_t* out, uint32_t count) noexcept
    {
        ++batch_calls;
        return read_rows_by_handle(schedules, kNumCitizens, KIND_CITIZEN, ids, out, count);
    }

    inline uint32_t read_habitats_batch_bytes(const uint8_t* zones, uint8_t* out, uint32_t count) noexcept
    {
        ++batch_calls;
        return read_rows_by_handle(habitats, kNumHabitats, KIND_ZONE, zones, out, count);
    }

    // A FieldSample32 request asks for 1..4 of the channels 0..7.
    static inline bool field_samples_ok(const uint8_t* raw, uint32_t count) noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            FieldSample32 s{};
            std::memcpy(&s, raw + size_t(i) * sizeof(s), sizeof(s));
            uint32_t bits = 0u;
            for (uint32_t m = s.channel_mask & 0xFFu; m != 0u; m &= m - 1u)
                ++bits;
            if (s.channel_mask > 0xFFu || bits == 0u || bits > 4u)
                return false;
        }
        return true;
    }

    // In place: each record asks for channels at a position, and gets the values of the nearest cell of the 8 x 8
    // grid with 32 m spacing, for the set bits in ascending order; unused values and the channels 4..7, which this
    // scene does not have, are 0. The grid is the captured window: a position off it or not finite gives the canonical
    // quiet NaN 0x7FC00000 for each set bit. Returns `count`, or 0 with no row written for a request that
    // field_samples_ok refuses.
    inline uint32_t sample_fields_batch_bytes(uint8_t* req_out, uint32_t count) noexcept
    {
        ++batch_calls;
        if (!field_samples_ok(req_out, count))
        {
            ++cmds_rejected;
            return 0u;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            FieldSample32 s{};
            std::memcpy(&s, req_out + size_t(i) * sizeof(s), sizeof(s));
            FieldSample32 row{};
            row.px = canon_f32(s.px); row.py = canon_f32(s.py); row.pz = canon_f32(s.pz);
            row.channel_mask = s.channel_mask;
            const float gx = s.px * 0.03125f + 0.5f, gz = s.pz * 0.03125f + 0.5f;
            const bool inside = gx >= 0.0f && gx < 8.0f && gz >= 0.0f && gz < 8.0f && std::isfinite(s.py);
            const FieldSample32& cell = fields[inside ? (uint32_t(gz) << 3) | uint32_t(gx) : 0u];
            uint32_t used = 0u;
            for (uint32_t c = 0; c < 8u; ++c)
                if ((s.channel_mask >> c) & 1u)
                    row.vals[used++] = !inside ? canon_f32(std::numeric_limits<float>::quiet_NaN())
                                       : c < 4u && ((cell.channel_mask >> c) & 1u) ? cell.vals[c] : 0.0f;
            std::memcpy(req_out + size_t(i) * sizeof(row), &row, sizeof(row));
        }
        return count;
    }

    // The native pilot binds one cooked district job. A seeker kernel is a different schema.
    static constexpr uint32_t kDistrictSchema = 0x5501u;
    static constexpr uint64_t kDistrictGrants = kGrantSimFlow | kGrantSimSocial;
    static inline bool district_kernel(uint64_t kernel) noexcept
    {
        const uint32_t id = kernel_handle64_id(kernel);
        return id != 0u && kernel == pack_kernel_handle64(false, kDistrictSchema, id);
    }

    // Validate the original Luau number before conversion, including fractions, NaN and infinity.
    static inline bool living_dispatch_ok(size_t uniforms_len, size_t out_len, double max_cmds) noexcept
    {
        return uniforms_len >= 12u && max_cmds >= 1.0 && max_cmds <= double(INT32_MAX) &&
               max_cmds == double(uint32_t(max_cmds)) && size_t(max_cmds) <= out_len / sizeof(LivingCmd32);
    }

    struct DistrictResult { uint32_t rows; const char* error; };

    // The four words hold the unpublished selection. Count, validate and reserve before
    // writing a single byte. Ascending set bits yield target order in this scene (slot = id).
    // The caller alone can submit these records, through Social.submit_batch.
    inline DistrictResult district_commands(uint64_t kernel, const uint8_t* uniforms, size_t ulen,
                                             uint8_t* out, size_t olen, double max_cmds) const noexcept
    {
        if (!district_kernel(kernel) || !uniforms || !out || !living_dispatch_ok(ulen, olen, max_cmds) ||
            ranges_overlap(uniforms, ulen, out, olen))
            return {0u, "invalid_arg"};
        int32_t price;
        std::memcpy(&price, uniforms + 4u, sizeof(price));
        static_assert(kNumCitizens == 4 * 64, "district selection width");
        uint64_t selected[4]{};
        uint32_t count = 0;
        for (uint32_t i = 0; i < kNumCitizens; ++i)
        {
            const CitizenState48& row = citizens[i];
            if (row.citizen == 0u) continue;
            if (row.citizen != pack_handle64(i, 1u, KIND_CITIZEN)) return {0u, "invalid_arg"};
            const uint32_t bits = uint32_t(row.needs_wealth_u64 >> 32);
            int32_t wealth;
            std::memcpy(&wealth, &bits, sizeof(wealth));
            if ((row.needs_wealth_u64 & 255u) > 200u && wealth >= price)
            {
                selected[i >> 6] |= uint64_t(1) << (i & 63u);
                ++count;
            }
        }
        if (count > uint32_t(max_cmds)) return {0u, "batch_overflow"};
        uint32_t written = 0;
        for (uint32_t c = 0; c < 4; ++c)
        {
            for (uint64_t live = selected[c]; live; live &= live - 1u)
            {
                const uint32_t i = 64u * c + uint32_t(__builtin_ctzll(live));
                const LivingCmd32 cmd{LW_OP_NEED_DELTA, 0u, 0u, citizens[i].citizen, 0u, -48, price};
                std::memcpy(out + size_t(written++) * sizeof(cmd), &cmd, sizeof(cmd));
            }
        }
        return {written, nullptr};
    }

    // Private Gate 12 workload. The scalar arm applies these same 736 mutations.
    // It is never exposed as Jobs.dispatch_living_batch.
    inline uint32_t benchmark_step_all_tables(int32_t phase_i32) noexcept
    {
        ++batch_calls;
        uint32_t ops = 0u;
        for (uint32_t i = 0; i < kNumCitizens; ++i)
        {
            const int32_t nd = ((i & 3u) == 0u) ? (2 + phase_i32) : -1;
            (void)step_citizen_lane(i, nd);
            const int16_t ad = static_cast<int16_t>(32 + (phase_i32 * 8));
            const int16_t td = static_cast<int16_t>(16);
            (void)step_edge_lane(i, ad, td);
            ops += 2u;
        }
        for (uint32_t i = 0; i < kNumMarkets; ++i)
        {
            const uint16_t side = static_cast<uint16_t>(i & 1u);
            const uint16_t qty = static_cast<uint16_t>(4u + (i & 3u));
            const int32_t lim = side == 0u ? (256 << 16) : (32 << 16);
            (void)step_market_order(i, side, qty, lim);
            ++ops;
        }
        for (uint32_t i = 0; i < kNumPolities; ++i)
        {
            (void)step_polity_lane(i, 4 + phase_i32, (i & 1u) ? 5 : -5);
            ++ops;
        }
        for (uint32_t i = 0; i < kNumHabitats; ++i)
        {
            (void)step_habitat_lane(i, 1024 * (1 + phase_i32));
            ++ops;
        }
        for (uint32_t i = 0; i < kNumFields; ++i)
        {
            const float td = canon_f32(0.0625f * float(1 + phase_i32));
            const float md = canon_f32(-0.00390625f);
            (void)step_field_lane(i, td, md);
            ++ops;
        }
        cmds_processed += ops;
        return ops;
    }

    inline uint64_t state_digest() const noexcept
    {
        uint64_t h = 14695981039346656037ULL;
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i)
            {
                h ^= b[i];
                h *= 1099511628211ULL;
            }
        };
        mix(citizens, sizeof(citizens));
        mix(edges, sizeof(edges));
        mix(markets, sizeof(markets));
        mix(polities, sizeof(polities));
        mix(habitats, sizeof(habitats));
        mix(fields, sizeof(fields));
        return h;
    }

    // state_digest (the pinned Gate 12 value) plus the state it leaves out.
    inline uint64_t full_state_digest() const noexcept
    {
        uint64_t h = state_digest();
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i)
            {
                h ^= b[i];
                h *= 1099511628211ULL;
            }
        };
        const uint64_t words[13] = {cal_year, cal_day, cal_hour, cal_min, cal_season, cal_tick,
                                    living_overlay_flags, map_pins_count, territory_districts, rumors_queued,
                                    facts_requested, quests_spawned, treaties_active};
        mix(words, sizeof(words));
        mix(schedules, sizeof(schedules));
        mix(disclosure_allow, sizeof(disclosure_allow));
        mix(disclosure_vals, sizeof(disclosure_vals));
        return h;
    }
};
static_assert(offsetof(LivingWorldBatchHost, host_magic) == 0, "LivingWorldBatchHost::host_magic must be at offset 0");

// ============================================================================
// 3f. SapphireHostApi v5.6 Pillar 05 Frozen Wire Structs (10 alignas(16)) &
//     Pillar5BatchHost (UI/Audio/Loc/A11y/Debug/Studio/Coop, 0 GC, 0 FMA!)
// ============================================================================
struct alignas(16) UiPatchCmd32
{
    uint32_t widget_id;         // [0..4)
    uint16_t op;                // [4..6)  1..=8 valid; >=0x8000 SO6-sealed
    uint16_t flags;             // [6..8)  0
    int32_t  x_q13_2;           // [8..12)
    int32_t  y_q13_2;           // [12..16)
    int32_t  w_q13_2;           // [16..20)
    int32_t  h_q13_2;           // [20..24)
    uint32_t val0_bits;         // [24..28) f32 bits or LocId
    uint32_t val1_u32;          // [28..32) rgba32 or token
};
static_assert(sizeof(UiPatchCmd32) == 32 && alignof(UiPatchCmd32) == 16 &&
              offsetof(UiPatchCmd32, op) == 4 && offsetof(UiPatchCmd32, val1_u32) == 28,
              "UiPatchCmd32 ABI mismatch");

struct alignas(16) UiSpringCmd32
{
    uint32_t widget_id;         // [0..4)
    uint16_t prop_id;           // [4..6)  0..=6
    uint16_t flags;             // [6..8)  b0=on2s, b1=respect_st8, b15=ILLEGAL_ST8_BYPASS
    float    target;            // [8..12)
    float    vel_impulse;       // [12..16)
    float    stiffness;         // [16..20)
    float    damping;           // [20..24)
    float    mass;              // [24..28)
    uint32_t preset_id;         // [28..32)
};
static_assert(sizeof(UiSpringCmd32) == 32 && alignof(UiSpringCmd32) == 16 &&
              offsetof(UiSpringCmd32, target) == 8 && offsetof(UiSpringCmd32, preset_id) == 28,
              "UiSpringCmd32 ABI mismatch");

struct alignas(16) AudioCmd32
{
    uint16_t op;                // [0..2)  1=POST..10=FOLEY_TRIGGER
    uint16_t flags;             // [2..4)  0
    uint32_t asset_or_bus_id;   // [4..8)
    uint64_t handle_or_ent_h64; // [8..16)
    float    px;                // [16..20)
    float    py;                // [20..24)
    float    pz;                // [24..28)
    float    param_f32;         // [28..32)
};
static_assert(sizeof(AudioCmd32) == 32 && alignof(AudioCmd32) == 16 &&
              offsetof(AudioCmd32, handle_or_ent_h64) == 8 && offsetof(AudioCmd32, param_f32) == 28,
              "AudioCmd32 ABI mismatch");

struct alignas(16) AudioRtpcCmd16
{
    uint32_t rtpc_id;           // [0..4)
    uint32_t target_or_bus_id;  // [4..8)
    float    value_f32;         // [8..12)
    uint16_t slew_ms;           // [12..14)
    uint16_t flags;             // [14..16)
};
static_assert(sizeof(AudioRtpcCmd16) == 16 && alignof(AudioRtpcCmd16) == 16 &&
              offsetof(AudioRtpcCmd16, value_f32) == 8 && offsetof(AudioRtpcCmd16, flags) == 14,
              "AudioRtpcCmd16 ABI mismatch");

struct alignas(16) LocFormatReq32
{
    uint32_t loc_id;            // [0..4)
    uint16_t arg_mask;          // [4..6)  2b/arg: 0=none,1=i32,2=f32,3=q16
    uint16_t out_cap_bytes;     // [6..8)
    uint32_t out_offset;        // [8..12)
    uint32_t a0_bits;           // [12..16)
    uint32_t a1_bits;           // [16..20)
    uint32_t a2_bits;           // [20..24)
    uint32_t a3_bits;           // [24..28)
    uint32_t out_written_len;   // [28..32)
};
static_assert(sizeof(LocFormatReq32) == 32 && alignof(LocFormatReq32) == 16 &&
              offsetof(LocFormatReq32, out_offset) == 8 && offsetof(LocFormatReq32, out_written_len) == 28,
              "LocFormatReq32 ABI mismatch");

struct alignas(16) A11yNodeCmd32
{
    uint32_t node_id;           // [0..4)
    uint32_t parent_id;         // [4..8)
    uint32_t name_loc_id;       // [8..12)
    uint16_t role_u16;          // [12..14)
    uint16_t state_flags;       // [14..16) b0..5=AccessKit, b15=ILLEGAL_CONSENT_BYPASS
    int16_t  x_q13_2;           // [16..18)
    int16_t  y_q13_2;           // [18..20)
    int16_t  w_q13_2;           // [20..22)
    int16_t  h_q13_2;           // [22..24)
    float    value_f32;         // [24..28)
    uint32_t action_mask;       // [28..32)
};
static_assert(sizeof(A11yNodeCmd32) == 32 && alignof(A11yNodeCmd32) == 16 &&
              offsetof(A11yNodeCmd32, state_flags) == 14 && offsetof(A11yNodeCmd32, action_mask) == 28,
              "A11yNodeCmd32 ABI mismatch");

struct alignas(16) SdhCueCmd32
{
    uint32_t speaker_loc_id;    // [0..4)
    uint32_t caption_loc_id;    // [4..8)
    uint32_t sector_mask_32;    // [8..12)
    uint32_t duration_ms;       // [12..16)
    uint16_t priority;          // [16..18)
    uint16_t flags;             // [18..20)
    int32_t  arg0_i32;          // [20..24)
    float    distance_m;        // [24..28)
    uint32_t rgba32;            // [28..32)
};
static_assert(sizeof(SdhCueCmd32) == 32 && alignof(SdhCueCmd32) == 16 &&
              offsetof(SdhCueCmd32, priority) == 16 && offsetof(SdhCueCmd32, rgba32) == 28,
              "SdhCueCmd32 ABI mismatch");

struct alignas(16) DebugTraceCmd32
{
    uint16_t op;                // [0..2)  1..=8: BOX,LINE,SPHERE,COUNTER_ID,FLIGHT_CRUMB,CAUSAL_MARK,MCP_EVENT,UI_DAMAGE_RECT
    uint16_t flags;             // [2..4)
    uint32_t id_or_fmt;         // [4..8)
    float    x;                 // [8..12)
    float    y;                 // [12..16)
    float    z;                 // [16..20)
    uint32_t a0_bits;           // [20..24)
    uint32_t a1_bits;           // [24..28)
    uint32_t rgba32;            // [28..32)
};
static_assert(sizeof(DebugTraceCmd32) == 32 && alignof(DebugTraceCmd32) == 16 &&
              offsetof(DebugTraceCmd32, x) == 8 && offsetof(DebugTraceCmd32, rgba32) == 28,
              "DebugTraceCmd32 ABI mismatch");

struct alignas(16) StudioPatchCmd32
{
    uint64_t prefab_node_id;    // [0..8)
    uint32_t field_hash_u32;    // [8..12)
    uint16_t patch_op;          // [12..14)
    uint16_t flags;             // [14..16)
    float    p0_f32;            // [16..20)
    float    p1_f32;            // [20..24)
    float    p2_f32;            // [24..28)
    float    p3_f32;            // [28..32)
};
static_assert(sizeof(StudioPatchCmd32) == 32 && alignof(StudioPatchCmd32) == 16 &&
              offsetof(StudioPatchCmd32, field_hash_u32) == 8 && offsetof(StudioPatchCmd32, p3_f32) == 28,
              "StudioPatchCmd32 ABI mismatch");

struct alignas(16) CoopPeerRow32
{
    uint64_t actor_h64;         // [0..8)
    uint64_t citizen_h64;       // [8..16)
    uint16_t slot_id;           // [16..18)
    uint16_t flags;             // [18..20) b0=active,b1=auth,b2=ready,b3=assist
    uint32_t permission_epoch;  // [20..24)
    uint32_t roster_epoch;      // [24..28)
    uint32_t focal_anchor_id;   // [28..32)
};
static_assert(sizeof(CoopPeerRow32) == 32 && alignof(CoopPeerRow32) == 16 &&
              offsetof(CoopPeerRow32, slot_id) == 16 && offsetof(CoopPeerRow32, focal_anchor_id) == 28,
              "CoopPeerRow32 ABI mismatch");

// Each op writes only the fields it names; the other operands of its record are ignored.
//   RECT x, y, w, h | OPACITY (clamped 0..1), SCALE, ROT (radians): val0 as f32 | TEXT_ID: val0 as LocId
//   COLOR: val1 as rgba32 | VISIBLE: val1 != 0 | ANCHOR_PILL: val1 as anchor token
enum UiPatchOp : uint16_t
{
    UI_OP_RECT        = 1,
    UI_OP_OPACITY     = 2,
    UI_OP_SCALE       = 3,
    UI_OP_ROT         = 4,
    UI_OP_TEXT_ID     = 5,
    UI_OP_COLOR       = 6,
    UI_OP_VISIBLE     = 7,
    UI_OP_ANCHOR_PILL = 8,
    UI_OP_SO6_SEALED  = 0x8000u,
};

// px, py, pz is a world-space position in metres and a gain is linear, clamped to 0..4.
// Each op writes only the fields it names. The ops marked "refused" have no kernel here: invalid_arg.
enum AudioCmdOp : uint16_t
{
    AUD_OP_POST          = 1,  // starts the voice: asset, position, param = gain
    AUD_OP_STOP          = 2,  // stops the voice; param is ignored
    AUD_OP_POS_VEL       = 3,  // position, param = gain. It sends no velocity, and the host stores none:
                               // a mixer that needs one derives it from the position change of the voice.
    AUD_OP_BUS_GAIN      = 4,  // bus asset_or_bus_id (0..15), param = gain
    AUD_OP_STEM_GAIN     = 5,  // refused
    AUD_OP_DUCK          = 6,  // refused
    AUD_OP_PORTAL_OCCL   = 7,  // param = low-pass cutoff in Hz, clamped to 100..20000
    AUD_OP_PATCH_PARAM   = 8,  // refused
    AUD_OP_QUANT_CUE     = 9,  // refused
    AUD_OP_FOLEY_TRIGGER = 10, // as POST
};

struct UiWidgetState
{
    float    pos;
    float    vel;
    int32_t  x_q13_2;
    int32_t  y_q13_2;
    int32_t  w_q13_2;
    int32_t  h_q13_2;
    float    opacity;
    float    scale;
    float    rot_rad;
    uint32_t text_loc_id;
    uint32_t rgba32;
    uint32_t anchor_token;
    uint32_t visible;
    uint32_t flags;
};

struct AudioVoiceState
{
    float    px;
    float    py;
    float    pz;
    float    gain;
    float    lpf_hz;
    uint32_t asset_id;
    uint32_t flags;
    uint32_t active;
};

struct A11yNodeState
{
    uint32_t parent_id;
    uint32_t name_loc_id;
    uint16_t role_u16;
    uint16_t state_flags;
    int16_t  x_q13_2;
    int16_t  y_q13_2;
    int16_t  w_q13_2;
    int16_t  h_q13_2;
    float    value_f32;
    uint32_t action_mask;
};

struct alignas(64) Pillar5BatchHost
{
    static constexpr uint32_t kHostMagic    = 0x53503548u; // "SP5H"
    static constexpr uint32_t kNumUi        = 128;
    static constexpr uint32_t kNumAudio     = 64;
    static constexpr uint32_t kNumLoc       = 64;
    static constexpr uint32_t kLocSlotBytes = 32;
    static constexpr uint32_t kNumA11y      = 64;  // nodes of the start scene
    static constexpr uint32_t kA11yRows     = 128; // node ids, as many as widgets
    static constexpr uint32_t kNumA11yRoles = 13;  // the A11yRole values of luau_api_idl.toml
    static constexpr uint32_t kNumDebug     = 64;
    static constexpr uint32_t kNumPeers     = 16;
    static constexpr uint32_t kNumBuses     = 16;

    uint32_t host_magic     = kHostMagic;
    uint32_t host_magic_pad = 0;

    uint64_t grant_mask     = kGrantAll;
    bool     is_dev         = true;
    bool     confirmed_tick = true;
    bool     st8_reduce_motion = false;
    bool     st8_strobe_ratchet = false;
    uint32_t local_rtt_ms   = 28;
    uint32_t local_loss_bps = 15;

    uint64_t scalar_calls   = 0;
    uint64_t fastcall_hits  = 0;
    uint64_t batch_calls    = 0;
    uint64_t cmds_processed = 0;
    uint64_t cmds_rejected  = 0;

    uint32_t trace_head         = 0;
    uint32_t sdh_count          = 0;
    uint32_t studio_patch_count = 0;
    uint32_t active_tx_id       = 0;
    uint32_t checkpoint_gen     = 1;
    uint32_t calendar_votes     = 0;
    uint32_t ugc_imports        = 0;
    uint32_t tts_spoken         = 0;
    uint32_t local_slot_id      = 0;
    uint64_t studio_overlay_flags = 0;

    alignas(64) UiWidgetState    ui[kNumUi]{};
    alignas(64) AudioVoiceState  voices[kNumAudio]{};
    alignas(64) float            rtpcs[kNumAudio]{};
    alignas(64) float            bus_gain[kNumBuses]{};
    alignas(64) uint8_t          loc_scratch[kNumLoc * kLocSlotBytes]{};
    alignas(64) A11yNodeState    a11y[kA11yRows]{};
    alignas(64) DebugTraceCmd32  trace_ring[kNumDebug]{};
    alignas(64) float            counters[16]{};
    alignas(64) CoopPeerRow32    peers[kNumPeers]{};
    alignas(64) StudioPatchCmd32 studio_patches[64]{};
    uint32_t voice_gen[kNumAudio]{}; // generation of the live handle of each voice
    uint64_t voices_minted = 0;

    void init_scene() noexcept
    {
        for (uint32_t& g : voice_gen)
            g = 1u;
        voices_minted = 0;
        grant_mask = kGrantAll;
        is_dev = true;
        confirmed_tick = true;
        st8_reduce_motion = false;
        st8_strobe_ratchet = false;
        local_rtt_ms = 28;
        local_loss_bps = 15;
        scalar_calls = 0;
        fastcall_hits = 0;
        batch_calls = 0;
        cmds_processed = 0;
        cmds_rejected = 0;
        trace_head = 0;
        sdh_count = 0;
        studio_patch_count = 0;
        active_tx_id = 0;
        checkpoint_gen = 1;
        calendar_votes = 0;
        ugc_imports = 0;
        tts_spoken = 0;
        local_slot_id = 0;
        studio_overlay_flags = 0;

        for (uint32_t i = 0; i < kNumUi; ++i)
        {
            ui[i].pos = canon_f32(float(i) * 0.5f);
            ui[i].vel = 0.0f;
            ui[i].x_q13_2 = int32_t(i * 16u);
            ui[i].y_q13_2 = int32_t((i & 15u) * 24u);
            ui[i].w_q13_2 = 256;
            ui[i].h_q13_2 = 64;
            ui[i].opacity = 1.0f;
            ui[i].scale = 1.0f;
            ui[i].rot_rad = 0.0f;
            ui[i].text_loc_id = 0u;
            ui[i].rgba32 = 0xFFFFFFFFu;
            ui[i].anchor_token = 0u;
            ui[i].visible = 1u;
            ui[i].flags = 1u;
        }
        for (uint32_t i = 0; i < kNumAudio; ++i)
        {
            voices[i].px = canon_f32(float(i & 7u) * 4.0f);
            voices[i].py = 1.5f;
            voices[i].pz = canon_f32(float(i >> 3) * 4.0f);
            voices[i].gain = 0.75f;
            voices[i].lpf_hz = 18000.0f;
            voices[i].asset_id = i & 7u;
            voices[i].flags = 1u;
            voices[i].active = 1u;
            rtpcs[i] = 0.5f;
        }
        for (float& g : bus_gain)
            g = 1.0f;
        std::memset(loc_scratch, 0, sizeof(loc_scratch));
        for (uint32_t i = 0; i < kNumA11y; ++i)
        {
            a11y[i].parent_id = i > 0 ? (i - 1u) : 0u;
            a11y[i].name_loc_id = 100u + i;
            a11y[i].role_u16 = static_cast<uint16_t>(i % 13u);
            a11y[i].state_flags = 1u;
            a11y[i].x_q13_2 = static_cast<int16_t>(i * 8u);
            a11y[i].y_q13_2 = static_cast<int16_t>((i & 7u) * 16u);
            a11y[i].w_q13_2 = 160;
            a11y[i].h_q13_2 = 40;
            a11y[i].value_f32 = 0.0f;
            a11y[i].action_mask = 1u;
        }
        for (uint32_t i = kNumA11y; i < kA11yRows; ++i)
            a11y[i] = A11yNodeState{};
        std::memset(trace_ring, 0, sizeof(trace_ring));
        std::memset(counters, 0, sizeof(counters));
        std::memset(studio_patches, 0, sizeof(studio_patches));
        for (uint32_t i = 0; i < kNumPeers; ++i)
        {
            peers[i].actor_h64 = pack_handle64(1000u + i, 1u, KIND_ACTOR);
            peers[i].citizen_h64 = pack_handle64(2000u + i, 1u, KIND_CITIZEN);
            peers[i].slot_id = static_cast<uint16_t>(i);
            peers[i].flags = static_cast<uint16_t>((i == 0u) ? 0x07u : 0x05u);
            peers[i].permission_epoch = 1u;
            peers[i].roster_epoch = 1u;
            peers[i].focal_anchor_id = 500u + i;
        }
    }

    // One-way ST8 strobe ratchet: once clamped, can NEVER be relaxed during session!
    inline void ratchet_st8_strobe(bool clamp) noexcept
    {
        if (clamp)
            st8_strobe_ratchet = true;
    }

    // Zero-FMA deterministic damped spring lane (shared by Arm A scalar & Arm B batch)
    inline float step_ui_spring_lane(const UiSpringCmd32& cmd) noexcept
    {
        UiWidgetState& w = ui[cmd.widget_id & (kNumUi - 1u)];
        if (st8_reduce_motion)
        {
            w.pos = canon_f32(cmd.target);
            w.vel = 0.0f;
            return w.pos;
        }
        constexpr float dt = 0.015625f; // exact 1/64 s
        const float tgt = canon_f32(cmd.target);
        const float k = canon_f32(cmd.stiffness);
        const float c = canon_f32(cmd.damping);
        const float m = canon_f32(cmd.mass);
        const float diff = canon_f32(tgt - w.pos);
        const float f_spring = canon_f32(diff * k);
        const float v0 = canon_f32(w.vel + canon_f32(cmd.vel_impulse));
        const float f_damp = canon_f32(v0 * c);
        const float net = canon_f32(f_spring - f_damp);
        const float a = canon_f32(net / m);
        const float dv = canon_f32(a * dt);
        const float v1 = canon_f32(v0 + dv);
        const float dp = canon_f32(v1 * dt);
        const float p1 = canon_f32(w.pos + dp);
        // An explicit step diverges for a stiff spring, and its values can leave the f32 range. The widget then
        // rests at its target, so the state of a widget is always finite.
        const bool in_range = std::isfinite(v1) && std::isfinite(p1);
        w.vel = in_range ? v1 : 0.0f;
        w.pos = in_range ? p1 : tgt;
        w.flags = cmd.flags;
        return w.pos;
    }

    inline bool validate_ui_springs_bytes(const uint8_t* raw, uint32_t count, const char*& err_out) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            UiSpringCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(UiSpringCmd32), sizeof(UiSpringCmd32));
            if (cmd.flags & 0x8000u)
            {
                err_out = "strobe_clamped";
                return false;
            }
            if (cmd.widget_id >= kNumUi || cmd.prop_id > 6u || (cmd.flags & 0x7FFCu) != 0u ||
                !std::isfinite(cmd.target) || !std::isfinite(cmd.vel_impulse) ||
                !std::isfinite(cmd.stiffness) || !std::isfinite(cmd.damping) ||
                !std::isfinite(cmd.mass) || !(cmd.mass > 0.0f))
            {
                err_out = "invalid_arg";
                return false;
            }
        }
        err_out = nullptr;
        return true;
    }

    inline const char* drain_ui_spring_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        const char* err = nullptr;
        if (!validate_ui_springs_bytes(raw, count, err))
        {
            if (err && std::strcmp(err, "strobe_clamped") == 0)
                st8_strobe_ratchet = true;
            ++cmds_rejected;
            return err;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            UiSpringCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(UiSpringCmd32), sizeof(UiSpringCmd32));
            (void)step_ui_spring_lane(cmd);
        }
        cmds_processed += count;
        return nullptr;
    }

    // nullptr = accepted. A batch with one bad command changes nothing.
    inline const char* ui_patches_error(const uint8_t* raw, uint32_t count) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            UiPatchCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(UiPatchCmd32), sizeof(UiPatchCmd32));
            if (cmd.op >= UI_OP_SO6_SEALED)
                return "so6_denied";
            if (cmd.op == 0u || cmd.op > UI_OP_ANCHOR_PILL || cmd.widget_id >= kNumUi || cmd.flags != 0u)
                return "invalid_arg";
            float v = 0.0f;
            std::memcpy(&v, &cmd.val0_bits, sizeof(v));
            if ((cmd.op == UI_OP_OPACITY || cmd.op == UI_OP_SCALE || cmd.op == UI_OP_ROT) && !std::isfinite(v))
                return "invalid_arg";
        }
        return nullptr;
    }

    inline void step_ui_patch_lane(const UiPatchCmd32& cmd) noexcept
    {
        UiWidgetState& w = ui[cmd.widget_id & (kNumUi - 1u)];
        float v = 0.0f;
        std::memcpy(&v, &cmd.val0_bits, sizeof(v));
        switch (cmd.op)
        {
        case UI_OP_RECT:
            w.x_q13_2 = cmd.x_q13_2;
            w.y_q13_2 = cmd.y_q13_2;
            w.w_q13_2 = cmd.w_q13_2;
            w.h_q13_2 = cmd.h_q13_2;
            break;
        case UI_OP_OPACITY:     w.opacity = canon_f32(v < 0.0f ? 0.0f : (v > 1.0f ? 1.0f : v)); break;
        case UI_OP_SCALE:       w.scale = canon_f32(v); break;
        case UI_OP_ROT:         w.rot_rad = canon_f32(v); break;
        case UI_OP_TEXT_ID:     w.text_loc_id = cmd.val0_bits; break;
        case UI_OP_COLOR:       w.rgba32 = cmd.val1_u32; break;
        case UI_OP_VISIBLE:     w.visible = cmd.val1_u32 != 0u ? 1u : 0u; break;
        case UI_OP_ANCHOR_PILL: w.anchor_token = cmd.val1_u32; break;
        default: break;
        }
    }

    inline const char* drain_ui_patch_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        if (const char* err = ui_patches_error(raw, count))
        {
            ++cmds_rejected;
            return err;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            UiPatchCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(UiPatchCmd32), sizeof(UiPatchCmd32));
            step_ui_patch_lane(cmd);
        }
        cmds_processed += count;
        return nullptr;
    }

    static inline bool audio_op_has_kernel(uint16_t op) noexcept
    {
        return op == AUD_OP_POST || op == AUD_OP_STOP || op == AUD_OP_POS_VEL || op == AUD_OP_BUS_GAIN ||
               op == AUD_OP_PORTAL_OCCL || op == AUD_OP_FOLEY_TRIGGER;
    }

    // The handle of the next voice. After kNumAudio voices the oldest slot is used again with a new generation.
    inline uint64_t mint_voice() noexcept
    {
        const uint32_t slot = static_cast<uint32_t>(voices_minted % kNumAudio);
        if (voices_minted >= kNumAudio)
        {
            voice_gen[slot] = (voice_gen[slot] + 1u) & 0x00FFFFFFu;
            if (voice_gen[slot] == 0u)
                voice_gen[slot] = 1u;
        }
        ++voices_minted;
        return pack_handle64(slot, voice_gen[slot], KIND_AUDIO);
    }
    inline bool voice_live(uint64_t h) const noexcept
    {
        const uint32_t slot = handle64_index(h);
        return slot < kNumAudio && h == pack_handle64(slot, voice_gen[slot], KIND_AUDIO);
    }

    // What an AudioCmd32 may name: nothing (voice 0), a live voice, or an emitting entity for the two ops that
    // start a sound. STOP also takes a sound patch and a voice that is no longer live, and ignores both; this host
    // gives a patch no voices. BUS_GAIN does not use the handle.
    inline bool audio_target_ok(const AudioCmd32& cmd) const noexcept
    {
        const uint64_t h = cmd.handle_or_ent_h64;
        const uint8_t kind = handle64_kind(h);
        if (h == 0u || cmd.op == AUD_OP_BUS_GAIN)
            return true;
        if (cmd.op == AUD_OP_STOP)
            return kind == KIND_AUDIO || kind == KIND_SOUND_PATCH;
        if (kind == KIND_AUDIO)
            return voice_live(h);
        return (cmd.op == AUD_OP_POST || cmd.op == AUD_OP_FOLEY_TRIGGER) && kind != 0u &&
               !is_stage_only_handle64(h) && handle64_gen(h) != 0u;
    }

    // Shared Audio lane (0 FMA, canonical f32). Returns the gain of the voice the handle names. An entity plays on
    // the voice of its slot modulo the number of voices.
    inline float step_audio_lane(const AudioCmd32& cmd) noexcept
    {
        if (cmd.op == AUD_OP_STOP && cmd.handle_or_ent_h64 != 0u && !voice_live(cmd.handle_or_ent_h64))
            return 0.0f;
        AudioVoiceState& v = voices[handle64_index(cmd.handle_or_ent_h64) & (kNumAudio - 1u)];
        const float p = canon_f32(cmd.param_f32);
        const float gain = p < 0.0f ? 0.0f : (p > 4.0f ? 4.0f : p);
        switch (cmd.op)
        {
        case AUD_OP_POST:
        case AUD_OP_FOLEY_TRIGGER:
            v.asset_id = cmd.asset_or_bus_id;
            v.flags = cmd.flags;
            v.active = 1u;
            [[fallthrough]];
        case AUD_OP_POS_VEL:
            v.px = canon_f32(cmd.px);
            v.py = canon_f32(cmd.py);
            v.pz = canon_f32(cmd.pz);
            v.gain = gain;
            break;
        case AUD_OP_STOP:
            v.active = 0u;
            v.gain = 0.0f;
            break;
        case AUD_OP_BUS_GAIN:
            bus_gain[cmd.asset_or_bus_id & (kNumBuses - 1u)] = gain;
            break;
        case AUD_OP_PORTAL_OCCL:
            v.lpf_hz = p < 100.0f ? 100.0f : (p > 20000.0f ? 20000.0f : p);
            break;
        default:
            break;
        }
        return v.gain;
    }

    inline bool validate_audio_cmds_bytes(const uint8_t* raw, uint32_t count) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            AudioCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(AudioCmd32), sizeof(AudioCmd32));
            if (!audio_op_has_kernel(cmd.op) || cmd.flags != 0u || !audio_target_ok(cmd) || (cmd.op == AUD_OP_BUS_GAIN && cmd.asset_or_bus_id >= kNumBuses) ||
                !std::isfinite(cmd.px) || !std::isfinite(cmd.py) ||
                !std::isfinite(cmd.pz) || !std::isfinite(cmd.param_f32))
                return false;
        }
        return true;
    }

    inline const char* drain_audio_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        if (!validate_audio_cmds_bytes(raw, count))
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            AudioCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(AudioCmd32), sizeof(AudioCmd32));
            (void)step_audio_lane(cmd);
        }
        cmds_processed += count;
        return nullptr;
    }

    inline const char* drain_rtpc_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        for (uint32_t i = 0; i < count; ++i)
        {
            AudioRtpcCmd16 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(AudioRtpcCmd16), sizeof(AudioRtpcCmd16));
            if (cmd.rtpc_id >= kNumAudio || !std::isfinite(cmd.value_f32))
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            AudioRtpcCmd16 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(AudioRtpcCmd16), sizeof(AudioRtpcCmd16));
            rtpcs[cmd.rtpc_id & (kNumAudio - 1u)] = canon_f32(cmd.value_f32);
        }
        cmds_processed += count;
        return nullptr;
    }

    // Zero-alloc, zero-snprintf locale-independent ASCII formatter: "L%02u:%d"
    static inline uint32_t format_loc_ascii(uint32_t loc_id, int32_t a0, uint8_t* dst, uint32_t cap) noexcept
    {
        char tmp[32];
        uint32_t pos = 0;
        tmp[pos++] = 'L';
        const uint32_t lid = loc_id % 10000u;
        if (lid < 10u)
        {
            tmp[pos++] = '0';
            tmp[pos++] = static_cast<char>('0' + lid);
        }
        else
        {
            char drev[12];
            uint32_t dn = 0;
            uint32_t v = lid;
            while (v > 0u)
            {
                drev[dn++] = static_cast<char>('0' + (v % 10u));
                v /= 10u;
            }
            while (dn > 0u)
                tmp[pos++] = drev[--dn];
        }
        tmp[pos++] = ':';
        int64_t val = int64_t(a0);
        if (val < 0)
        {
            tmp[pos++] = '-';
            val = -val;
        }
        if (val == 0)
        {
            tmp[pos++] = '0';
        }
        else
        {
            char drev[16];
            uint32_t dn = 0;
            uint64_t uv = static_cast<uint64_t>(val);
            while (uv > 0u)
            {
                drev[dn++] = static_cast<char>('0' + (uv % 10u));
                uv /= 10u;
            }
            while (dn > 0u)
                tmp[pos++] = drev[--dn];
        }
        const uint32_t w = pos < cap ? pos : cap;
        if (w > 0 && dst)
            std::memcpy(dst, tmp, w);
        return w;
    }

    // Bytes written to out_text: 0 when the text does not fit there (nothing is copied).
    inline uint32_t step_loc_format_lane(uint32_t slot_idx, uint32_t loc_id, int32_t a0,
                                         uint8_t* out_text, uint32_t out_off, uint32_t out_cap, size_t out_len) noexcept
    {
        uint8_t* slot_dst = loc_scratch + size_t(slot_idx & (kNumLoc - 1u)) * kLocSlotBytes;
        std::memset(slot_dst, 0, kLocSlotBytes);
        const uint32_t cap = out_cap < kLocSlotBytes ? out_cap : kLocSlotBytes;
        const uint32_t written = format_loc_ascii(loc_id, a0, slot_dst, cap);
        if (!out_text || size_t(out_off) + size_t(written) > out_len)
            return 0u;
        std::memcpy(out_text + out_off, slot_dst, written);
        return written;
    }

    // True when each range out_offset..out_offset + out_cap_bytes lies in the text buffer and starts at or after the
    // end of the range before it. The caller has checked that the buffer holds `count` requests.
    static bool loc_ranges_ok(const uint8_t* reqs_raw, uint32_t count, size_t out_len) noexcept
    {
        uint64_t end = 0;
        for (uint32_t i = 0; i < count; ++i)
        {
            LocFormatReq32 req{};
            std::memcpy(&req, reqs_raw + size_t(i) * sizeof(req), sizeof(req));
            if (req.out_offset < end)
                return false;
            end = uint64_t(req.out_offset) + req.out_cap_bytes;
            if (end > out_len)
                return false;
        }
        return true;
    }

    // Returns the number of text bytes, or 0 with nothing written when a range is bad (loc_ranges_ok) or the requests
    // and the text overlap.
    inline uint32_t format_loc_batch_bytes(uint8_t* reqs_raw, uint32_t count,
                                           uint8_t* out_text, size_t out_len) noexcept
    {
        ++batch_calls;
        if (!loc_ranges_ok(reqs_raw, count, out_len) ||
            ranges_overlap(reqs_raw, size_t(count) * sizeof(LocFormatReq32), out_text, out_len))
        {
            ++cmds_rejected;
            return 0u;
        }
        uint32_t total_written = 0u;
        for (uint32_t i = 0; i < count; ++i)
        {
            LocFormatReq32 req{};
            std::memcpy(&req, reqs_raw + size_t(i) * sizeof(LocFormatReq32), sizeof(LocFormatReq32));
            int32_t a0 = 0;
            std::memcpy(&a0, &req.a0_bits, sizeof(a0));
            const uint32_t w = step_loc_format_lane(i, req.loc_id, a0, out_text, req.out_offset, req.out_cap_bytes, out_len);
            req.out_written_len = w;
            std::memcpy(reqs_raw + size_t(i) * sizeof(LocFormatReq32), &req, sizeof(LocFormatReq32));
            total_written += w;
        }
        cmds_processed += count;
        return total_written;
    }

    // Shared AccessKit node lane
    inline uint32_t step_a11y_node_lane(const A11yNodeCmd32& cmd) noexcept
    {
        A11yNodeState& n = a11y[cmd.node_id & (kA11yRows - 1u)];
        n.parent_id = cmd.parent_id;
        n.name_loc_id = cmd.name_loc_id;
        n.role_u16 = cmd.role_u16;
        n.state_flags = cmd.state_flags;
        n.x_q13_2 = cmd.x_q13_2;
        n.y_q13_2 = cmd.y_q13_2;
        n.w_q13_2 = cmd.w_q13_2;
        n.h_q13_2 = cmd.h_q13_2;
        n.value_f32 = canon_f32(cmd.value_f32);
        n.action_mask = cmd.action_mask;
        return n.name_loc_id;
    }

    inline bool validate_a11y_nodes_bytes(const uint8_t* raw, uint32_t count, const char*& err_out) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            A11yNodeCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(A11yNodeCmd32), sizeof(A11yNodeCmd32));
            if (cmd.state_flags & 0x8000u)
            {
                err_out = "so6_denied";
                return false;
            }
            if (cmd.node_id >= kA11yRows || cmd.parent_id >= kA11yRows || cmd.role_u16 >= kNumA11yRoles ||
                (cmd.state_flags & 0x7FC0u) != 0u || !std::isfinite(cmd.value_f32))
            {
                err_out = "invalid_arg";
                return false;
            }
        }
        err_out = nullptr;
        return true;
    }

    inline const char* drain_a11y_nodes_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        const char* err = nullptr;
        if (!validate_a11y_nodes_bytes(raw, count, err))
        {
            ++cmds_rejected;
            return err;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            A11yNodeCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(A11yNodeCmd32), sizeof(A11yNodeCmd32));
            (void)step_a11y_node_lane(cmd);
        }
        cmds_processed += count;
        return nullptr;
    }

    inline const char* drain_sdh_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        for (uint32_t i = 0; i < count; ++i)
        {
            SdhCueCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(SdhCueCmd32), sizeof(SdhCueCmd32));
            if (cmd.priority > 3u || !std::isfinite(cmd.distance_m) || cmd.distance_m < 0.0f)
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
        }
        sdh_count += count;
        cmds_processed += count;
        return nullptr;
    }

    // Shared Debug trace lane (IS_DEV gated)
    inline uint32_t step_debug_trace_lane(const DebugTraceCmd32& cmd) noexcept
    {
        DebugTraceCmd32 clean = cmd;
        clean.x = canon_f32(cmd.x);
        clean.y = canon_f32(cmd.y);
        clean.z = canon_f32(cmd.z);
        const uint32_t idx = trace_head & (kNumDebug - 1u);
        trace_ring[idx] = clean;
        ++trace_head;
        if (clean.op == 4u) // COUNTER_ID
        {
            float v = 0.0f;
            std::memcpy(&v, &clean.a0_bits, sizeof(v));
            counters[clean.id_or_fmt & 15u] = canon_f32(v);
        }
        return trace_head;
    }

    inline bool validate_debug_traces_bytes(const uint8_t* raw, uint32_t count, const char*& err_out) const noexcept
    {
        if (!is_dev)
        {
            err_out = "dev_only";
            return false;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            DebugTraceCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(DebugTraceCmd32), sizeof(DebugTraceCmd32));
            if (cmd.op == 0u || cmd.op > 8u ||
                !std::isfinite(cmd.x) || !std::isfinite(cmd.y) || !std::isfinite(cmd.z))
            {
                err_out = "invalid_arg";
                return false;
            }
        }
        err_out = nullptr;
        return true;
    }

    inline const char* drain_debug_trace_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        const char* err = nullptr;
        if (!validate_debug_traces_bytes(raw, count, err))
        {
            ++cmds_rejected;
            return err;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            DebugTraceCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(DebugTraceCmd32), sizeof(DebugTraceCmd32));
            (void)step_debug_trace_lane(cmd);
        }
        cmds_processed += count;
        return nullptr;
    }

    inline const char* drain_studio_patch_batch_bytes(const uint8_t* raw, uint32_t count) noexcept
    {
        ++batch_calls;
        if (!is_dev)
        {
            ++cmds_rejected;
            return "dev_only";
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            StudioPatchCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(StudioPatchCmd32), sizeof(StudioPatchCmd32));
            if (cmd.patch_op == 0u || cmd.patch_op > 8u ||
                !std::isfinite(cmd.p0_f32) || !std::isfinite(cmd.p1_f32) ||
                !std::isfinite(cmd.p2_f32) || !std::isfinite(cmd.p3_f32))
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            StudioPatchCmd32 cmd{};
            std::memcpy(&cmd, raw + size_t(i) * sizeof(StudioPatchCmd32), sizeof(StudioPatchCmd32));
            cmd.p0_f32 = canon_f32(cmd.p0_f32);
            cmd.p1_f32 = canon_f32(cmd.p1_f32);
            cmd.p2_f32 = canon_f32(cmd.p2_f32);
            cmd.p3_f32 = canon_f32(cmd.p3_f32);
            studio_patches[(studio_patch_count++) & 63u] = cmd;
        }
        cmds_processed += count;
        return nullptr;
    }

    // 100% deterministic peer batch read (independent of local_rtt_ms / local_loss_bps!)
    inline uint32_t read_peers_batch_bytes(uint8_t* out_raw, uint32_t max_peers) noexcept
    {
        ++batch_calls;
        const uint32_t n = max_peers > kNumPeers ? kNumPeers : max_peers;
        if (n > 0 && out_raw)
            std::memcpy(out_raw, peers, size_t(n) * sizeof(CoopPeerRow32));
        return n;
    }

    inline const char* try_save_checkpoint() noexcept
    {
        if (!confirmed_tick)
        {
            ++cmds_rejected;
            return "unconfirmed_tick";
        }
        ++checkpoint_gen;
        ++cmds_processed;
        return nullptr;
    }

    inline const char* try_calendar_vote(uint32_t days) noexcept
    {
        if (!confirmed_tick)
        {
            ++cmds_rejected;
            return "unconfirmed_tick";
        }
        if (days == 0u || days > 36500u)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        ++calendar_votes;
        ++cmds_processed;
        return nullptr;
    }

    inline const char* try_ugc_import() noexcept
    {
        if (!confirmed_tick)
        {
            ++cmds_rejected;
            return "unconfirmed_tick";
        }
        ++ugc_imports;
        ++cmds_processed;
        return nullptr;
    }

    // Exact FNV-1a 64-bit state digest over all 6 domains (EXCLUDING local_rtt_ms / local_loss_bps!)
    inline uint64_t state_digest() const noexcept
    {
        uint64_t h = 14695981039346656037ULL;
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i)
            {
                h ^= b[i];
                h *= 1099511628211ULL;
            }
        };
        auto mix_f32 = [&](float f) noexcept {
            const float c = canon_f32(f);
            uint32_t bits = 0;
            std::memcpy(&bits, &c, sizeof(bits));
            mix(&bits, sizeof(bits));
        };
        for (uint32_t i = 0; i < kNumUi; ++i)
        {
            mix_f32(ui[i].pos);
            mix_f32(ui[i].vel);
            mix(&ui[i].x_q13_2, sizeof(int32_t) * 4u);
            mix_f32(ui[i].opacity);
            mix_f32(ui[i].scale);
            mix_f32(ui[i].rot_rad);
            mix(&ui[i].text_loc_id, sizeof(uint32_t) * 5u);
        }
        for (uint32_t i = 0; i < kNumAudio; ++i)
        {
            mix_f32(voices[i].px);
            mix_f32(voices[i].py);
            mix_f32(voices[i].pz);
            mix_f32(voices[i].gain);
            mix_f32(voices[i].lpf_hz);
            mix(&voices[i].asset_id, sizeof(uint32_t) * 3u);
            mix_f32(rtpcs[i]);
        }
        for (float g : bus_gain)
            mix_f32(g);
        mix(loc_scratch, sizeof(loc_scratch));
        for (uint32_t i = 0; i < kA11yRows; ++i)
        {
            static const A11yNodeState unset{};
            if (i >= kNumA11y) // a row outside the start scene counts, with its id, once a node is set
            {
                if (std::memcmp(&a11y[i], &unset, sizeof(unset)) == 0)
                    continue;
                mix(&i, sizeof(i));
            }
            mix(&a11y[i].parent_id, sizeof(uint32_t) * 2u);
            mix(&a11y[i].role_u16, sizeof(uint16_t) * 2u);
            mix(&a11y[i].x_q13_2, sizeof(int16_t) * 4u);
            mix_f32(a11y[i].value_f32);
            mix(&a11y[i].action_mask, sizeof(uint32_t));
        }
        for (uint32_t i = 0; i < kNumDebug; ++i)
        {
            mix(&trace_ring[i].op, sizeof(uint16_t) * 2u);
            mix(&trace_ring[i].id_or_fmt, sizeof(uint32_t));
            mix_f32(trace_ring[i].x);
            mix_f32(trace_ring[i].y);
            mix_f32(trace_ring[i].z);
            mix(&trace_ring[i].a0_bits, sizeof(uint32_t) * 3u);
        }
        // The minted count fixes the generation of every voice, and with it the handles that a later command may
        // name. Like a node outside the start scene it counts once a voice is minted.
        if (voices_minted != 0u)
            mix(&voices_minted, sizeof(voices_minted));
        for (uint32_t i = 0; i < 16u; ++i)
            mix_f32(counters[i]);
        mix(peers, sizeof(peers));
        mix(studio_patches, sizeof(studio_patches));
        const uint64_t words[12] = {uint64_t(st8_reduce_motion),
                                    uint64_t(st8_strobe_ratchet), trace_head, sdh_count, studio_patch_count,
                                    active_tx_id, checkpoint_gen, calendar_votes, ugc_imports, tts_spoken,
                                    local_slot_id, studio_overlay_flags};
        mix(words, sizeof(words));
        return h;
    }
};
static_assert(offsetof(Pillar5BatchHost, host_magic) == 0, "Pillar5BatchHost::host_magic must be at offset 0");

// ============================================================================
// 3g. SapphireHostApi v5.7 Procedural Graphics & Luau PCG Wire ABI (6 structs),
//     Pure-Integer Q16.16 Philox Noise Kernel (0 FMA, 0 libm) & ProcGenBatchHost
// ============================================================================
// Interleaved vertex of a dynamic mesh. pos holds unsigned normalized positions inside the mesh AABB:
//   x = bounds_min + pos / 65535 * (bounds_max - bounds_min), with the bounds given to upload_dynamic_mesh.
struct CoreVertexMl16
{
    uint16_t pos[3];  // [0..6)   pos_unorm16 x, y, z
    int8_t   oct[2];  // [6..8)   Octahedral snorm8x2 normal
    uint16_t uv[2];   // [8..12)  uv_unorm16 u, v
    uint32_t rgba8;   // [12..16) Packed ColorRgba32
};
static_assert(sizeof(CoreVertexMl16) == 16 && alignof(CoreVertexMl16) == 4 && offsetof(CoreVertexMl16, oct) == 6 &&
              offsetof(CoreVertexMl16, uv) == 8 && offsetof(CoreVertexMl16, rgba8) == 12, "CoreVertexMl16 ABI mismatch");

struct alignas(16) DynMeshUploadCmd32
{
    uint64_t mesh_h64;      // [0..8)   DynamicMeshHandle (LUTAG 4, kind 150)
    uint32_t vtx_offset;    // [8..12)  Vertex offset in vtx_buf, in vertices
    uint32_t vtx_count;     // [12..16) Vertex count
    uint32_t idx_offset;    // [16..20) Index offset in idx_buf, in indices of 2 B, or 4 B with flag bit0
    uint32_t idx_count;     // [20..24) Index count
    uint16_t flags;         // [24..26) bit0=idx_u32, bit1=weld_spatial, bit2=refit_bvh, bit3=dirty_subrange; 0x8000 FORBIDDEN
    uint16_t material_slot; // [26..28) Target material slot
    uint32_t bounds_crc32;  // [28..32) Optional bounds checksum
};
static_assert(sizeof(DynMeshUploadCmd32) == 32 && alignof(DynMeshUploadCmd32) == 16, "DynMeshUploadCmd32 ABI mismatch");

struct alignas(16) DynTexUploadCmd32
{
    uint64_t tex_h64;         // [0..8)   DynamicTexHandle (LUTAG 4, kind 151)
    uint16_t x;               // [8..10)  Dirty rect X
    uint16_t y;               // [10..12) Dirty rect Y
    uint16_t w;               // [12..14) Dirty rect width
    uint16_t h;               // [14..16) Dirty rect height
    uint32_t src_byte_offset; // [16..20) Source byte offset in px_buf
    uint32_t src_row_stride;  // [20..24) 0=tight; staging pads to 256 B WebGPU alignment
    uint16_t format_u16;      // [24..26) 0=r8_unorm, 1=rgba8_unorm, 2=rgba16_float; must be the format of the texture
    uint16_t flags;           // [26..28) bit0=regen_mips, bit1=coalesce_16x16; 0x8000 FORBIDDEN
    uint32_t mip_level;       // [28..32) Target mip level
};
static_assert(sizeof(DynTexUploadCmd32) == 32 && alignof(DynTexUploadCmd32) == 16, "DynTexUploadCmd32 ABI mismatch");

struct alignas(16) CustomDispatchCmd32
{
    uint64_t target_h64;           // [0..8)   0, or the ComputeKernelHandle (153) of a dispatch or the CustomPassHandle (152) of a pass
    uint32_t groups_x_or_mesh_slot;// [8..12)  Workgroups X or mesh slot; 0 = as the argument
    uint32_t groups_y;             // [12..16) Workgroups Y, 0 in a pass
    uint32_t groups_z;             // [16..20) Workgroups Z, 0 in a pass
    uint32_t bind_crc32;           // [20..24) 0 in a record of a script
    uint16_t pass_kind;            // [24..26) 0=compute_kernel, 1=custom_surface_pass, 2=custom_post_pass
    uint16_t flags;                // [26..28) bit0=tier_checked, bit1=fallback_ok, bits 2..13 zero; 0x4000 READBACK, 0x8000 RAW_WGSL FORBIDDEN
    uint32_t param_bytes;          // [28..32) Uniform parameter bytes (<= 256 B)
};
static_assert(sizeof(CustomDispatchCmd32) == 32 && alignof(CustomDispatchCmd32) == 16, "CustomDispatchCmd32 ABI mismatch");

struct alignas(16) NoiseTileReq32
{
    uint32_t seed;             // [0..4)   Deterministic integer seed
    int32_t  origin_x_q16;     // [4..8)   Tile origin X (Q16.16)
    int32_t  origin_y_q16;     // [8..12)  Tile origin Y (Q16.16)
    int32_t  step_q16;         // [12..16) Sample step per texel (Q16.16)
    uint16_t tile_w;           // [16..18) 1..=64
    uint16_t tile_h;           // [18..20) 1..=64
    uint8_t  noise_kind;       // [20..21) 0..=7 (NoiseKind ordinal)
    uint8_t  octaves;          // [21..22) 1..=4
    uint16_t gain_q15;         // [22..24) Q1.15 gain (default 16384 = 0.5)
    uint32_t lacunarity_q16;   // [24..28) Q16.16 lacunarity (default 131072 = 2.0)
    uint32_t out_offset_bytes; // [28..32) Output byte offset in out_buf
};
static_assert(sizeof(NoiseTileReq32) == 32 && alignof(NoiseTileReq32) == 16, "NoiseTileReq32 ABI mismatch");

struct alignas(16) WfcCellOut16
{
    uint16_t cx;             // [0..2)   Cell X
    uint16_t cy;             // [2..4)   Cell Y
    uint16_t cz;             // [4..6)   Cell Z
    uint16_t tile_id;        // [6..8)   Resolved tile ID
    uint8_t  rot_q90;        // [8..9)   0..=3 quarter-turn rotation
    uint8_t  flags;          // [9..10)  bit0=connected, bit1=collar, bit2=pinned, bits 3 and up = tile role (P10)
    uint16_t biome_or_zone;  // [10..12) Biome or zone ordinal
    uint32_t commit_tick_lo; // [12..16) Deterministic commit tick low 32 bits
};
static_assert(sizeof(WfcCellOut16) == 16 && alignof(WfcCellOut16) == 16, "WfcCellOut16 ABI mismatch");

// Pure-integer deterministic Philox-style hash & Q16.16 procedural noise (0 FMA, 0 libm, exact cross-ISA).
inline uint32_t philox_hash2_u32(uint32_t seed, int32_t ix, int32_t iy) noexcept
{
    uint32_t c0 = static_cast<uint32_t>(ix);
    uint32_t c1 = static_cast<uint32_t>(iy);
    uint32_t c2 = seed ^ 0xA511E9B3u;
    uint32_t c3 = (seed * 0x9E3779B9u) ^ 0x63D83595u;
    uint32_t k0 = seed;
    uint32_t k1 = seed ^ 0xBB67AE85u;
    for (int r = 0; r < 4; ++r)
    {
        const uint64_t p0 = uint64_t(0xD2511F53u) * uint64_t(c0);
        const uint64_t p1 = uint64_t(0xCD9E8D57u) * uint64_t(c2);
        const uint32_t n0 = uint32_t(p1 >> 32) ^ c1 ^ k0;
        const uint32_t n1 = uint32_t(p1);
        const uint32_t n2 = uint32_t(p0 >> 32) ^ c3 ^ k1;
        const uint32_t n3 = uint32_t(p0);
        c0 = n0; c1 = n1; c2 = n2; c3 = n3;
        k0 += 0x9E3779B9u;
        k1 += 0xBB67AE85u;
    }
    return c0 ^ c2;
}

inline uint32_t philox_hash3_u32(uint32_t seed, int32_t ix, int32_t iy, int32_t iz) noexcept
{
    return philox_hash2_u32(philox_hash2_u32(seed, ix, iy), iz, static_cast<int32_t>(seed ^ 0x517CC1B7u));
}

// a + n * step modulo 2^32: script-supplied Q16.16 coordinates wrap instead of overflowing a signed int.
inline int32_t wrap_add_q16(int32_t a, uint32_t n, int32_t step) noexcept
{
    return static_cast<int32_t>(uint32_t(a) + n * uint32_t(step));
}

// (v * lac) >> 16 with the product taken modulo 2^64, for the same reason.
inline int64_t wrap_mul_shift16(int64_t v, int32_t lac_q16) noexcept
{
    return static_cast<int64_t>(uint64_t(v) * uint64_t(int64_t(lac_q16))) >> 16;
}

inline int32_t noise_fade_q16(int32_t t_q16) noexcept
{
    // Quintic Hermite: t^3 * (t * (6*t - 15) + 10) in exact Q16.16 integer arithmetic.
    const int64_t t = t_q16;
    const int64_t t2 = (t * t) >> 16;
    const int64_t t3 = (t2 * t) >> 16;
    const int64_t inner = ((t * ((6LL * t) - (15LL << 16))) >> 16) + (10LL << 16);
    return static_cast<int32_t>((t3 * inner) >> 16);
}

inline int32_t noise_lerp_q16(int32_t a, int32_t b, int32_t t_q16) noexcept
{
    return a + static_cast<int32_t>((int64_t(b - a) * int64_t(t_q16)) >> 16);
}

inline int32_t noise_value2_q16(uint32_t seed, int32_t x_q16, int32_t y_q16) noexcept
{
    const int32_t ix = x_q16 >> 16;
    const int32_t iy = y_q16 >> 16;
    const int32_t fx = x_q16 & 0xFFFF;
    const int32_t fy = y_q16 & 0xFFFF;
    const int32_t u = noise_fade_q16(fx);
    const int32_t v = noise_fade_q16(fy);
    auto corner = [&](int32_t cx, int32_t cy) noexcept -> int32_t {
        const uint32_t h = philox_hash2_u32(seed, cx, cy);
        return static_cast<int32_t>(h >> 15) - 65536; // [-65536, 65535]
    };
    const int32_t n00 = corner(ix, iy);
    const int32_t n10 = corner(ix + 1, iy);
    const int32_t n01 = corner(ix, iy + 1);
    const int32_t n11 = corner(ix + 1, iy + 1);
    return noise_lerp_q16(noise_lerp_q16(n00, n10, u), noise_lerp_q16(n01, n11, u), v);
}

inline int32_t noise_grad2_q16(uint32_t seed, int32_t x_q16, int32_t y_q16) noexcept
{
    static constexpr int8_t kGx[8] = { 1, -1,  0,  0,  1, -1,  1, -1 };
    static constexpr int8_t kGy[8] = { 0,  0,  1, -1,  1,  1, -1, -1 };
    const int32_t ix = x_q16 >> 16;
    const int32_t iy = y_q16 >> 16;
    const int32_t fx = x_q16 & 0xFFFF;
    const int32_t fy = y_q16 & 0xFFFF;
    const int32_t u = noise_fade_q16(fx);
    const int32_t v = noise_fade_q16(fy);
    auto gdot = [&](int32_t cx, int32_t cy, int32_t dx, int32_t dy) noexcept -> int32_t {
        const uint32_t g = philox_hash2_u32(seed, cx, cy) & 7u;
        return int32_t(kGx[g]) * dx + int32_t(kGy[g]) * dy;
    };
    const int32_t n00 = gdot(ix,     iy,     fx,         fy);
    const int32_t n10 = gdot(ix + 1, iy,     fx - 65536, fy);
    const int32_t n01 = gdot(ix,     iy + 1, fx,         fy - 65536);
    const int32_t n11 = gdot(ix + 1, iy + 1, fx - 65536, fy - 65536);
    return noise_lerp_q16(noise_lerp_q16(n00, n10, u), noise_lerp_q16(n01, n11, u), v);
}

inline int32_t noise_grad3_q16(uint32_t seed, int32_t x_q16, int32_t y_q16, int32_t z_q16) noexcept
{
    static constexpr int8_t kGx[16] = { 1,-1, 1,-1, 1,-1, 1,-1, 0, 0, 0, 0, 1,-1, 0, 0 };
    static constexpr int8_t kGy[16] = { 1, 1,-1,-1, 0, 0, 0, 0, 1,-1, 1,-1, 1, 1,-1,-1 };
    static constexpr int8_t kGz[16] = { 0, 0, 0, 0, 1, 1,-1,-1, 1, 1,-1,-1, 0, 0, 1,-1 };
    const int32_t ix = x_q16 >> 16;
    const int32_t iy = y_q16 >> 16;
    const int32_t iz = z_q16 >> 16;
    const int32_t fx = x_q16 & 0xFFFF;
    const int32_t fy = y_q16 & 0xFFFF;
    const int32_t fz = z_q16 & 0xFFFF;
    const int32_t u = noise_fade_q16(fx);
    const int32_t v = noise_fade_q16(fy);
    const int32_t w = noise_fade_q16(fz);
    auto gdot = [&](int32_t cx, int32_t cy, int32_t cz, int32_t dx, int32_t dy, int32_t dz) noexcept -> int32_t {
        const uint32_t g = philox_hash3_u32(seed, cx, cy, cz) & 15u;
        return int32_t(kGx[g]) * dx + int32_t(kGy[g]) * dy + int32_t(kGz[g]) * dz;
    };
    const int32_t n000 = gdot(ix,     iy,     iz,     fx,         fy,         fz);
    const int32_t n100 = gdot(ix + 1, iy,     iz,     fx - 65536, fy,         fz);
    const int32_t n010 = gdot(ix,     iy + 1, iz,     fx,         fy - 65536, fz);
    const int32_t n110 = gdot(ix + 1, iy + 1, iz,     fx - 65536, fy - 65536, fz);
    const int32_t n001 = gdot(ix,     iy,     iz + 1, fx,         fy,         fz - 65536);
    const int32_t n101 = gdot(ix + 1, iy,     iz + 1, fx - 65536, fy,         fz - 65536);
    const int32_t n011 = gdot(ix,     iy + 1, iz + 1, fx,         fy - 65536, fz - 65536);
    const int32_t n111 = gdot(ix + 1, iy + 1, iz + 1, fx - 65536, fy - 65536, fz - 65536);
    const int32_t nx00 = noise_lerp_q16(n000, n100, u);
    const int32_t nx10 = noise_lerp_q16(n010, n110, u);
    const int32_t nx01 = noise_lerp_q16(n001, n101, u);
    const int32_t nx11 = noise_lerp_q16(n011, n111, u);
    return noise_lerp_q16(noise_lerp_q16(nx00, nx10, v), noise_lerp_q16(nx01, nx11, v), w);
}

inline void noise_worley2_q16(uint32_t seed, int32_t x_q16, int32_t y_q16, uint8_t metric,
                              int32_t& f1_out, int32_t& f2_out) noexcept
{
    const int32_t ix = x_q16 >> 16;
    const int32_t iy = y_q16 >> 16;
    const int32_t fx = x_q16 & 0xFFFF;
    const int32_t fy = y_q16 & 0xFFFF;
    int32_t f1 = 0x7FFFFFFF;
    int32_t f2 = 0x7FFFFFFF;
    for (int32_t dy = -1; dy <= 1; ++dy)
    {
        for (int32_t dx = -1; dx <= 1; ++dx)
        {
            const uint32_t h = philox_hash2_u32(seed, ix + dx, iy + dy);
            const int32_t px = dx * 65536 + static_cast<int32_t>(h & 0xFFFFu);
            const int32_t py = dy * 65536 + static_cast<int32_t>((h >> 16) & 0xFFFFu);
            const int32_t rx = px - fx;
            const int32_t ry = py - fy;
            const int32_t ax = rx < 0 ? -rx : rx;
            const int32_t ay = ry < 0 ? -ry : ry;
            int32_t d = 0;
            if (metric == 1u) // manhattan
                d = ax + ay;
            else if (metric == 2u) // chebyshev
                d = ax > ay ? ax : ay;
            else // euclidean_sq in Q16
                d = static_cast<int32_t>((int64_t(rx) * int64_t(rx) + int64_t(ry) * int64_t(ry)) >> 16);
            if (d < f1)
            {
                f2 = f1;
                f1 = d;
            }
            else if (d < f2)
            {
                f2 = d;
            }
        }
    }
    f1_out = f1;
    f2_out = f2;
}

inline int32_t noise_fbm2_q16(uint32_t seed, int32_t x_q16, int32_t y_q16, uint8_t octaves,
                              int32_t lac_q16, int32_t gain_q15, bool ridged) noexcept
{
    if (octaves < 1u) octaves = 1u;
    if (octaves > 8u) octaves = 8u;
    if (lac_q16 <= 0) lac_q16 = 131072; // 2.0
    if (gain_q15 <= 0) gain_q15 = 16384; // 0.5
    if (gain_q15 > 32768) gain_q15 = 32768; // 1.0, the largest gain of NoiseTileReq32
    int64_t sum = 0;
    int64_t amp = 65536;
    int64_t fx = x_q16;
    int64_t fy = y_q16;
    for (uint8_t o = 0; o < octaves; ++o)
    {
        int32_t n = noise_grad2_q16(seed + uint32_t(o) * 1013u, static_cast<int32_t>(fx), static_cast<int32_t>(fy));
        if (ridged)
        {
            const int32_t an = n < 0 ? -n : n;
            n = 65536 - (an > 65536 ? 65536 : an);
        }
        sum += (int64_t(n) * amp) >> 16;
        fx = wrap_mul_shift16(fx, lac_q16);
        fy = wrap_mul_shift16(fy, lac_q16);
        amp = (amp * int64_t(gain_q15)) >> 15;
    }
    if (sum < -65536) sum = -65536;
    if (sum > 65536) sum = 65536;
    return static_cast<int32_t>(sum);
}

inline uint32_t noise_sample_rgba8(uint32_t seed, int32_t x_q16, int32_t y_q16,
                                   uint8_t noise_kind, uint8_t octaves,
                                   uint16_t gain_q15, uint32_t lac_q16) noexcept
{
    int32_t n = 0;
    switch (noise_kind & 7u)
    {
    case 0u: n = noise_value2_q16(seed, x_q16, y_q16); break;
    case 1u: n = noise_grad2_q16(seed, x_q16, y_q16); break;
    case 2u: n = noise_grad3_q16(seed, x_q16, y_q16, 0); break;
    case 3u:
    {
        int32_t f1 = 0, f2 = 0;
        noise_worley2_q16(seed, x_q16, y_q16, 0u, f1, f2);
        n = 65536 - (f1 > 131072 ? 131072 : f1);
        break;
    }
    case 4u:
    {
        int32_t f1 = 0, f2 = 0;
        noise_worley2_q16(seed, x_q16, y_q16, 0u, f1, f2);
        n = 65536 - (f2 > 131072 ? 131072 : f2);
        break;
    }
    case 5u: n = noise_fbm2_q16(seed, x_q16, y_q16, octaves, int32_t(lac_q16), int32_t(gain_q15), false); break;
    case 6u: n = noise_fbm2_q16(seed, x_q16, y_q16, octaves, int32_t(lac_q16), int32_t(gain_q15), true); break;
    default: n = noise_grad3_q16(seed, x_q16, y_q16, x_q16 ^ y_q16); break;
    }
    int32_t v = (n + 65536) >> 9;
    if (v < 0) v = 0;
    if (v > 255) v = 255;
    const uint32_t r = uint32_t(v);
    const uint32_t g = (r * 205u) >> 8;
    const uint32_t b = (r * 155u) >> 8;
    return r | (g << 8) | (b << 16) | 0xFF000000u;
}

// Returns the number of texels, or 0 with nothing written when the buffer is shorter than `tile_count` requests or a
// tile would overwrite the next requests.
inline uint32_t noise_fill_tile_buf_bytes(const uint8_t* req_raw, size_t req_len,
                                          uint8_t* out_raw, size_t out_len,
                                          uint32_t tile_count) noexcept
{
    uint32_t written = 0;
    if (size_t(tile_count) > req_len / sizeof(NoiseTileReq32) ||
        ranges_overlap(req_raw, size_t(tile_count) * sizeof(NoiseTileReq32), out_raw, out_len))
        return 0u;
    for (uint32_t t = 0; t < tile_count; ++t)
    {
        NoiseTileReq32 req{};
        std::memcpy(&req, req_raw + size_t(t) * sizeof(NoiseTileReq32), sizeof(req));
        const uint32_t tw = (req.tile_w >= 1u && req.tile_w <= 64u) ? req.tile_w : 0u;
        const uint32_t th = (req.tile_h >= 1u && req.tile_h <= 64u) ? req.tile_h : 0u;
        // A tile outside the limits of NoiseTileReq32 is skipped.
        if (tw == 0u || th == 0u || req.step_q16 < 1 || req.step_q16 > 32768 || req.noise_kind > 7u
            || req.octaves < 1u || req.octaves > 4u || req.gain_q15 > 32768u
            || req.lacunarity_q16 < 65536u || req.lacunarity_q16 > 262144u || req.out_offset_bytes % 4u != 0u)
            continue;
        const size_t tile_bytes = size_t(tw) * size_t(th) * sizeof(uint32_t);
        if (size_t(req.out_offset_bytes) > out_len || tile_bytes > out_len - size_t(req.out_offset_bytes))
            continue;
        uint8_t* dst = out_raw + req.out_offset_bytes;
        for (uint32_t ty = 0; ty < th; ++ty)
        {
            const int32_t py = wrap_add_q16(req.origin_y_q16, ty, req.step_q16);
            for (uint32_t tx = 0; tx < tw; ++tx)
            {
                const int32_t px = wrap_add_q16(req.origin_x_q16, tx, req.step_q16);
                const uint32_t rgba = noise_sample_rgba8(
                    req.seed, px, py, req.noise_kind, req.octaves, req.gain_q15, req.lacunarity_q16);
                std::memcpy(dst + size_t(ty * tw + tx) * sizeof(uint32_t), &rgba, sizeof(rgba));
                ++written;
            }
        }
    }
    return written;
}

// Returns `count`, or 0 with nothing written when a buffer is shorter than `count` vectors of 12 bytes.
inline uint32_t noise_curl3_buf_bytes(uint32_t seed, const uint8_t* in_xyz, size_t in_len,
                                      uint8_t* out_vec3, size_t out_len,
                                      uint32_t count, int32_t freq_q16) noexcept
{
    if (size_t(count) > in_len / 12u || size_t(count) > out_len / 12u)
        return 0u;
    uint32_t written = 0;
    const int32_t eps = 256;
    for (uint32_t i = 0; i < count; ++i)
    {
        float p[3]{};
        std::memcpy(p, in_xyz + size_t(i) * 12u, 12u);
        auto to_q16 = [](float v) noexcept -> int32_t {
            if (!std::isfinite(v)) return 0;
            const double scaled = double(v) * 65536.0;
            if (scaled > 2147483000.0) return 2147483000;
            if (scaled < -2147483000.0) return -2147483000;
            return static_cast<int32_t>(scaled);
        };
        const int32_t xq = static_cast<int32_t>((int64_t(to_q16(p[0])) * int64_t(freq_q16)) >> 16);
        const int32_t yq = static_cast<int32_t>((int64_t(to_q16(p[1])) * int64_t(freq_q16)) >> 16);
        const int32_t zq = static_cast<int32_t>((int64_t(to_q16(p[2])) * int64_t(freq_q16)) >> 16);
        const int32_t xp = wrap_add_q16(xq, 1u, eps), xm = wrap_add_q16(xq, 1u, -eps);
        const int32_t yp = wrap_add_q16(yq, 1u, eps), ym = wrap_add_q16(yq, 1u, -eps);
        const int32_t zp = wrap_add_q16(zq, 1u, eps), zm = wrap_add_q16(zq, 1u, -eps);
        const int32_t dy_z = noise_grad3_q16(seed + 11u, xq, yp, zq) - noise_grad3_q16(seed + 11u, xq, ym, zq);
        const int32_t dz_y = noise_grad3_q16(seed + 23u, xq, yq, zp) - noise_grad3_q16(seed + 23u, xq, yq, zm);
        const int32_t dz_x = noise_grad3_q16(seed + 37u, xq, yq, zp) - noise_grad3_q16(seed + 37u, xq, yq, zm);
        const int32_t dx_z = noise_grad3_q16(seed + 11u, xp, yq, zq) - noise_grad3_q16(seed + 11u, xm, yq, zq);
        const int32_t dx_y = noise_grad3_q16(seed + 23u, xp, yq, zq) - noise_grad3_q16(seed + 23u, xm, yq, zq);
        const int32_t dy_x = noise_grad3_q16(seed + 37u, xq, yp, zq) - noise_grad3_q16(seed + 37u, xq, ym, zq);
        constexpr float kInv = 1.0f / 65536.0f;
        float out[3] = {
            canon_f32(float(dy_z - dz_y) * kInv),
            canon_f32(float(dz_x - dx_z) * kInv),
            canon_f32(float(dx_y - dy_x) * kInv),
        };
        std::memcpy(out_vec3 + size_t(i) * 12u, out, 12u);
        ++written;
    }
    return written;
}

struct alignas(64) ProcGenBatchHost
{
    static constexpr uint32_t kHostMagic    = 0x50473537u; // "PG57"
    static constexpr uint32_t kNumVerts     = 128;
    static constexpr uint32_t kNumIndices   = 192;
    static constexpr uint32_t kTexW         = 16;
    static constexpr uint32_t kTexH         = 16;
    static constexpr uint32_t kComputeLanes = 64;
    static constexpr uint32_t kWfcCells     = 64;
    static constexpr uint32_t kMaxPoolSlots = 64;
    static constexpr uint32_t kWfcSessions  = 8;
    static constexpr uint32_t kMatOverrideRows  = StageRenderCmdRing::kMaterialSlots; // one row for each material slot
    static constexpr uint32_t kMatOverrideSlots = 4;

    static constexpr uint32_t kMeshCapBytes[4] = { 256u * 1024u, 512u * 1024u, 2u * 1024u * 1024u, 4u * 1024u * 1024u };
    static constexpr uint32_t kTexCapBytes[4]  = { 1024u * 1024u, 4u * 1024u * 1024u, 8u * 1024u * 1024u, 16u * 1024u * 1024u };
    static constexpr uint32_t kCustomSlots[4]  = { 0u, 0u, 4u, 8u };

    uint32_t host_magic     = kHostMagic;
    uint32_t active_tier    = 3u; // 0=ML, 1=MH, 2=DL, 3=DH
    uint64_t grant_mask     = kGrantAll;
    uint64_t fastcall_hits  = 0;
    uint64_t scalar_calls   = 0;
    uint64_t cmds_processed = 0;
    uint64_t cmds_rejected  = 0;

    // Pool accounting (L5 Stage)
    uint32_t mesh_pool_used_bytes   = 0;
    uint32_t mesh_active_count      = 0;
    uint32_t tex_pool_used_bytes    = 0;
    uint32_t tex_active_count       = 0;
    uint32_t custom_passes_active   = 0;
    uint32_t compute_kernels_active = 0;
    uint32_t custom_slots_used      = 0;
    uint32_t custom_slot_hashes[8]{};
    uint32_t next_mesh_slot         = 1;
    uint32_t next_tex_slot          = 1;
    uint32_t next_wfc_slot          = 1;
    uint64_t current_tick           = 0;  // the host copies its Sim tick here; WFC sessions commit against it
    uint32_t pcg_world_seed         = 0x5A771F0Eu;
    uint32_t pcg_epoch              = 1u;
    uint32_t settlements_stamped    = 0u;
    uint32_t mip_regen_count        = 0u;
    uint32_t mesh_uploads_this_frame = 0u;
    uint32_t compute_dispatches     = 0u;
    uint32_t compute_fallbacks      = 0u;

    // A slot is live while its alloc_bytes is not 0. Its generation goes up on release, so an old handle
    // does not reach the next resource in the slot.
    uint32_t mesh_alloc_bytes[kMaxPoolSlots]{};
    uint32_t mesh_gen[kMaxPoolSlots]{};
    uint32_t mesh_max_verts[kMaxPoolSlots]{};
    uint32_t mesh_max_indices[kMaxPoolSlots]{};
    float    mesh_bounds[kMaxPoolSlots][6]{}; // min xyz, max xyz: decodes the unorm positions
    uint32_t tex_alloc_bytes[kMaxPoolSlots]{};
    uint32_t tex_gen[kMaxPoolSlots]{};
    uint16_t tex_dim_w[kMaxPoolSlots]{};
    uint16_t tex_dim_h[kMaxPoolSlots]{};
    uint16_t tex_fmt[kMaxPoolSlots]{};
    uint64_t mat_tex_overrides[kMatOverrideRows][kMatOverrideSlots]{};
    const StageRenderCmdRing* materials = nullptr; // owner of the material slots, set by the host. Not state: not hashed.

    // Scene geometry, dynamic texture + incremental mips, compute lanes (L5) and committed WFC cells (L4)
    alignas(64) CoreVertexMl16 verts[kNumVerts]{};
    alignas(64) uint16_t       indices[kNumIndices]{};
    int32_t  aabb_min_unorm16[3]{};
    int32_t  aabb_max_unorm16[3]{};
    alignas(64) uint32_t       tex_rgba[kTexW * kTexH]{};
    alignas(64) uint32_t       mip1[64]{};
    alignas(64) uint32_t       mip2[16]{};
    alignas(64) uint32_t       compute_out[kComputeLanes]{};

    struct WfcSession
    {
        uint32_t     gen;         // 0 = never used
        uint32_t     seed;
        uint64_t     commit_tick; // the cells are readable from this tick on
        WfcCellOut16 cells[kWfcCells];
    };
    alignas(64) WfcSession     wfc_sessions[kWfcSessions]{};

    static inline bool contains_raw_wgsl_token(const char* s, size_t len) noexcept
    {
        if (!s || len == 0)
            return true;
        auto has = [&](const char* tok) noexcept -> bool {
            const size_t tlen = std::strlen(tok);
            if (tlen > len)
                return false;
            for (size_t i = 0; i + tlen <= len; ++i)
            {
                if (std::memcmp(s + i, tok, tlen) == 0)
                    return true;
            }
            return false;
        };
        return has("@compute") || has("@fragment") || has("@vertex") ||
               has("@workgroup_size") || has("fn main") || has("shader_src") ||
               has("wgsl_source") || has("pipeline_override");
    }

    // floor(clamp(p, 0, 1) * 65535 + 0.5); a non-finite p gives 0.
    static inline uint16_t f32_to_unorm16(float p) noexcept
    {
        if (!std::isfinite(p) || p <= 0.0f)
            return 0;
        return p >= 1.0f ? uint16_t(65535) : static_cast<uint16_t>(double(p) * 65535.0 + 0.5);
    }

    // The position is already normalized to 0..1 inside the mesh bounds.
    static inline void pack_vertex_lane(CoreVertexMl16& dst, float px, float py, float pz,
                                        uint16_t oct_nrm, uint32_t uv_u32, uint32_t rgba8) noexcept
    {
        dst.pos[0] = f32_to_unorm16(px);
        dst.pos[1] = f32_to_unorm16(py);
        dst.pos[2] = f32_to_unorm16(pz);
        std::memcpy(dst.oct, &oct_nrm, sizeof(dst.oct));
        std::memcpy(dst.uv, &uv_u32, sizeof(dst.uv));
        dst.rgba8 = rgba8;
    }

    static inline uint32_t avg4_rgba8(uint32_t a, uint32_t b, uint32_t c, uint32_t d) noexcept
    {
        const uint32_t r = ((a & 0xFFu) + (b & 0xFFu) + (c & 0xFFu) + (d & 0xFFu)) >> 2;
        const uint32_t g = (((a >> 8) & 0xFFu) + ((b >> 8) & 0xFFu) + ((c >> 8) & 0xFFu) + ((d >> 8) & 0xFFu)) >> 2;
        const uint32_t bl = (((a >> 16) & 0xFFu) + ((b >> 16) & 0xFFu) + ((c >> 16) & 0xFFu) + ((d >> 16) & 0xFFu)) >> 2;
        const uint32_t al = (((a >> 24) & 0xFFu) + ((b >> 24) & 0xFFu) + ((c >> 24) & 0xFFu) + ((d >> 24) & 0xFFu)) >> 2;
        return r | (g << 8) | (bl << 16) | (al << 24);
    }

    void init_scene() noexcept
    {
        host_magic = kHostMagic;
        active_tier = 3u;
        grant_mask = kGrantAll;
        fastcall_hits = 0;
        scalar_calls = 0;
        cmds_processed = 0;
        cmds_rejected = 0;
        mesh_pool_used_bytes = 0;
        mesh_active_count = 0;
        tex_pool_used_bytes = 0;
        tex_active_count = 0;
        custom_passes_active = 0;
        compute_kernels_active = 0;
        custom_slots_used = 0;
        std::memset(custom_slot_hashes, 0, sizeof(custom_slot_hashes));
        next_mesh_slot = 1;
        next_tex_slot = 1;
        next_wfc_slot = 1;
        current_tick = 0;
        pcg_world_seed = 0x5A771F0Eu;
        pcg_epoch = 1u;
        settlements_stamped = 0u;
        mip_regen_count = 0u;
        mesh_uploads_this_frame = 0u;
        compute_dispatches = 0u;
        compute_fallbacks = 0u;
        std::memset(mesh_alloc_bytes, 0, sizeof(mesh_alloc_bytes));
        std::memset(tex_alloc_bytes, 0, sizeof(tex_alloc_bytes));
        std::memset(mesh_max_verts, 0, sizeof(mesh_max_verts));
        std::memset(mesh_max_indices, 0, sizeof(mesh_max_indices));
        std::memset(mesh_bounds, 0, sizeof(mesh_bounds));
        for (uint32_t s = 0; s < kMaxPoolSlots; ++s)
            mesh_gen[s] = tex_gen[s] = 1u;
        std::memset(tex_dim_w, 0, sizeof(tex_dim_w));
        std::memset(tex_dim_h, 0, sizeof(tex_dim_h));
        std::memset(tex_fmt, 0, sizeof(tex_fmt));
        std::memset(mat_tex_overrides, 0, sizeof(mat_tex_overrides));

        // Slot 0 pre-bound scene mesh & 16x16 scene texture for Gate 14 & runner probes
        mesh_alloc_bytes[0] = kNumVerts * sizeof(CoreVertexMl16) + kNumIndices * sizeof(uint16_t);
        mesh_max_verts[0] = kNumVerts;
        mesh_max_indices[0] = kNumIndices;
        const float scene_bounds[6] = {0.0f, 0.0f, 0.0f, 3.75f, 0.875f, 1.75f};
        std::memcpy(mesh_bounds[0], scene_bounds, sizeof(scene_bounds));
        mesh_pool_used_bytes = mesh_alloc_bytes[0];
        mesh_active_count = 1u;
        tex_dim_w[0] = kTexW;
        tex_dim_h[0] = kTexH;
        tex_fmt[0] = 1u; // rgba8_unorm
        tex_alloc_bytes[0] = kTexW * kTexH * 4u;
        tex_pool_used_bytes = tex_alloc_bytes[0];
        tex_active_count = 1u;

        for (uint32_t i = 0; i < kNumVerts; ++i)
        {
            const uint32_t gx = i & 15u;
            const uint32_t gz = i >> 4;
            pack_vertex_lane(
                verts[i],
                float(gx) / 15.0f,
                float((gx + gz) & 7u) / 7.0f,
                float(gz) / 7.0f,
                0x7F00u,
                (gx << 12) | ((gz << 13) << 16),
                0xFF204080u + (i << 8));
        }
        for (uint32_t i = 0; i < kNumIndices; ++i)
            indices[i] = static_cast<uint16_t>(i % kNumVerts);
        commit_mesh_bounds(kNumVerts);

        std::memset(tex_rgba, 0, sizeof(tex_rgba));
        std::memset(mip1, 0, sizeof(mip1));
        std::memset(mip2, 0, sizeof(mip2));
        std::memset(compute_out, 0, sizeof(compute_out));
        std::memset(wfc_sessions, 0, sizeof(wfc_sessions));
        open_wfc_session(0u, 1337u, 0u); // slot 0: the scene's session, committed before the first tick
    }

    // Starts a solve in `slot` under a new generation. This host fills the cells at once; readers see them
    // from commit_tick on.
    void open_wfc_session(uint32_t slot, uint32_t seed, uint64_t commit_tick) noexcept
    {
        WfcSession& ses = wfc_sessions[slot];
        ses.gen = (ses.gen + 1u) & 0xFFFFFFu;
        if (ses.gen == 0u)
            ses.gen = 1u;
        ses.seed = seed;
        ses.commit_tick = commit_tick;
        WfcCellOut16* wfc_cells = ses.cells;
        for (uint32_t i = 0; i < kWfcCells; ++i)
        {
            const uint32_t h = philox_hash2_u32(seed, int32_t(i & 7u), int32_t(i >> 3));
            wfc_cells[i].cx = static_cast<uint16_t>(i & 7u);
            wfc_cells[i].cy = 0u;
            wfc_cells[i].cz = static_cast<uint16_t>(i >> 3);
            wfc_cells[i].tile_id = static_cast<uint16_t>(1u + (h & 31u));
            wfc_cells[i].rot_q90 = static_cast<uint8_t>((h >> 8) & 3u);
            wfc_cells[i].flags = static_cast<uint8_t>(1u | ((i == 0u || i == 63u) ? 2u : 0u));
            wfc_cells[i].biome_or_zone = static_cast<uint16_t>((h >> 12) & 7u);
            wfc_cells[i].commit_tick_lo = uint32_t(commit_tick);
        }
    }

    // Craft.solve_wfc: a new session that becomes ready at commit_tick. It takes the next slot whose session
    // is not pending; the old handle of that slot turns stale. "capacity_full" when every session is pending.
    const char* solve_wfc(uint32_t seed, uint64_t commit_tick, uint64_t& out_h64) noexcept
    {
        for (uint32_t n = 0; n < kWfcSessions; ++n)
        {
            const uint32_t s = (next_wfc_slot + n) % kWfcSessions;
            if (wfc_sessions[s].gen != 0u && current_tick < wfc_sessions[s].commit_tick)
                continue;
            open_wfc_session(s, seed, commit_tick);
            next_wfc_slot = (s + 1u) % kWfcSessions;
            out_h64 = pack_handle64(s, wfc_sessions[s].gen, KIND_WFC_SESSION);
            ++cmds_processed;
            return nullptr;
        }
        ++cmds_rejected;
        return "capacity_full";
    }

    // The session a handle names, or nullptr when the handle is stale or of another kind.
    const WfcSession* wfc_session(uint64_t session_h64) const noexcept
    {
        const uint32_t s = handle64_index(session_h64);
        if (handle64_kind(session_h64) != KIND_WFC_SESSION || s >= kWfcSessions || wfc_sessions[s].gen == 0u ||
            handle64_gen(session_h64) != wfc_sessions[s].gen)
            return nullptr;
        return &wfc_sessions[s];
    }

    // 0 = pending, 1 = ready, 3 = stale (2, contradiction_exhausted, does not occur on this host).
    uint32_t wfc_status(uint64_t session_h64) const noexcept
    {
        const WfcSession* ses = wfc_session(session_h64);
        return !ses ? 3u : (current_tick < ses->commit_tick ? 0u : 1u);
    }

    void commit_mesh_bounds(uint32_t count) noexcept
    {
        if (count == 0u) return;
        if (count > kNumVerts) count = kNumVerts;
        int32_t mnx = verts[0].pos[0], mny = verts[0].pos[1], mnz = verts[0].pos[2];
        int32_t mxx = mnx, mxy = mny, mxz = mnz;
        for (uint32_t i = 1; i < count; ++i)
        {
            const int32_t x = verts[i].pos[0], y = verts[i].pos[1], z = verts[i].pos[2];
            if (x < mnx) mnx = x;
            if (y < mny) mny = y;
            if (z < mnz) mnz = z;
            if (x > mxx) mxx = x;
            if (y > mxy) mxy = y;
            if (z > mxz) mxz = z;
        }
        aabb_min_unorm16[0] = mnx; aabb_min_unorm16[1] = mny; aabb_min_unorm16[2] = mnz;
        aabb_max_unorm16[0] = mxx; aabb_max_unorm16[1] = mxy; aabb_max_unorm16[2] = mxz;
    }

    inline void update_mips_for_texel(uint32_t tx, uint32_t ty) noexcept
    {
        const uint32_t mx = tx >> 1;
        const uint32_t my = ty >> 1;
        const uint32_t bx = mx << 1;
        const uint32_t by = my << 1;
        mip1[my * 8u + mx] = avg4_rgba8(
            tex_rgba[by * kTexW + bx],
            tex_rgba[by * kTexW + bx + 1u],
            tex_rgba[(by + 1u) * kTexW + bx],
            tex_rgba[(by + 1u) * kTexW + bx + 1u]);
        const uint32_t m2x = mx >> 1;
        const uint32_t m2y = my >> 1;
        const uint32_t b2x = m2x << 1;
        const uint32_t b2y = m2y << 1;
        mip2[m2y * 4u + m2x] = avg4_rgba8(
            mip1[b2y * 8u + b2x],
            mip1[b2y * 8u + b2x + 1u],
            mip1[(b2y + 1u) * 8u + b2x],
            mip1[(b2y + 1u) * 8u + b2x + 1u]);
    }

    void rebuild_all_mips() noexcept
    {
        for (uint32_t my = 0; my < 8u; ++my)
        {
            for (uint32_t mx = 0; mx < 8u; ++mx)
            {
                const uint32_t bx = mx << 1;
                const uint32_t by = my << 1;
                mip1[my * 8u + mx] = avg4_rgba8(
                    tex_rgba[by * kTexW + bx],
                    tex_rgba[by * kTexW + bx + 1u],
                    tex_rgba[(by + 1u) * kTexW + bx],
                    tex_rgba[(by + 1u) * kTexW + bx + 1u]);
            }
        }
        for (uint32_t my = 0; my < 4u; ++my)
        {
            for (uint32_t mx = 0; mx < 4u; ++mx)
            {
                const uint32_t bx = mx << 1;
                const uint32_t by = my << 1;
                mip2[my * 4u + mx] = avg4_rgba8(
                    mip1[by * 8u + bx],
                    mip1[by * 8u + bx + 1u],
                    mip1[(by + 1u) * 8u + bx],
                    mip1[(by + 1u) * 8u + bx + 1u]);
            }
        }
        ++mip_regen_count;
    }

    inline uint32_t eval_noise_texel_lane(uint32_t seed, int32_t ox, int32_t oy, int32_t step,
                                          uint32_t tx, uint32_t ty, uint8_t kind, uint8_t octaves,
                                          uint16_t gain_q15 = 16384u, uint32_t lac_q16 = 131072u) noexcept
    {
        const uint32_t rgba = noise_sample_rgba8(
            seed, wrap_add_q16(ox, tx, step), wrap_add_q16(oy, ty, step), kind, octaves, gain_q15, lac_q16);
        tex_rgba[(ty & 15u) * kTexW + (tx & 15u)] = rgba;
        return rgba;
    }

    inline uint32_t step_compute_lane(uint32_t idx, uint32_t param_u32) noexcept
    {
        const uint32_t i = idx & (kComputeLanes - 1u);
        const uint32_t t = tex_rgba[i];
        const uint32_t c = verts[i].rgba8;
        const uint32_t v = (t ^ (c * 2654435761u)) + param_u32 + (i * 0x9E3779B9u);
        compute_out[i] = v;
        return v;
    }

    inline const WfcCellOut16& read_wfc_cell_lane(uint32_t idx) const noexcept
    {
        return wfc_sessions[0].cells[idx & (kWfcCells - 1u)];
    }

    static inline uint32_t next_gen(uint32_t g) noexcept
    {
        g = (g + 1u) & 0xFFFFFFu;
        return g ? g : 1u;
    }
    inline bool mesh_live(uint64_t h) const noexcept
    {
        const uint32_t s = handle64_index(h);
        return handle64_kind(h) == KIND_DYNAMIC_MESH && s < kMaxPoolSlots && mesh_alloc_bytes[s] != 0u &&
               handle64_gen(h) == mesh_gen[s];
    }
    // Stage.material.set_texture_override. nullptr = written. Nothing is masked: a handle that is not a live
    // material (or a host without a material owner) gives "stale_handle" and writes nothing.
    const char* set_texture_override(uint64_t inst, int slot, uint64_t tex) noexcept
    {
        if (!materials || !materials->material_live(inst))
            return "stale_handle";
        if (slot < 0 || slot >= int(kMatOverrideSlots) || handle64_kind(tex) != KIND_DYNAMIC_TEX)
            return "invalid_arg";
        if (!tex_live(tex))
            return "stale_handle";
        mat_tex_overrides[handle64_index(inst)][slot] = tex;
        ++cmds_processed;
        return nullptr;
    }
    inline bool tex_live(uint64_t h) const noexcept
    {
        const uint32_t s = handle64_index(h);
        return handle64_kind(h) == KIND_DYNAMIC_TEX && s < kMaxPoolSlots && tex_alloc_bytes[s] != 0u &&
               handle64_gen(h) == tex_gen[s];
    }

    const char* create_dynamic_mesh(uint32_t max_verts, uint32_t max_indices, uint64_t& out_h64) noexcept
    {
        if (max_verts == 0u || max_verts > 65536u || max_indices > 196608u)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        const uint64_t need = uint64_t(max_verts) * sizeof(CoreVertexMl16) + uint64_t(max_indices) * sizeof(uint16_t);
        const uint32_t cap = kMeshCapBytes[active_tier & 3u];
        if (need > cap || mesh_pool_used_bytes > cap - uint32_t(need) || mesh_active_count >= kMaxPoolSlots)
        {
            ++cmds_rejected;
            return "pool_exhausted";
        }
        uint32_t slot = next_mesh_slot;
        for (uint32_t n = 0; n < kMaxPoolSlots; ++n)
        {
            const uint32_t s = (slot + n) % kMaxPoolSlots;
            if (mesh_alloc_bytes[s] == 0u)
            {
                mesh_alloc_bytes[s] = uint32_t(need);
                mesh_max_verts[s] = max_verts;
                mesh_max_indices[s] = max_indices;
                const float unit[6] = {0.0f, 0.0f, 0.0f, 1.0f, 1.0f, 1.0f}; // until the first upload sets them
                std::memcpy(mesh_bounds[s], unit, sizeof(unit));
                mesh_pool_used_bytes += uint32_t(need);
                ++mesh_active_count;
                next_mesh_slot = (s + 1u) % kMaxPoolSlots;
                out_h64 = pack_handle64(s, mesh_gen[s], KIND_DYNAMIC_MESH);
                ++cmds_processed;
                return nullptr;
            }
        }
        ++cmds_rejected;
        return "pool_exhausted";
    }

    const char* release_dynamic_mesh(uint64_t mesh_h64) noexcept
    {
        if (handle64_kind(mesh_h64) != KIND_DYNAMIC_MESH)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        const uint32_t slot = handle64_index(mesh_h64);
        if (!mesh_live(mesh_h64))
        {
            ++cmds_rejected;
            return "stale_handle";
        }
        if (mesh_pool_used_bytes >= mesh_alloc_bytes[slot])
            mesh_pool_used_bytes -= mesh_alloc_bytes[slot];
        else
            mesh_pool_used_bytes = 0u;
        mesh_alloc_bytes[slot] = 0u;
        mesh_gen[slot] = next_gen(mesh_gen[slot]);
        if (mesh_active_count > 0u) --mesh_active_count;
        ++cmds_processed;
        return nullptr;
    }

    // Every index of an upload names one of its vertices. The caller has checked that `count` indices fit in `raw`.
    static bool indices_name_vertices(const uint8_t* raw, uint32_t count, uint32_t stride, uint32_t vtx_count) noexcept
    {
        for (uint32_t k = 0; k < count; ++k)
        {
            uint16_t narrow = 0;
            if (stride == 2u)
                std::memcpy(&narrow, raw + size_t(k) * 2u, sizeof(narrow));
            if ((stride == 2u ? uint32_t(narrow) : load_u32(raw + size_t(k) * 4u)) >= vtx_count)
                return false;
        }
        return true;
    }

    // Read-only check of one upload with 2-byte indices; nullptr = accepted.
    const char* mesh_upload_error(uint64_t mesh_h64, size_t vtx_len, uint32_t vtx_count, const uint8_t* idx_raw,
                                  size_t idx_len, uint32_t idx_count, const float bmin[3], const float bmax[3]) const noexcept
    {
        if (handle64_kind(mesh_h64) != KIND_DYNAMIC_MESH)
            return "invalid_arg";
        if (!mesh_live(mesh_h64))
            return "stale_handle";
        const uint32_t slot = handle64_index(mesh_h64);
        if (vtx_count == 0u || vtx_count > kNumVerts || idx_count > kNumIndices ||
            vtx_count > mesh_max_verts[slot] || idx_count > mesh_max_indices[slot] ||
            size_t(vtx_count) * sizeof(CoreVertexMl16) > vtx_len ||
            size_t(idx_count) * sizeof(uint16_t) > idx_len ||
            !indices_name_vertices(idx_raw, idx_count, sizeof(uint16_t), vtx_count))
            return "invalid_arg";
        for (int a = 0; a < 3; ++a)
            if (!std::isfinite(bmin[a]) || !std::isfinite(bmax[a]) || bmax[a] < bmin[a])
                return "invalid_arg";
        return nullptr;
    }

    const char* upload_dynamic_mesh_bytes(uint64_t mesh_h64, const uint8_t* vtx_raw, size_t vtx_len,
                                          uint32_t vtx_count, const uint8_t* idx_raw, size_t idx_len,
                                          uint32_t idx_count, const float bmin[3], const float bmax[3]) noexcept
    {
        if (const char* err = mesh_upload_error(mesh_h64, vtx_len, vtx_count, idx_raw, idx_len, idx_count, bmin, bmax))
        {
            ++cmds_rejected;
            return err;
        }
        float bounds[6];
        for (int a = 0; a < 3; ++a)
        {
            bounds[a] = canon_f32(bmin[a]);
            bounds[a + 3] = canon_f32(bmax[a]);
        }
        std::memcpy(mesh_bounds[handle64_index(mesh_h64)], bounds, sizeof(bounds));
        std::memcpy(verts, vtx_raw, size_t(vtx_count) * sizeof(CoreVertexMl16));
        if (idx_count > 0u)
            std::memcpy(indices, idx_raw, size_t(idx_count) * sizeof(uint16_t));
        commit_mesh_bounds(vtx_count);
        ++mesh_uploads_this_frame;
        ++cmds_processed;
        return nullptr;
    }

    static uint32_t index_bytes(const DynMeshUploadCmd32& c) noexcept { return (c.flags & 1u) ? 4u : 2u; }
    static uint32_t load_u32(const uint8_t* raw) noexcept
    {
        uint32_t v = 0;
        std::memcpy(&v, raw, sizeof(v));
        return v;
    }

    // The command has no bounds field: each mesh keeps the bounds of its last upload_dynamic_mesh.
    const char* submit_dynamic_uploads_batch_bytes(const uint8_t* cmd_raw, size_t cmd_len,
                                                   const uint8_t* vtx_raw, size_t vtx_len,
                                                   const uint8_t* idx_raw, size_t idx_len,
                                                   uint32_t count) noexcept
    {
        if (const char* err = batch_size_error(count, cmd_len, sizeof(DynMeshUploadCmd32), 256))
        {
            ++cmds_rejected;
            return err;
        }
        // Full 64-bit overflow-safe + live-slot atomic pre-validation pass (zero partial mutations on error)
        const uint64_t max_vtx_elems = uint64_t(vtx_len) / sizeof(CoreVertexMl16);
        for (uint32_t i = 0; i < count; ++i)
        {
            DynMeshUploadCmd32 c{};
            std::memcpy(&c, cmd_raw + size_t(i) * sizeof(c), sizeof(c));
            if (c.flags & 0x8000u)
            {
                ++cmds_rejected;
                return "so6_denied";
            }
            if (handle64_kind(c.mesh_h64) != KIND_DYNAMIC_MESH)
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
            const uint32_t slot = handle64_index(c.mesh_h64);
            if (!mesh_live(c.mesh_h64))
            {
                ++cmds_rejected;
                return "stale_handle";
            }
            const uint64_t v_end = uint64_t(c.vtx_offset) + uint64_t(c.vtx_count);
            const uint64_t i_end = uint64_t(c.idx_offset) + uint64_t(c.idx_count);
            // Flag bits 4..14 are not defined. An index below vtx_count fits the u16 index store of this host.
            if ((c.flags & 0x7FF0u) != 0u ||
                c.vtx_count == 0u || c.vtx_count > kNumVerts || c.idx_count > kNumIndices ||
                c.vtx_count > mesh_max_verts[slot] || c.idx_count > mesh_max_indices[slot] ||
                v_end > max_vtx_elems || i_end > uint64_t(idx_len) / index_bytes(c) ||
                !indices_name_vertices(idx_raw + size_t(c.idx_offset) * index_bytes(c), c.idx_count, index_bytes(c), c.vtx_count))
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            DynMeshUploadCmd32 c{};
            std::memcpy(&c, cmd_raw + size_t(i) * sizeof(c), sizeof(c));
            const size_t v_off_bytes = size_t(uint64_t(c.vtx_offset) * sizeof(CoreVertexMl16));
            const size_t i_off_bytes = size_t(uint64_t(c.idx_offset) * index_bytes(c));
            const bool wide = index_bytes(c) == 4u;
            const char* err = upload_dynamic_mesh_bytes(
                c.mesh_h64,
                vtx_raw + v_off_bytes, vtx_len - v_off_bytes, c.vtx_count,
                idx_raw + i_off_bytes, idx_len - i_off_bytes, wide ? 0u : c.idx_count,
                &mesh_bounds[handle64_index(c.mesh_h64)][0], &mesh_bounds[handle64_index(c.mesh_h64)][3]);
            if (err)
                return err;
            for (uint32_t k = 0; wide && k < c.idx_count; ++k)
                indices[k] = static_cast<uint16_t>(load_u32(idx_raw + i_off_bytes + size_t(k) * 4u));
        }
        return nullptr;
    }

    const char* create_dynamic_texture(uint32_t w, uint32_t h, uint16_t fmt, uint64_t& out_h64) noexcept
    {
        if (w == 0u || h == 0u || w > 1024u || h > 1024u || fmt > 2u)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        const uint32_t bpp = (fmt == 0u) ? 1u : (fmt == 1u ? 4u : 8u);
        const uint64_t need = uint64_t(w) * uint64_t(h) * uint64_t(bpp);
        const uint32_t cap = kTexCapBytes[active_tier & 3u];
        if (need > cap || tex_pool_used_bytes > cap - uint32_t(need) || tex_active_count >= kMaxPoolSlots)
        {
            ++cmds_rejected;
            return "pool_exhausted";
        }
        uint32_t slot = next_tex_slot;
        for (uint32_t n = 0; n < kMaxPoolSlots; ++n)
        {
            const uint32_t s = (slot + n) % kMaxPoolSlots;
            if (tex_alloc_bytes[s] == 0u)
            {
                tex_alloc_bytes[s] = uint32_t(need);
                tex_dim_w[s] = static_cast<uint16_t>(w);
                tex_dim_h[s] = static_cast<uint16_t>(h);
                tex_fmt[s] = fmt;
                tex_pool_used_bytes += uint32_t(need);
                ++tex_active_count;
                next_tex_slot = (s + 1u) % kMaxPoolSlots;
                out_h64 = pack_handle64(s, tex_gen[s], KIND_DYNAMIC_TEX);
                ++cmds_processed;
                return nullptr;
            }
        }
        ++cmds_rejected;
        return "pool_exhausted";
    }

    const char* release_dynamic_texture(uint64_t tex_h64) noexcept
    {
        if (handle64_kind(tex_h64) != KIND_DYNAMIC_TEX)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        const uint32_t slot = handle64_index(tex_h64);
        if (!tex_live(tex_h64))
        {
            ++cmds_rejected;
            return "stale_handle";
        }
        if (tex_pool_used_bytes >= tex_alloc_bytes[slot])
            tex_pool_used_bytes -= tex_alloc_bytes[slot];
        else
            tex_pool_used_bytes = 0u;
        tex_alloc_bytes[slot] = 0u;
        tex_gen[slot] = next_gen(tex_gen[slot]);
        tex_dim_w[slot] = 0u;
        tex_dim_h[slot] = 0u;
        if (tex_active_count > 0u) --tex_active_count;
        ++cmds_processed;
        return nullptr;
    }

    const char* upload_texture_rect_bytes(uint64_t tex_h64, uint32_t x, uint32_t y,
                                          uint32_t w, uint32_t h,
                                          const uint8_t* px_raw, size_t px_len,
                                          uint32_t row_stride = 0u) noexcept // 0 = tight rows
    {
        if (handle64_kind(tex_h64) != KIND_DYNAMIC_TEX)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        const uint32_t slot = handle64_index(tex_h64);
        if (!tex_live(tex_h64))
        {
            ++cmds_rejected;
            return "stale_handle";
        }
        const uint32_t tw = tex_dim_w[slot];
        const uint32_t th = tex_dim_h[slot];
        const uint32_t bpp = (tex_fmt[slot] == 0u) ? 1u : (tex_fmt[slot] == 1u ? 4u : 8u);
        const size_t stride = row_stride ? row_stride : size_t(w) * bpp;
        if (w == 0u || h == 0u || x > tw || y > th || w > tw - x || h > th - y ||
            stride < size_t(w) * bpp || uint64_t(stride) * (h - 1u) + uint64_t(w) * bpp > px_len)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        if (bpp == 4u)
        {
            const uint32_t cw = (x + w <= kTexW) ? w : (x < kTexW ? kTexW - x : 0u);
            const uint32_t ch = (y + h <= kTexH) ? h : (y < kTexH ? kTexH - y : 0u);
            for (uint32_t ry = 0; ry < ch; ++ry)
            {
                std::memcpy(&tex_rgba[(y + ry) * kTexW + x],
                            px_raw + size_t(ry) * stride,
                            size_t(cw) * 4u);
            }
            if (cw > 0u && ch > 0u)
                rebuild_all_mips();
        }
        ++cmds_processed;
        return nullptr;
    }

    const char* submit_texture_uploads_batch_bytes(const uint8_t* cmd_raw, size_t cmd_len,
                                                   const uint8_t* px_raw, size_t px_len,
                                                   uint32_t count) noexcept
    {
        if (const char* err = batch_size_error(count, cmd_len, sizeof(DynTexUploadCmd32), 256))
        {
            ++cmds_rejected;
            return err;
        }
        // Full atomic pre-validation pass (zero partial mutations on error)
        for (uint32_t i = 0; i < count; ++i)
        {
            DynTexUploadCmd32 c{};
            std::memcpy(&c, cmd_raw + size_t(i) * sizeof(c), sizeof(c));
            if (c.flags & 0x8000u)
            {
                ++cmds_rejected;
                return "so6_denied";
            }
            if (handle64_kind(c.tex_h64) != KIND_DYNAMIC_TEX)
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
            const uint32_t slot = handle64_index(c.tex_h64);
            if (!tex_live(c.tex_h64))
            {
                ++cmds_rejected;
                return "stale_handle";
            }
            const uint32_t tw = tex_dim_w[slot];
            const uint32_t th = tex_dim_h[slot];
            const uint32_t bpp = (tex_fmt[slot] == 0u) ? 1u : (tex_fmt[slot] == 1u ? 4u : 8u);
            // The record's pixels are in the format of the texture: an upload does not convert.
            const uint64_t row_bytes = uint64_t(c.w) * uint64_t(bpp);
            const uint64_t stride = c.src_row_stride ? uint64_t(c.src_row_stride) : row_bytes;
            const uint64_t need_bytes = stride * uint64_t(c.h ? c.h - 1u : 0u) + row_bytes;
            // This host stores level 0 and builds the other levels from it. Flag bits 2..14 are not defined.
            if (c.mip_level != 0u || (c.flags & 0x7FFCu) != 0u || c.format_u16 != tex_fmt[slot] || stride < row_bytes ||
                c.w == 0u || c.h == 0u || c.x > tw || c.y > th || c.w > tw - c.x || c.h > th - c.y ||
                uint64_t(c.src_byte_offset) > uint64_t(px_len) ||
                need_bytes > uint64_t(px_len) - uint64_t(c.src_byte_offset))
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            DynTexUploadCmd32 c{};
            std::memcpy(&c, cmd_raw + size_t(i) * sizeof(c), sizeof(c));
            const char* err = upload_texture_rect_bytes(
                c.tex_h64, c.x, c.y, c.w, c.h,
                px_raw + c.src_byte_offset, px_len - c.src_byte_offset, c.src_row_stride);
            if (err)
                return err;
        }
        return nullptr;
    }

    bool bind_custom_slot(const char* key, size_t klen, bool is_compute) noexcept
    {
        uint32_t kh = 2166136261u ^ (is_compute ? 0x5A01u : 0x5A02u);
        for (size_t i = 0; i < klen; ++i)
        {
            kh ^= uint8_t(key[i]);
            kh *= 16777619u;
        }
        if (kh == 0u) kh = 1u;
        const uint32_t cap = kCustomSlots[active_tier & 3u];
        for (uint32_t i = 0; i < custom_slots_used && i < 8u; ++i)
        {
            if (custom_slot_hashes[i] == kh)
                return true;
        }
        if (custom_slots_used >= cap || custom_slots_used >= 8u)
            return false;
        custom_slot_hashes[custom_slots_used++] = kh;
        if (is_compute) ++compute_kernels_active;
        else ++custom_passes_active;
        return true;
    }

    // The CustomDispatchCmd32 of a compute dispatch or a custom pass: a whole record, no sealed flag, the kind of
    // the call (0 = compute, 1 = surface, 2 = post) and the length of the parameter buffer, at most 256 bytes.
    // The target and the three words repeat what the arguments say: the group counts of a dispatch, or the mesh slot
    // of a pass and two zeros. Each is 0 (not given) or the value of the call. bind_crc32 is 0: the bindings
    // belong to the sealed pass or kernel, and a script has no table to hash.
    static const char* custom_record_error(const uint8_t* bind_raw, size_t bind_len, size_t param_len, bool compute,
                                           uint32_t x_or_slot, uint32_t y, uint32_t z) noexcept
    {
        CustomDispatchCmd32 cmd{};
        if (!bind_raw || bind_len < sizeof(cmd))
            return "invalid_arg";
        std::memcpy(&cmd, bind_raw, sizeof(cmd));
        if ((cmd.flags & 0xC000u) != 0u)
            return "so6_denied";
        const auto differs = [](uint32_t field, uint32_t arg) { return field != 0u && field != arg; };
        const uint8_t kind = compute ? KIND_COMPUTE_KERNEL : KIND_CUSTOM_PASS;
        if ((compute ? cmd.pass_kind != 0u : cmd.pass_kind != 1u && cmd.pass_kind != 2u) ||
            (cmd.flags & 0x3FFCu) != 0u || cmd.bind_crc32 != 0u || cmd.param_bytes > 256u || cmd.param_bytes != param_len ||
            (cmd.target_h64 != 0u && (handle64_kind(cmd.target_h64) != kind || handle64_gen(cmd.target_h64) == 0u)) ||
            differs(cmd.groups_x_or_mesh_slot, x_or_slot) || differs(cmd.groups_y, y) || differs(cmd.groups_z, z))
            return "invalid_arg";
        return nullptr;
    }

    const char* dispatch_compute_bytes(const char* kernel_key, size_t klen,
                                       uint32_t gx, uint32_t gy, uint32_t gz,
                                       const uint8_t* bind_raw, size_t bind_len,
                                       const uint8_t* param_raw, size_t param_len) noexcept
    {
        if (contains_raw_wgsl_token(kernel_key, klen))
        {
            ++cmds_rejected;
            return "so6_denied";
        }
        if (const char* err = custom_record_error(bind_raw, bind_len, param_len, true, gx, gy, gz))
        {
            ++cmds_rejected;
            return err;
        }
        if (kCustomSlots[active_tier & 3u] == 0u)
        {
            ++compute_fallbacks;
            ++cmds_rejected;
            return "tier_fallback_required";
        }
        // Each axis is 1..65535, so the product cannot wrap; this host runs at most 65536 groups.
        if (gx == 0u || gy == 0u || gz == 0u || gx > 65535u || gy > 65535u || gz > 65535u ||
            uint64_t(gx) * uint64_t(gy) * uint64_t(gz) > 65536ULL)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        if (!bind_custom_slot(kernel_key, klen, true))
        {
            ++cmds_rejected;
            return "pool_exhausted";
        }
        uint32_t param_u32 = 0u;
        if (param_raw && param_len >= sizeof(uint32_t))
            std::memcpy(&param_u32, param_raw, sizeof(param_u32));
        for (uint32_t i = 0; i < kComputeLanes; ++i)
            (void)step_compute_lane(i, param_u32);
        ++compute_dispatches;
        ++cmds_processed;
        return nullptr;
    }

    const char* submit_custom_pass_bytes(const char* pass_key, size_t klen, uint64_t mesh_h64,
                                         const uint8_t* bind_raw, size_t bind_len,
                                         const uint8_t* param_raw, size_t param_len) noexcept
    {
        if (contains_raw_wgsl_token(pass_key, klen))
        {
            ++cmds_rejected;
            return "so6_denied";
        }
        if (const char* err = custom_record_error(bind_raw, bind_len, param_len, false, handle64_index(mesh_h64), 0u, 0u))
        {
            ++cmds_rejected;
            return err;
        }
        if (kCustomSlots[active_tier & 3u] == 0u)
        {
            ++compute_fallbacks;
            ++cmds_rejected;
            return "tier_fallback_required";
        }
        if (handle64_kind(mesh_h64) != KIND_DYNAMIC_MESH)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        if (!mesh_live(mesh_h64))
        {
            ++cmds_rejected;
            return "stale_handle";
        }
        if (!bind_custom_slot(pass_key, klen, false))
        {
            ++cmds_rejected;
            return "pool_exhausted";
        }
        (void)param_raw; (void)param_len;
        ++cmds_processed;
        return nullptr;
    }

    // 0 cells for a stale session and for one that is still pending.
    uint32_t read_wfc_result_buf_bytes(uint64_t session_h64, uint8_t* out_raw, size_t out_len,
                                       uint32_t max_cells) const noexcept
    {
        if (wfc_status(session_h64) != 1u)
            return 0u;
        uint32_t n = max_cells < kWfcCells ? max_cells : kWfcCells;
        const uint32_t cap = static_cast<uint32_t>(out_len / sizeof(WfcCellOut16));
        if (n > cap) n = cap;
        if (n > 0u)
            std::memcpy(out_raw, wfc_session(session_h64)->cells, size_t(n) * sizeof(WfcCellOut16));
        return n;
    }

    uint64_t l4_wfc_digest() const noexcept
    {
        uint64_t h = 14695981039346656037ULL;
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i) { h ^= b[i]; h *= 1099511628211ULL; }
        };
        static_assert(sizeof(WfcSession) == 16 + sizeof(WfcCellOut16) * kWfcCells, "no padding in the digest");
        mix(wfc_sessions, sizeof(wfc_sessions));
        mix(&next_wfc_slot, sizeof(next_wfc_slot));
        return h;
    }

    // Everything a call can change, except the call counters (cmds, uploads, dispatches, fallbacks, mip
    // rebuilds) and the host-set tier, grants and tick.
    uint64_t state_digest() const noexcept
    {
        uint64_t h = 14695981039346656037ULL;
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i) { h ^= b[i]; h *= 1099511628211ULL; }
        };
        mix(verts, sizeof(verts));
        mix(indices, sizeof(indices));
        mix(aabb_min_unorm16, sizeof(aabb_min_unorm16));
        mix(aabb_max_unorm16, sizeof(aabb_max_unorm16));
        mix(tex_rgba, sizeof(tex_rgba));
        mix(mip1, sizeof(mip1));
        mix(mip2, sizeof(mip2));
        mix(compute_out, sizeof(compute_out));
        mix(mesh_alloc_bytes, sizeof(mesh_alloc_bytes));
        mix(mesh_gen, sizeof(mesh_gen));
        mix(mesh_max_verts, sizeof(mesh_max_verts));
        mix(mesh_max_indices, sizeof(mesh_max_indices));
        mix(mesh_bounds, sizeof(mesh_bounds));
        mix(tex_alloc_bytes, sizeof(tex_alloc_bytes));
        mix(tex_gen, sizeof(tex_gen));
        mix(tex_dim_w, sizeof(tex_dim_w));
        mix(tex_dim_h, sizeof(tex_dim_h));
        mix(tex_fmt, sizeof(tex_fmt));
        mix(mat_tex_overrides, sizeof(mat_tex_overrides));
        mix(custom_slot_hashes, sizeof(custom_slot_hashes));
        const uint32_t words[8] = {next_mesh_slot, next_tex_slot, custom_slots_used, custom_passes_active,
                                   compute_kernels_active, pcg_world_seed, pcg_epoch, settlements_stamped};
        mix(words, sizeof(words));
        const uint64_t wfc = l4_wfc_digest();
        mix(&wfc, sizeof(wfc));
        return h;
    }
};
static_assert(offsetof(ProcGenBatchHost, host_magic) == 0, "ProcGenBatchHost::host_magic must be at offset 0");

// ============================================================================
// 3g. SapphireHostApi v5.8 Pillar-02 Frozen Wire ABI (15 x alignas(16) Structs)
//     & Deterministic Non-FMA Pillar02BatchHost (Nav, Ai, Mounts, World, Stage)
// ============================================================================
struct alignas(16) AnimCmd32
{
    uint64_t target_h64;        // [0..8)   Target Actor Handle64
    uint16_t op;                // [8..10)  AnimCmdOp, 1..=4
    uint16_t param_or_slot;     // [10..12) Param ID or bone/slot
    uint32_t flags_blend_ticks; // [12..16) flags (hi16: b14 = sealed, the others 0) | blend_ticks (lo16)
    float    vec3[3];           // [16..28) Vector payload
    float    aux_f32;           // [28..32) Scalar payload
};
static_assert(sizeof(AnimCmd32) == 32 && alignof(AnimCmd32) == 16, "AnimCmd32 ABI mismatch");
static_assert(offsetof(AnimCmd32, aux_f32) == 28, "AnimCmd32 offset mismatch");

// AnimCmd32.op: the Stage.anim function of the same name, with aux_f32 as its weight or value.
enum AnimCmdOp : uint16_t
{
    ANIM_OP_SET_IK_TARGET    = 1, // param_or_slot = effector row of the IK rig, vec3 = world position
    ANIM_OP_SET_PARAM        = 2, // param_or_slot = parameter row of the graph
    ANIM_OP_SET_LAYER_WEIGHT = 3, // param_or_slot = layer row
    ANIM_OP_SET_RIG_PARAM    = 4, // param_or_slot = parameter row of the control rig
};

struct alignas(16) VfxSpawnCmd32
{
    float    pos[3];            // [0..12)  World position
    uint32_t scale_f16_dur_f16; // [12..16) scale f16 (lo16) | dur_sec f16 (hi16)
    uint32_t rot_oct24_flags8;  // [16..20) oct24 direction | flags (bits 24..31)
    uint32_t effect_hash;       // [20..24) Cooked effect key hash
    uint32_t tint_rgba8;        // [24..28) ColorRgba32
    uint32_t owner_or_prio;     // [28..32) Owner slot or TBOC priority
};
static_assert(sizeof(VfxSpawnCmd32) == 32 && alignof(VfxSpawnCmd32) == 16, "VfxSpawnCmd32 ABI mismatch");
static_assert(offsetof(VfxSpawnCmd32, owner_or_prio) == 28, "VfxSpawnCmd32 offset mismatch");

struct alignas(16) CrowdInstance32
{
    float    pos[3];            // [0..12)  World position
    uint32_t yaw_q16_scale_q16; // [12..16) yaw q16 (lo16) | scale q16 (hi16)
    uint32_t clip_id_phase_q16; // [16..20) clip_id (lo16) | phase q16 (hi16)
    uint32_t tint_rgba8;        // [20..24) Tint ColorRgba32
    uint32_t arch_lod_flags;    // [24..28) Archetype / LOD / flags
    uint32_t citizen_slot;      // [28..32) Citizen/instance slot
};
static_assert(sizeof(CrowdInstance32) == 32 && alignof(CrowdInstance32) == 16, "CrowdInstance32 ABI mismatch");
static_assert(offsetof(CrowdInstance32, citizen_slot) == 28, "CrowdInstance32 offset mismatch");

struct alignas(16) SwarmInstanceData32
{
    float    pos[3];             // [0..12)  Boid world position
    uint32_t vel_oct16_scale_f16;// [12..16) vel oct16 | scale f16
    uint32_t bmt_frame_phase;    // [16..20) BMT frame + phase
    uint32_t tint_seed_u32;      // [20..24) Per-boid color/seed
    uint64_t swarm_h64_or_flags; // [24..32) SwarmHandle or packed flags
};
static_assert(sizeof(SwarmInstanceData32) == 32 && alignof(SwarmInstanceData32) == 16, "SwarmInstanceData32 ABI mismatch");
static_assert(offsetof(SwarmInstanceData32, swarm_h64_or_flags) == 24, "SwarmInstanceData32 offset mismatch");

struct alignas(16) NavPathReq32
{
    float    from_xyz[3];              // [0..12)  Start XYZ
    uint32_t radius_f16_flags_u16;     // [12..16) radius f16 (lo16) | flags u16 (hi16)
    float    to_xyz[3];                // [16..28) Goal XYZ
    uint32_t area_mask_u16_max_pts_u16;// [28..32) area_mask u16 (lo16) | max_pts u16 (hi16)
};
static_assert(sizeof(NavPathReq32) == 32 && alignof(NavPathReq32) == 16, "NavPathReq32 ABI mismatch");
static_assert(offsetof(NavPathReq32, area_mask_u16_max_pts_u16) == 28, "NavPathReq32 offset mismatch");

struct alignas(16) NavPathPt16
{
    float    pos[3];            // [0..12)  Waypoint XYZ
    uint16_t area_flags;        // [12..14) Nav area flags
    uint16_t req_idx_or_offmesh;// [14..16) Batch request index or offmesh link id
};
static_assert(sizeof(NavPathPt16) == 16 && alignof(NavPathPt16) == 16, "NavPathPt16 ABI mismatch");
static_assert(offsetof(NavPathPt16, req_idx_or_offmesh) == 14, "NavPathPt16 offset mismatch");

struct alignas(16) EqsReq32
{
    uint64_t observer_h64;           // [0..8)   Observer Actor Handle64
    uint32_t query_hash;             // [8..12)  Query template hash
    uint32_t max_hits_u16_flags_u16; // [12..16) max_hits (lo16) | flags (hi16)
    float    target_xyz[3];          // [16..28) Target/focus position
    float    radius_m;               // [28..32) Search radius (Meters)
};
static_assert(sizeof(EqsReq32) == 32 && alignof(EqsReq32) == 16, "EqsReq32 ABI mismatch");
static_assert(offsetof(EqsReq32, radius_m) == 28, "EqsReq32 offset mismatch");

struct alignas(16) EqsScorePt16
{
    float    pos[3];            // [0..12)  Candidate XYZ
    uint16_t score_f16;         // [12..14) Normalized score (f16)
    uint16_t req_idx;           // [14..16) Request ordinal
};
static_assert(sizeof(EqsScorePt16) == 16 && alignof(EqsScorePt16) == 16, "EqsScorePt16 ABI mismatch");
static_assert(offsetof(EqsScorePt16, req_idx) == 14, "EqsScorePt16 offset mismatch");

struct alignas(16) SensoryReport32
{
    uint64_t observer_h64;      // [0..8)   Observer Actor Handle64
    uint64_t target_h64;        // [8..16)  Target Actor Handle64
    float    last_known_pos[3]; // [16..28) Last perceived position
    uint16_t sense_band_alert;  // [28..30) [sense:4 | vocal_band:4 | alert:4 | flags:4]
    uint16_t confidence_q16;    // [30..32) Confidence [0..65535]
};
static_assert(sizeof(SensoryReport32) == 32 && alignof(SensoryReport32) == 16, "SensoryReport32 ABI mismatch");
static_assert(offsetof(SensoryReport32, confidence_q16) == 30, "SensoryReport32 offset mismatch");

struct alignas(16) SwarmState32
{
    uint64_t swarm_h64;         // [0..8)   SwarmHandle
    float    centroid_xyz[3];   // [8..20)  Flock centroid
    float    radius_m;          // [20..24) Bounding radius
    uint16_t alive_count;       // [24..26) Live boid count
    uint16_t cohesion_q15;      // [26..28) Cohesion metric
    uint16_t cmd_kind_flags;    // [28..30) Active SwarmCmdKind | flags
    uint16_t threat_q15;        // [30..32) Threat level
};
static_assert(sizeof(SwarmState32) == 32 && alignof(SwarmState32) == 16, "SwarmState32 ABI mismatch");
static_assert(offsetof(SwarmState32, threat_q15) == 30, "SwarmState32 offset mismatch");

struct alignas(16) SwarmCmd32
{
    uint64_t swarm_h64;         // [0..8)   SwarmHandle
    uint64_t target_h64;        // [8..16)  Optional target Actor (0 if none)
    float    dest_xyz[3];       // [16..28) Destination XYZ
    uint16_t cmd_kind;          // [28..30) SwarmCmdKind ordinal
    uint16_t speed_flags;       // [30..32) speed_q8 (lo8) | flags (hi8: bit 15 0x8000 = SO6 override DENIED)
};
static_assert(sizeof(SwarmCmd32) == 32 && alignof(SwarmCmd32) == 16, "SwarmCmd32 ABI mismatch");
static_assert(offsetof(SwarmCmd32, speed_flags) == 30, "SwarmCmd32 offset mismatch");

struct alignas(16) WaterWindSample32
{
    float    pos_xyz[3];          // [0..12)  Sample world position (IN/OUT)
    float    surf_y_or_wind_mps;  // [12..16) Water surface Y or wind speed (m/s)
    float    nrm_or_vel_xyz[3];   // [16..28) Water normal or wind velocity XYZ
    uint16_t state_shelter_flags; // [28..30) WaterSurfaceState / ShelterClass | query flags
    uint16_t depth_or_gust_f16;   // [30..32) Water depth / turbulence f16
};
static_assert(sizeof(WaterWindSample32) == 32 && alignof(WaterWindSample32) == 16, "WaterWindSample32 ABI mismatch");
static_assert(offsetof(WaterWindSample32, depth_or_gust_f16) == 30, "WaterWindSample32 offset mismatch");

struct alignas(16) SpellImpulseCmd64
{
    float    origin[3];         // [0..12)  Impulse center (Meters)
    float    radius_m;          // [12..16) Radius (Meters)
    float    dir_axis[3];       // [16..28) Axis/direction vector
    float    radial_ns;         // [28..32) Radial impulse (N*s)
    float    swirl_ns;          // [32..36) Swirl impulse (N*s)
    uint8_t  falloff;           // [36..37) Falloff curve
    uint8_t  flags;             // [37..38) Control flags
    uint16_t ttl_ticks;         // [38..40) Time-to-live (Ticks)
    uint32_t realm_epoch;       // [40..44) Realm epoch
    uint32_t owner_id;          // [44..48) Caster actor slot
    uint8_t  pad[16];           // [48..64) Reserved (zero)
};
static_assert(sizeof(SpellImpulseCmd64) == 64 && alignof(SpellImpulseCmd64) == 16, "SpellImpulseCmd64 ABI mismatch");
static_assert(offsetof(SpellImpulseCmd64, pad) == 48, "SpellImpulseCmd64 offset mismatch");

struct alignas(16) InteractSplat32
{
    float    pos_xyz[3];             // [0..12)  World position
    float    radius_m;               // [12..16) Splat radius (Meters)
    float    dir_xz[2];              // [16..24) Travel direction XZ
    uint32_t strength_f16_depth_f16; // [24..28) strength f16 (lo16) | depth_m f16 (hi16)
    uint32_t channel_flags;          // [28..32) Clipmap channel bitmask + flags
};
static_assert(sizeof(InteractSplat32) == 32 && alignof(InteractSplat32) == 16, "InteractSplat32 ABI mismatch");
static_assert(offsetof(InteractSplat32, channel_flags) == 28, "InteractSplat32 offset mismatch");

struct alignas(16) CinemaTrackCmd32
{
    uint64_t track_or_seq_h64;  // [0..8)   CinemaTrackHandle or StageSequence
    int64_t  frame_i64;         // [8..16)  Rational frame index
    uint32_t rate_num;          // [16..20) Frame rate numerator
    uint32_t rate_den;          // [20..24) Frame rate denominator
    uint16_t op_grammar;        // [24..26) bits 0..8 CinemaTrackOp, bits 8..16 CinemaGrammarShot ordinal 0..7 (SHOT only)
    uint16_t flags_shutter;     // [26..28) bits 0..9 shutter angle in degrees (0 = no change, 1..360), bits 9..14 zero,
                                //          bit 14 (0x4000) Stage->Sim DENIED, bit 15 (0x8000) ST8 override DENIED
    float    param_f32;         // [28..32) Scalar parameter of the op
};
// A field an op does not list must have no bit set.
enum CinemaTrackOp : uint8_t
{
    CIN_OP_SEEK     = 1, // frame_i64 at rate_num / rate_den, both nonzero
    CIN_OP_STOP     = 2, // param = blend-out seconds, >= 0
    CIN_OP_PAUSE    = 3,
    CIN_OP_RESUME   = 4,
    CIN_OP_SET_RATE = 5, // param = playback rate, finite
    CIN_OP_SHOT     = 6, // shot ordinal; param = seconds, > 0
};
static_assert(sizeof(CinemaTrackCmd32) == 32 && alignof(CinemaTrackCmd32) == 16, "CinemaTrackCmd32 ABI mismatch");
static_assert(offsetof(CinemaTrackCmd32, param_f32) == 28, "CinemaTrackCmd32 offset mismatch");

// Row of Fields.carve_sdf_batch, at most 512 a call.
struct alignas(16) SdfCarveCmd16
{
    float    center[3];         // [0..12)  Sphere center (Meters)
    float    radius_m;          // [12..16) Sphere radius (Meters), finite and > 0
};
static_assert(sizeof(SdfCarveCmd16) == 16 && alignof(SdfCarveCmd16) == 16, "SdfCarveCmd16 ABI mismatch");
static_assert(offsetof(SdfCarveCmd16, radius_m) == 12, "SdfCarveCmd16 offset mismatch");

// Deterministic zero-FMA, zero-libm Cody-Waite + 224-bit Payne-Hanek trigonometric pair.
inline void sin_cos_cw(float x, float& s_out, float& c_out) noexcept
{
    x = canon_f32(x);
    if (!std::isfinite(x))
    {
        s_out = canon_f32(std::numeric_limits<float>::quiet_NaN());
        c_out = s_out;
        return;
    }
    if (x == 0.0f)
    {
        s_out = 0.0f;
        c_out = 1.0f;
        return;
    }
    const bool neg = (x < 0.0f);
    const double ax = std::fabs(static_cast<double>(x));
    uint32_t q = 0u;
    double r_d = 0.0;
    if (ax <= 134217728.0) // |x| <= 2^27: exact 24b-split Cody-Waite in double (0 libm, 0 int32 UB)
    {
        constexpr double kTwoOverPi = 0.63661977236758134308;
        constexpr double kHalfPi1   = 0x1.921fb40000000p+0;
        constexpr double kHalfPi2   = 0x1.4442d00000000p-24;
        constexpr double kHalfPi3   = 0x1.8469898cc5170p-48;
        const double qd = std::floor((ax * kTwoOverPi) + 0.5);
        const double q_mod4 = qd - (4.0 * std::floor(qd * 0.25));
        q = static_cast<uint32_t>(static_cast<int32_t>(q_mod4)) & 3u;
        const double r0 = ax - (qd * kHalfPi1);
        const double r1 = r0 - (qd * kHalfPi2);
        r_d = r1 - (qd * kHalfPi3);
    }
    else
    {
        // Pure-integer 224-bit Payne-Hanek range reduction for |x| > 2^27 up to FLT_MAX.
        static constexpr uint32_t kInvHalfPiWords[7] = {
            0xa2f9836eu, 0x4e441529u, 0xfc2757d1u, 0xf534ddc0u,
            0xdb629599u, 0x3c439041u, 0xfe5163abu,
        };
        uint32_t bits = 0u;
        std::memcpy(&bits, &x, sizeof(bits));
        const int exp_bits = static_cast<int>((bits >> 23) & 0xFFu);
        const uint32_t mant = (bits & 0x7FFFFFu) | 0x800000u;
        const int e2 = exp_bits - 150;
        const int w = e2 >> 5;
        const int b = e2 & 31;
        auto word_at = [](int idx) noexcept -> uint32_t {
            return (idx >= 0 && idx < 7) ? kInvHalfPiWords[idx] : 0u;
        };
        uint32_t s[4]{};
        for (int i = 0; i < 4; ++i)
        {
            const uint64_t pair = (static_cast<uint64_t>(word_at(w - 1 + i)) << 32) |
                                   static_cast<uint64_t>(word_at(w + i));
            s[i] = static_cast<uint32_t>((pair << b) >> 32);
        }
        uint64_t acc = static_cast<uint64_t>(mant) * static_cast<uint64_t>(s[3]);
        const uint64_t c2 = acc >> 32;
        acc = (static_cast<uint64_t>(mant) * static_cast<uint64_t>(s[2])) + c2;
        const uint32_t f_mid = static_cast<uint32_t>(acc);
        const uint64_t c1 = acc >> 32;
        acc = (static_cast<uint64_t>(mant) * static_cast<uint64_t>(s[1])) + c1;
        const uint32_t f_hi = static_cast<uint32_t>(acc);
        const uint64_t c0 = acc >> 32;
        const uint64_t qi = (static_cast<uint64_t>(mant) * static_cast<uint64_t>(s[0])) + c0;
        q = static_cast<uint32_t>(qi) & 3u;
        const uint64_t frac = (static_cast<uint64_t>(f_hi) << 32) | static_cast<uint64_t>(f_mid);
        constexpr double kHalfPiD = 0x1.921fb54442d18p+0;
        if ((frac >> 63) != 0ULL)
        {
            q = (q + 1u) & 3u;
            const uint64_t neg_frac = (~frac) + 1ULL;
            r_d = -static_cast<double>(neg_frac) * 0x1.0p-64 * kHalfPiD;
        }
        else
        {
            r_d = static_cast<double>(frac) * 0x1.0p-64 * kHalfPiD;
        }
    }
    if (neg)
    {
        r_d = -r_d;
        q = (4u - q) & 3u;
    }
    const float r = static_cast<float>(r_d);
    const float r2 = r * r;
    const float p_sin = -0.166666567f + r2 * (0.0083330255f - r2 * 0.00019807418f);
    float s_val = r + (r * (r2 * p_sin));
    float c_val = 1.0f + (r2 * (-0.5f + r2 * (0.041666456f - r2 * 0.0013887316f)));
    if (s_val > 1.0f) s_val = 1.0f; else if (s_val < -1.0f) s_val = -1.0f;
    if (c_val > 1.0f) c_val = 1.0f; else if (c_val < -1.0f) c_val = -1.0f;
    switch (q & 3u)
    {
    case 0: s_out = canon_f32(s_val);  c_out = canon_f32(c_val);  break;
    case 1: s_out = canon_f32(c_val);  c_out = canon_f32(-s_val); break;
    case 2: s_out = canon_f32(-s_val); c_out = canon_f32(-c_val); break;
    default: s_out = canon_f32(-c_val); c_out = canon_f32(s_val); break;
    }
}

struct alignas(64) Pillar02BatchHost
{
    static constexpr uint32_t kHostMagic    = 0x50303242u; // "P02B"
    static constexpr uint32_t kLanes        = 64;
    static constexpr uint32_t kMaxPoolSlots = 64;
    static constexpr uint32_t kMlImpulseCap = 16;
    static constexpr uint32_t kDaImpulseCap = 128;
    static constexpr uint32_t kMlCarveCap   = 346;
    static constexpr uint32_t kMlBoidCap    = 300;
    static constexpr uint32_t kDecalCap[4]  = { 64u, 96u, 192u, 256u };

    uint32_t host_magic     = kHostMagic;
    uint32_t active_tier    = 3u; // 0=ML, 1=MH, 2=DL, 3=DH
    uint64_t grant_mask     = kGrantAll;
    uint64_t fastcall_hits  = 0;
    uint64_t scalar_calls   = 0;
    uint64_t cmds_processed     = 0; // Stage commands processed
    uint64_t sim_cmds_processed = 0; // Sim commands processed (isolated from Stage!)
    uint64_t cmds_rejected      = 0;
    bool     confirmed_tick     = true;
    bool     is_dev             = true;

    St8StrobeGuard st8{};

    // Weather / Ocean / Environment state
    uint32_t weather_preset      = 0u;
    float    weather_intensity   = 0.25f;
    float    env_time_s          = 1.25f;
    uint32_t ocean_sea_state     = 3u;
    float    ocean_swell_amp_m   = 1.35f;
    float    ocean_chop          = 0.60f;
    float    ocean_foam_bias     = 0.42f;
    float    foliage_lod_bias    = 0.0f;
    float    foliage_wind_scale  = 1.0f;
    float    foliage_grass_dens  = 0.95f;
    float    sim_crowd_density_bias = 1.0f;
    float    snow_depth_scale    = 1.0f;
    uint32_t render_caps_mask    = 0x1FFu;
    uint32_t lightning_strikes   = 0;
    uint32_t sdf_carves_total    = 0;
    uint64_t sdf_carve_hash      = 0;  // FNV-1a over every accepted SdfCarveCmd16; this host keeps no SDF volume
    uint32_t impulses_active     = 0;  // rows 0..impulses_active of spell_impulses are live, oldest first
    uint64_t sim_tick            = 0;  // set by advance_sim_tick
    uint32_t cinema_seq_playing  = 1u;
    int64_t  cinema_frame_i64    = 0;
    uint32_t cinema_rate_num     = 24000u;
    uint32_t cinema_rate_den     = 1001u;
    uint32_t cinema_aspect       = 0u;
    float    cinema_playback_rate = 1.0f;
    uint32_t cinema_shutter_deg  = 180u;
    uint32_t cinema_shot         = 0u;
    float    cinema_shot_left_s  = 0.0f;
    float    anim_time_cadence   = 1.0f;
    uint32_t vfx_emitters        = 4u;
    uint32_t vfx_particles       = 0u;
    uint32_t vfx_tboc_culled     = 0u;
    uint32_t vfx_sharp_count     = 0u;
    uint32_t splats_submitted    = 0u;
    uint32_t crowd_instances     = 0u;
    uint32_t swarm_gpu_count     = 0u;
    uint32_t active_nav_cuts     = 0u;
    uint32_t active_flow_fields  = 0u;
    uint32_t active_swarms       = 0u;
    uint32_t active_ribbons      = 0u;
    uint32_t active_cinema_tracks = 0u;
    uint32_t active_wind_volumes = 0u;
    uint32_t active_fluid_strands = 0u;
    uint32_t active_cloth_pins   = 0u;
    uint32_t next_pool_id        = 1u;

    uint8_t  nav_cut_alive[kMaxPoolSlots]{};
    uint8_t  flow_field_alive[kMaxPoolSlots]{};
    float    flow_goal_xyz[kMaxPoolSlots][3]{};
    uint8_t  swarm_alive[kMaxPoolSlots]{};
    uint8_t  ribbon_alive[kMaxPoolSlots]{};
    uint8_t  cinema_track_alive[kMaxPoolSlots]{};
    uint8_t  wind_volume_alive[kMaxPoolSlots]{};
    uint8_t  fluid_strand_alive[kMaxPoolSlots]{};
    uint8_t  cloth_pin_alive[kMaxPoolSlots]{};
    uint32_t nav_cut_gen[kMaxPoolSlots]{};
    uint32_t flow_field_gen[kMaxPoolSlots]{};
    uint32_t swarm_gen[kMaxPoolSlots]{};
    uint32_t swarm_boids[kMaxPoolSlots]{};
    uint32_t ribbon_gen[kMaxPoolSlots]{};
    uint32_t cinema_track_gen[kMaxPoolSlots]{};
    float    cinema_track_left_s[kMaxPoolSlots]{}; // a cut-in track frees itself when this reaches 0
    float    cinema_track_rate[kMaxPoolSlots]{};
    uint8_t  cinema_track_paused[kMaxPoolSlots]{};
    uint32_t wind_volume_gen[kMaxPoolSlots]{};
    uint32_t fluid_strand_gen[kMaxPoolSlots]{};
    uint32_t cloth_pin_gen[kMaxPoolSlots]{};
    float    anatomy_hp[kLanes]{};
    uint8_t  anatomy_broken[kLanes]{};
    float    flight_airspeed[kLanes]{};
    float    flight_pitch[kLanes]{};
    float    flight_throttle[kLanes]{};
    LightSlotPool lights{};

    // Canonical L4 + L5 state arrays verified bit-for-bit across Arm A and Arm B
    alignas(64) NavPathPt16       nav_paths[kLanes]{};
    alignas(64) uint16_t          nav_counts[kLanes]{};
    alignas(64) EqsScorePt16      eqs_scores[kLanes]{};
    alignas(64) SensoryReport32   sensory_reports[kLanes]{};
    alignas(64) SwarmState32      swarms[kLanes]{};
    alignas(64) WaterWindSample32 water_wind_samples[kLanes]{};
    alignas(64) SpellImpulseCmd64 spell_impulses[kDaImpulseCap]{};
    alignas(64) uint64_t          spell_impulse_expiry[kDaImpulseCap]{}; // first tick at which the row is gone
    alignas(64) HeroLightRig16    hero_rigs[kLanes]{};
    alignas(64) uint64_t          hero_actors[kLanes]{};
    alignas(64) AnimCmd32         anim_cmds[kLanes]{};
    alignas(64) VfxSpawnCmd32     vfx_cmds[kLanes]{};
    alignas(64) InteractSplat32   splat_cmds[kLanes]{};
    alignas(64) CinemaTrackCmd32  cinema_cmds[kLanes]{};

    static inline uint32_t next_pool_gen(uint32_t g) noexcept
    {
        ++g;
        const uint32_t masked = g & 0xFFFFFFu;
        return masked == 0u ? 1u : masked;
    }

    static inline bool alloc_pool_slot(uint8_t* alive, uint32_t* gens, uint32_t& active_cnt,
                                       uint32_t& out_slot, uint32_t& out_gen) noexcept
    {
        if (active_cnt >= kMaxPoolSlots)
            return false;
        for (uint32_t s = 0u; s < kMaxPoolSlots; ++s)
        {
            if (alive[s] == 0u)
            {
                alive[s] = 1u;
                if ((gens[s] & 0xFFFFFFu) == 0u)
                    gens[s] = 1u;
                out_slot = s;
                out_gen = gens[s];
                ++active_cnt;
                return true;
            }
        }
        return false;
    }

    static inline bool release_pool_slot(uint8_t* alive, uint32_t* gens, uint32_t& active_cnt, uint64_t h) noexcept
    {
        const uint32_t sl = handle64_index(h);
        if (sl >= kMaxPoolSlots || alive[sl] == 0u || handle64_gen(h) != gens[sl])
            return false;
        alive[sl] = 0u;
        if (active_cnt > 0u)
            --active_cnt;
        gens[sl] = next_pool_gen(gens[sl]);
        return true;
    }

    void clear_swarm_pool() noexcept
    {
        active_swarms = 0u;
        std::memset(swarm_alive, 0, sizeof(swarm_alive));
        std::memset(swarm_boids, 0, sizeof(swarm_boids));
        std::memset(swarms, 0, sizeof(swarms));
    }

    void init_scene() noexcept
    {
        active_tier = 3u;
        grant_mask = kGrantAll;
        fastcall_hits = 0;
        scalar_calls = 0;
        cmds_processed = 0;
        sim_cmds_processed = 0;
        cmds_rejected = 0;
        confirmed_tick = true;
        is_dev = true;
        st8.reset_for_vm();
        weather_preset = 0u;
        weather_intensity = 0.25f;
        env_time_s = 1.25f;
        ocean_sea_state = 3u;
        ocean_swell_amp_m = 1.35f;
        ocean_chop = 0.60f;
        ocean_foam_bias = 0.42f;
        foliage_lod_bias = 0.0f;
        foliage_wind_scale = 1.0f;
        foliage_grass_dens = 0.95f;
        sim_crowd_density_bias = 1.0f;
        snow_depth_scale = 1.0f;
        render_caps_mask = 0x1FFu;
        lightning_strikes = 0;
        sdf_carves_total = 0;
        sdf_carve_hash = 14695981039346656037ULL;
        impulses_active = 0;
        sim_tick = 0;
        lights.clear();
        cinema_seq_playing = 1u;
        cinema_frame_i64 = 0;
        cinema_rate_num = 24000u;
        cinema_rate_den = 1001u;
        cinema_aspect = 0u;
        cinema_playback_rate = 1.0f;
        cinema_shutter_deg = 180u;
        cinema_shot = 0u;
        cinema_shot_left_s = 0.0f;
        std::memset(cinema_track_left_s, 0, sizeof(cinema_track_left_s));
        std::memset(cinema_track_rate, 0, sizeof(cinema_track_rate));
        std::memset(cinema_track_paused, 0, sizeof(cinema_track_paused));
        std::memset(spell_impulse_expiry, 0, sizeof(spell_impulse_expiry));
        anim_time_cadence = 1.0f;
        vfx_emitters = 4u;
        vfx_particles = 0u;
        vfx_tboc_culled = 0u;
        vfx_sharp_count = 0u;
        splats_submitted = 0u;
        crowd_instances = 0u;
        swarm_gpu_count = 0u;
        active_nav_cuts = 0u;
        active_flow_fields = 0u;
        active_swarms = kLanes;
        active_ribbons = 0u;
        active_cinema_tracks = 0u;
        active_wind_volumes = 0u;
        active_fluid_strands = 0u;
        active_cloth_pins = 0u;
        next_pool_id = 1u;

        std::memset(nav_cut_alive, 0, sizeof(nav_cut_alive));
        std::memset(flow_field_alive, 0, sizeof(flow_field_alive));
        std::memset(flow_goal_xyz, 0, sizeof(flow_goal_xyz));
        std::memset(swarm_alive, 0, sizeof(swarm_alive));
        std::memset(swarm_boids, 0, sizeof(swarm_boids));
        std::memset(ribbon_alive, 0, sizeof(ribbon_alive));
        std::memset(cinema_track_alive, 0, sizeof(cinema_track_alive));
        std::memset(wind_volume_alive, 0, sizeof(wind_volume_alive));
        std::memset(fluid_strand_alive, 0, sizeof(fluid_strand_alive));
        std::memset(cloth_pin_alive, 0, sizeof(cloth_pin_alive));
        for (uint32_t i = 0; i < kMaxPoolSlots; ++i)
        {
            nav_cut_gen[i] = 1u;
            flow_field_gen[i] = 1u;
            swarm_gen[i] = 1u;
            ribbon_gen[i] = 1u;
            cinema_track_gen[i] = 1u;
            wind_volume_gen[i] = 1u;
            fluid_strand_gen[i] = 1u;
            cloth_pin_gen[i] = 1u;
        }
        std::memset(anatomy_broken, 0, sizeof(anatomy_broken));
        std::memset(nav_paths, 0, sizeof(nav_paths));
        std::memset(nav_counts, 0, sizeof(nav_counts));
        std::memset(eqs_scores, 0, sizeof(eqs_scores));
        std::memset(sensory_reports, 0, sizeof(sensory_reports));
        std::memset(water_wind_samples, 0, sizeof(water_wind_samples));
        std::memset(spell_impulses, 0, sizeof(spell_impulses));
        std::memset(hero_rigs, 0, sizeof(hero_rigs));
        std::memset(hero_actors, 0, sizeof(hero_actors));
        std::memset(anim_cmds, 0, sizeof(anim_cmds));
        std::memset(vfx_cmds, 0, sizeof(vfx_cmds));
        std::memset(splat_cmds, 0, sizeof(splat_cmds));
        std::memset(cinema_cmds, 0, sizeof(cinema_cmds));

        for (uint32_t i = 0; i < kLanes; ++i)
        {
            anatomy_hp[i] = 120.0f;
            flight_airspeed[i] = 18.0f;
            flight_pitch[i] = 0.0f;
            flight_throttle[i] = 0.65f;
            swarm_alive[i] = 1u;
            swarm_boids[i] = 32u;
            swarms[i] = SwarmState32{};
            swarms[i].swarm_h64 = pack_handle64(i, 1u, KIND_SWARM);
            swarms[i].centroid_xyz[0] = float(i) * 2.0f;
            swarms[i].centroid_xyz[1] = 12.0f;
            swarms[i].centroid_xyz[2] = float(i & 7u) * 3.0f;
            swarms[i].radius_m = 6.0f;
            swarms[i].alive_count = 32u;
            swarms[i].cohesion_q15 = 24576u;
            swarms[i].cmd_kind_flags = 0u;
            swarms[i].threat_q15 = 8192u;
            hero_actors[i] = pack_handle64(100u + i, 1u, KIND_ACTOR);
        }
    }

    // 1. D18 HPA* Nav Pathing Lane
    inline NavPathPt16 eval_nav_path_lane(uint32_t idx, float fx, float fy, float fz,
                                          float tx, float ty, float tz,
                                          uint16_t area_mask, uint16_t max_pts) noexcept
    {
        const uint32_t lane = idx & (kLanes - 1u);
        const float mx = canon_f32((canon_f32(fx) + canon_f32(tx)) * 0.5f);
        const float my = canon_f32((canon_f32(fy) + canon_f32(ty)) * 0.5f + 0.25f);
        const float mz = canon_f32((canon_f32(fz) + canon_f32(tz)) * 0.5f);
        NavPathPt16 pt{};
        pt.pos[0] = mx;
        pt.pos[1] = my;
        pt.pos[2] = mz;
        pt.area_flags = area_mask;
        pt.req_idx_or_offmesh = static_cast<uint16_t>(idx & 0xFFFFu);
        nav_paths[lane] = pt;
        (void)max_pts;
        nav_counts[lane] = 1u; // this lane writes one point per request, so it reports one
        ++sim_cmds_processed;
        return pt;
    }

    uint32_t find_paths_batch_bytes(const uint8_t* req_raw, size_t req_len,
                                    uint8_t* pts_raw, size_t pts_len,
                                    uint8_t* cnt_raw, size_t cnt_len,
                                    uint32_t count) noexcept
    {
        if (count > kLanes || size_t(count) * sizeof(NavPathReq32) > req_len ||
            size_t(count) * sizeof(NavPathPt16) > pts_len ||
            size_t(count) * sizeof(uint16_t) > cnt_len ||
            ranges_overlap(req_raw, size_t(count) * sizeof(NavPathReq32), pts_raw, size_t(count) * sizeof(NavPathPt16)) ||
            ranges_overlap(req_raw, size_t(count) * sizeof(NavPathReq32), cnt_raw, size_t(count) * sizeof(uint16_t)) ||
            ranges_overlap(pts_raw, size_t(count) * sizeof(NavPathPt16), cnt_raw, size_t(count) * sizeof(uint16_t)))
        {
            ++cmds_rejected;
            return 0u;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            NavPathReq32 req{};
            std::memcpy(&req, req_raw + size_t(i) * sizeof(req), sizeof(req));
            if (!std::isfinite(req.from_xyz[0]) || !std::isfinite(req.from_xyz[1]) || !std::isfinite(req.from_xyz[2]) ||
                !std::isfinite(req.to_xyz[0])   || !std::isfinite(req.to_xyz[1])   || !std::isfinite(req.to_xyz[2]) ||
                ((req.radius_f16_flags_u16 >> 16) & 0xC000u) != 0u)
            {
                ++cmds_rejected;
                return 0u;
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            NavPathReq32 req{};
            std::memcpy(&req, req_raw + size_t(i) * sizeof(req), sizeof(req));
            const uint16_t area = static_cast<uint16_t>(req.area_mask_u16_max_pts_u16 & 0xFFFFu);
            const uint16_t maxp = static_cast<uint16_t>((req.area_mask_u16_max_pts_u16 >> 16) & 0xFFFFu);
            const NavPathPt16 pt = eval_nav_path_lane(
                i, req.from_xyz[0], req.from_xyz[1], req.from_xyz[2],
                req.to_xyz[0], req.to_xyz[1], req.to_xyz[2], area, maxp);
            std::memcpy(pts_raw + size_t(i) * sizeof(NavPathPt16), &pt, sizeof(pt));
            const uint16_t c = nav_counts[i & (kLanes - 1u)];
            std::memcpy(cnt_raw + size_t(i) * sizeof(uint16_t), &c, sizeof(c));
        }
        return count;
    }

    // 2. D18 Tactical EQS Scoring Lane
    inline EqsScorePt16 eval_eqs_lane(uint32_t idx, float tx, float ty, float tz,
                                      float radius_m, uint32_t query_hash) noexcept
    {
        const uint32_t lane = idx & (kLanes - 1u);
        const float r = std::isfinite(radius_m) && radius_m > 0.0f ? radius_m : 1.0f;
        const float phase = static_cast<float>((query_hash + idx * 17u) & 63u) * 0.09817477f;
        float s = 0.0f, c = 1.0f;
        sin_cos_cw(phase, s, c);
        const float ox = canon_f32(canon_f32(tx) + (c * (r * 0.5f)));
        const float oy = canon_f32(ty);
        const float oz = canon_f32(canon_f32(tz) + (s * (r * 0.5f)));
        const float score = canon_f32(0.5f + (0.4f * ((c + 1.0f) * 0.5f)));
        EqsScorePt16 pt{};
        pt.pos[0] = ox;
        pt.pos[1] = oy;
        pt.pos[2] = oz;
        pt.score_f16 = encode_f16(score);
        pt.req_idx = static_cast<uint16_t>(idx & 0xFFFFu);
        eqs_scores[lane] = pt;
        ++sim_cmds_processed;
        return pt;
    }

    uint32_t eqs_query_batch_bytes(const uint8_t* req_raw, size_t req_len,
                                   uint8_t* out_raw, size_t out_len, uint32_t count) noexcept
    {
        if (count > kLanes || size_t(count) * sizeof(EqsReq32) > req_len ||
            size_t(count) * sizeof(EqsScorePt16) > out_len)
        {
            ++cmds_rejected;
            return 0u;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            EqsReq32 req{};
            std::memcpy(&req, req_raw + size_t(i) * sizeof(req), sizeof(req));
            if (is_stage_only_handle64(req.observer_h64) ||
                !std::isfinite(req.target_xyz[0]) || !std::isfinite(req.target_xyz[1]) ||
                !std::isfinite(req.target_xyz[2]) || !std::isfinite(req.radius_m) ||
                ((req.max_hits_u16_flags_u16 >> 16) & 0xC000u) != 0u)
            {
                ++cmds_rejected;
                return 0u;
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            EqsReq32 req{};
            std::memcpy(&req, req_raw + size_t(i) * sizeof(req), sizeof(req));
            const EqsScorePt16 pt = eval_eqs_lane(
                i, req.target_xyz[0], req.target_xyz[1], req.target_xyz[2], req.radius_m, req.query_hash);
            std::memcpy(out_raw + size_t(i) * sizeof(EqsScorePt16), &pt, sizeof(pt));
        }
        return count;
    }

    // 3. D18 5-Sense Perception Lane
    inline SensoryReport32 eval_sense_lane(uint32_t idx, uint64_t obs_h64, uint64_t tgt_h64,
                                           uint16_t sense_alert, uint16_t conf_q16) noexcept
    {
        const uint32_t lane = idx & (kLanes - 1u);
        SensoryReport32 rep{};
        rep.observer_h64 = obs_h64;
        rep.target_h64 = tgt_h64;
        rep.last_known_pos[0] = canon_f32(static_cast<float>(idx) * 1.5f);
        rep.last_known_pos[1] = 0.0f;
        rep.last_known_pos[2] = canon_f32(static_cast<float>(idx & 7u) * 2.0f);
        rep.sense_band_alert = sense_alert;
        rep.confidence_q16 = conf_q16;
        sensory_reports[lane] = rep;
        ++sim_cmds_processed;
        return rep;
    }

    // What this scene lets observer i sense: its target, the packed sense | band | alert word and the confidence.
    struct SenseInput { uint64_t target_h64; uint16_t sense_band_alert, confidence_u16; };
    static SenseInput scene_sense_input(uint32_t i) noexcept
    {
        return {pack_handle64(200u + i, 1u, KIND_ACTOR), static_cast<uint16_t>((i % 5u) | (3u << 4) | (2u << 8)), 52428u};
    }

    uint32_t perception_batch_bytes(const uint8_t* obs_raw, size_t obs_len,
                                    uint8_t* out_raw, size_t out_len, uint32_t count) noexcept
    {
        if (count > kLanes || size_t(count) * sizeof(uint64_t) > obs_len ||
            size_t(count) * sizeof(SensoryReport32) > out_len ||
            ranges_overlap(obs_raw, size_t(count) * sizeof(uint64_t), out_raw, size_t(count) * sizeof(SensoryReport32)))
        {
            ++cmds_rejected;
            return 0u;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            uint64_t oh = 0;
            std::memcpy(&oh, obs_raw + size_t(i) * sizeof(uint64_t), sizeof(oh));
            if (is_stage_only_handle64(oh))
            {
                ++cmds_rejected;
                return 0u;
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            uint64_t oh = 0;
            std::memcpy(&oh, obs_raw + size_t(i) * sizeof(uint64_t), sizeof(oh));
            const SenseInput in = scene_sense_input(i);
            const SensoryReport32 rep = eval_sense_lane(i, oh, in.target_h64, in.sense_band_alert, in.confidence_u16);
            std::memcpy(out_raw + size_t(i) * sizeof(SensoryReport32), &rep, sizeof(rep));
        }
        return count;
    }

    // 4. D38 Swarm Command Lane (SO6 0x8000, slot/gen lookup & L5 handle rejection!)
    inline void step_swarm_lane(uint32_t idx, const SwarmCmd32& cmd) noexcept
    {
        const uint32_t h_slot = handle64_index(cmd.swarm_h64);
        const uint32_t lane = (h_slot < kLanes && swarm_alive[h_slot] != 0u) ? h_slot : (idx & (kLanes - 1u));
        SwarmState32& st = swarms[lane];
        st.swarm_h64 = cmd.swarm_h64;
        const float dx = canon_f32(cmd.dest_xyz[0]) - st.centroid_xyz[0];
        const float dy = canon_f32(cmd.dest_xyz[1]) - st.centroid_xyz[1];
        const float dz = canon_f32(cmd.dest_xyz[2]) - st.centroid_xyz[2];
        st.centroid_xyz[0] = canon_f32(st.centroid_xyz[0] + dx * 0.25f);
        st.centroid_xyz[1] = canon_f32(st.centroid_xyz[1] + dy * 0.25f);
        st.centroid_xyz[2] = canon_f32(st.centroid_xyz[2] + dz * 0.25f);
        for (int a = 0; a < 3; ++a) // two finite points can be further apart than the f32 range
            if (!std::isfinite(st.centroid_xyz[a]))
                st.centroid_xyz[a] = canon_f32(cmd.dest_xyz[a]);
        st.cmd_kind_flags = cmd.cmd_kind;
        st.threat_q15 = static_cast<uint16_t>((cmd.cmd_kind == 1u) ? 28672u : 12288u);
        ++sim_cmds_processed;
    }

    static constexpr uint16_t kMaxSwarmCmdKind = 5u; // SwarmCmdKind: 0 = move_to .. 5 = retreat

    const char* submit_swarm_cmds_batch_bytes(const uint8_t* raw, size_t len, uint32_t count) noexcept
    {
        if (const char* err = batch_size_error(count, len, sizeof(SwarmCmd32), kLanes))
        {
            ++cmds_rejected;
            return err;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            SwarmCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            if ((c.speed_flags & 0x8000u) != 0u ||
                is_stage_only_handle64(c.swarm_h64) ||
                (c.target_h64 != 0ULL && is_stage_only_handle64(c.target_h64)))
            {
                ++cmds_rejected;
                return "so6_denied";
            }
            if (handle64_kind(c.swarm_h64) != KIND_SWARM || c.cmd_kind > kMaxSwarmCmdKind ||
                !std::isfinite(c.dest_xyz[0]) || !std::isfinite(c.dest_xyz[1]) || !std::isfinite(c.dest_xyz[2]))
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
            const uint32_t sl = handle64_index(c.swarm_h64);
            if (sl >= kMaxPoolSlots || swarm_alive[sl] == 0u || handle64_gen(c.swarm_h64) != swarm_gen[sl])
            {
                ++cmds_rejected;
                return "stale_handle";
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            SwarmCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            step_swarm_lane(i, c);
        }
        return nullptr;
    }

    uint32_t read_swarms_batch_bytes(const uint8_t* h_raw, size_t h_len,
                                     uint8_t* out_raw, size_t out_len, uint32_t count) noexcept
    {
        if (count > kLanes || size_t(count) * sizeof(uint64_t) > h_len ||
            size_t(count) * sizeof(SwarmState32) > out_len ||
            ranges_overlap(h_raw, size_t(count) * sizeof(uint64_t), out_raw, size_t(count) * sizeof(SwarmState32)))
        {
            ++cmds_rejected;
            return 0u;
        }
        uint32_t slots[kLanes]; // each handle is read once, so the slot that is copied is the slot that was checked
        for (uint32_t i = 0; i < count; ++i)
        {
            uint64_t h = 0;
            std::memcpy(&h, h_raw + size_t(i) * sizeof(uint64_t), sizeof(h));
            const uint32_t sl = handle64_index(h);
            if (is_stage_only_handle64(h) || handle64_kind(h) != KIND_SWARM ||
                sl >= kMaxPoolSlots || swarm_alive[sl] == 0u || handle64_gen(h) != swarm_gen[sl])
            {
                ++cmds_rejected;
                return 0u;
            }
            slots[i] = sl;
        }
        for (uint32_t i = 0; i < count; ++i)
            std::memcpy(out_raw + size_t(i) * sizeof(SwarmState32), &swarms[slots[i]], sizeof(SwarmState32));
        return count;
    }

    // 5. D15 Deterministic Non-FMA Cody-Waite Gerstner Ocean + Wind Lane
    inline WaterWindSample32 eval_water_wind_lane(uint32_t idx, float px, float py, float pz,
                                                  bool is_wind, uint16_t in_flags) noexcept
    {
        const uint32_t lane = idx & (kLanes - 1u);
        px = canon_f32(px);
        py = canon_f32(py);
        pz = canon_f32(pz);
        WaterWindSample32 w{};
        w.pos_xyz[0] = px;
        w.pos_xyz[1] = py;
        w.pos_xyz[2] = pz;

        if (is_wind)
        {
            float s = 0.0f, c = 1.0f;
            sin_cos_cw(canon_f32((px * 0.05f) + (pz * 0.03f) + env_time_s), s, c);
            const float gust = canon_f32(6.5f + 4.5f * ocean_chop + 2.25f * s);
            w.surf_y_or_wind_mps = gust;
            w.nrm_or_vel_xyz[0] = canon_f32(gust * 0.75f);
            w.nrm_or_vel_xyz[1] = canon_f32(s * 0.5f);
            w.nrm_or_vel_xyz[2] = canon_f32(gust * 0.45f);
            w.state_shelter_flags = static_cast<uint16_t>(in_flags & 3u);
            w.depth_or_gust_f16 = encode_f16(canon_f32(0.15f + 0.15f * (c + 1.0f)));
        }
        else
        {
            // Explicit state query override in bits 8..10 (1..4 -> WaterSurfaceState 0..3)
            // OR spatial deterministic mapping at y = 0.0 m.
            uint16_t wstate = 1u; // default liquid
            const uint16_t hint = static_cast<uint16_t>((in_flags >> 8) & 7u);
            if (hint >= 1u && hint <= 4u)
                wstate = static_cast<uint16_t>(hint - 1u);
            else if (px < -100.0f)
                wstate = 0u; // dry
            else if (pz < -100.0f)
                wstate = 2u; // frozen
            else if (std::fabs(px) > 5000.0f || std::fabs(pz) > 5000.0f)
                wstate = 3u; // unready

            if (wstate == 1u) // liquid
            {
                float s1 = 0.0f, c1 = 1.0f, s2 = 0.0f, c2 = 1.0f;
                sin_cos_cw(canon_f32(px * 0.125f + pz * 0.0625f + env_time_s), s1, c1);
                sin_cos_cw(canon_f32(px * 0.05f - pz * 0.15f + env_time_s * 1.5f), s2, c2);
                const float h = canon_f32(0.35f + ocean_swell_amp_m * 0.25f * (s1 + 0.5f * c2));
                const float nx = canon_f32(-0.12f * c1);
                const float nz = canon_f32(-0.08f * s2);
                float ny2 = 1.0f - ((nx * nx) + (nz * nz));
                if (ny2 < 0.0f) ny2 = 0.0f;
                const float ny = canon_f32(std::sqrt(ny2));
                w.surf_y_or_wind_mps = h;
                w.nrm_or_vel_xyz[0] = nx;
                w.nrm_or_vel_xyz[1] = ny;
                w.nrm_or_vel_xyz[2] = nz;
                w.state_shelter_flags = 1u;
                const float depth = canon_f32(h > py ? (h - py) : 0.0f);
                w.depth_or_gust_f16 = encode_f16(depth);
            }
            else
            {
                // dry (0), frozen (2), unready (3) at y = 0.0 -> strictly canonical +0.0f!
                w.surf_y_or_wind_mps = 0.0f;
                w.nrm_or_vel_xyz[0] = 0.0f;
                w.nrm_or_vel_xyz[1] = 1.0f;
                w.nrm_or_vel_xyz[2] = 0.0f;
                w.state_shelter_flags = wstate;
                w.depth_or_gust_f16 = 0u;
            }
        }
        water_wind_samples[lane] = w;
        ++sim_cmds_processed;
        return w;
    }

    uint32_t sample_water_wind_batch_bytes(uint8_t* raw, size_t len, uint32_t count, bool is_wind) noexcept
    {
        if (count > kLanes || size_t(count) * sizeof(WaterWindSample32) > len)
        {
            ++cmds_rejected;
            return 0u;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            WaterWindSample32 q{};
            std::memcpy(&q, raw + size_t(i) * sizeof(q), sizeof(q));
            if (!std::isfinite(q.pos_xyz[0]) || !std::isfinite(q.pos_xyz[1]) || !std::isfinite(q.pos_xyz[2]))
            {
                ++cmds_rejected;
                return 0u;
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            WaterWindSample32 q{};
            std::memcpy(&q, raw + size_t(i) * sizeof(q), sizeof(q));
            const WaterWindSample32 out = eval_water_wind_lane(
                i, q.pos_xyz[0], q.pos_xyz[1], q.pos_xyz[2], is_wind, q.state_shelter_flags);
            std::memcpy(raw + size_t(i) * sizeof(out), &out, sizeof(out));
        }
        return count;
    }

    // 6. D12 Hero Light Rig Batch Lane
    inline void apply_hero_rig_lane(uint32_t idx, uint64_t actor_h64, const HeroLightRig16& rig) noexcept
    {
        const uint32_t lane = idx & (kLanes - 1u);
        hero_actors[lane] = actor_h64;
        hero_rigs[lane] = rig;
        ++cmds_processed;
    }

    // Under strict ST8: true when the key colour of any rig is brighter than the light cap. 1/256 of the cap
    // is the rounding room of the RGB9E5 encoding. No bit of the rig is a strobe flag.
    bool hero_rigs_over_cap(const uint8_t* rigs, uint32_t count) const noexcept
    {
        if (!st8.strict_latched)
            return false;
        const float cap = st8.max_light_intensity * (1.0f + 1.0f / 256.0f);
        for (uint32_t i = 0; i < count; ++i)
        {
            HeroLightRig16 rig{};
            std::memcpy(&rig, rigs + size_t(i) * sizeof(rig), sizeof(rig));
            float r = 0.0f, g = 0.0f, b = 0.0f;
            unpack_rgb9e5(rig.w1, r, g, b);
            if (r > cap || g > cap || b > cap)
                return true;
        }
        return false;
    }

    const char* submit_hero_rigs_batch_bytes(const uint8_t* act_raw, size_t act_len,
                                             const uint8_t* rig_raw, size_t rig_len, uint32_t count) noexcept
    {
        const char* size_err = size_t(count) * sizeof(uint64_t) > act_len
            ? "invalid_arg" : batch_size_error(count, rig_len, sizeof(HeroLightRig16), kLanes);
        if (size_err)
        {
            ++cmds_rejected;
            return size_err;
        }
        if (hero_rigs_over_cap(rig_raw, count))
        {
            st8.strobe_clamped = true;
            ++st8.clamp_events;
            ++cmds_rejected;
            return "strobe_clamped";
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            uint64_t ah = 0;
            HeroLightRig16 rig{};
            std::memcpy(&ah, act_raw + size_t(i) * sizeof(uint64_t), sizeof(ah));
            std::memcpy(&rig, rig_raw + size_t(i) * sizeof(rig), sizeof(rig));
            apply_hero_rig_lane(i, ah, rig);
        }
        return nullptr;
    }

    // 7. D16 Animation Batch Lane
    inline void apply_anim_lane(uint32_t idx, const AnimCmd32& cmd) noexcept
    {
        const uint32_t lane = idx & (kLanes - 1u);
        anim_cmds[lane] = cmd;
        ++cmds_processed;
    }

    // Stage.anim takes a character: an entity, an actor or a citizen. This host has no table of them, so it can
    // refuse a null handle and a wrong kind, but not a handle whose character is gone.
    static bool anim_target_ok(uint64_t h) noexcept
    {
        const uint8_t kind = handle64_kind(h);
        return (kind == KIND_ENTITY || kind == KIND_ACTOR || kind == KIND_CITIZEN) && handle64_gen(h) != 0u;
    }

    // Why one record is refused, or nullptr. Of the flags only bit 14, the seal, has a meaning.
    static const char* anim_cmd_error(const AnimCmd32& c) noexcept
    {
        const uint32_t flags = c.flags_blend_ticks >> 16;
        if ((flags & 0x4000u) != 0u)
            return "so6_denied";
        if (c.op < ANIM_OP_SET_IK_TARGET || c.op > ANIM_OP_SET_RIG_PARAM || flags != 0u || !anim_target_ok(c.target_h64) ||
            !std::isfinite(c.vec3[0]) || !std::isfinite(c.vec3[1]) || !std::isfinite(c.vec3[2]) || !std::isfinite(c.aux_f32))
            return "invalid_arg";
        return nullptr;
    }

    const char* submit_anim_batch_bytes(const uint8_t* raw, size_t len, uint32_t count) noexcept
    {
        if (count > kLanes || size_t(count) * sizeof(AnimCmd32) > len)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            AnimCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            if (const char* err = anim_cmd_error(c))
            {
                ++cmds_rejected;
                return err;
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            AnimCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            apply_anim_lane(i, c);
        }
        return nullptr;
    }

    // 8. D17 Stylized VFX Spawn Batch Lane
    inline void apply_vfx_lane(uint32_t idx, const VfxSpawnCmd32& cmd) noexcept
    {
        const uint32_t lane = idx & (kLanes - 1u);
        vfx_cmds[lane] = cmd;
        ++vfx_particles;
        ++cmds_processed;
    }

    const char* submit_vfx_batch_bytes(const uint8_t* raw, size_t len, uint32_t count) noexcept
    {
        if (count > kLanes || size_t(count) * sizeof(VfxSpawnCmd32) > len)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            VfxSpawnCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            const uint8_t f8 = static_cast<uint8_t>((c.rot_oct24_flags8 >> 24) & 0xFFu);
            if ((f8 & 0x80u) != 0u && st8.strict_latched)
            {
                st8.strobe_clamped = true;
                ++st8.clamp_events;
                ++cmds_rejected;
                return "strobe_clamped";
            }
            if ((f8 & 0x40u) != 0u)
            {
                ++cmds_rejected;
                return "so6_denied";
            }
            if (!std::isfinite(c.pos[0]) || !std::isfinite(c.pos[1]) || !std::isfinite(c.pos[2]))
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            VfxSpawnCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            apply_vfx_lane(i, c);
        }
        return nullptr;
    }

    // 9. D14/D39 Interact / Snow / Trail Splat Batch Lane
    inline void apply_splat_lane(uint32_t idx, const InteractSplat32& s) noexcept
    {
        const uint32_t lane = idx & (kLanes - 1u);
        splat_cmds[lane] = s;
        ++splats_submitted;
        ++cmds_processed;
    }

    const char* submit_interact_splats_batch_bytes(const uint8_t* raw, size_t len, uint32_t count) noexcept
    {
        if (const char* err = batch_size_error(count, len, sizeof(InteractSplat32), kLanes))
        {
            ++cmds_rejected;
            return err;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            InteractSplat32 s{};
            std::memcpy(&s, raw + size_t(i) * sizeof(s), sizeof(s));
            if ((s.channel_flags & 0xC000u) != 0u)
            {
                ++cmds_rejected;
                return "so6_denied";
            }
            if (!std::isfinite(s.pos_xyz[0]) || !std::isfinite(s.pos_xyz[1]) || !std::isfinite(s.pos_xyz[2]) ||
                !std::isfinite(s.radius_m) || s.radius_m <= 0.0f ||
                !std::isfinite(s.dir_xz[0]) || !std::isfinite(s.dir_xz[1]))
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            InteractSplat32 s{};
            std::memcpy(&s, raw + size_t(i) * sizeof(s), sizeof(s));
            apply_splat_lane(i, s);
        }
        return nullptr;
    }

    // Cinema track batch + ST8 cutin guard + SpellImpulse64 + SDF carve
    // A CinemaTrackHandle whose slot has moved past its generation names a track that has ended. Every other
    // handle that is not a live track names the sequence: StageSequence, or the sequence handles that the
    // runner still packs with the track kind.
    bool cinema_track_live(uint64_t h) const noexcept
    {
        const uint32_t s = handle64_index(h);
        return handle64_kind(h) == KIND_CINEMA_TRACK && s < kMaxPoolSlots && cinema_track_alive[s] != 0u &&
               handle64_gen(h) == cinema_track_gen[s];
    }
    bool cinema_track_ended(uint64_t h) const noexcept
    {
        const uint32_t s = handle64_index(h);
        return handle64_kind(h) == KIND_CINEMA_TRACK && s < kMaxPoolSlots && handle64_gen(h) < cinema_track_gen[s];
    }

    // A cut-in track that lasts duration_s seconds of advance_cinema time.
    const char* start_cinema_track(float duration_s, uint64_t& out_h64) noexcept
    {
        if (!std::isfinite(duration_s) || duration_s <= 0.0f)
        {
            ++cmds_rejected;
            return "invalid_arg";
        }
        uint32_t slot = 0u, gen = 1u;
        if (!alloc_pool_slot(cinema_track_alive, cinema_track_gen, active_cinema_tracks, slot, gen))
        {
            ++cmds_rejected;
            return "pool_exhausted";
        }
        cinema_track_left_s[slot] = canon_f32(duration_s);
        cinema_track_rate[slot] = 1.0f;
        cinema_track_paused[slot] = 0u;
        out_h64 = pack_handle64(slot, gen, KIND_CINEMA_TRACK);
        ++cmds_processed;
        return nullptr;
    }

    // Stage.cinema.stop: frees a track, or stops the sequence. "stale_handle" once the track has ended.
    const char* stop_cinema(uint64_t h) noexcept
    {
        if (cinema_track_ended(h))
        {
            ++cmds_rejected;
            return "stale_handle";
        }
        if (cinema_track_live(h))
            (void)release_pool_slot(cinema_track_alive, cinema_track_gen, active_cinema_tracks, h);
        else
            cinema_seq_playing = 0u;
        ++cmds_processed;
        return nullptr;
    }

    // Stage frame advance: runs down the tracks and the grammar shot, and frees the tracks that end.
    void advance_cinema(float dt_s) noexcept
    {
        if (!std::isfinite(dt_s) || dt_s <= 0.0f)
            return;
        for (uint32_t s = 0; s < kMaxPoolSlots; ++s)
        {
            if (cinema_track_alive[s] == 0u || cinema_track_paused[s] != 0u)
                continue;
            cinema_track_left_s[s] = canon_f32(cinema_track_left_s[s] - dt_s * cinema_track_rate[s]);
            if (!(cinema_track_left_s[s] > 0.0f))
                (void)release_pool_slot(cinema_track_alive, cinema_track_gen, active_cinema_tracks,
                                        pack_handle64(s, cinema_track_gen[s], KIND_CINEMA_TRACK));
        }
        cinema_shot_left_s = canon_f32(cinema_shot_left_s > dt_s ? cinema_shot_left_s - dt_s : 0.0f);
    }

    // nullptr = accepted. The two seal bits come first, then the op and its fields, then the handle.
    const char* cinema_cmds_error(const uint8_t* raw, uint32_t count) const noexcept
    {
        for (uint32_t i = 0; i < count; ++i)
        {
            CinemaTrackCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            if ((c.flags_shutter & 0x8000u) != 0u)
                return "strobe_clamped";
            if ((c.flags_shutter & 0x4000u) != 0u)
                return "so6_denied";
            const uint32_t op = c.op_grammar & 0xFFu, shot = c.op_grammar >> 8;
            uint32_t param_bits = 0;
            std::memcpy(&param_bits, &c.param_f32, sizeof(param_bits));
            const bool time_set = c.frame_i64 != 0 || c.rate_num != 0u || c.rate_den != 0u;
            bool ok = (c.flags_shutter & 0x3E00u) == 0u && (c.flags_shutter & 0x1FFu) <= 360u &&
                      std::isfinite(c.param_f32) && (op == CIN_OP_SHOT ? shot <= 7u : shot == 0u) &&
                      (handle64_kind(c.track_or_seq_h64) == KIND_CINEMA_TRACK ||
                       handle64_kind(c.track_or_seq_h64) == KIND_STAGE_SEQUENCE);
            switch (op)
            {
            case CIN_OP_SEEK:     ok = ok && c.rate_num != 0u && c.rate_den != 0u && param_bits == 0u; break;
            case CIN_OP_STOP:     ok = ok && !time_set && c.param_f32 >= 0.0f; break;
            case CIN_OP_PAUSE:
            case CIN_OP_RESUME:   ok = ok && !time_set && param_bits == 0u; break;
            case CIN_OP_SET_RATE: ok = ok && !time_set; break;
            case CIN_OP_SHOT:     ok = ok && !time_set && c.param_f32 > 0.0f; break;
            default:              ok = false; break;
            }
            if (!ok)
                return "invalid_arg";
            if (cinema_track_ended(c.track_or_seq_h64))
                return "stale_handle";
            // A track that an earlier command of this batch stops is stale for the rest of the batch.
            if (!cinema_track_live(c.track_or_seq_h64))
                continue;
            for (uint32_t j = 0; j < i; ++j)
            {
                CinemaTrackCmd32 e{};
                std::memcpy(&e, raw + size_t(j) * sizeof(e), sizeof(e));
                if (e.track_or_seq_h64 == c.track_or_seq_h64 && (e.op_grammar & 0xFFu) == CIN_OP_STOP)
                    return "stale_handle";
            }
        }
        return nullptr;
    }

    // Cinema track batch: one refused command refuses the batch with no write.
    const char* submit_cinema_track_batch_bytes(const uint8_t* raw, size_t len, uint32_t count) noexcept
    {
        if (const char* err = batch_size_error(count, len, sizeof(CinemaTrackCmd32), kLanes))
        {
            ++cmds_rejected;
            return err;
        }
        if (const char* err = cinema_cmds_error(raw, count))
        {
            if (std::strcmp(err, "strobe_clamped") == 0)
            {
                st8.strobe_clamped = true;
                ++st8.clamp_events;
            }
            ++cmds_rejected;
            return err;
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            CinemaTrackCmd32 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            // cinema_cmds_error refused every command after a STOP of its track, so this is also the state at validation.
            const bool track = cinema_track_live(c.track_or_seq_h64);
            const uint32_t s = handle64_index(c.track_or_seq_h64);
            switch (c.op_grammar & 0xFFu)
            {
            case CIN_OP_SEEK:
                cinema_frame_i64 = c.frame_i64;
                cinema_rate_num = c.rate_num;
                cinema_rate_den = c.rate_den;
                break;
            case CIN_OP_STOP:
                if (track)
                    (void)release_pool_slot(cinema_track_alive, cinema_track_gen, active_cinema_tracks, c.track_or_seq_h64);
                else
                    cinema_seq_playing = 0u;
                break;
            case CIN_OP_PAUSE:
            case CIN_OP_RESUME: {
                const bool pause = (c.op_grammar & 0xFFu) == CIN_OP_PAUSE;
                if (track)
                    cinema_track_paused[s] = pause ? 1u : 0u;
                else
                    cinema_seq_playing = pause ? 0u : 1u;
                break;
            }
            case CIN_OP_SET_RATE:
                (track ? cinema_track_rate[s] : cinema_playback_rate) = canon_f32(c.param_f32);
                break;
            case CIN_OP_SHOT:
                cinema_shot = c.op_grammar >> 8;
                cinema_shot_left_s = canon_f32(c.param_f32);
                break;
            default:
                break;
            }
            if ((c.flags_shutter & 0x1FFu) != 0u)
                cinema_shutter_deg = c.flags_shutter & 0x1FFu;
            cinema_cmds[i & (kLanes - 1u)] = c;
            ++cmds_processed;
        }
        return nullptr;
    }

    // Sim tick advance: drops the impulses whose time to live has run out and keeps the order of the rest.
    void advance_sim_tick(uint64_t tick) noexcept
    {
        sim_tick = tick;
        uint32_t kept = 0;
        for (uint32_t i = 0; i < impulses_active; ++i)
        {
            if (spell_impulse_expiry[i] <= tick)
                continue;
            if (kept != i)
            {
                spell_impulses[kept] = spell_impulses[i];
                spell_impulse_expiry[kept] = spell_impulse_expiry[i];
            }
            ++kept;
        }
        for (uint32_t i = kept; i < impulses_active; ++i)
        {
            spell_impulses[i] = SpellImpulseCmd64{};
            spell_impulse_expiry[i] = 0;
        }
        impulses_active = kept;
    }

    // An impulse lives for ttl_ticks ticks from sim_tick; 0 counts as 1.
    const char* submit_spell_impulses_batch_bytes(const uint8_t* raw, size_t len, uint32_t count) noexcept
    {
        if (const char* err = batch_size_error(count, len, sizeof(SpellImpulseCmd64), kLanes))
        {
            ++cmds_rejected;
            return err;
        }
        const uint32_t cap = (active_tier <= 1u) ? kMlImpulseCap : kDaImpulseCap;
        if (impulses_active > cap || count > cap - impulses_active)
        {
            ++cmds_rejected;
            return "pool_exhausted";
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            SpellImpulseCmd64 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            if (!std::isfinite(c.origin[0]) || !std::isfinite(c.origin[1]) || !std::isfinite(c.origin[2]) ||
                !std::isfinite(c.radius_m) || c.radius_m <= 0.0f ||
                !std::isfinite(c.dir_axis[0]) || !std::isfinite(c.dir_axis[1]) || !std::isfinite(c.dir_axis[2]) ||
                !std::isfinite(c.radial_ns) || !std::isfinite(c.swirl_ns))
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            SpellImpulseCmd64 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            spell_impulses[impulses_active + i] = c;
            spell_impulse_expiry[impulses_active + i] = sim_tick + (c.ttl_ticks ? c.ttl_ticks : 1u);
            ++sim_cmds_processed;
        }
        impulses_active += count;
        return nullptr;
    }

    const char* carve_sdf_batch_bytes(const uint8_t* raw, size_t len, uint32_t count) noexcept
    {
        if (!confirmed_tick)
        {
            ++cmds_rejected;
            return "unconfirmed_tick";
        }
        if (const char* err = batch_size_error(count, len, sizeof(SdfCarveCmd16), 512))
        {
            ++cmds_rejected;
            return err;
        }
        if (active_tier == 0u && (sdf_carves_total >= kMlCarveCap || count > kMlCarveCap - sdf_carves_total))
        {
            ++cmds_rejected;
            return "pool_exhausted";
        }
        for (uint32_t i = 0; i < count; ++i)
        {
            SdfCarveCmd16 c{};
            std::memcpy(&c, raw + size_t(i) * sizeof(c), sizeof(c));
            if (!std::isfinite(c.center[0]) || !std::isfinite(c.center[1]) || !std::isfinite(c.center[2]) ||
                !std::isfinite(c.radius_m) || c.radius_m <= 0.0f)
            {
                ++cmds_rejected;
                return "invalid_arg";
            }
        }
        for (size_t i = 0; i < size_t(count) * sizeof(SdfCarveCmd16); ++i)
        {
            sdf_carve_hash ^= raw[i];
            sdf_carve_hash *= 1099511628211ULL;
        }
        sdf_carves_total += count;
        sim_cmds_processed += count;
        return nullptr;
    }

    // L4 Sim-only FNV-1a digest (proves Stage/GPU/readback cannot mutate L4 Sim!)
    uint64_t sim_state_digest() const noexcept
    {
        uint64_t h = 14695981039346656037ULL;
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i) { h ^= b[i]; h *= 1099511628211ULL; }
        };
        mix_sim_state(mix);
        return h;
    }

    template<typename Mix>
    void mix_sim_state(Mix& mix) const noexcept
    {
        mix(nav_paths, sizeof(nav_paths));
        mix(nav_counts, sizeof(nav_counts));
        mix(eqs_scores, sizeof(eqs_scores));
        mix(sensory_reports, sizeof(sensory_reports));
        mix(swarms, sizeof(swarms));
        mix(water_wind_samples, sizeof(water_wind_samples));
        mix(spell_impulses, sizeof(spell_impulses));
        mix(spell_impulse_expiry, sizeof(spell_impulse_expiry));
        mix(nav_cut_alive, sizeof(nav_cut_alive));
        mix(nav_cut_gen, sizeof(nav_cut_gen));
        mix(flow_field_alive, sizeof(flow_field_alive));
        mix(flow_field_gen, sizeof(flow_field_gen));
        mix(flow_goal_xyz, sizeof(flow_goal_xyz));
        mix(swarm_alive, sizeof(swarm_alive));
        mix(swarm_gen, sizeof(swarm_gen));
        mix(swarm_boids, sizeof(swarm_boids));
        mix(anatomy_hp, sizeof(anatomy_hp));
        mix(anatomy_broken, sizeof(anatomy_broken));
        mix(flight_airspeed, sizeof(flight_airspeed));
        mix(flight_pitch, sizeof(flight_pitch));
        mix(flight_throttle, sizeof(flight_throttle));
        const float env[3] = {weather_intensity, env_time_s, sim_crowd_density_bias};
        mix(env, sizeof(env));
        const uint64_t words[9] = {weather_preset, lightning_strikes, sdf_carves_total, sdf_carve_hash, impulses_active,
                                    sim_tick, active_nav_cuts, active_flow_fields, active_swarms};
        mix(words, sizeof(words));
    }

    // Canonical FNV-1a 64-bit digest of everything a call can change: the 9 Gate 15 workstream arrays, the
    // pools, the environment, the cinema state, the lights and ST8. Left out: the call counters and the
    // host-set tier, grants, dev mode and confirmed_tick.
    uint64_t state_digest() const noexcept
    {
        uint64_t h = 14695981039346656037ULL;
        auto mix = [&](const void* p, size_t n) noexcept {
            const auto* b = static_cast<const uint8_t*>(p);
            for (size_t i = 0; i < n; ++i) { h ^= b[i]; h *= 1099511628211ULL; }
        };
        mix_sim_state(mix);
        mix(hero_rigs, sizeof(hero_rigs));
        mix(hero_actors, sizeof(hero_actors));
        mix(anim_cmds, sizeof(anim_cmds));
        mix(vfx_cmds, sizeof(vfx_cmds));
        mix(splat_cmds, sizeof(splat_cmds));
        mix(cinema_cmds, sizeof(cinema_cmds));
        mix(ribbon_alive, sizeof(ribbon_alive));
        mix(ribbon_gen, sizeof(ribbon_gen));
        mix(cinema_track_alive, sizeof(cinema_track_alive));
        mix(cinema_track_gen, sizeof(cinema_track_gen));
        mix(cinema_track_left_s, sizeof(cinema_track_left_s));
        mix(cinema_track_rate, sizeof(cinema_track_rate));
        mix(cinema_track_paused, sizeof(cinema_track_paused));
        mix(wind_volume_alive, sizeof(wind_volume_alive));
        mix(wind_volume_gen, sizeof(wind_volume_gen));
        mix(fluid_strand_alive, sizeof(fluid_strand_alive));
        mix(fluid_strand_gen, sizeof(fluid_strand_gen));
        mix(cloth_pin_alive, sizeof(cloth_pin_alive));
        mix(cloth_pin_gen, sizeof(cloth_pin_gen));
        const float env[10] = {ocean_swell_amp_m, ocean_chop, ocean_foam_bias, foliage_lod_bias, foliage_wind_scale,
                               foliage_grass_dens, snow_depth_scale, anim_time_cadence, cinema_playback_rate, cinema_shot_left_s};
        mix(env, sizeof(env));
        const uint64_t words[22] = {ocean_sea_state, render_caps_mask, cinema_seq_playing, uint64_t(cinema_frame_i64),
                                    cinema_rate_num, cinema_rate_den, cinema_aspect, cinema_shutter_deg, cinema_shot,
                                    vfx_emitters, vfx_particles, vfx_tboc_culled, vfx_sharp_count, splats_submitted,
                                    crowd_instances, swarm_gpu_count, active_ribbons, active_cinema_tracks,
                                    active_wind_volumes, active_fluid_strands, active_cloth_pins, next_pool_id};
        mix(words, sizeof(words));
        mix(lights.gen, sizeof(lights.gen));
        mix(lights.alive, sizeof(lights.alive));
        mix_st8_state(mix, st8);
        return h;
    }
};
static_assert(offsetof(Pillar02BatchHost, host_magic) == 0, "Pillar02BatchHost::host_magic must be at offset 0");

static_assert(offsetof(PhysicsBatchHost, host_magic) == 0, "PhysicsBatchHost::host_magic must be at offset 0");

// Host of the Actor.hp fastcall (slot 200) in the Gate 8 bench.
struct FastcallHost
{
    static constexpr uint32_t kHostMagic = 0x46435048u; // "FCPH"
    uint32_t host_magic     = kHostMagic;
    uint32_t host_magic_pad = 0;
    uint64_t grant_mask     = ~0ULL;
    uint64_t fastcall_hits  = 0;
    int32_t  hp_table[1024]{};
};
static_assert(offsetof(FastcallHost, host_magic) == 0, "FastcallHost::host_magic must be at offset 0");

// ============================================================================
// 4. SIMD 16-Byte TValue Zeroing (LUA_TNIL == 0, sizeof(TValue) == 16)
//    Used by the thread reset to clear [stack, stack + clear_end).
// ============================================================================
inline void simd_zero_tvalues(void* ptr, size_t count) noexcept
{
    auto* dst = static_cast<uint8_t*>(ptr);
#if defined(__ARM_NEON)
    const uint64x2_t z = vdupq_n_u64(0);
    auto* p = reinterpret_cast<uint64_t*>(dst);
    // Common shallow-hook fast path (<= 8 TValues = 128 B = 2 cache lines).
    if (count <= 8)
    {
        if (count >= 4)
        {
            vst1q_u64(p + 0, z);
            vst1q_u64(p + 2, z);
            vst1q_u64(p + 4, z);
            vst1q_u64(p + 6, z);
            p += 8;
            count -= 4;
        }
        if (count >= 4)
        {
            vst1q_u64(p + 0, z);
            vst1q_u64(p + 2, z);
            vst1q_u64(p + 4, z);
            vst1q_u64(p + 6, z);
            return;
        }
        if (count >= 2)
        {
            vst1q_u64(p + 0, z);
            vst1q_u64(p + 2, z);
            p += 4;
            count -= 2;
        }
        if (count)
            vst1q_u64(p, z);
        return;
    }
    size_t i = 0;
    for (; i + 4 <= count; i += 4)
    {
        uint64_t* q = reinterpret_cast<uint64_t*>(dst + i * 16);
        vst1q_u64(q + 0, z);
        vst1q_u64(q + 2, z);
        vst1q_u64(q + 4, z);
        vst1q_u64(q + 6, z);
    }
    for (; i < count; ++i)
        vst1q_u64(reinterpret_cast<uint64_t*>(dst + i * 16), z);
#elif defined(__AVX2__)
    const __m256i z = _mm256_setzero_si256();
    size_t i = 0;
    for (; i + 4 <= count; i += 4)
    {
        _mm256_storeu_si256(reinterpret_cast<__m256i*>(dst + i * 16), z);
        _mm256_storeu_si256(reinterpret_cast<__m256i*>(dst + (i + 2) * 16), z);
    }
    for (; i + 2 <= count; i += 2)
        _mm256_storeu_si256(reinterpret_cast<__m256i*>(dst + i * 16), z);
    if (i < count)
        _mm_storeu_si128(reinterpret_cast<__m128i*>(dst + i * 16), _mm_setzero_si128());
#elif defined(__x86_64__) || defined(_M_X64) || defined(__SSE2__)
    const __m128i z = _mm_setzero_si128();
    size_t i = 0;
    for (; i + 2 <= count; i += 2)
    {
        _mm_storeu_si128(reinterpret_cast<__m128i*>(dst + i * 16), z);
        _mm_storeu_si128(reinterpret_cast<__m128i*>(dst + (i + 1) * 16), z);
    }
    for (; i < count; ++i)
        _mm_storeu_si128(reinterpret_cast<__m128i*>(dst + i * 16), z);
#else
    if (count > 0)
        std::memset(dst, 0, count * 16);
#endif
}

// ============================================================================
// 5. Cross-Platform 64-Byte Aligned Allocation Helpers (POSIX + Windows MSVC)
// ============================================================================
inline uint8_t* aligned_alloc_64(size_t bytes) noexcept
{
    const size_t rounded = (bytes + 63u) & ~size_t(63u);
    if (rounded == 0)
        return nullptr;
#if defined(_WIN32)
    return static_cast<uint8_t*>(_aligned_malloc(rounded, 64));
#else
    void* ptr = nullptr;
    if (::posix_memalign(&ptr, 64, rounded) != 0)
        return nullptr;
    return static_cast<uint8_t*>(ptr);
#endif
}

inline void aligned_free_64(void* ptr) noexcept
{
    if (!ptr)
        return;
#if defined(_WIN32)
    _aligned_free(ptr);
#else
    std::free(ptr);
#endif
}

// ============================================================================
// 6. SapphireVmSlab: Fixed Pre-Committed Arena Allocator + Boot Snapshot
//    Hard memory ceiling (NO std::malloc sandbox escape!), 16B external-buffer
//    alignment enforcement, underflow-safe live_bytes, free-safe onallocate_cb.
// ============================================================================
struct SapphireVmSlab;

struct SlabBootSnapshot
{
    std::vector<uint8_t> image;
    size_t bump = 0;
    size_t state_offset = 0;
    size_t live_bytes = 0;
    size_t peak_bytes = 0;
    std::array<uintptr_t, 16> free_list_offsets{};
    uintptr_t origin_base = 0;
    bool valid = false;
};

struct SapphireVmSlab
{
    // 1 MiB covers unpatched 32 KiB Luau GC pages + 9 pinned BatchView column buffers + utf8
    // with 0 OS allocs while enforcing a hard slab ceiling (no std::malloc escape!).
    static constexpr size_t kDefaultCapacity = 1024u * 1024u;
    static constexpr size_t kMinClassShift = 4; // 16 B minimum payload
    static constexpr size_t kNumClasses = 16;   // 16 B .. 512 KiB
    static constexpr uintptr_t kNullOffset = ~uintptr_t(0);

    struct alignas(16) BlockHeader
    {
        uint32_t cap;
        uint32_t cls;
        BlockHeader* next;
    };
    static_assert(sizeof(BlockHeader) == 16);

    uint8_t* storage = nullptr;
    size_t capacity = 0;
    size_t bump = 0;
    bool owns_storage = false;
    std::array<BlockHeader*, kNumClasses> free_lists{};

    // Telemetry counters
    size_t live_bytes = 0;
    size_t peak_bytes = 0;
    size_t total_allocs = 0;
    size_t total_frees = 0;
    size_t total_reallocs = 0;
    size_t os_allocs = 0;
    size_t denied = 0;

    // Hook-phase instrumentation (both lua_Alloc and Luau internal onallocate)
    bool in_hook = false;
    bool deny_growth = false;
    size_t hook_ext_allocs = 0;
    size_t onallocate_events = 0;
    size_t onallocate_bytes = 0;
    size_t hook_onallocate_events = 0;
    size_t hook_onallocate_bytes = 0;

    explicit SapphireVmSlab(size_t cap = kDefaultCapacity)
        : capacity(cap), owns_storage(true)
    {
        // One upfront 64B-aligned arena commitment; 0 OS heap allocations during VM lifetime.
        storage = aligned_alloc_64(cap);
        if (!storage)
            capacity = 0;
    }

    SapphireVmSlab(uint8_t* external_buf, size_t cap) noexcept
        : storage(nullptr), capacity(0), owns_storage(false)
    {
        // Enforce 16-byte alignment on external buffers to prevent misaligned BlockHeader UB.
        if (external_buf && cap >= sizeof(BlockHeader) + (size_t(1) << kMinClassShift))
        {
            const uintptr_t raw = reinterpret_cast<uintptr_t>(external_buf);
            const uintptr_t aligned = (raw + 15u) & ~uintptr_t(15u);
            const size_t pad = static_cast<size_t>(aligned - raw);
            if (pad < cap)
            {
                storage = reinterpret_cast<uint8_t*>(aligned);
                capacity = cap - pad;
            }
        }
    }

    ~SapphireVmSlab()
    {
        if (owns_storage && storage)
            aligned_free_64(storage);
    }

    SapphireVmSlab(const SapphireVmSlab&) = delete;
    SapphireVmSlab& operator=(const SapphireVmSlab&) = delete;

    void reset_arena() noexcept
    {
        // All allocations live strictly inside storage (os_allocs == 0); zero leak on reset!
        bump = 0;
        free_lists.fill(nullptr);
        live_bytes = 0;
        peak_bytes = 0;
        total_allocs = 0;
        total_frees = 0;
        total_reallocs = 0;
        os_allocs = 0;
        denied = 0;
        in_hook = false;
        deny_growth = false;
        hook_ext_allocs = 0;
        onallocate_events = 0;
        onallocate_bytes = 0;
        hook_onallocate_events = 0;
        hook_onallocate_bytes = 0;
    }

    // Capture a pre-booted VM inside this slab for O(memcpy) sub-microsecond reloads.
    SlabBootSnapshot capture_boot_snapshot(lua_State* L) const
    {
        SlabBootSnapshot snap;
        if (!storage || !L || !owns_ptr(L) || bump == 0 || bump > capacity || os_allocs != 0)
            return snap;
        const uintptr_t base = reinterpret_cast<uintptr_t>(storage);
        snap.origin_base = base;
        snap.bump = bump;
        snap.state_offset = static_cast<size_t>(reinterpret_cast<uintptr_t>(L) - base);
        snap.live_bytes = live_bytes;
        snap.peak_bytes = peak_bytes;
        for (size_t c = 0; c < kNumClasses; ++c)
        {
            snap.free_list_offsets[c] = free_lists[c]
                ? (reinterpret_cast<uintptr_t>(free_lists[c]) - base)
                : kNullOffset;
        }
        snap.image.resize(bump);
        std::memcpy(snap.image.data(), storage, bump);
        snap.valid = true;
        return snap;
    }

    // Restore a pre-booted VM image into this SAME slab instance in O(memcpy(bump)).
    lua_State* restore_boot_snapshot(const SlabBootSnapshot& snap) noexcept
    {
        if (!snap.valid || !storage || snap.bump > capacity)
            return nullptr;
        const uintptr_t base = reinterpret_cast<uintptr_t>(storage);
        // Same-slab address invariant: internal Luau GC pointers require identical base address.
        if (base != snap.origin_base)
            return nullptr;
        std::memcpy(storage, snap.image.data(), snap.bump);
        bump = snap.bump;
        for (size_t c = 0; c < kNumClasses; ++c)
        {
            free_lists[c] = (snap.free_list_offsets[c] != kNullOffset)
                ? reinterpret_cast<BlockHeader*>(base + snap.free_list_offsets[c])
                : nullptr;
        }
        live_bytes = snap.live_bytes;
        peak_bytes = snap.peak_bytes;
        total_allocs = 0;
        total_frees = 0;
        total_reallocs = 0;
        os_allocs = 0;
        denied = 0;
        in_hook = false;
        deny_growth = false;
        hook_ext_allocs = 0;
        onallocate_events = 0;
        onallocate_bytes = 0;
        hook_onallocate_events = 0;
        hook_onallocate_bytes = 0;
        return reinterpret_cast<lua_State*>(storage + snap.state_offset);
    }

    void begin_hook() noexcept
    {
        in_hook = true;
        hook_ext_allocs = 0;
        hook_onallocate_events = 0;
        hook_onallocate_bytes = 0;
    }

    void end_hook() noexcept
    {
        in_hook = false;
    }

    static uint32_t class_for(size_t n) noexcept
    {
        if (n <= (size_t(1) << kMinClassShift))
            return 0;
        uint32_t cls = 0;
        size_t cap = size_t(1) << kMinClassShift;
        while (cap < n && cls + 1 < kNumClasses)
        {
            cap <<= 1;
            ++cls;
        }
        return cls;
    }

    bool owns_ptr(const void* p) const noexcept
    {
        if (!storage || !p)
            return false;
        const auto addr = reinterpret_cast<uintptr_t>(p);
        const auto base = reinterpret_cast<uintptr_t>(storage);
        return addr >= base && addr < base + capacity;
    }

    inline void update_live_bytes(size_t osize, size_t nsize) noexcept
    {
        if (live_bytes >= osize)
            live_bytes -= osize;
        else
            live_bytes = 0;
        live_bytes += nsize;
        if (live_bytes > peak_bytes)
            peak_bytes = live_bytes;
    }

    void* alloc_raw(size_t nsize) noexcept
    {
        ++total_allocs;
        if (in_hook)
            ++hook_ext_allocs;
        const uint32_t cls = class_for(nsize);
        const size_t cap = size_t(1) << (kMinClassShift + cls);
        if (cap >= nsize && free_lists[cls])
        {
            BlockHeader* blk = free_lists[cls];
            free_lists[cls] = blk->next;
            blk->next = nullptr;
            return blk + 1;
        }
        const size_t aligned_bump = (bump + 15u) & ~size_t(15u);
        const size_t total = sizeof(BlockHeader) + cap;
        if (storage && cap >= nsize && aligned_bump <= capacity && total <= capacity - aligned_bump)
        {
            auto* blk = reinterpret_cast<BlockHeader*>(storage + aligned_bump);
            bump = aligned_bump + total;
            blk->cap = static_cast<uint32_t>(cap);
            blk->cls = cls;
            blk->next = nullptr;
            return blk + 1;
        }
        // Hard slab ceiling: NEVER escape to unbounded std::malloc (prevents OOM/leak).
        ++denied;
        return nullptr;
    }

    void free_raw(void* ptr) noexcept
    {
        if (!ptr)
            return;
        ++total_frees;
        if (owns_ptr(ptr))
        {
            auto* blk = reinterpret_cast<BlockHeader*>(ptr) - 1;
            blk->next = free_lists[blk->cls];
            free_lists[blk->cls] = blk;
        }
    }

    void* realloc_block(void* ptr, size_t osize, size_t nsize) noexcept
    {
        if (deny_growth && nsize > osize)
        {
            ++denied;
            return nullptr;
        }
        if (nsize == 0)
        {
            if (ptr)
            {
                free_raw(ptr);
                if (live_bytes >= osize)
                    live_bytes -= osize;
                else
                    live_bytes = 0;
            }
            return nullptr;
        }
        if (!ptr)
        {
            void* p = alloc_raw(nsize);
            if (p)
                update_live_bytes(0, nsize);
            return p;
        }
        ++total_reallocs;
        if (!owns_ptr(ptr))
        {
            ++denied;
            return nullptr;
        }
        auto* blk = reinterpret_cast<BlockHeader*>(ptr) - 1;
        if (nsize <= blk->cap)
        {
            if (in_hook && nsize > osize)
                ++hook_ext_allocs;
            update_live_bytes(osize, nsize);
            return ptr;
        }
        void* np = alloc_raw(nsize);
        if (!np)
            return nullptr;
        std::memcpy(np, ptr, osize < nsize ? osize : nsize);
        free_raw(ptr);
        update_live_bytes(osize, nsize);
        return np;
    }

    static void* alloc_cb(void* ud, void* ptr, size_t osize, size_t nsize) noexcept
    {
        return static_cast<SapphireVmSlab*>(ud)->realloc_block(ptr, osize, nsize);
    }

    static void onallocate_cb(lua_State* L, void*, size_t osize, size_t nsize, uint8_t, int, int) noexcept
    {
        // Ignore deallocations (nsize == 0) so frees are never miscounted as allocations.
        if (nsize == 0)
            return;
        void* ud = nullptr;
        lua_getallocf(L, &ud);
        if (!ud)
            return;
        auto& slab = *static_cast<SapphireVmSlab*>(ud);
        ++slab.onallocate_events;
        if (nsize > osize)
            slab.onallocate_bytes += (nsize - osize);
        if (slab.in_hook)
        {
            ++slab.hook_onallocate_events;
            if (nsize > osize)
                slab.hook_onallocate_bytes += (nsize - osize);
        }
    }

    static void attach_callbacks(lua_State* L) noexcept
    {
        lua_callbacks(L)->onallocate = &SapphireVmSlab::onallocate_cb;
    }
};

} // namespace sapphire_v5
