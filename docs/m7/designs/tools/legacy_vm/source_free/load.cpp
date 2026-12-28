#include "lua.h"
#include "lualib.h"
#include <cstring>

// This proves the top-level chunk loads and exports the expected names and hook.
// Retain no VM and dispatch no phase event in this setup-only control.
extern "C" bool check_knell(const char* bytes, size_t len)
{
    lua_State* vm = luaL_newstate();
    if (!vm)
        return false;
    luaL_sandbox(vm);
    bool ok = luau_load(vm, "=knell_colossus.luau", bytes, len, 0) == 0 &&
              lua_pcall(vm, 0, 1, 0) == 0 && lua_istable(vm, 1) &&
              lua_getfield(vm, 1, "on_phase") == LUA_TFUNCTION &&
              lua_getfield(vm, 1, "names") == LUA_TTABLE && lua_objlen(vm, 3) == 2;
    const char* names[] = {"tolling", "phase_shift"};
    for (int i = 0; ok && i < 2; ++i)
        ok = lua_rawgeti(vm, 3, i + 1) == LUA_TSTRING && !std::strcmp(lua_tostring(vm, -1), names[i]);
    lua_close(vm);
    return ok;
}
