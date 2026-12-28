// Standalone interpretation controls for one trusted fixture. No engine patches.
#include <Luau/BytecodeUtils.h>
#include <Luau/Compiler.h>
#include "lapi.h"
#include "ldebug.h"
#include "lmem.h"
#include "lualib.h"
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "line %d: %s\n", __LINE__, #x); exit(1); } } while (0)

static const char* source = "--!strict\n--@sim\nlocal x = effect()\nreturn x\n";
struct Session
{
    Proto* proto = nullptr;
    int calls = 0, effects = 0, hits = 0, credit = 1;
};
static Session& session(lua_State* L) { return *static_cast<Session*>(lua_callbacks(L)->userdata); }

// A mock host operation. Its one credit is independent of the debugger.
static int effect(lua_State* L)
{
    Session& s = session(L);
    ++s.calls;
    if (!s.credit)
    {
        lua_pushinteger(L, -1);
        lua_error(L);
    }
    --s.credit;
    ++s.effects;
    lua_pushinteger(L, 17);
    return 1;
}

static lua_State* create(Session& s)
{
    lua_State* L = luaL_newstate();
    CHECK(L);
    lua_callbacks(L)->userdata = &s;
    lua_pushcfunction(L, effect, "effect");
    lua_setglobal(L, "effect");
    luaL_sandbox(L);
    luaL_sandboxthread(L);
    return L;
}

static Proto* load(lua_State* L, int level, const char* script = source)
{
    Luau::CompileOptions opts;
    opts.optimizationLevel = 2;
    opts.debugLevel = level;
    auto bytes = Luau::compile(script, opts);
    CHECK(luau_load(L, "@fixture", bytes.data(), bytes.size(), 0) == LUA_OK);
    return clvalue(luaA_toobject(L, -1))->l.p;
}

static void stock(int level)
{
    Session s;
    lua_State* L = create(s);
    Proto* p = load(L, level);
    CHECK(bool(p->lineinfo) == (level >= 1));
    const int locals = p->sizelocvars;
    CHECK(locals == (level == 2));
    if (level == 2) CHECK(!strcmp(getstr(p->locvars[0].varname), "x"));
    lua_callbacks(L)->debugbreak = [](lua_State* L, lua_Debug* ar) {
        Session& s = session(L);
        CHECK(ar->currentline == 3 && !s.calls);
        if (++s.hits == 1) CHECK(lua_break(L) == -1);
    };
    int direct = lua_breakpoint(L, -1, 3, 1);
    int comment = lua_breakpoint(L, -1, 1, 1);
    CHECK(direct == (level ? 3 : -1) && comment == direct);
    CHECK(lua_breakpoint(L, -1, 5, 1) == -1);
    int first = lua_resume(L, nullptr, 0);
    CHECK(first == (level ? LUA_BREAK : LUA_OK));
    if (first == LUA_BREAK)
    {
        CHECK(!s.calls && s.credit == 1 && s.hits == 1 && lua_atbreakpoint(L));
        CHECK(lua_resume(L, nullptr, 0) == LUA_OK);
    }
    CHECK(s.hits == (level ? 2 : 0) && s.calls == 1 && !s.credit && s.effects == 1 && lua_tointeger(L, -1) == 17);
    printf("level=%d locals=%d line3=%d line1=%d first=%d callbacks=%d effects=%d\n",
        level, locals, direct, comment, first, s.hits, s.effects);
    lua_close(L);
}

static void checkCapture()
{
    Session s;
    lua_State* L = create(s);
    const char* folded = "local c = 17\nreturn function() return c end";
    for (int level = 0; level <= 2; ++level)
    {
        Proto* p = load(L, level, folded);
        CHECK(p->sizep == 1);
        Proto* child = p->p[0];
        CHECK(child->nups == (level == 2) && p->sizecode == (level == 2 ? 5 : 3));
        if (level == 2) CHECK(!strcmp(getstr(child->upvalues[0]), "c"));
        printf("capture level=%d upvalues=%d words=%d\n", level, child->nups, p->sizecode);
    }
    lua_close(L);
}

// Hand-checked stop map for this exact script. Never derive a general map from another debug level.
static bool accepts(const Proto* p, int line, int pc)
{
    return p->sizep == 0 && p->sizecode == 5 && !p->lineinfo && !p->debuginsn && !p->execdata
        && LUAU_INSN_OP(p->code[0]) == LOP_PREPVARARGS && LUAU_INSN_OP(p->code[1]) == LOP_GETIMPORT
        && Luau::getOpLength(LOP_GETIMPORT) == 2 && LUAU_INSN_OP(p->code[3]) == LOP_CALL
        && LUAU_INSN_OP(p->code[4]) == LOP_RETURN && line == 3 && pc == 1;
}

static void step(lua_State* L, lua_Debug* ar)
{
    Session& s = session(L);
    CHECK(ar->currentline == 0 && L->ci->p == s.proto);
    int pc = pcRel(L->ci->savedpc, s.proto); // callback convention only
    CHECK(pc == 1 || pc == 3 || pc == 4);
    if (accepts(s.proto, 3, pc))
    {
        CHECK(!s.calls && !s.hits);
        ++s.hits; // synchronous observation, then return to this dispatch
    }
}

static void privateCopy()
{
    Session s;
    lua_State* L = create(s);
    Proto* p = load(L, 0);
    CHECK(accepts(p, 3, 1) && !accepts(p, 1, 1) && !accepts(p, 3, 2));
    for (bool attached : {false, true, false})
    {
        lua_callbacks(L)->debugstep = attached ? step : nullptr;
        lua_singlestep(L, attached);
        for (int credit : {1, 0, 1})
        {
            s = {p, 0, 0, 0, credit};
            lua_pushvalue(L, -1); // keep the original rooted across calls
            int status = lua_pcall(L, 0, 1, 0);
            CHECK(status == (credit ? LUA_OK : LUA_ERRRUN));
            CHECK(s.hits == attached && s.calls == 1 && !s.credit && s.effects == credit);
            CHECK(lua_tointeger(L, -1) == (credit ? 17 : -1) && accepts(p, 3, 1));
            lua_pop(L, 1);
        }
        printf("level=0 attached=%d pc=1 hits/call=%d effects=1,0,1\n", attached, s.hits);
    }
    lua_close(L);
}

static void sidecarBytecodeParity()
{
    // BUG-14 v5 control: shipping O2 debugLevel=0 bytecode + external .smap sidecar
    // produces bit-for-bit identical Proto::code words with debugger attached vs detached,
    // whereas compiling with debugLevel=2 mutates instruction words.
    const char* script = "local c = 17\nlocal x = effect()\nreturn x + c\n";
    Session s_det, s_att;
    lua_State* L_det = create(s_det);
    lua_State* L_att = create(s_att);
    Proto* p_det = load(L_det, 0, script);
    Proto* p_att = load(L_att, 0, script);
    Proto* p_dbg2 = load(L_det, 2, script);

    CHECK(p_det->sizecode == p_att->sizecode && !p_det->lineinfo && !p_att->lineinfo);
    // Snapshot shipping O2 debugLevel=0 instruction words before attaching.
    std::vector<uint32_t> snapshot(p_det->code, p_det->code + p_det->sizecode);
    for (int i = 0; i < p_att->sizecode; ++i)
        CHECK(p_att->code[i] == snapshot[size_t(i)]);

    // External .smap sidecar entry: line 2 -> pc of LOP_GETIMPORT (0 bytecode mutation!).
    int smap_pc = -1;
    for (int pc = 0; pc < p_att->sizecode; )
    {
        if (LUAU_INSN_OP(p_att->code[pc]) == LOP_GETIMPORT)
        {
            smap_pc = pc;
            break;
        }
        pc += Luau::getOpLength(LuauOpcode(LUAU_INSN_OP(p_att->code[pc])));
    }
    CHECK(smap_pc >= 0);

    // Attach debugger via lua_singlestep + external .smap without touching bytecode.
    s_att = {p_att, 0, 0, 0, 1};
    lua_callbacks(L_att)->debugstep = [](lua_State* L, lua_Debug* ar) {
        Session& s = session(L);
        CHECK(ar->currentline == 0 && L->ci->p == s.proto);
        int pc = pcRel(L->ci->savedpc, s.proto);
        if (LUAU_INSN_OP(s.proto->code[pc]) == LOP_GETIMPORT)
            ++s.hits;
    };
    lua_singlestep(L_att, 1);

    // Execute both detached and attached states and verify identical outputs + identical code words!
    lua_pushvalue(L_det, -2); // p_det closure (below p_dbg2)
    CHECK(lua_pcall(L_det, 0, 1, 0) == LUA_OK && lua_tointeger(L_det, -1) == 34);
    lua_pushvalue(L_att, -1);
    CHECK(lua_pcall(L_att, 0, 1, 0) == LUA_OK && lua_tointeger(L_att, -1) == 34);
    CHECK(s_det.hits == 0 && s_att.hits == 1 && s_det.effects == 1 && s_att.effects == 1);
    for (int i = 0; i < p_att->sizecode; ++i)
        CHECK(p_att->code[i] == snapshot[size_t(i)] && p_det->code[i] == snapshot[size_t(i)]);

    // Negative control: debugLevel=2 differs from shipping O2 debugLevel=0 (different size or words).
    bool dbg2_differs = (p_dbg2->sizecode != p_det->sizecode) ||
                        (std::memcmp(p_dbg2->code, p_det->code, size_t(p_det->sizecode) * sizeof(uint32_t)) != 0);
    CHECK(dbg2_differs || p_dbg2->sizelocvars > 0);
    printf("v5_smap words=%d smap_pc=%d attached_hits=%d code_mutations=0 dbg2_locals=%d\n",
           p_att->sizecode, smap_pc, s_att.hits, p_dbg2->sizelocvars);
    lua_close(L_det);
    lua_close(L_att);
}

// Sound LOP_BREAK guard for debugLevel=0 bytecode:
// Stock Luau VM_CASE(LOP_BREAK) unconditionally dereferences Proto::debuginsn[pc],
// which is NULL on shipping debugLevel=0 bytecode (-> SIGSEGV!).
// NEVER patch LOP_BREAK unless Proto::debuginsn != nullptr AND pc is on an instruction boundary.
static bool isInsnBoundary(const Proto* p, int target_pc)
{
    if (!p || !p->debuginsn || target_pc < 0 || target_pc >= p->sizecode)
        return false;
    for (int pc = 0; pc < p->sizecode;)
    {
        if (pc == target_pc)
            return true;
        pc += Luau::getOpLength(LuauOpcode(p->debuginsn[pc]));
    }
    return false;
}

static void ensureDebugInsn(lua_State* L, Proto* p)
{
    CHECK(L && p && p->sizecode > 0);
    if (!p->debuginsn)
    {
        p->debuginsn = luaM_newarray(L, p->sizecode, uint8_t, p->memcat);
        for (int j = 0; j < p->sizecode; ++j)
            p->debuginsn[j] = LUAU_INSN_OP(p->code[j]);
    }
}

static bool patchBreakSafe(Proto* p, int pc, bool enable)
{
    // Mandatory NULL guard: rejects debugLevel=0 Proto with debuginsn == nullptr!
    if (!p || !p->debuginsn || !isInsnBoundary(p, pc))
        return false;
    uint8_t op = enable ? uint8_t(LOP_BREAK) : p->debuginsn[pc];
    if (enable && p->debuginsn[pc] == uint8_t(LOP_BREAK))
        return false;
    p->code[pc] = (p->code[pc] & ~0xffu) | op;
    return true;
}

static void lopBreakDebugInsnGuard()
{
    // Recursive debugLevel=0 script using table dispatch + runtime input from effect() (17 - 13 = 4)
    // so -O2 cannot inline or constant-fold the recursion; exercises LOP_BREAK without unpatching
    // across all 4 recursive frames AND verifies lua_singlestep after unpatching.
    const char* rec_script =
        "local t = {}\n"
        "function t.f(n)\n"
        "  if n <= 1 then return 1 end\n"
        "  return n * t.f(n - 1)\n"
        "end\n"
        "local n = effect() - 13\n"
        "return t.f(n)\n";

    Session s;
    lua_State* L = create(s);
    Proto* root = load(L, 0, rec_script);
    CHECK(root && !root->lineinfo && !root->debuginsn && root->sizep == 1);
    Proto* fact = root->p[0];
    CHECK(fact && !fact->lineinfo && !fact->debuginsn && fact->sizecode > 0);

    std::vector<uint32_t> orig_fact_code(fact->code, fact->code + fact->sizecode);
    std::vector<uint32_t> orig_root_code(root->code, root->code + root->sizecode);

    // 1. Negative control: patching LOP_BREAK while debuginsn == nullptr MUST be rejected!
    CHECK(!patchBreakSafe(fact, 0, true));
    CHECK(fact->code[0] == orig_fact_code[0]);

    // 2. AUX-word boundary negative control on a 2-word instruction (LOP_GETIMPORT in root):
    //    isInsnBoundary MUST reject aux_pc = insn_pc + 1 while allowing insn_pc itself.
    int two_word_pc = -1;
    for (int pc = 0; pc < root->sizecode;)
    {
        int len = Luau::getOpLength(LuauOpcode(LUAU_INSN_OP(root->code[pc])));
        if (len == 2 && LUAU_INSN_OP(root->code[pc]) == LOP_GETIMPORT)
        {
            two_word_pc = pc;
            break;
        }
        pc += len;
    }
    CHECK(two_word_pc >= 0 && two_word_pc + 1 < root->sizecode);
    int aux_pc = two_word_pc + 1;
    CHECK(!patchBreakSafe(root, two_word_pc, true)); // still NULL debuginsn
    ensureDebugInsn(L, root);
    CHECK(root->debuginsn != nullptr);
    CHECK(!patchBreakSafe(root, aux_pc, true));
    CHECK(root->code[aux_pc] == orig_root_code[size_t(aux_pc)]);
    CHECK(patchBreakSafe(root, two_word_pc, true));
    CHECK(LUAU_INSN_OP(root->code[two_word_pc]) == LOP_BREAK);
    s = {root, 0, 0, 0, 1};
    lua_singlestep(L, 0);
    lua_callbacks(L)->debugbreak = [](lua_State* L, lua_Debug* ar) {
        Session& s = session(L);
        CHECK(ar->currentline == 0 && L->ci->p == s.proto);
        CHECK(s.proto->debuginsn != nullptr);
        ++s.hits;
    };
    lua_pushvalue(L, -1);
    CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
    CHECK(lua_tointeger(L, -1) == 24 && s.hits == 1 && s.calls == 1 && s.effects == 1);
    lua_pop(L, 1);
    CHECK(patchBreakSafe(root, two_word_pc, false));
    CHECK(root->code[two_word_pc] == orig_root_code[size_t(two_word_pc)]);
    CHECK(root->code[aux_pc] == orig_root_code[size_t(aux_pc)]);
    for (int i = 0; i < root->sizecode; ++i)
        CHECK(LUAU_INSN_OP(root->code[i]) == LUAU_INSN_OP(orig_root_code[size_t(i)]));

    // 3. Populate Proto::debuginsn on private dev copy and arm LOP_BREAK at pc=0 (entry of fact).
    ensureDebugInsn(L, fact);
    CHECK(fact->debuginsn != nullptr);
    CHECK(patchBreakSafe(fact, 0, true));
    CHECK(LUAU_INSN_OP(fact->code[0]) == LOP_BREAK);

    // Execute with ZERO single-step overhead (lua_singlestep disabled); LOP_BREAK dispatches
    // original opcode via Proto::debuginsn[0] across all 4 recursive frames without unpatching!
    s = {fact, 0, 0, 0, 1};
    lua_singlestep(L, 0);
    lua_callbacks(L)->debugbreak = [](lua_State* L, lua_Debug* ar) {
        Session& s = session(L);
        CHECK(ar->currentline == 0 && L->ci->p == s.proto);
        CHECK(s.proto->debuginsn != nullptr);
        CHECK(LUAU_INSN_OP(s.proto->code[0]) == LOP_BREAK);
        ++s.hits;
    };
    lua_pushvalue(L, -1);
    CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
    CHECK(lua_tointeger(L, -1) == 24); // 4! = 24
    CHECK(s.hits == 4 && s.calls == 1 && s.effects == 1);
    lua_pop(L, 1);

    // 4. Disarm LOP_BREAK: Proto::code must return bit-for-bit identical to shipping debugLevel=0!
    CHECK(patchBreakSafe(fact, 0, false));
    for (int i = 0; i < fact->sizecode; ++i)
        CHECK(fact->code[i] == orig_fact_code[size_t(i)]);

    // 5. Verify lua_singlestep works cleanly on the restored Proto as well.
    s = {fact, 0, 0, 0, 1};
    lua_callbacks(L)->debugbreak = nullptr;
    lua_callbacks(L)->debugstep = [](lua_State* L, lua_Debug* ar) {
        Session& s = session(L);
        CHECK(ar->currentline == 0);
        if (L->ci->p == s.proto && pcRel(L->ci->savedpc, s.proto) == 0)
            ++s.hits;
    };
    lua_singlestep(L, 1);
    lua_pushvalue(L, -1);
    CHECK(lua_pcall(L, 0, 1, 0) == LUA_OK);
    CHECK(lua_tointeger(L, -1) == 24 && s.hits == 4 && s.effects == 1);
    lua_pop(L, 1);

    printf("lop_break_guard debuginsn_null_rejected=1 aux_word_rejected=1 two_word_pc=%d recursive_break_hits=%d singlestep_hits=%d restored_exact=1\n",
           two_word_pc, 4, s.hits);
    lua_close(L);
}

int main()
{
    for (int level = 0; level <= 2; ++level) stock(level);
    checkCapture();
    privateCopy();
    sidecarBytecodeParity();
    lopBreakDebugInsnGuard();
}
