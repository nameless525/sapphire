// Luau 0.740, LP64. Fail even in release builds.
// Upgraded for Sapphire Luau v5.0: ThreadFloorSlot[8] (128 B inline table) + dirty-watermark reset.
#include "lua.h"
#include "ldo.h"
#include "luacode.h"
#include <array>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "line %d: %s\n", __LINE__, #x); exit(1); } } while (0)

constexpr int Frames = 64, Values = 256;
constexpr int MaxFloorSlots = 8;

struct ThreadFloorSlot
{
    lua_State* owner = nullptr;
    int32_t frames = 0;
    int32_t values = 0;
};
static_assert(sizeof(ThreadFloorSlot) == 16 && offsetof(lua_State, userdata) == 128);
using ThreadFloorTable = std::array<ThreadFloorSlot, MaxFloorSlots>;
static_assert(sizeof(ThreadFloorTable) == 128);

struct Meter
{
    ThreadFloorTable floors{};
    size_t live = 0, peak = 0;
    int calls = 0, denied = 0, changes = 0, growth = 0;
    int last_cleared_slots = 0;
    bool guard = false;

    void set_floor(lua_State* owner, int frames, int values)
    {
        for (auto& s : floors)
        {
            if (s.owner == owner)
            {
                s.frames = frames;
                s.values = values;
                return;
            }
        }
        for (auto& s : floors)
        {
            if (s.owner == nullptr)
            {
                s = {owner, frames, values};
                return;
            }
        }
        CHECK(false && "exceeded ThreadFloorSlot[8] capacity");
    }

    void clear_floor(lua_State* owner)
    {
        for (auto& s : floors)
            if (s.owner == owner)
                s = {};
    }

    const ThreadFloorSlot* find_floor(lua_State* owner) const noexcept
    {
        for (const auto& s : floors)
            if (s.owner == owner)
                return &s;
        return nullptr;
    }
};

static Meter& meter(lua_State* L) { return *static_cast<Meter*>(L->global->ud); }

// Slab-owned. The root must outlive the reservation, including while userdata is null.
int sapphireStackFloor(lua_State* L, bool frames) noexcept
{
    const ThreadFloorSlot* s = meter(L).find_floor(L);
    return s ? (frames ? s->frames : s->values) : 0;
}

void sapphireOnThreadReset(lua_State* L, int cleared_slots) noexcept
{
    meter(L).last_cleared_slots = cleared_slots;
}

static void* allocate(void* ud, void* ptr, size_t old, size_t size)
{
    auto& m = *static_cast<Meter*>(ud);
    ++m.calls;
    if (m.guard && size > old)
    {
        ++m.denied;
        return nullptr;
    }
    void* result = size ? realloc(ptr, size) : nullptr;
    if (!size) free(ptr);
    CHECK((!size || result) && m.live >= old);
    m.live = m.live - old + size;
    if (m.live > m.peak) m.peak = m.live;
    return result;
}

static int leaf(lua_State* L)
{
    CHECK(L->ci - L->base_ci + 1 == Frames);
    // stacklimitreached tests <=. Use the last safe request, then push a numeric sentinel.
    int count = Values - 1 - int(L->top - L->stack);
    CHECK(count > 0);
    lua_rawcheckstack(L, count);
    while (count--) lua_pushinteger(L, 731);
    CHECK(L->top - L->stack == Values - 1);
    if (*static_cast<bool*>(lua_getthreaddata(L))) lua_error(L);
    return 1;
}

// Prepare a fixed chain off the measured path. No libraries, recursion or per-call closure creation.
static void prepare(lua_State* L)
{
    std::string code = "local f0 = ...\n";
    for (int i = 1; i <= Frames - 2; ++i)
        code += "local function f" + std::to_string(i) + "() return f" + std::to_string(i-1) + "() end\n";
    code += "return f" + std::to_string(Frames - 2);
    size_t size;
    char* bytes = luau_compile(code.data(), code.size(), nullptr, &size);
    CHECK(bytes && luau_load(L, "=chain", bytes, size, 0) == LUA_OK);
    free(bytes);
    lua_pushcfunction(L, leaf, "leaf");
    CHECK(lua_pcall(L, 1, 1, 0) == LUA_OK);
}

static void reserve(lua_State* co, int frames, int values)
{
    luaD_reallocCI(co, frames);
    luaD_reallocstack(co, values, 0);
    meter(co).set_floor(co, frames, values);
}

enum Mode { Warm, Count, Guard, Short };

static void invoke(lua_State* co, Mode mode, bool fault, bool patched)
{
    Meter& m = meter(co);
    bool expectOOM = mode == Short || (mode == Guard && !patched);
    m.calls = m.changes = m.growth = m.denied = 0;
    m.guard = mode != Count;
    lua_setthreaddata(co, &fault);
    lua_xpush(lua_mainthread(co), co, 1);
    int status = lua_resume(co, nullptr, 0);
    lua_setthreaddata(co, nullptr);
    CHECK(status == (expectOOM ? LUA_ERRMEM : fault ? LUA_ERRRUN : LUA_OK));
    if (!expectOOM)
    {
        CHECK(lua_tointeger(co, -1) == 731);
        if (fault) CHECK(co->top - co->stack == Values);
    }
    if (mode == Warm)
    {
        lua_pop(co, 1); // leave both arrays idle at their verified high water
        m.guard = false;
        CHECK(lua_isthreadreset(co) && !m.calls && !m.changes);
        return;
    }
    int growth = m.growth, changes = m.changes;
    if (!patched) m.guard = false; // stock reset can allocate a new small block
    lua_resetthread(co);
    m.guard = false;
    CHECK(lua_isthreadreset(co) && !co->openupval && !co->userdata && !co->nCcalls && !co->baseCcalls);
    for (int i = 0; i < co->stacksize; ++i) CHECK(ttisnil(co->stack + i));
    printf("  %s %s status=%d growth=%d reset_changes=%d allocator_calls=%d denied=%d reset=%d/%d\n",
           mode == Count ? "count" : mode == Guard ? "guard" : "short", fault ? "fault" : "clean", status, growth, m.changes - changes,
           m.calls, m.denied, co->size_ci, co->stacksize);
    CHECK(expectOOM ? m.denied == 1 : !m.denied);
    if (patched)
    {
        const auto* slot = m.find_floor(co);
        CHECK(slot && m.calls == m.denied && !m.changes && co->size_ci == slot->frames && co->stacksize == slot->values + EXTRA_STACK);
    }
    else
    {
        CHECK(co->size_ci == BASIC_CI_SIZE && co->stacksize == BASIC_STACK_SIZE + EXTRA_STACK);
        if (mode == Count) CHECK(growth && m.changes > changes);
    }
}

static void checkV5MultiThreadAndDirtyReset(lua_State* L)
{
    Meter& m = meter(L);
    // 1. Verify all 8 concurrent ThreadFloorSlot[8] entries survive GC while a 9th shrinks.
    lua_State* pool[MaxFloorSlots];
    for (int i = 0; i < MaxFloorSlots; ++i)
    {
        pool[i] = lua_newthread(L);
        reserve(pool[i], 32 + i * 4, 128 + i * 16);
    }
    lua_State* unreserved = lua_newthread(L);
    luaD_reallocCI(unreserved, 64);
    luaD_reallocstack(unreserved, 256, 0);
    for (int gc = 0; gc < 4; ++gc)
        lua_gc(L, LUA_GCCOLLECT, 0);
    for (int i = 0; i < MaxFloorSlots; ++i)
    {
        CHECK(pool[i]->size_ci == 32 + i * 4);
        CHECK(pool[i]->stacksize == 128 + i * 16 + EXTRA_STACK);
    }
    CHECK(unreserved->size_ci == 16 && unreserved->stacksize == 72);

    // 2. Verify dirty-watermark reset on a shallow hook clears <= 256 B (vs 4,176 B full stack).
    const char* shallow_src = "return function(x) local y = x + 7; local z = y * 3; return z end";
    size_t sz = 0;
    char* bc = luau_compile(shallow_src, strlen(shallow_src), nullptr, &sz);
    CHECK(bc && luau_load(L, "=shallow", bc, sz, 0) == LUA_OK);
    free(bc);
    CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);

    lua_State* co = pool[MaxFloorSlots - 1]; // 60/245 (or reserve 64/256)
    reserve(co, Frames, Values);
    lua_resetthread(co); // ensure baseline clean
    m.calls = m.changes = m.denied = 0;
    m.guard = true;
    lua_xpush(L, co, -1);
    lua_pushinteger(co, 15);
    CHECK(lua_resume(co, nullptr, 1) == LUA_OK);
    CHECK(lua_tointeger(co, -1) == 66);
    lua_resetthread(co);
    m.guard = false;
    const int full_bytes = co->stacksize * int(sizeof(TValue));
    const int cleared_bytes = m.last_cleared_slots * int(sizeof(TValue));
    CHECK(full_bytes == 4176);
    CHECK(cleared_bytes > 0 && cleared_bytes <= 336);
    CHECK(m.calls == 0 && m.changes == 0 && m.denied == 0);
    for (int i = 0; i < co->stacksize; ++i)
        CHECK(ttisnil(co->stack + i));

    // 3. Soundness regression (#110): host pushes 12 values on base_ci[0], pops 11, then resets.
    //    Every slot in [0..261) must be cleared to nil (no stale GC roots above L->top!).
    for (int k = 0; k < 12; ++k)
        lua_pushinteger(co, 900 + k);
    lua_pop(co, 11);
    CHECK(co->top - co->stack == 2);
    lua_resetthread(co);
    for (int i = 0; i < co->stacksize; ++i)
        CHECK(ttisnil(co->stack + i));
    // Also verify expanded base_ci[0].top (40 pushed values via lua_rawcheckstack, 39 popped).
    lua_rawcheckstack(co, 40);
    for (int k = 0; k < 40; ++k)
        lua_pushinteger(co, 1200 + k);
    lua_pop(co, 39);
    lua_resetthread(co);
    for (int i = 0; i < co->stacksize; ++i)
        CHECK(ttisnil(co->stack + i));

    printf("  v5_floors threads=%d dirty_reset_slots=%d/%d dirty_reset_bytes=%d/%d saved_pct=%.2f%% base_ci0_sound=ok\n",
           MaxFloorSlots, cleared_bytes / int(sizeof(TValue)), co->stacksize, cleared_bytes, full_bytes,
           100.0 * double(full_bytes - cleared_bytes) / double(full_bytes));

    for (int i = 0; i < MaxFloorSlots; ++i)
        m.clear_floor(pool[i]);
    lua_pop(L, MaxFloorSlots + 2); // pop pool[0..7], unreserved, shallow closure
}

int main(int argc, char** argv)
{
    CHECK(argc == 2);
    bool patched = !strcmp(argv[1], "floor");
    Meter m;
    lua_State* L = lua_newstate(allocate, &m);
    CHECK(L && L->global->ecb.context == nullptr);
    lua_callbacks(L)->onallocate = [](lua_State* th, void*, size_t old, size_t size, uint8_t, int, int) {
        ++meter(th).changes;
        meter(th).growth += size > old;
    };
    prepare(L);
    lua_State* co = lua_newthread(L);
    lua_State* sibling = lua_newthread(L);
    lua_gc(L, LUA_GCCOLLECT, 0);
    reserve(co, Frames, Values);
    luaD_reallocCI(sibling, Frames);
    luaD_reallocstack(sibling, Values, 0);
    invoke(co, Warm, false, patched);
    printf("%s reserve=%d/%d live=%zu logical=%zu\n", argv[1], co->size_ci, co->stacksize, m.live, L->global->totalbytes);
    for (int i = 1; i <= 4; ++i)
    {
        lua_gc(L, LUA_GCCOLLECT, 0);
        printf("  gc%d entry=%d/%d sibling=%d/%d live=%zu logical=%zu\n", i, co->size_ci, co->stacksize,
               sibling->size_ci, sibling->stacksize, m.live, L->global->totalbytes);
        CHECK(co->size_ci == (patched ? Frames : sibling->size_ci));
        CHECK(co->stacksize == (patched ? Values + EXTRA_STACK : sibling->stacksize));
    }
    CHECK(sibling->size_ci == 16 && sibling->stacksize == 72);
    lua_resetthread(sibling);
    CHECK(sibling->size_ci == BASIC_CI_SIZE && sibling->stacksize == BASIC_STACK_SIZE + EXTRA_STACK);
    for (bool fault : {false, true, false}) invoke(co, Count, fault, patched);
    for (bool fault : {false, true, false})
    {
        lua_gc(L, LUA_GCCOLLECT, 0);
        invoke(co, Guard, fault, patched);
    }

    // Make each limit fail independently, keeping the other at full capacity.
    if (patched)
    {
        // Excess remains collectible. A floor must not disable all shrink requests.
        luaD_reallocCI(co, Frames + 2);
        luaD_reallocstack(co, Values + 2, 0);
        lua_gc(L, LUA_GCCOLLECT, 0);
        CHECK(co->size_ci == Frames && co->stacksize == Values + EXTRA_STACK);
        for (bool shortCI : {true, false})
        {
            m.clear_floor(co);
            reserve(co, Frames - shortCI, Values - !shortCI);
            invoke(co, Short, false, patched);
        }
        m.clear_floor(co);
        checkV5MultiThreadAndDirtyReset(L);
    }
    m.floors = {};
    lua_close(L);
    printf("  peak=%zu close_live=%zu\n", m.peak, m.live);
    CHECK(m.live == 0);
}
