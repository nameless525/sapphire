// Sapphire Luau v5.0 — BUG-02 onallocate Probe (designs/tools/vm_alloc/onallocate_probe.cpp).
// Proves three invariants against real Luau 0.740:
//   1. Page-internal blindness (BUG-02): external lua_Alloc sees 0 calls when Luau allocates
//      inside a warm 4 KiB / 16 KiB GC page, whereas lua_callbacks(L)->onallocate catches EVERY alloc.
//   2. v4-style closure clone leak: lua_clonefunction inside a hook is caught immediately by onallocate.
//   3. v5 zero-alloc steady hook: SapphireVmSlab + borrowed handle + Handle64 lightuserdata +
//      QueryBuffer64 executes 1,000 hooks with os_allocs == 0, ext_allocs == 0, AND onallocate == 0!
#include <Luau/Compiler.h>
#include <lua.h>
#include <lualib.h>

#include "../luau_vm/slab_alloc.hpp"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "onallocate_probe fail line %d: %s\n", __LINE__, #x); exit(1); } } while (0)

using namespace sapphire_v5;

static int noop_batch(lua_State* L)
{
    auto* qb = static_cast<QueryBuffer64*>(lua_tolightuserdatatagged(L, 1, TAG_QUERY_BUF));
    CHECK(qb != nullptr);
    uint32_t sum = 0;
    for (uint32_t i = 0; i < qb->count; ++i)
        sum += static_cast<uint32_t>(qb->soa_hp[i]);
    lua_pushunsigned(L, sum);
    return 1;
}

int main()
{
    SapphireVmSlab slab(SapphireVmSlab::kDefaultCapacity);
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    CHECK(L);
    SapphireVmSlab::attach_callbacks(L);
    register_handle64_tags(L);

    lua_pushcfunction(L, noop_batch, "noop_batch");
    lua_setglobal(L, "noop_batch");

    // Pre-warm Luau's small-object GC pages (strings, tables, closures) so subsequent
    // small allocations land inside existing pages (0 external lua_Alloc calls!).
    {
        for (int i = 0; i < 64; ++i)
        {
            lua_createtable(L, 0, 0);
            lua_pop(L, 1);
            char buf[32];
            std::snprintf(buf, sizeof(buf), "warm_key_%d", i);
            lua_pushstring(L, buf);
            lua_pop(L, 1);
        }
        lua_gc(L, LUA_GCCOLLECT, 0);
    }

    // Phase 1: Prove external lua_Alloc blindness vs lua_callbacks(L)->onallocate (BUG-02).
    slab.begin_hook();
    lua_createtable(L, 0, 0); // allocates LuaTable GCO inside an already-allocated Luau page!
    lua_pop(L, 1);
    slab.end_hook();
    const size_t p1_ext = slab.hook_ext_allocs;
    const size_t p1_onalloc_ev = slab.hook_onallocate_events;
    const size_t p1_onalloc_bytes = slab.hook_onallocate_bytes;
    CHECK(p1_ext == 0);
    CHECK(p1_onalloc_ev >= 1 && p1_onalloc_bytes > 0);

    // Phase 2: Prove v4-style lua_clonefunction per hook is caught by onallocate.
    const char* hook_src = "return function(actor, qb) return noop_batch(qb) end";
    Luau::CompileOptions opts;
    opts.optimizationLevel = 2;
    opts.debugLevel = 0;
    std::string bc = Luau::compile(hook_src, opts);
    CHECK(luau_load(L, "=hook", bc.data(), bc.size(), 0) == LUA_OK);
    CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
    int fn_ref = lua_ref(L, -1);
    lua_pop(L, 1);

    // Warm closure page once
    lua_getref(L, fn_ref);
    lua_clonefunction(L, -1);
    lua_pop(L, 2);
    lua_gc(L, LUA_GCCOLLECT, 0);

    slab.begin_hook();
    lua_getref(L, fn_ref);
    lua_clonefunction(L, -1);
    lua_pop(L, 2);
    slab.end_hook();
    const size_t p2_onalloc_ev = slab.hook_onallocate_events;
    const size_t p2_onalloc_bytes = slab.hook_onallocate_bytes;
    CHECK(p2_onalloc_ev >= 1 && p2_onalloc_bytes > 0);

    // Phase 3: v5 Borrowed handle + Handle64 + QueryBuffer64 + SapphireVmSlab -> strictly 0 allocs!
    QueryBuffer64 qbuf{};
    qbuf.count = 8;
    for (uint32_t i = 0; i < 8; ++i)
        qbuf.soa_hp[i] = 100;

    // Warm one call
    lua_getref(L, fn_ref);
    push_handle64(L, TAG_ACTOR, 7, 1);
    lua_pushlightuserdatatagged(L, &qbuf, TAG_QUERY_BUF);
    CHECK(lua_pcall(L, 2, 1, 0) == LUA_OK && lua_tounsigned(L, -1) == 800u);
    lua_pop(L, 1);

    // Pause GC and execute 1,000 steady-state hooks with deny_growth armed!
    slab.begin_hook();
    slab.deny_growth = true;
    for (int i = 0; i < 1000; ++i)
    {
        lua_getref(L, fn_ref);
        push_handle64(L, TAG_ACTOR, uint32_t(i + 1), 2);
        lua_pushlightuserdatatagged(L, &qbuf, TAG_QUERY_BUF);
        CHECK(lua_pcall(L, 2, 1, 0) == LUA_OK && lua_tounsigned(L, -1) == 800u);
        lua_pop(L, 1);
    }
    slab.deny_growth = false;
    slab.end_hook();

    const size_t p3_ext = slab.hook_ext_allocs;
    const size_t p3_onalloc_ev = slab.hook_onallocate_events;
    const size_t p3_onalloc_bytes = slab.hook_onallocate_bytes;
    const size_t total_os_allocs = slab.os_allocs;

    CHECK(p3_ext == 0 && p3_onalloc_ev == 0 && p3_onalloc_bytes == 0 && total_os_allocs == 0);

    printf("{\"phase1_page_internal\":{\"ext_allocs\":%zu,\"onallocate_events\":%zu,\"onallocate_bytes\":%zu},"
           "\"phase2_clone_leak\":{\"onallocate_events\":%zu,\"onallocate_bytes\":%zu},"
           "\"phase3_v5_steady_1000_hooks\":{\"ext_allocs\":%zu,\"onallocate_events\":%zu,\"onallocate_bytes\":%zu,\"os_allocs\":%zu}}\n",
           p1_ext, p1_onalloc_ev, p1_onalloc_bytes,
           p2_onalloc_ev, p2_onalloc_bytes,
           p3_ext, p3_onalloc_ev, p3_onalloc_bytes, total_os_allocs);

    lua_unref(L, fn_ref);
    lua_close(L);
    return 0;
}
