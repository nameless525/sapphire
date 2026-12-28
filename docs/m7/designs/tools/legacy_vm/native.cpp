// Fixed one-world adapter. Only reader.rs owns the verified input slices.
// Build against VM and Common alone. No parser, compiler or source loader.
#include "lua.h"
#include "lualib.h"
#include <cstdio>
#include <cstdlib>
#include <cstring>

static thread_local lua_State* vm;
static thread_local void* active;
static thread_local unsigned long long count;
static thread_local size_t live, peak, requests;
static void require(bool ok)
{
    if (!ok)
        std::abort();
}

static void* alloc(void*, void* ptr, size_t old, size_t size)
{
    ++requests;
    if (!size)
    {
        live -= old;
        std::free(ptr);
        return nullptr;
    }
    void* out = std::realloc(ptr, size);
    if (out)
    {
        live = live - old + size;
        if (live > peak)
            peak = live;
    }
    return out;
}

// All potentially throwing VM operations are outside the Rust callback.
extern "C" double action(void* frame, int op, double a, double b);
template<int Op> static int binding(lua_State* L)
{
    require(active && lua_gettop(L) == (Op == 0 ? 1 : 2));
    double result = action(active, Op, luaL_checknumber(L, 1), Op == 0 ? 0 : luaL_checknumber(L, 2));
    if (Op == 0)
        lua_pushnumber(L, result);
    return Op == 0;
}

static void run(const char* name, const char* bytes, size_t length, int results)
{
    require(!active && luau_load(vm, name, bytes, length, 0) == 0);
    require(lua_pcall(vm, 0, results, 0) == 0);
}

static void names(const char* const* expected, int n)
{
    require(lua_istable(vm, -1));
    lua_setreadonly(vm, -1, true);
    lua_getfield(vm, -1, "names");
    require(lua_istable(vm, -1) && lua_objlen(vm, -1) == n);
    lua_setreadonly(vm, -1, true);
    for (int i = 0; i < n; ++i)
    {
        lua_rawgeti(vm, -1, i + 1);
        require(lua_type(vm, -1) == LUA_TSTRING && !std::strcmp(lua_tostring(vm, -1), expected[i]));
        lua_pop(vm, 1);
    }
    lua_pop(vm, 1);
}

extern "C" void start_vm(const char* boot, size_t nboot, const char* fight, size_t nfight)
{
    require(!vm);
    std::fputs("VM start\n", stderr);
    vm = lua_newstate(alloc, nullptr);
    require(vm);
    // Only the libraries needed to initialize the pinned prelude.
    const luaL_Reg libs[] = {{"", luaopen_base}, {"string", luaopen_string}, {"table", luaopen_table}};
    for (auto lib : libs)
    {
        lua_pushcfunction(vm, lib.func, lib.name);
        lua_pushstring(vm, lib.name);
        lua_call(vm, 1, 0);
    }
    const luaL_Reg api[] = {{"flag", binding<0>}, {"set_board", binding<1>}, {"set_flag", binding<2>},
                            {"force_move", binding<3>}, {nullptr, nullptr}};
    luaL_register(vm, "sapphire", api);
    lua_pop(vm, 1);
    run("=prelude", boot, nboot, 0);
    luaL_sandbox(vm);
    require(lua_getreadonly(vm, LUA_GLOBALSINDEX));
    // Distinguish the prelude's conversion from the stock builtin.
    lua_getglobal(vm, "tonumber");
    lua_pushliteral(vm, "1.25");
    require(lua_pcall(vm, 1, 1, 0) == 0 && lua_isnil(vm, -1));
    lua_pop(vm, 1);
    lua_callbacks(vm)->interrupt = [](lua_State*, int gc) {
        if (gc < 0)
            ++count;
    };
    run("=dialogue-flag.luau", fight, nfight, 1);
    const char* expected[] = {"ward_lit", "ward_answered", "overhead"};
    names(expected, 3);
    lua_getfield(vm, -1, "on_beat");
    require(lua_isfunction(vm, -1));
    lua_remove(vm, -2);
    require(lua_gettop(vm) == 1); // root the hook
}

extern "C" void bind_conditions(const char* code, size_t length)
{
    std::fputs("VM bind\n", stderr);
    run("=dialogue 0", code, length, 1);
    const char* expected[] = {"ward_lit", "met_guide"};
    names(expected, 2);
    lua_getfield(vm, -1, "conditions");
    require(lua_istable(vm, -1) && lua_objlen(vm, -1) == 2);
    lua_setreadonly(vm, -1, true);
    lua_rawgeti(vm, -1, 1);
    lua_rawgeti(vm, -2, 2);
    require(lua_isfunction(vm, -1) && lua_isfunction(vm, -2));
    // Replace both old roots only once all checks have passed.
    while (lua_gettop(vm) > 3)
        lua_remove(vm, 2);
}

extern "C" int invoke(void* frame, int id, double tick)
{
    require(vm && !active && id >= -1 && id < 2);
    const auto before = requests;
    lua_pushvalue(vm, id + 2); // -1 beat or zero-based condition
    if (id < 0)
    {
        lua_pushnumber(vm, tick);
        lua_pushnumber(vm, 0);
        lua_pushnumber(vm, 0);
    }
    active = frame;
    int status = lua_pcall(vm, id < 0 ? 3 : 0, id < 0 ? 0 : 1, 0);
    active = nullptr;
    require(status == 0 && requests == before);
    if (id < 0)
        return 0;
    require(lua_isboolean(vm, -1));
    int answer = lua_toboolean(vm, -1);
    lua_pop(vm, 1);
    return answer;
}

extern "C" unsigned long long interrupts()
{
    return count;
}

extern "C" void close_vm()
{
    lua_close(vm);
    vm = nullptr;
    require(live == 0);
    std::fprintf(stderr, "VM peak requested %zu closed %zu\n", peak, live);
}
