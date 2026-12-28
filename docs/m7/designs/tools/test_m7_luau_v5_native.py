"""Native C++ / Rust verification suite for Sapphire Luau v5.9 runtime, security, ABI & 15-gate benchmarks."""
from concurrent.futures import ThreadPoolExecutor
import copy
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from . import luau_check, m7_api, m7_dispatch
    from .luau_vm import v5_bench
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_dispatch
    from luau_vm import v5_bench

HERE = Path(__file__).resolve().parent


def _has_luau_toolchain() -> bool:
    if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
        return False
    try:
        luau_check.luau_source()
        return True
    except RuntimeError:
        return False


def _codes_in_source(members, codes) -> dict:
    """{member: SapphireError codes that its C++ function can return}, read from the source of the runner.

    Follows the calls of each function into the other functions of luau_runner.cpp and slab_alloc.hpp. A method
    is found by its name alone, so the result can hold a code too many but not one too few."""
    word = re.compile(r'"(?:\\.|[^"\\\n])*"|//[^\n]*|/\*.*?\*/', re.S)
    header, runner = (word.sub(lambda m: m[0] if m[0][0] == '"' else " ", path.read_text(encoding="utf-8"))
                      for path in (HERE / "luau_vm" / "slab_alloc.hpp", HERE / "luau_runner.cpp"))
    text = header + runner
    brace = re.compile(r'"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])+\'|[{}]')

    def block(start):
        depth = 0
        for m in brace.finditer(text, start):
            depth += {"{": 1, "}": -1}.get(m[0], 0)
            if depth == 0:
                return text[start:m.end()]
        raise ValueError("unbalanced braces")

    functions = {}  # name -> [(position, body, is a lambda)]
    head = re.compile(r"\bauto (\w+) = \[[^\]\n]*\]\([^{};]*\{"
                      r"|^ {0,4}(?:template<[^\n]*>\n)?(?:static |inline |constexpr )*(?:const )?[\w:]+(?:<[^<>\n]*>)?[ *&]+"
                      r"(\w+)\([^;{}]*\)(?: const)?(?: noexcept)?\s*\{", re.M)
    for m in head.finditer(text):
        name = m[1] or m[2]
        if name not in ("if", "for", "while", "switch", "return"):
            functions.setdefault(name, []).append((m.start(), block(m.end() - 1), bool(m[1])))
    literal = re.compile(r'(?:lua_pushliteral\(L, |lua_pushstring\(L, |return |[?:=] )"([a-z0-9_]+)"')
    call = re.compile(r"(\.|->|\b)(\w+)(?:<\w+>)?\(")

    def visible(name, position, method):
        found = functions.get(name, [])
        return [f for f in found if not f[2]] if method else [f for f in found if f[0] <= position][-1:]

    def collect(function, seen):
        if function[0] in seen:
            return set()
        seen.add(function[0])
        out = set()
        for access, name in call.findall(function[1]):
            if name != "materials_full_code":  # its code depends on the member: test_full_pools_return_listed_codes
                for callee in visible(name, function[0], access != ""):
                    out |= collect(callee, seen)
        listed = re.findall(r'full_pool_as\(.*, "(\w+)"\);', function[1])
        if listed:  # the runner replaces the host's "pool_exhausted" by the code of this member
            out = out - {"pool_exhausted"} | set(listed)
        return out | codes.intersection(literal.findall(function[1]))

    registered = []  # (position, table, member, function)
    for m in re.finditer(r"luaL_Reg (\w+)\[\] = \{", text):
        # The table goes to a helper with its name, or into a loop that ends with lua_setglobal.
        table = (re.compile(r'\w+\(L, "(\w+)", ' + m[1] + r"\b").search(text, m.end())
                 or re.compile(rf'= {m[1]};.*?lua_setglobal\(L, "(\w+)"\)', re.S).search(text, m.end()))
        if table:
            registered += [(m.start(), table[1], *row) for row in re.findall(r'\{"(\w+)", (\w+)\}', block(m.end() - 1))]
    owner = re.compile(r'(?:lua_setfield\(L, -2, |lua_setglobal\(L, )"(\w+)"')
    for m in re.finditer(r'lua_pushcfunction\(L, (\w+), "(\w+)"\)', text):
        for table in owner.finditer(text, m.end()):
            if {f"{table[1]}.{m[2]}", f"Stage.{table[1]}.{m[2]}"} & members:
                registered.append((m.start(), table[1], m[2], m[1]))
                break
    out = {}
    for position, table, member, function in registered:
        for name in (f"{table}.{member}", f"Stage.{table}.{member}"):
            if name in members and visible(function, position, False):
                out.setdefault(name, set()).update(collect(visible(function, position, False)[0], set()))
                break
    return out


class LuauV5RunnerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if not _has_luau_toolchain():
            raise unittest.SkipTest("Offline Luau C++17 toolchain not available")
        cls.runner = luau_check.build()

    def test_v5_sim_and_stage_minimal_stdlib_handle64_qbuf_batchview_and_zero_hook_allocs(self):
        shared_script = """
assert(os == nil and io == nil and debug == nil and coroutine == nil)
assert(math.random == nil and math.randomseed == nil and math.noise == nil)
assert(SapphireV5.fp_deterministic())

-- G2 deterministic math & vector (RNE round, canonical +0.0 & +qNaN, DET_VEC_NORM)
assert(math.lerp(0, 10, 0.5) == 5)
assert(math.lerp(-0.0, 0.0, 1.0) == 0.0 and (1 / math.lerp(-0.0, 0.0, 1.0)) > 0)
assert(math.floor(-0.0) == 0.0 and (1 / math.floor(-0.0)) > 0)
assert(math.ceil(-0.0) == 0.0 and (1 / math.ceil(-0.0)) > 0)
assert(math.abs(-0.0) == 0.0 and (1 / math.abs(-0.0)) > 0)
assert(math.sqrt(-0.0) == 0.0 and (1 / math.sqrt(-0.0)) > 0)
assert(math.round(2.5) == 2 and math.round(3.5) == 4)
assert(math.round(-0.1) == 0.0 and (1 / math.round(-0.1)) > 0)
local nan_a = math.min(0 / 0, 1)
local nan_b = math.min(1, 0 / 0)
assert(nan_a ~= nan_a and nan_b ~= nan_b)
local nan_s = math.sign(0 / 0)
assert(nan_s ~= nan_s)
local vn = vector.normalize(vector.create(3, 4, 0))
assert(math.abs(vn.x - 0.6) < 1e-6 and math.abs(vn.y - 0.8) < 1e-6 and vn.z == 0)
local vzero = vector.normalize(vector.create(0, 0, 0))
assert(vzero.x ~= vzero.x and vzero.y ~= vzero.y and vzero.z ~= vzero.z)
assert(string.len("sapphire") == 8 and string.sub("sapphire", 1, 3) == "sap")

-- Canonical LUTAG 0..7 handles & D35 §1.1/§5.1 HandleKind IDs (1,2,193,201,203)
local actor = Handle64.actor(42, 7)
local ent = Handle64.entity(99, 12)
local obj = Handle64.object(55, 3)
local fact = Handle64.fact(4095, 1000001)
local zone = Handle64.zone(8, 2)
local quest = Handle64.quest(19, 4)
local anim = Handle64.anim(33, 5)
assert(typeof(actor) == "Actor" and typeof(ent) == "Entity")
assert(typeof(obj) == "ObjectId" and typeof(fact) == "FactId")
assert(typeof(zone) == "ZoneHandle" and typeof(quest) == "QuestId" and typeof(anim) == "AnimHandle")
assert(Handle64.index(actor) == 42 and Handle64.gen(actor) == 7 and Handle64.kind(actor) == 2)
assert(Handle64.index(ent) == 99 and Handle64.gen(ent) == 12 and Handle64.kind(ent) == 1)
assert(Handle64.kind(zone) == 33)
assert(Handle64.kind(obj) == 193 and Handle64.kind(quest) == 201 and Handle64.kind(fact) == 203)
assert(Handle64.index(fact) == 4095 and Handle64.gen(fact) == 1000001)
local rb = Handle64.rigid_body(5, 2)
local jh = Handle64.joint(6, 2)
local sv = Handle64.sensor(7, 2)
local vh = Handle64.vehicle(0, 1)
assert(typeof(rb) == "RigidBody" and Handle64.kind(rb) == 4)
assert(typeof(jh) == "JointHandle" and Handle64.kind(jh) == 5)
assert(typeof(sv) == "SensorVolume" and Handle64.kind(sv) == 6)
assert(typeof(vh) == "Vehicle" and Handle64.kind(vh) == 7)

-- Single-value BitMask64<T> must survive multi-arg calls without truncation.
local function combine_masks(a, b, tag)
    assert(typeof(a) == "BitMask64" and typeof(b) == "BitMask64" and tag == "ok")
    return Handle64.bitmask_or(a, b)
end
local m = combine_masks(Handle64.bitmask(1, 0), Handle64.bitmask(0, 1), "ok")
assert(Handle64.bitmask_has(m, 0) and Handle64.bitmask_has(m, 32) and Handle64.bitmask_count(m) == 2)

-- Define.action supports both canonical (name, spec) and table ({key, sim_signal}) forms
Define.action("whistle", { signal = "combat.surge" })
Define.action({ key = "dash", sim_signal = "combat.dash" })

-- Pinned BatchView zero-copy buffer SoA (int32 HP > 65,535, vel_buf, capacity, canonical 3-arg aoe_apply_batch!)
local v0 = vector.create(0, 0, 0)
local bv = Query.batch_view(v0, 20, 64)
assert(typeof(bv) == "BatchView" and bv:count() == 64 and bv.capacity == 1024)
assert(typeof(bv:actor_at(1)) == "Actor" and bv:actor_at(65) == nil)
assert(bv:hp_at(1) == 100000 and buffer.readi32(bv.hp_buf, 0) == 100000)
assert(buffer.len(bv.entity_buf) == 1024 * 8)
assert(buffer.readf32(bv.pos_x_buf, 0) == 1.0 and buffer.len(bv.vel_buf) == 1024 * 12)
-- Canonical v5.1 3-arg signature: Combat.aoe_apply_batch(view, mask, spec)
assert(Combat.aoe_apply_batch(bv, bv:to_mask64(), { amount = 35, gauge_amount = 2 }) == nil)
assert(SapphireV5.staged_cmds() >= 64)

-- Legacy QueryBuffer64 + S3 read-only snapshot check + zero-alloc steady hook probe
local arr = {10, 20, 30}
local applied_total = 0
local iter_sum = 0
Rule.on("combat.surge", { atomic = true, coalesce = "per_tick" }, function(ev)
    assert(typeof(ev) == "Actor")
    for _, v in ipairs(arr) do
        iter_sum += v
    end
    local qb = Query.batch_actors_near(v0, 10, 8)
    assert(typeof(qb) == "QueryBuffer64" and QueryBuffer64.count(qb) == 8)
    assert(typeof(QueryBuffer64.actor_at(qb, 0)) == "Actor")
    assert(typeof(QueryBuffer64.to_mask64(qb)) == "BitMask64")
    local hp_before = QueryBuffer64.hp_at(qb, 0)
    if Combat.aoe_damage_and_gauge(qb, 25, 10) == nil then applied_total += QueryBuffer64.count(qb) end
    -- S3 immutability: QueryBuffer64 snapshot is NEVER mutated in place!
    assert(QueryBuffer64.hp_at(qb, 0) == hp_before)
end)

local qb_idl = Query.batch_actors_near(v0, 10, 8)
local idl_err = Combat.aoe_damage_and_gauge(QueryBuffer64.to_mask64(qb_idl), {
    amount = 21,
    kind = "arcane",
    gauge = "arcane",
    gauge_amount = 1,
})
assert(idl_err == nil)

-- Warm once, then assert strictly zero allocations (onallocate == 0) across 100 hooks (including ipairs!).
Rule.emit("combat.surge", actor)
SapphireV5.begin_hook_probe()
for i = 1, 100 do
    Rule.set_tick(1000 + i)
    Rule.emit("combat.surge", actor)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "steady hook allocated")
assert(applied_total == 808 and iter_sum == 6060)
"""
        sim_extra = """
-- SAP002/SAP021: pairs, next, pcall, string.format, utf8, and Stage strictly omitted from v5-sim!
assert(utf8 == nil and pairs == nil and next == nil and pcall == nil and string.format == nil and Stage == nil)
"""
        stage_extra = """
assert(utf8 ~= nil and pairs ~= nil and next ~= nil and pcall ~= nil and string.format ~= nil and Stage ~= nil)
assert(string.format("fps=%.1f hits=%d tag=%s %%", 60.0, 8, "ok") == "fps=60.0 hits=8 tag=ok %")
-- Cross-arch safe negative %x (two's complement 64-bit, no ARM64/x86 UB)
assert(string.format("%x", -1) == "ffffffffffffffff")
-- No 127 B truncation on long formatted strings
local long_s = string.format("%200s", "abc")
assert(string.len(long_s) == 200 and string.sub(long_s, 198, 200) == "abc")
-- Reject invalid snprintf flag combos & missing args cleanly via pcall (no longjmp UB!)
local ok1 = pcall(function() return string.format("%#s", "x") end)
local ok2 = pcall(function() return string.format("%#d", 5) end)
local ok3 = pcall(function() return string.format("%d %d", 1) end)
assert(not ok1 and not ok2 and not ok3)
-- Canonical nan / inf / +0.0
assert(string.format("%.1f %f %f", -0.0, 0 / 0, 1 / 0) == "0.0 nan inf")
-- SapphireHostApi v5.2 Stage resource Handle64 kinds (132/133/139/140 under LUTAG 4) & ST8 one-way ratchet!
assert(MaterialParam.EMISSIVE_R == 4 and MaterialParam.ROUGHNESS == 9)
local h_decal = Stage.decal.spawn("decal:scorch", vector.create(0, 0, 0), vector.create(0, 1, 0), 1.0)
local h_light = Stage.light.spawn_point(vector.create(0, 2, 0), vector.create(1, 1, 1), 2.0, 8.0)
local h_mat   = Stage.material.create_instance("mat:hero")
local h_mesh  = Stage.mesh.create_instance_batch("mesh:pillar", 16)
assert(Handle64.kind(h_decal) == 132 and Handle64.kind(h_light) == 133)
assert(Handle64.kind(h_mat) == 139 and Handle64.kind(h_mesh) == 140)
Stage.post.set_strobe_guard(true)
Stage.post.set_strobe_guard(false)
local sb = Stage.post.strobe_budget()
assert(sb.reduced_flashes_active == true and sb.max_flashes_per_sec == 1)
assert(Stage.post.trigger_impact_frame("dual_color_pop", 0.4) == nil)
assert(Stage.post.trigger_impact_frame("dual_color_pop", 0.4) == "strobe_clamped")
-- Zero-alloc batched render push probe (MatParamCmd16 + DecalCmd48 + InstanceXform48)
local mat_buf = buffer.create(2 * 16)
local inst_buf = buffer.create(4 * 48)
local decal_buf = buffer.create(2 * 48)
Stage.render.pack_handle(mat_buf, 0, h_mat)
buffer.writeu16(mat_buf, 8, 0)
buffer.writeu8(mat_buf, 10, MaterialParam.ROUGHNESS)
buffer.writeu8(mat_buf, 11, 2)
buffer.writef32(mat_buf, 12, 0.25)
for i = 0, 1 do
    local off = i * 48
    buffer.writef32(decal_buf, off + 0, i * 2.0)
    buffer.writef32(decal_buf, off + 4, 0.0)
    buffer.writef32(decal_buf, off + 8, 0.0)
    buffer.writef32(decal_buf, off + 28, 1.0)
    buffer.writef32(decal_buf, off + 32, 1.0)
    buffer.writef32(decal_buf, off + 36, 1.0)
    buffer.writef32(decal_buf, off + 40, 1.0)
end
assert(Stage.material.set_batch(mat_buf, 1) == nil)
assert(Stage.mesh.submit_instances_buf("mesh:pillar", inst_buf, 4) == nil)
assert(Stage.decal.spawn_batch(decal_buf, 2) == nil)
SapphireV5.begin_hook_probe()
for _ = 1, 20 do
    assert(Stage.material.set_batch(mat_buf, 1) == nil)
    assert(Stage.mesh.submit_instances_buf("mesh:pillar", inst_buf, 4) == nil)
    assert(Stage.decal.spawn_batch(decal_buf, 2) == nil)
end
local s_evs, s_bytes, s_ext = SapphireV5.end_hook_probe()
assert(s_evs == 0 and s_bytes == 0 and s_ext == 0, "stage render batch allocated")
"""
        for mode, extra in (("v5-sim", sim_extra), ("v5-stage", stage_extra)):
            with self.subTest(mode=mode):
                proc = subprocess.run(
                    [str(self.runner), mode, "--stats", "v5_probe.luau"],
                    input=extra + shared_script,
                    text=True,
                    capture_output=True,
                    timeout=30,
                )
                self.assertEqual(proc.returncode, 0, proc.stderr)
                stats = json.loads(proc.stdout.strip())
                self.assertTrue(stats["fp_deterministic"])
                self.assertLess(stats["stdlib_bytes"], 18 * 1024)
                self.assertEqual(stats["os_allocs"], 0)
                self.assertEqual(stats["hook_ext_allocs"], 0)
                self.assertEqual(stats["hook_onallocate_events"], 0)
                self.assertEqual(stats["hook_onallocate_bytes"], 0)
                self.assertEqual(stats["rules_registered"], 1)
                self.assertEqual(stats["actions_defined"], 2)
                self.assertEqual(stats["batch_aoe_calls"], 103)
                self.assertEqual(stats["batch_targets_applied"], 880)
                if mode == "v5-stage":
                    self.assertTrue(stats["strobe_clamped"])
                    self.assertGreater(stats["stage_cmds_processed"], 0)

    def test_handle64_rejects_querybuf_and_bitmask_aslr_leak(self):
        # Security regression (N-01 + v5.4): TAG_QUERY_BUF (5), TAG_BITMASK64 (8),
        # TAG_STRUCT_REF64 (9), and TAG_KERNEL_HANDLE64 (10) must NEVER leak bits
        # or pass as handles through Handle64.index / Handle64.gen / Handle64.kind!
        cases = (
            'local qb = Query.batch_actors_near(vector.create(0,0,0), 10, 4); Handle64.index(qb)',
            'local qb = Query.batch_actors_near(vector.create(0,0,0), 10, 4); Handle64.gen(qb)',
            'local qb = Query.batch_actors_near(vector.create(0,0,0), 10, 4); Handle64.kind(qb)',
            'local m = Handle64.bitmask(1, 0); Handle64.index(m)',
            'local m = Handle64.bitmask(1, 0); Handle64.gen(m)',
            'local r = Struct.ref_sim(1, 1, 0); Handle64.index(r)',
            'local r = Struct.ref_sim(1, 1, 0); Handle64.gen(r)',
            'local r = Struct.ref_sim(1, 1, 0); Handle64.kind(r)',
            'local k = Jobs.define("seeker_step"); Handle64.index(k)',
            'local k = Jobs.define("seeker_step"); Handle64.gen(k)',
            'local k = Jobs.define("seeker_step"); Handle64.kind(k)',
        )
        results = luau_check.run_batch(
            "v5-sim",
            [(f"aslr_{i}.luau", src.encode("utf-8")) for i, src in enumerate(cases)],
            binary=self.runner,
        )
        for i, (rc, _out, err) in enumerate(results):
            with self.subTest(case=i):
                self.assertNotEqual(rc, 0, "Handle64 failed to reject non-handle lightuserdata!")
                self.assertIn(b"rejects non-handle lightuserdata", err)

    def test_rule_emit_reentrant_uaf_safe_priority_and_per_tick_coalesce(self):
        # Memory safety regression (N-02): Rule.on inside Rule.emit callback forces hs.rules
        # vector reallocation across lua_pcall -> must NOT UAF, must honor priority & coalesce!
        script = """
local order = {}
Rule.on("sig.reent", { priority = "flavor" }, function()
    order[#order + 1] = 2
end)
Rule.on("sig.reent", { priority = 0 }, function()
    order[#order + 1] = 0
    for i = 1, 40 do
        Rule.on("sig.extra", {}, function() end)
    end
end)
Rule.on("sig.reent", {}, function()
    order[#order + 1] = 1
end)
local n = Rule.emit("sig.reent")
assert(n == 3 and order[1] == 0 and order[2] == 1 and order[3] == 2)

-- Per-tick coalescing under explicit tick mode
local fired = 0
Rule.on("sig.coal", { coalesce = "per_tick" }, function()
    fired += 1
end)
Rule.set_tick(1)
Rule.emit("sig.coal")
Rule.emit("sig.coal")
assert(fired == 1)
Rule.set_tick(2)
Rule.emit("sig.coal")
assert(fired == 2)
"""
        proc = subprocess.run(
            [str(self.runner), "v5-sim", "reent.luau"],
            input=script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_branchless_u64_grant_denial_and_batch_mode_and_header_cache_key(self):
        # Verify C-01 fix: luau_check hashes slab_alloc.hpp into build cache key!
        includes = luau_check._collect_local_includes(luau_check.RUNNER)
        self.assertTrue(any(p.name == "slab_alloc.hpp" for p in includes), includes)

        # Verify branchless u64 capability denial (SAP005) and --batch execution
        items = [
            ("ok_a.luau", b'print("hello_a"); assert(1 + 1 == 2)'),
            ("deny_combat.luau", b'SapphireV5.set_grants(0); Query.batch_view(vector.create(0,0,0), 10, 4)'),
            ("ok_b.luau", b'local bv = Query.batch_view(vector.create(0,0,0), 10, 8); assert(bv:count() == 8)'),
        ]
        res = luau_check.run_batch("v5-sim", items, binary=self.runner)
        self.assertEqual(len(res), 3)
        self.assertEqual(res[0][0], 0)
        self.assertEqual(res[0][1], b"hello_a\n")
        self.assertNotEqual(res[1][0], 0)
        self.assertIn(b"SAP005", res[1][2])
        self.assertEqual(res[2][0], 0)

    def test_v52_stage_regressions_enums_grants_f16_and_decal_validation(self):
        # Regression checks for Wave 4A (#226) bugs #1-#4 + #6 on real Luau 0.740 v5-stage.
        script = """
-- #1: Canonical snake_case RenderWorkflow enum literals accepted, bogus rejected.
assert(Stage.render.set_workflow_defaults("standard_pbr") == nil)
assert(Stage.render.set_workflow_defaults("stylized_pbr") == nil)
assert(Stage.render.set_workflow_defaults("anime_character") == nil)
assert(Stage.render.set_workflow_defaults("bogus_workflow") == "invalid_arg")

-- #2: Canonical snake_case Tonemapper literals accepted cleanly.
Stage.post.set_tonemap("agx")
Stage.post.set_tonemap("khronos_pbr_neutral")
Stage.post.set_tonemap("anime_film")

-- #3: Missing Stage.render bindings present + per-domain submit_batch grants + full DecalCmd48 validation.
assert(type(Stage.render.set_style_preset) == "function")
assert(type(Stage.render.set_hero_light) == "function")
local bad_decal = buffer.create(48)
buffer.writef32(bad_decal, 28, 1.0)
buffer.writef32(bad_decal, 32, 1.0)
buffer.writef32(bad_decal, 36, 1.0)
buffer.writef32(bad_decal, 40, 0.0) -- hz == 0 must be rejected
assert(Stage.decal.spawn_batch(bad_decal, 1) == "invalid_arg")
buffer.writef32(bad_decal, 40, 1.0)
buffer.writef32(bad_decal, 20, 0 / 0) -- NaN qy must be rejected
assert(Stage.decal.spawn_batch(bad_decal, 1) == "invalid_arg")
buffer.writef32(bad_decal, 20, 0.0)
assert(Stage.decal.spawn_batch(bad_decal, 1) == nil)

-- #4: LightCmd32 IEEE-754 f16 intensity 0x3C00 (1.0) must NOT falsely trip ST8 strobe clamp!
local light_buf = buffer.create(32)
local lit = Stage.light.spawn_point(vector.create(0, 2, 0), vector.create(1, 1, 1), 1.0, 8.0)
buffer.writef32(light_buf, 12, 8.0)       -- radius_m = 8.0
buffer.writeu16(light_buf, 24, 0x3C00)    -- intensity_f16 = 1.0
buffer.writeu32(light_buf, 28, Handle64.index(lit)) -- stable_source_id
assert(Stage.light.submit_batch(light_buf, 1) == nil)

-- #3b: Stage.post.submit_batch requires ONLY Stage.post grant (bit 21 = 0x200000), NOT Stage.render!
local rbuf = buffer.create(16)
SapphireV5.set_grants(0, 0x200000)
assert(Stage.post.submit_batch(rbuf, 0) == nil)
assert(Stage.post.submit_batch(rbuf, 1) == "invalid_arg") -- wire id 0 is no command
local ok_render_denied = pcall(function() Stage.render.submit_batch(rbuf, 1) end)
assert(not ok_render_denied)
-- Stage.mesh.submit_batch requires ONLY Stage.mesh grant (bit 22 = 0x400000), NOT Stage.render!
SapphireV5.set_grants(0, 0x400000)
buffer.writeu16(rbuf, 0, 0x9605) -- MESH_SET_VISIBLE
assert(Stage.mesh.submit_batch(rbuf, 1) == nil)
assert(not pcall(function() Stage.material.submit_batch(rbuf, 1) end))
"""
        proc = subprocess.run(
            [str(self.runner), "v5-stage", "--stats", "v52_regressions.luau"],
            input=script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        stats = json.loads(proc.stdout.strip())
        self.assertFalse(stats["strobe_clamped"], "LightCmd32 0x3C00 (1.0 f16) falsely tripped ST8!")
        self.assertGreater(stats["stage_cmds_processed"], 0)

    def test_v53_native_physics_character_vehicles_canon_fp_and_grants(self):
        # Verify v5.3 native C++ Physics/Character/Vehicles/CollisionLayer bindings,
        # frozen 32B/48B binary wire ABI, SAP002 canonical float buffers, and 0 steady allocs.
        script = """
-- SAP002 canonical float buffer reads/writes (-0.0 -> +0.0, -qNaN -> +qNaN)
local fbuf = buffer.create(32)
buffer.writeu32(fbuf, 0, 0x80000000) -- raw -0.0f
buffer.writeu32(fbuf, 4, 0xFFC01234) -- raw -qNaN f32
local z32 = buffer.readf32(fbuf, 0)
assert(z32 == 0.0 and (1 / z32) > 0, "readf32 failed to canonicalize -0.0")
local n32 = buffer.readf32(fbuf, 4)
assert(n32 ~= n32)
buffer.writef32(fbuf, 0, -0.0)
buffer.writef32(fbuf, 4, n32)
assert(buffer.readu32(fbuf, 0) == 0x00000000, "writef32 stored negative zero")
assert(buffer.readu32(fbuf, 4) == 0x7FC00000, "writef32 did not canonicalize NaN to +qNaN")
buffer.writef64(fbuf, 8, -0.0)
assert(buffer.readu32(fbuf, 8) == 0 and buffer.readu32(fbuf, 12) == 0)

-- CollisionLayer constants & BitMask64 mask helper
assert(CollisionLayer.WORLD_STATIC == 0 and CollisionLayer.GRAPPLE_ANCHOR == 13 and CollisionLayer.CAMERA_BLOCK == 15)
local lmask = CollisionLayer.mask(CollisionLayer.WORLD_STATIC, CollisionLayer.TERRAIN, CollisionLayer.DYNAMIC_PROP)
assert(typeof(lmask) == "BitMask64" and Handle64.bitmask_count(lmask) == 3)

-- Frozen stride constants & RayReq32/RayHit32/PhysCmd32/BodyState48/WheelContact32 roundtrip
assert(Physics.RAY_REQ_STRIDE == 32 and Physics.RAY_HIT_STRIDE == 32 and Physics.PHYS_CMD_STRIDE == 32)
assert(Physics.BODY_STATE_STRIDE == 48 and Physics.WHEEL_CONTACT_STRIDE == 32 and Physics.CONTACT_EVENT_STRIDE == 48)
local ray_req = buffer.create(4 * 32)
local ray_hit = buffer.create(4 * 32)
local cmd_buf = buffer.create(4 * 32)
local h_buf = buffer.create(4 * 8)
local st_buf = buffer.create(4 * 48)
local wheel_buf = buffer.create(16 * 32)
local body0 = Handle64.rigid_body(0, 1)
local veh0 = Handle64.vehicle(0, 1)
Physics.pack_handle(h_buf, 0, body0)
Physics.pack_ray(ray_req, 0, vector.create(0.0, 2.0, 2.0), vector.create(1.0, 0.0, 0.0), 12.0, lmask)
assert(Physics.raycast_batch(ray_req, ray_hit, 1) == 1)
local ok, hit_ent, dist_m, hit_nrm, mat_id, hit_flags = Physics.unpack_ray_hit(ray_hit, 0)
assert(ok == true and hit_ent ~= nil and dist_m > 0.0 and hit_flags == 1 and mat_id >= 1)
assert(hit_nrm.x < -0.5)

Physics.pack_cmd(cmd_buf, 0, Physics.CMD_IMPULSE, body0, vector.create(8.0, 0.0, 0.0), 0.0, 1)
assert(Physics.submit_batch(cmd_buf, 1) == nil)
assert(Physics.read_bodies_batch(h_buf, st_buf, 1) == 1)
assert(buffer.readf32(st_buf, 20) > 0.0) -- lin_vel.x updated!

-- Character & Vehicles bindings (incl. f64 large-world platform_pose_dvec3 at +/-50 km!)
local actor = Handle64.actor(1, 1)
assert(Character.move_wish(actor, vector.create(4.0, 0.0, 2.0)) == nil)
assert(Character.is_grounded(actor) == true)
local g_ok, g_nrm, g_slope, g_mat, g_sup = Character.ground_state_fast(actor)
assert(g_ok == true and g_nrm.y == 1.0 and g_slope == 0.0 and g_mat == 1 and g_sup ~= nil)
local px, py, pz, qx, qy, qz, qw = Vehicles.platform_pose_dvec3(veh0)
assert(px == 49812.375 and py == 12.5 and pz == -49901.125 and qw == 1.0)
assert(Vehicles.wheel_contacts(veh0, wheel_buf, 16) == 16)
assert(buffer.readf32(wheel_buf, 16) >= 3400.0)
local v_ok, v_spd, v_rpm = Vehicles.drivetrain_state(veh0)
assert(v_ok == true and v_rpm >= 1200.0)
local in_w, wy, _wn, _wf, depth = Physics.sample_water(vector.create(0, -2.5, 0))
assert(in_w == true and wy == 0.0 and depth == 2.5)
local hlo, hhi = Physics.determinism_hash()
assert(hlo ~= 0 or hhi ~= 0)

-- Steady zero-alloc probe over 50 iterations of packed physics & wheel batch calls
SapphireV5.begin_hook_probe()
for _ = 1, 50 do
    Physics.pack_ray(ray_req, 0, vector.create(0.0, 2.0, 2.0), vector.create(1.0, 0.0, 0.0), 12.0, lmask)
    Physics.raycast_batch(ray_req, ray_hit, 1)
    local h_ok = Physics.unpack_ray_hit(ray_hit, 0)
    assert(h_ok == true)
    Physics.pack_cmd(cmd_buf, 0, Physics.CMD_IMPULSE, body0, vector.create(1.0, 0.0, 0.0), 0.0, 1)
    Physics.submit_batch(cmd_buf, 1)
    Vehicles.wheel_contacts(veh0, wheel_buf, 16)
end
local pevs, pbytes, pext = SapphireV5.end_hook_probe()
assert(pevs == 0 and pbytes == 0 and pext == 0, "v5.3 physics batch allocated in steady hook")
"""
        proc = subprocess.run(
            [str(self.runner), "v5-sim", "--stats", "v53_phys_probe.luau"],
            input=script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        stats = json.loads(proc.stdout.strip())
        self.assertEqual(stats["os_allocs"], 0)
        self.assertEqual(stats["hook_onallocate_events"], 0)

        # Canonical IDL Sim grant bit separation (P0-3):
        # bit 2 = sapphire.actor, bit 3 = sapphire.physics, bit 16 = sapphire.define, bit 28 = sapphire.vehicles
        grant_cases = [
            # Actor grant (1<<2) allows Actor.hp, denies Physics.submit_batch
            ("actor_only_ok.luau", b"SapphireV5.set_grants(4); assert(Actor.hp(Handle64.actor(1,1)) == 100)", 0),
            ("actor_denies_phys.luau", b"SapphireV5.set_grants(4); Physics.submit_batch(buffer.create(32), 1)", 1),
            # Physics grant (1<<3) allows Physics.submit_batch, denies Actor.hp & Vehicles
            ("phys_only_ok.luau", b"SapphireV5.set_grants(8); local b=buffer.create(32); Physics.pack_cmd(b,0,1,Handle64.rigid_body(0,1),vector.create(1,0,0),0,1); assert(Physics.submit_batch(b,1)==nil)", 0),
            ("phys_denies_actor.luau", b"SapphireV5.set_grants(8); Actor.hp(Handle64.actor(1,1))", 1),
            ("phys_denies_veh.luau", b"SapphireV5.set_grants(8); Vehicles.wheel_contacts(Handle64.vehicle(0,1), buffer.create(128), 4)", 1),
            # Define grant (1<<16 = 0x10000) allows Define.action, denies Physics
            ("define_only_ok.luau", b"SapphireV5.set_grants(0x10000); assert(Define.action('w', {signal='s'}) == 1)", 0),
            ("define_denies_phys.luau", b"SapphireV5.set_grants(0x10000); Physics.submit_batch(buffer.create(32), 1)", 1),
            # Vehicles grant (1<<28 = 0x10000000) allows Vehicles.wheel_contacts, denies Physics; bit 30 (ugc) MUST NOT grant Vehicles!
            ("veh_only_ok.luau", b"SapphireV5.set_grants(0x10000000); assert(Vehicles.wheel_contacts(Handle64.vehicle(0,1), buffer.create(128), 4) == 4)", 0),
            ("veh_denies_phys.luau", b"SapphireV5.set_grants(0x10000000); Physics.submit_batch(buffer.create(32), 1)", 1),
            ("ugc_bit30_denies_veh.luau", b"SapphireV5.set_grants(0x40000000); Vehicles.wheel_contacts(Handle64.vehicle(0,1), buffer.create(128), 4)", 1),
        ]
        res = luau_check.run_batch("v5-sim", [(n, s) for n, s, _ in grant_cases], binary=self.runner)
        for (name, _src, want_rc), (rc, _out, err) in zip(grant_cases, res):
            with self.subTest(grant_case=name):
                if want_rc == 0:
                    self.assertEqual(rc, 0, err.decode("utf-8", "replace"))
                else:
                    self.assertNotEqual(rc, 0)
                    self.assertIn(b"SAP005", err)

    def test_v54_native_jobs_value_structs_dom_isolation_and_grants(self):
        # Verify v5.4 native C++ Define.value_struct/soa_table, Struct (LUTAG 9, dom==0),
        # Jobs (LUTAG 10, L4), Stage.jobs (L5, dom==1), L4/L5 isolation, ST8 clamp, and 0 allocs!
        sim_script = """
local s_id = Define.value_struct("SeekerState", { px = "f32", py = "f32", pz = "f32", energy = "f32" })
local t_id = Define.soa_table("Seekers", "SeekerState", 512)
assert(s_id >= 1 and t_id >= 1)

local r0 = Struct.ref_sim(t_id, s_id, 0)
assert(typeof(r0) == "StructRef64" and Struct.dom(r0) == 0 and Struct.row(r0) == 0)
local px_init = Struct.get_f32(r0, 0)
assert(Struct.get_f32(r0, 0, 9999.0) == px_init) -- extra arg must never mutate!
Struct.set_f32(r0, 0, px_init + 0.5)
assert(math.abs(Struct.get_f32(r0, 0) - (px_init + 0.5)) < 1e-6)
assert(math.abs(Struct.read_f32(r0, 0) - (px_init + 0.5)) < 1e-6) -- compat alias

local k_l4 = Jobs.define("seeker_step")
assert(typeof(k_l4) == "KernelHandle64")
local e_sum = Jobs.enqueue_s2(k_l4, 1.0, 2.0, -1.0, 0.016, 36.0)
assert(e_sum > 0.0)
local st = Jobs.stats()
assert(st.l4_jobs == 1 and st.sim_cmds > 0 and st.reduce_threat == e_sum)

-- Zero-alloc steady probe across 50 L4 job + StructRef64 iterations
SapphireV5.begin_hook_probe()
for _ = 1, 50 do
    local cur = Struct.get_f32(r0, 0)
    Struct.set_f32(r0, 0, cur + 0.01)
    local es = Jobs.enqueue_s2(k_l4, 1.0, 2.0, -1.0, 0.016, 36.0)
    assert(es > 0.0)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.4 L4 jobs allocated in steady hook")
"""
        proc = subprocess.run(
            [str(self.runner), "v5-sim", "--stats", "v54_sim_jobs.luau"],
            input=sim_script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        stats = json.loads(proc.stdout.strip())
        self.assertEqual(stats["os_allocs"], 0)
        self.assertEqual(stats["hook_onallocate_events"], 0)

        stage_script = """
-- L4/L5 isolation inside v5-stage where both Struct/Jobs and Stage.jobs are visible
local r_l4 = Struct.ref_sim(1, 1, 0)
local r_l5 = Stage.jobs.ref_stage(2, 2, 0)
assert(typeof(r_l4) == "StructRef64" and Struct.dom(r_l4) == 0)
assert(typeof(r_l5) == "StructRef64" and Struct.dom(r_l5) == 1)

local k_l4 = Jobs.define("sim_k")
local k_l5 = Stage.jobs.define("flock_k")
assert(typeof(k_l4) == "KernelHandle64" and typeof(k_l5) == "KernelHandle64")

-- Positive L5 Stage.jobs path + ST8 light intensity clamp (<= 12.0)
local glow_before = Stage.jobs.get_f32(r_l5, 6)
assert(Stage.jobs.get_f32(r_l5, 6, 9999.0) == glow_before) -- extra arg must never mutate!
Stage.jobs.set_f32(r_l5, 6, 99.0)
assert(Stage.jobs.get_f32(r_l5, 6) <= 12.0)
assert(Stage.jobs.struct_read_f32(r_l5, 6) <= 12.0) -- compat alias
assert(glow_before > 0.0)
local emitted = Stage.jobs.enqueue(k_l5, 0.0, 4.0, 0.0, 0.016)
assert(emitted == 512)
local sst = Stage.jobs.stats()
assert(sst.l5_jobs == 1 and sst.stage_cmds == 512 and sst.strobe_clamped == true)

-- Negative controls: strict L4/L5 domain & kernel handle separation (SAP041 / SAP042)
local function has_substr(hay, needle)
    local hl = string.len(hay)
    local nl = string.len(needle)
    for i = 1, hl - nl + 1 do
        if string.sub(hay, i, i + nl - 1) == needle then
            return true
        end
    end
    return false
end
local ok1, err1 = pcall(function() Struct.get_f32(r_l5, 0) end)
local ok2, err2 = pcall(function() Struct.set_f32(r_l5, 0, 1.0) end)
local ok3, err3 = pcall(function() Stage.jobs.get_f32(r_l4, 0) end)
local ok4, err4 = pcall(function() Stage.jobs.set_f32(r_l4, 0, 1.0) end)
local ok5, err5 = pcall(function() Jobs.enqueue_s2(k_l5, 0, 0, 0, 0.016, 16) end)
local ok6, err6 = pcall(function() Stage.jobs.enqueue(k_l4, 0, 0, 0, 0.016) end)
assert(not ok1 and has_substr(tostring(err1), "SAP042"))
assert(not ok2 and has_substr(tostring(err2), "SAP042"))
assert(not ok3 and has_substr(tostring(err3), "SAP041"))
assert(not ok4 and has_substr(tostring(err4), "SAP041"))
assert(not ok5 and has_substr(tostring(err5), "SAP042"))
assert(not ok6 and has_substr(tostring(err6), "SAP041"))

-- Zero-alloc steady probe across 50 L5 Stage.jobs iterations
SapphireV5.begin_hook_probe()
for _ = 1, 50 do
    local g = Stage.jobs.get_f32(r_l5, 6)
    Stage.jobs.set_f32(r_l5, 6, g)
    assert(Stage.jobs.enqueue(k_l5, 0.0, 4.0, 0.0, 0.016) == 512)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.4 L5 stage jobs allocated in steady hook")
"""
        proc_s = subprocess.run(
            [str(self.runner), "v5-stage", "--stats", "v54_stage_jobs.luau"],
            input=stage_script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc_s.returncode, 0, proc_s.stderr)
        sstats = json.loads(proc_s.stdout.strip())
        self.assertEqual(sstats["os_allocs"], 0)
        self.assertEqual(sstats["hook_onallocate_events"], 0)

        # Grant enforcement: Flow (1<<27 = 0x08000000) for Jobs/Struct, Define (1<<16 = 0x10000) for Define.value_struct
        grant_cases = [
            ("flow_allows_jobs.luau", b"SapphireV5.set_grants(0x08000000); local k=Jobs.define('s'); assert(Jobs.enqueue_s2(k,0,0,0,0.016,16)>0)", 0),
            ("flow_denies_define_vs.luau", b"SapphireV5.set_grants(0x08000000); Define.value_struct('S', {})", 1),
            ("define_allows_vs.luau", b"SapphireV5.set_grants(0x10000); assert(Define.value_struct('S', {}) >= 1)", 0),
            ("define_denies_jobs.luau", b"SapphireV5.set_grants(0x10000); Jobs.define('s')", 1),
        ]
        gres = luau_check.run_batch("v5-sim", [(n, s) for n, s, _ in grant_cases], binary=self.runner)
        for (name, _src, want_rc), (rc, _out, err) in zip(grant_cases, gres):
            with self.subTest(v54_grant_case=name):
                if want_rc == 0:
                    self.assertEqual(rc, 0, err.decode("utf-8", "replace"))
                else:
                    self.assertNotEqual(rc, 0)
                    self.assertIn(b"SAP005", err)

    def test_v55_living_world_native_strict_sandbox_and_so6_guards(self):
        # 1. Strict --@stage sandbox: ZERO L4 Sim mutators, ZERO public Handle64 constructors,
        #    Stage material set_pbr/clearcoat/cel_rim do NOT corrupt slot+1, v5.5 Stage living-world APIs!
        strict_stage_script = """
assert(Combat == nil and Physics == nil and Character == nil and Vehicles == nil)
assert(Query == nil and Rule == nil and Define == nil and Struct == nil and Jobs == nil)
assert(World == nil and Social == nil and Politics == nil and Economy == nil and Living == nil and Fields == nil and Quest == nil and Actor == nil)
assert(Handle64.actor == nil and Handle64.entity == nil and Handle64.fact == nil and Handle64.polity == nil)
assert(type(Handle64.index) == "function" and type(Handle64.bitmask) == "function")
assert(math.fmod ~= nil) -- allowed in Stage

-- Material slot+1 corruption regression check (set_pbr, set_clearcoat, set_cel_rim on slot 10 must NOT touch slot 11!)
local h10 = Stage.material.create_instance("mat:slot10")
local slot10 = Handle64.index(h10)
Stage.material.create_instance("mat:slot11")
local before_next = {}
for p = 0, 27 do before_next[p] = SapphireV5.mat_param_at(slot10 + 1, p) end
assert(Stage.material.set_pbr(h10, 0, vector.create(1, 1, 1), 0.8, 0.35, 1.0) == nil)
assert(Stage.material.set_clearcoat(h10, 0, 0.5, 0.25) == nil)
assert(Stage.material.set_cel_rim(h10, 0, 0.4, 1.2, vector.create(1, 1, 1)) == nil)
for p = 0, 27 do assert(SapphireV5.mat_param_at(slot10 + 1, p) == before_next[p], "material helper corrupted slot + 1!") end

-- Stage v5.5 Living-World bindings & zero-alloc batch probe
assert(Stage.IS_DEV == true)
local yr, day, hr, mn, sea, tk = Stage.sim_read.calendar_fast()
assert(yr == 1 and day == 1 and hr == 8 and tk >= 100)
local nc, nm, np, nh = Stage.sim_read.worldsim_stats_fast()
assert(nc == 256 and nm == 64 and np == 32 and nh == 64)
local mkt_buf = buffer.create(64 * 32)
local pol_buf = buffer.create(32 * 48)
local pin_buf = buffer.create(8 * 32)
local terr_buf = buffer.create(8 * 4)
local d0 = SapphireV5.make_district(0, 1)
assert(typeof(d0) == "DistrictId" and Handle64.kind(d0) == 50)
assert(Stage.sim_read.market_ticker_buf(d0, mkt_buf, 64) == 8) -- the 8 commodities of one district
assert(Stage.sim_read.polity_summary_buf(pol_buf, 32) == 32)
local lflags = LivingDebugFlag.mask(LivingDebugFlag.DISTRICTS, LivingDebugFlag.MARKETS)
assert(typeof(lflags) == "BitMask64" and Handle64.bitmask_count(lflags) == 2)
Stage.debug.set_living_world_overlay(lflags)
assert(Stage.debug.draw_living_batch(pin_buf, 8) == nil)
assert(Stage.map.MAP_PIN_STRIDE == 32 and Stage.map.submit_pins_batch(pin_buf, 8) == nil)
Stage.map.set_territory_overlay(terr_buf, 8)
local p_cit, p_bps = Stage.profiler.worldsim_stats_fast()
assert(p_cit == 256 and p_bps == 9500)

SapphireV5.begin_hook_probe()
for _ = 1, 20 do
    Stage.sim_read.market_ticker_buf(d0, mkt_buf, 64)
    Stage.sim_read.polity_summary_buf(pol_buf, 32)
    Stage.map.submit_pins_batch(pin_buf, 8)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.5 stage living-world batch allocated")
"""
        proc_st = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "--test-probes", "--stats", "v55_strict_stage.luau"],
            input=strict_stage_script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc_st.returncode, 0, proc_st.stderr)
        st_stats = json.loads(proc_st.stdout.strip())
        self.assertEqual(st_stats["os_allocs"], 0)
        self.assertEqual(st_stats["hook_onallocate_events"], 0)

        # 2. Strict --@sim sandbox: NO math.fmod, NO public Handle64 constructors, Actor.health == Actor.hp,
        #    Rule.on string priorities + where/cooldown/confirmed_only/key/on_result, SO6 op>=0x8000 rejection,
        #    constant-time disclosure isolation, input barrier on World.time_skip_checked, and zero-alloc batching!
        strict_sim_script = """
assert(math.fmod == nil, "SAP002: math.fmod must be omitted in v5-sim!")
assert(Handle64.actor == nil and Handle64.fact == nil, "SAP050: public Handle64 constructors must be hidden!")

local c0 = SapphireV5.make_citizen(0, 1)
local c1 = SapphireV5.make_citizen(1, 1)
local p0 = SapphireV5.make_polity(0, 1)
local d0 = SapphireV5.make_district(0, 1)
assert(typeof(c0) == "CitizenId" and Handle64.kind(c0) == 192)
assert(typeof(p0) == "PolityId" and Handle64.kind(p0) == 71)
assert(typeof(d0) == "DistrictId" and Handle64.kind(d0) == 50)
assert(Actor.health(c0) == Actor.hp(c0))

-- Rule.on string priorities + where + cooldown + confirmed_only + key + on_result
local log = {}
Rule.on("lw.sig", { priority = "flavor" }, function() log[#log + 1] = "flavor" end)
Rule.on("lw.sig", { priority = "critical" }, function() log[#log + 1] = "critical" end)
Rule.on("lw.sig", { priority = "early" }, function() log[#log + 1] = "early" end)
Rule.on("lw.sig", { priority = "gameplay", where = function(ev) return ev.ok == true end, key = "k1",
                    on_result = function(r) log[#log + 1] = r end }, function() return "res_ok" end)
Rule.on("lw.sig", { priority = 2, confirmed_only = true }, function() log[#log + 1] = "conf" end)
SapphireV5.set_confirmed_tick(false)
Rule.emit("lw.sig", { ok = true, key = "k1" })
assert(#log == 4 and log[1] == "critical" and log[2] == "early" and log[3] == "res_ok" and log[4] == "flavor")
SapphireV5.set_confirmed_tick(true)
Rule.emit("lw.sig", { ok = false, key = "k1" })
assert(log[#log] == "conf")

-- Input barrier negative control on World.time_skip_checked
SapphireV5.set_confirmed_tick(false)
assert(World.time_skip_checked(5, "analytical_exact") == "unconfirmed_tick")
local _, d_before = World.calendar_fast()
assert(d_before == 1)
SapphireV5.set_confirmed_tick(true)
assert(World.time_skip_checked(5, "analytical_exact") == nil)
local _, d_after = World.calendar_fast()
assert(d_after == 6)

-- Constant-time 4-probe disclosure isolation
local good_f = SapphireV5.make_fact(100, 1)
local bad_f = SapphireV5.make_fact(999, 7)
local gv, gp = SapphireV5.lookup_disclosure(good_f)
local bv, bp = SapphireV5.lookup_disclosure(bad_f)
assert(gv == 0xD15C0001 and gp == 4 and bv == nil and bp == 4)

-- SO6 atomic batch guard: mixed 2-cmd batch [LW_OP_NEED_DELTA, 0x8001] rejected with ZERO mutation!
local function put_handle(buf, i, kind, idx) -- index @0, generation 1 and the kind byte @7
    buffer.writeu32(buf, i * 8, idx)
    buffer.writeu32(buf, i * 8 + 4, bit32.bor(1, bit32.lshift(kind, 24)))
end
local ids_buf = buffer.create(256 * 8)
for i = 0, 255 do put_handle(ids_buf, i, 192, i) end
local cit_buf = buffer.create(256 * Social.CITIZEN_STATE_STRIDE)
assert(Social.read_citizens_batch(ids_buf, cit_buf, 1) == 1)
local hunger_before = buffer.readu8(cit_buf, 8)
local cmd_buf = buffer.create(4 * Social.LIVING_CMD_STRIDE)
Social.pack_cmd(cmd_buf, 0, Social.LW_OP_NEED_DELTA, 0, 0, c0, c1, 25, 0)
Social.pack_cmd(cmd_buf, 1, 0x8001, 0, 0, c0, c1, 1, 0)
assert(Social.submit_batch(cmd_buf, 2) == "so6_denied")
assert(Social.read_citizens_batch(ids_buf, cit_buf, 1) == 1)
assert(buffer.readu8(cit_buf, 8) == hunger_before, "SO6 batch rejection must be atomic (0 mutations)!")
assert(Social.submit_batch(cmd_buf, 1) == nil)
assert(Social.read_citizens_batch(ids_buf, cit_buf, 1) == 1)
assert(buffer.readu8(cit_buf, 8) == hunger_before + 25)

-- Zero-alloc v5.5 living-world batch reads + kernel dispatch
local edge_buf = buffer.create(256 * Social.SOCIAL_EDGE_STRIDE)
local mkey_buf = buffer.create(64 * 4)
for i = 0, 63 do
    buffer.writeu16(mkey_buf, i * 4, i // 8)
    buffer.writeu16(mkey_buf, i * 4 + 2, i % 8)
end
local mkt_buf = buffer.create(64 * Economy.MARKET_ROW_STRIDE)
local pid_buf = buffer.create(32 * 8)
for i = 0, 31 do put_handle(pid_buf, i, 71, i) end
local pol_buf = buffer.create(32 * Politics.POLITY_STATE_STRIDE)
local hzn_buf = buffer.create(64 * 8)
for i = 0, 63 do put_handle(hzn_buf, i, 33, i) end
local hab_buf = buffer.create(64 * Living.HABITAT_ROW_STRIDE)
local fld_buf = buffer.create(64 * Fields.FIELD_SAMPLE_STRIDE)
local unif_buf = buffer.create(16)
for i = 0, 63 do buffer.writeu32(fld_buf, i * Fields.FIELD_SAMPLE_STRIDE + 12, 0x0F) end
local outc_buf = buffer.create(3 * Social.LIVING_CMD_STRIDE)
local k_lw = Jobs.define("living_district_step")
local wt = Struct.bind_world_table("ws/citizens_hot")
assert(wt.count == 256 and typeof(wt.row0) == "StructRef64")
-- The earlier +25 made citizen 0 hungry. Citizen 1 is hungry too, with wealth 1025.
Social.pack_cmd(cmd_buf, 0, Social.LW_OP_NEED_DELTA, 0, 0, c1, c0, 25, 0)
assert(Social.submit_batch(cmd_buf, 1) == nil)
buffer.writef32(unif_buf, 0, 1/60)
buffer.writei32(unif_buf, 4, 1000)
buffer.fill(outc_buf, 0, 0xAD)
local function refused(k, u, n, expected)
    local count, err = Jobs.dispatch_living_batch(k, u, outc_buf, n)
    assert(count == 0 and err == expected)
    for i = 0, 95 do assert(buffer.readu8(outc_buf, i) == 0xAD) end
end
refused(k_lw, unif_buf, 1, "batch_overflow")
refused(k_lw, unif_buf, 1.5, "invalid_arg")
refused(k_lw, outc_buf, 2, "invalid_arg")
refused(Jobs.define("seeker_step"), unif_buf, 2, "invalid_arg")
buffer.writei32(unif_buf, 4, 1001)
local n, err = Jobs.dispatch_living_batch(k_lw, unif_buf, outc_buf, 2)
assert(n == 1 and err == nil and buffer.readu32(outc_buf, 8) == 1)
buffer.writei32(unif_buf, 4, 1000)
-- An id that names no row gives a zero row; a real id gives its own row.
put_handle(ids_buf, 1, 192, 7)
put_handle(ids_buf, 2, 193, 2)
assert(Social.read_citizens_batch(ids_buf, cit_buf, 3) == 3)
assert(buffer.readu32(cit_buf, 48) == 7 and buffer.readu32(cit_buf, 96) == 0)
put_handle(ids_buf, 1, 192, 1)
put_handle(ids_buf, 2, 192, 2)
-- max_edges is an upper bound: only the edges that exist are written and counted.
local many_edges = buffer.create(300 * 32)
buffer.fill(many_edges, 0, 0xEE)
assert(Social.read_edges_batch(c0, many_edges, 300) == 256)
assert(buffer.readu32(many_edges, 256 * 32) == 0xEEEEEEEE)
assert(Social.read_edges_batch(SapphireV5.make_actor(1, 1), many_edges, 300) == 0)

SapphireV5.begin_hook_probe()
for _ = 1, 20 do
    assert(Social.read_citizens_batch(ids_buf, cit_buf, 256) == 256)
    assert(Social.read_edges_batch(c0, edge_buf, 256) == 256)
    assert(Economy.read_markets_batch(mkey_buf, mkt_buf, 64) == 64)
    assert(Politics.read_polities_batch(pid_buf, pol_buf, 32) == 32)
    assert(Living.read_habitats_batch(hzn_buf, hab_buf, 64) == 64)
    assert(Fields.sample_batch(fld_buf, 64) == 64)
    local rows, code = Jobs.dispatch_living_batch(k_lw, unif_buf, outc_buf, 2)
    assert(rows == 2 and code == nil)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.5 sim living-world batch allocated")
for i = 0, 1 do
    local off = i * 32
    assert(buffer.readu32(outc_buf, off) == 1 and buffer.readu32(outc_buf, off+4) == 0)
    assert(buffer.readu32(outc_buf, off+8) == i and buffer.readu32(outc_buf, off+12) == 0xC0000001)
    assert(buffer.readu32(outc_buf, off+16) == 0 and buffer.readu32(outc_buf, off+20) == 0)
    assert(buffer.readi32(outc_buf, off+24) == -48 and buffer.readi32(outc_buf, off+28) == 1000)
end
assert(buffer.readu32(outc_buf, 64) == 0xADADADAD)
assert(buffer.readu8(cit_buf, 8) == hunger_before + 25, "dispatch left the world untouched")
local after = buffer.create(buffer.len(cit_buf))
buffer.copy(after, 0, cit_buf)
for i = 0, 1 do
    local off = i * Social.CITIZEN_STATE_STRIDE + 8
    buffer.writeu8(after, off, buffer.readu8(after, off) - 48)
end
assert(Social.submit_batch(outc_buf, 2) == nil)
assert(Social.read_citizens_batch(ids_buf, cit_buf, 256) == 256)
for i = 0, buffer.len(cit_buf) - 1 do
    assert(buffer.readu8(cit_buf, i) == buffer.readu8(after, i), "submission changed bytes outside the two hunger deltas")
end
assert(Jobs.dispatch_living_batch(k_lw, unif_buf, outc_buf, 2) == 0)
"""
        proc_sim = subprocess.run(
            [str(self.runner), "v5-sim", "--strict-sandbox", "--test-probes", "--stats", "v55_strict_sim.luau"],
            input=strict_sim_script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc_sim.returncode, 0, proc_sim.stderr)
        sim_stats = json.loads(proc_sim.stdout.strip())
        self.assertEqual(sim_stats["os_allocs"], 0)
        self.assertEqual(sim_stats["hook_onallocate_events"], 0)

        # The native district key fixes a 64-lane job that can emit once per lane.
        # Omitted options select the cooked job. A smaller output limit remains valid.
        accepted = [
            'Jobs.define("living/district_morale_step")',
            'Jobs.define("living_district_step", {})',
            'Jobs.define("living/district_morale_step", {chunk=64, max_cmds_per_chunk_mc=64, max_cmds_per_chunk_da=64})',
            'Jobs.define("living_district_step", {max_cmds_per_chunk_da=128})',
            'Jobs.define("seeker_step", {max_cmds_per_chunk_mc=1, max_cmds_per_chunk_da=1})',
        ]
        refused = [f'Jobs.define("{key}", {{{field}}})' for key in ("living/district_morale_step", "living_district_step")
                   for field in ("chunk=63", "chunk=65", "max_cmds_per_chunk_mc=63", "max_cmds_per_chunk_mc=65",
                                 "max_cmds_per_chunk_da=63", "max_cmds_per_chunk_da=129", "max_cmds_per_chunk_da=64.5",
                                 "max_cmds_per_chunk_da='64'", "max_cmds_per_chunk_da=0/0")]
        cases = accepted + refused
        results = luau_check.run_batch("v5-sim", [(f"shape{i}.luau", src.encode()) for i, src in enumerate(cases)], binary=self.runner)
        self.assertEqual(len(results), len(cases))
        for src, (code, _, stderr) in zip(cases, results):
            with self.subTest(district_shape=src):
                if src in accepted:
                    self.assertEqual(code, 0, stderr)
                else:
                    self.assertNotEqual(code, 0)
                    self.assertIn(b"SAP040", stderr)

        # Retaining a handle or table view must not retain Social authority.
        setup = b'local k = Jobs.define("living/district_morale_step"); local v = Struct.bind_world_table("ws/citizens_hot"); '
        denied = luau_check.run_batch("v5-sim", [
            ("revoked.luau", setup + b'SapphireV5.set_grants(0x08000000); Jobs.dispatch_living_batch(k, buffer.create(12), buffer.create(32), 1)'),
            ("revoked-view.luau", setup + b'SapphireV5.set_grants(0x08000000); v:find_by_id(1)'),
            ("revoked-flow.luau", setup + b'SapphireV5.set_grants(0x200); Jobs.dispatch_living_batch(k, buffer.create(12), buffer.create(32), 1)'),
            ("flow-only.luau", b'SapphireV5.set_grants(0x08000000); Struct.bind_world_table("ws/citizens_hot")'),
        ], binary=self.runner)
        for code, _, stderr in denied:
            self.assertNotEqual(code, 0)
            self.assertIn(b"SAP005", stderr)

        # 3. Verify Physics.determinism_hash requires kGrantSimTest (1<<17) in addition to kGrantSimPhysics (1<<3)
        det_res = luau_check.run_batch(
            "v5-sim",
            [
                ("phys_only_denies_dethash.luau", b"SapphireV5.set_grants(0x08); Physics.determinism_hash()"),
                ("phys_plus_test_allows_dethash.luau", b"SapphireV5.set_grants(0x20008); local a,b = Physics.determinism_hash(); assert(a ~= 0 or b ~= 0)"),
            ],
            binary=self.runner,
        )
        self.assertNotEqual(det_res[0][0], 0)
        self.assertIn(b"SAP005", det_res[0][2])
        self.assertEqual(det_res[1][0], 0, det_res[1][2].decode("utf-8", "replace"))

    def test_v56_pillar5_native_sandbox_shipping_and_so6_guards(self):
        # 1. Shipping mode (--dev-mode=false + --strict-sandbox) in v5-stage:
        #    Stage.IS_DEV == false, Stage.debug/Stage.studio stripped (SAP007),
        #    atomic ST8/SO6 rejection, MapPinCmd32 NaN validation, zero-alloc steady batches!
        shipping_stage_script = """
local function contains(hay, needle)
    local hl, nl = #hay, #needle
    for i = 1, hl - nl + 1 do
        if string.sub(hay, i, i + nl - 1) == needle then return true end
    end
    return false
end

assert(Stage.IS_DEV == false, "Stage.IS_DEV must be false under --dev-mode=false")
assert(Coop == nil and Save == nil and Ugc == nil and LiveOps == nil, "SAP001: Sim globals leaked to strict --@stage")

local dbg_buf = buffer.create(2 * Stage.debug.DEBUG_TRACE_STRIDE)
local ok_dbg, err_dbg = pcall(function() return Stage.debug.submit_trace_batch(dbg_buf, 1) end)
assert(not ok_dbg and contains(tostring(err_dbg), "SAP007"), "Stage.debug must raise SAP007 in shipping")

local ok_stu, err_stu = pcall(function() return Stage.studio.begin_tx("shipping_probe") end)
assert(not ok_stu and contains(tostring(err_stu), "SAP007"), "Stage.studio must raise SAP007 in shipping")

local ok_prof, err_prof = pcall(function() Stage.profiler.counter_id(1, 42.0) end)
assert(not ok_prof and contains(tostring(err_prof), "SAP007"), "Stage.profiler.counter_id must raise SAP007 in shipping")

local ok_ws, err_ws = pcall(function() return Stage.profiler.worldsim_stats_fast() end)
assert(not ok_ws and contains(tostring(err_ws), "SAP007"), "Stage.profiler.worldsim_stats_fast must raise SAP007 in shipping")

-- Verify canonical v5_stage.d.luau ABI constants & return-tuple orders
assert(Stage.ui.UI_OP_RECT == 1 and Stage.ui.UI_OP_OPACITY == 2 and Stage.ui.UI_OP_SCALE == 3 and Stage.ui.UI_OP_ROT == 4)
assert(Stage.ui.UI_OP_TEXT_ID == 5 and Stage.ui.UI_OP_COLOR == 6 and Stage.ui.UI_OP_VISIBLE == 7 and Stage.ui.UI_OP_ANCHOR_PILL == 8)
assert(Stage.ui.focus_widget("hud_compass") == nil)
local bpm, beat, bar, beat_phase, cue_hash, quant_ms = Stage.audio.beat_info_fast()
assert(bpm == 120 and beat == 1 and bar == 1 and beat_phase == 0.25 and cue_hash == 42 and quant_ms == 4800)
local abod, sbod, ccnt, islands, bpe = Stage.sim_read.physics_stats_fast()
assert(abod > 0 and sbod == 128 and ccnt >= 0 and islands == 7 and bpe >= 0)
local hbuf = buffer.create(16)
assert(Stage.input.play_local_haptic_curve(hbuf) == nil)
assert(Stage.input.set_local_trigger_effect("right", "weapon", 0.2, 0.8) == nil)
assert(Stage.input.play_haptic_curve(1, hbuf) == "so6_denied", "foreign-slot haptic must return so6_denied")
assert(Stage.input.set_trigger_effect(1, "right", "weapon", 0.2, 0.8) == "so6_denied", "foreign-slot trigger must return so6_denied")
local cur_buf = buffer.create(32)
assert(Stage.loc.format_currency_q16_buf(655360, "gold", cur_buf, 0, 32) > 0)
assert(Stage.a11y.remap_conflict_count("combat") == 0)
assert(Stage.a11y.apply_remap_preset("one_handed") == nil)
assert(Stage.platform.request_pack_download("pack_hd_audio") == nil)

-- Verify MapPinCmd32 NaN payload validation (fixing prior unchecked buffer bug)
local pin_buf = buffer.create(Stage.map.MAP_PIN_STRIDE)
buffer.writef32(pin_buf, 0, 0 / 0)
assert(Stage.map.submit_pins_batch(pin_buf, 1) == "invalid_arg", "MapPinCmd32 NaN must be rejected")
buffer.writef32(pin_buf, 0, 12.5)
assert(Stage.map.submit_pins_batch(pin_buf, 1) == nil)

-- Atomic ST8 spring bypass (0x8000) & SO6 A11y consent bypass (0x8000)
local spr_buf = buffer.create(2 * Stage.ui.UI_SPRING_STRIDE)
Stage.ui.pack_spring_cmd(spr_buf, 0, 0, 0, 99.0, 0.0, 120.0, 14.0, 2)
Stage.ui.pack_spring_cmd(spr_buf, 1, 1, 0, 99.0, 0.0, 120.0, 14.0, 0x8000)
local _, _, _, _, _, pos_before = Stage.ui.hud_layout_fast(0)
assert(Stage.ui.submit_spring_batch(spr_buf, 2) == "strobe_clamped")
local _, _, _, _, _, pos_after = Stage.ui.hud_layout_fast(0)
assert(pos_after == pos_before, "ST8 rejection must be atomic (0 partial mutations)")

local a11y_buf = buffer.create(2 * Stage.a11y.A11Y_NODE_STRIDE)
Stage.a11y.pack_node_cmd(a11y_buf, 0, 0, 0, 100, 2, 1, 0, 0, 64, 32, 0.5, 1)
Stage.a11y.pack_node_cmd(a11y_buf, 1, 1, 0, 101, 2, 0x8000, 0, 0, 64, 32, 0.5, 1)
assert(Stage.a11y.submit_nodes_batch(a11y_buf, 2) == "so6_denied")

-- Zero-alloc steady v5.6 Stage UI/Audio/Loc/A11y/Telemetry batches
local ui_buf = buffer.create(4 * Stage.ui.UI_SPRING_STRIDE)
local aud_buf = buffer.create(4 * Stage.audio.AUDIO_CMD_STRIDE)
local loc_req = buffer.create(4 * Stage.loc.LOC_FORMAT_REQ_STRIDE)
local loc_out = buffer.create(4 * 32)
local a_ok_buf = buffer.create(4 * Stage.a11y.A11Y_NODE_STRIDE)
for i = 0, 3 do
    Stage.ui.pack_spring_cmd(ui_buf, i, i, 0, 20.0 + i, 0.0, 120.0, 14.0, 2)
    Stage.audio.pack_cmd(aud_buf, i, Stage.audio.AUD_OP_POS_VEL, 1, nil, vector.create(i, 1, 0), 0.8)
    buffer.writeu32(loc_req, i * 32 + 0, 100 + i)
    buffer.writeu16(loc_req, i * 32 + 6, 32)
    buffer.writeu32(loc_req, i * 32 + 8, i * 32)
    buffer.writei32(loc_req, i * 32 + 12, i * 10)
    Stage.a11y.pack_node_cmd(a_ok_buf, i, i, 0, 100 + i, 2, 1, 0, 0, 64, 32, 0.5, 1)
end
SapphireV5.begin_hook_probe()
for _ = 1, 20 do
    assert(Stage.ui.submit_spring_batch(ui_buf, 4) == nil)
    assert(Stage.audio.submit_batch(aud_buf, 4) == nil)
    assert(Stage.loc.format_batch_buf(loc_req, 4, loc_out) > 0)
    assert(Stage.a11y.submit_nodes_batch(a_ok_buf, 4) == nil)
    local rtt, _, loss = Stage.sim_read.coop_net_telemetry_fast()
    assert(rtt >= 0 and loss >= 0)
    local _w, _h, hz = Stage.platform.display_metrics_fast()
    assert(hz > 0)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.6 shipping stage batch allocated")
"""
        proc_ship = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "--dev-mode=false", "--stats", "v56_ship_stage.luau"],
            input=shipping_stage_script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc_ship.returncode, 0, proc_ship.stderr)
        ship_stats = json.loads(proc_ship.stdout.strip())
        self.assertEqual(ship_stats["os_allocs"], 0)
        self.assertEqual(ship_stats["hook_onallocate_events"], 0)

        # 2. Dev mode (Stage.IS_DEV == true) exercises Stage.studio TX + StudioTxHandle + MCP + runtime set_dev_mode(false)
        dev_stage_script = """
assert(Stage.IS_DEV == true)
local tx = Stage.studio.begin_tx("p5_edit")
assert(typeof(tx) == "StudioTxHandle", "begin_tx must return StudioTxHandle")
local sp_buf = buffer.create(Stage.studio.STUDIO_PATCH_STRIDE)
Stage.studio.pack_field_patch(sp_buf, 0, 42, 0, 0x1234, 1, 1.0, 2.0, 3.0, 4.0)
assert(Stage.studio.submit_field_patch_batch(tx, sp_buf, 1) == nil)
assert(Stage.studio.commit_tx(tx) == nil)
local locked, lock_owner, lock_gen = Stage.studio.ofpa_cell_lock_fast(4, 7)
assert(locked == true and lock_owner == 1 and lock_gen == 1)
local pie_on, pie_paused, pie_tick = Stage.studio.pie_state_fast()
assert(pie_on == true and pie_paused == false and pie_tick == 1)
Stage.studio.set_lookdev_mode("albedo_checker", 0.0)
Stage.studio.set_studio_overlay(StudioOverlayFlag.mask(StudioOverlayFlag.OFPA_CELLS, StudioOverlayFlag.UI_DAMAGE_TILES, StudioOverlayFlag.HEATMAP_T17A))
assert(Stage.studio.trigger_gpu_capture("p5_cap") == nil)
local mcp_in = buffer.create(16)
local mcp_out = buffer.create(32)
local mcp_n, mcp_err = Stage.studio.mcp_invoke_tool("sapphire_query_live", mcp_in, 16, mcp_out)
assert(mcp_n == 8 and mcp_err == nil)
local stg_us, bud_us = Stage.profiler.frame_budget_fast()
assert(stg_us == 420 and bud_us == 1500)
local aud_us, ui_us, n_voices, n_springs = Stage.profiler.audio_ui_stats_fast()
assert(aud_us == 14 and ui_us == 38 and n_voices == 64 and n_springs == 128)
local ccs_buf = buffer.create(64)
assert(Stage.debug.mcp_query_ccs_buf(0xFF, ccs_buf, 64) == 16)
assert(A11yFlag.SCREEN_READER == 0 and A11yFlag.MENU_TTS == 1 and A11yFlag.SDH_CAPTIONS == 2 and A11yFlag.HIGH_CONTRAST == 3)
assert(A11yFlag.REDUCE_MOTION == 4 and A11yFlag.PHOTOSENSITIVE_SAFE == 5 and A11yFlag.DYSLEXIA_FONT == 6 and A11yFlag.ONE_HANDED == 7)
assert(StudioOverlayFlag.OFPA_CELLS == 0 and StudioOverlayFlag.UI_DAMAGE_TILES == 1 and StudioOverlayFlag.AUDIO_PORTALS == 2)
assert(StudioOverlayFlag.CAUSAL_LINKS == 3 and StudioOverlayFlag.A11Y_BOUNDS == 4 and StudioOverlayFlag.HEATMAP_T17A == 5)
assert(typeof(A11yFlag.mask(A11yFlag.SCREEN_READER, A11yFlag.MENU_TTS, A11yFlag.PHOTOSENSITIVE_SAFE, A11yFlag.DYSLEXIA_FONT)) == "BitMask64")
assert(typeof(StudioOverlayFlag.mask(StudioOverlayFlag.OFPA_CELLS, StudioOverlayFlag.UI_DAMAGE_TILES, StudioOverlayFlag.HEATMAP_T17A)) == "BitMask64")
local sp_h = Stage.audio.spawn_sound_patch("wind_gust")
assert(typeof(sp_h) == "SoundPatchHandle")

-- Dynamic shipping flip via SapphireV5.set_dev_mode(false)
local function contains(hay, needle)
    local hl, nl = #hay, #needle
    for i = 1, hl - nl + 1 do
        if string.sub(hay, i, i + nl - 1) == needle then return true end
    end
    return false
end
SapphireV5.set_dev_mode(false)
local ok2, err2 = pcall(function() return Stage.studio.begin_tx("blocked") end)
assert(not ok2 and contains(tostring(err2), "SAP007"))
"""
        proc_dev = subprocess.run(
            [str(self.runner), "v5-stage", "v56_dev_stage.luau"],
            input=dev_stage_script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc_dev.returncode, 0, proc_dev.stderr)

        # 3. Sim strict sandbox: Coop/Save/Ugc complete_input_barrier + zero-alloc peer/LiveOps fastpaths
        sim_p5_script = """
assert(Stage == nil, "SAP001: Stage leaked to --@sim")
SapphireV5.set_confirmed_tick(false)
assert(Coop.is_predicted_tick() == true)
assert(Coop.request_calendar_vote(7, "analytical_exact") == "unconfirmed_tick")
assert(Save.request_checkpoint() == "unconfirmed_tick")
assert(Ugc.import_blueprint() == "unconfirmed_tick")

SapphireV5.set_confirmed_tick(true)
assert(Coop.is_confirmed_tick() == true)
assert(Coop.request_calendar_vote(7, "analytical_exact") == nil)
assert(Save.request_checkpoint() == nil)
assert(Ugc.import_blueprint() == nil)

local prof_id, max_players, active_players, auth_mask = Coop.profile_fast()
assert(prof_id == 1 and max_players == 4 and active_players == 4 and auth_mask == 1)
local peer_buf = buffer.create(max_players * Coop.COOP_PEER_ROW_STRIDE)
SapphireV5.begin_hook_probe()
for _ = 1, 20 do
    assert(Coop.read_peers_batch(peer_buf, max_players) == max_players)
    local p, mp = Coop.profile_fast()
    assert(p == 1 and mp == 4)
    local gen = Save.snapshot_meta_fast()
    assert(gen >= 2)
    local rev = LiveOps.content_revision_fast()
    assert(rev == 506)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.6 sim Coop/Save/LiveOps allocated")
"""
        proc_sim = subprocess.run(
            [str(self.runner), "v5-sim", "--strict-sandbox", "--test-probes", "--stats", "v56_sim_p5.luau"],
            input=sim_p5_script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc_sim.returncode, 0, proc_sim.stderr)
        sim_stats = json.loads(proc_sim.stdout.strip())
        self.assertEqual(sim_stats["os_allocs"], 0)
        self.assertEqual(sim_stats["hook_onallocate_events"], 0)

    def test_v57_procgen_native_runtime_sap024_tier_caps_and_g8_isolation(self):
        # 1. Strict --@stage v5.7 test: cross-mode KernelMath.noise_*, DynamicMeshHandle(150),
        #    DynamicTexHandle(151), SAP024 raw WGSL & 0x8000 rejection, G8 0x4000 readback
        #    rejection + L4 digest invariance, ML/MH compute fallback, ML pool caps, 0 steady allocs!
        stage_v57_script = """
assert(Craft == nil and Politics == nil and World == nil, "SAP001: Sim PCG leaked to strict --@stage")
assert(KernelMath.NOISE_TILE_REQ_STRIDE == 32)
assert(Stage.mesh.CORE_VERTEX_ML16_STRIDE == 16 and Stage.mesh.DYN_MESH_UPLOAD_STRIDE == 32)
assert(Stage.render.DYN_TEX_UPLOAD_STRIDE == 32 and Stage.render.CUSTOM_DISPATCH_STRIDE == 32)
assert(Stage.sim_read.WFC_CELL_STRIDE == 16)

-- Pure-integer cross-mode KernelMath.noise_*
local h1 = KernelMath.noise_hash2_u32(1337, 4, 7)
local h2 = KernelMath.noise_hash2_u32(1337, 4, 7)
assert(h1 == h2)
local v2 = KernelMath.noise_value2_q16(1337, 65536, 32768)
local g2 = KernelMath.noise_grad2_q16(1337, 65536, 32768)
local g3 = KernelMath.noise_grad3_q16(1337, 65536, 32768, 16384)
local wf1, wf2 = KernelMath.noise_worley2_q16(1337, 65536, 32768, "manhattan")
local fbm = KernelMath.noise_fbm2_q16(1337, 65536, 32768, 3, 131072, 32768, false)
assert(wf1 <= wf2 and v2 >= -65536 and v2 <= 65536 and g2 >= -131072 and g3 >= -262144 and fbm >= -65536)
for _, gain in { 131072, 2147483647 } do -- a gain above 1.0 counts as 1.0
    assert(KernelMath.noise_fbm2_q16(1, 12345, 6789, 4, 131072, gain) == KernelMath.noise_fbm2_q16(1, 12345, 6789, 4, 131072, 65536))
end

-- DynamicMeshHandle (150) & DynamicTexHandle (151) lifecycle + material texture override
local mh, merr = Stage.mesh.create_dynamic_mesh(128, 192, "mat:proc")
assert(mh ~= nil and merr == nil and typeof(mh) == "DynamicMeshHandle" and Handle64.kind(mh) == 150)
local th, terr = Stage.render.create_dynamic_texture(16, 16, "rgba8_unorm")
assert(th ~= nil and terr == nil and typeof(th) == "DynamicTexHandle" and Handle64.kind(th) == 151)

local vtx_b = buffer.create(128 * 16)
local idx_b = buffer.create(192 * 2)
local pts_b = buffer.create(4 * 12)
local nreq_b = buffer.create(32)
local px_b = buffer.create(16 * 16 * 4)
local bind_ok = buffer.create(32)
local bind_pass = buffer.create(32)
local bind_wgsl = buffer.create(32)
local bind_rb = buffer.create(32)
local param_b = buffer.create(16)
local curl_in = buffer.create(4 * 12)
local curl_out = buffer.create(4 * 12)

Stage.mesh.pack_vertex_ml16(vtx_b, 0, vector.create(1.0, 2.0, 3.0), 0x7F00, 0x00010002, 0xFF112233)
assert(Stage.mesh.upload_dynamic_mesh(mh, vtx_b, 128, idx_b, 192, vector.create(0,0,0), vector.create(4,4,4)) == nil)
assert(Stage.mesh.extrude_spline_mesh(mh, pts_b, 4, 0.5, 6) == nil)
local act_m, used_m, cap_m, ups_m = Stage.mesh.dynamic_mesh_stats_fast()
assert(act_m >= 2 and used_m > 0 and cap_m == 4 * 1024 * 1024 and ups_m >= 1)

buffer.writeu32(nreq_b, 0, 1337)
buffer.writei32(nreq_b, 12, 16384)
buffer.writeu16(nreq_b, 16, 16)
buffer.writeu16(nreq_b, 18, 16)
buffer.writeu8(nreq_b, 20, 1)
buffer.writeu8(nreq_b, 21, 1)
buffer.writeu16(nreq_b, 22, 16384)
buffer.writeu32(nreq_b, 24, 131072)
assert(KernelMath.noise_fill_tile_buf(nreq_b, px_b, 1) == 256)
assert(KernelMath.noise_curl3_buf(1337, curl_in, curl_out, 4, 65536) == 4)
assert(Stage.render.upload_texture_rect(th, 0, 0, 16, 16, px_b) == nil)
assert(Stage.render.generate_texture_mips(th) == nil)

local mat_h = Stage.material.create_instance("mat:proc_ovr")
assert(Stage.material.set_texture_override(mat_h, 0, th) == nil)
assert(Stage.material.clear_texture_override(mat_h, 0) == nil)

-- Desktop DH compute + custom pass succeed; SAP024 raw WGSL & G8 0x4000 readback rejected!
buffer.writeu16(bind_ok, 26, 0x0003)
buffer.writeu32(bind_ok, 28, 16) -- the bytes of param_b
buffer.copy(bind_pass, 0, bind_ok)
buffer.writeu16(bind_pass, 24, 1) -- a surface pass
buffer.writeu16(bind_wgsl, 26, 0x8000)
buffer.writeu16(bind_rb, 26, 0x4000)
assert(Stage.render.active_tier() == "DH")
assert(Stage.render.dispatch_compute("proc:erosion_normal_dt", 1, 1, 1, bind_ok, param_b) == nil)
assert(Stage.render.submit_custom_pass("proc:stylized_rim_dt", mh, bind_pass, param_b) == nil)
assert(Stage.render.dispatch_compute("@compute @workgroup_size(8) fn main() {}", 1, 1, 1, bind_ok, param_b) == "so6_denied")
assert(Stage.render.dispatch_compute("proc:erosion_normal_dt", 1, 1, 1, bind_wgsl, param_b) == "so6_denied")
assert(Stage.render.dispatch_compute("proc:erosion_normal_dt", 1, 1, 1, bind_rb, param_b) == "so6_denied")

-- Mobile ML/MH tier fallback & ML pool bounds + L4 WFC digest invariance (G8!)
local d0_lo, d0_hi = SapphireV5.l4_wfc_digest()
SapphireV5.set_active_tier("ML")
assert(Stage.render.active_tier() == "ML")
assert(Stage.render.dispatch_compute("proc:erosion_normal_dt", 1, 1, 1, bind_ok, param_b) == "tier_fallback_required")
assert(Stage.render.submit_custom_pass("proc:stylized_rim_dt", mh, bind_pass, param_b) == "tier_fallback_required")
local bm, bme = Stage.mesh.create_dynamic_mesh(20000, 60000)
assert(bm == nil and bme == "pool_exhausted")
local bt, bte = Stage.render.create_dynamic_texture(512, 512, "rgba16_float")
assert(bt == nil and bte == "pool_exhausted")
assert(Stage.render.upload_texture_rect(th, 12, 0, 16, 16, px_b) == "invalid_arg")
local d1_lo, d1_hi = SapphireV5.l4_wfc_digest()
assert(d0_lo == d1_lo and d0_hi == d1_hi, "G8 violation: L5 tier/upload mutated L4 WFC state!")

-- Stage.sim_read.wfc_result_buf one-way read + zero-alloc steady probe
local wfc_h = SapphireV5.make_wfc_session(0, 1)
assert(typeof(wfc_h) == "WfcSessionHandle" and Handle64.kind(wfc_h) == 154)
local wfc_out = buffer.create(64 * 16)
SapphireV5.set_active_tier("DH")
SapphireV5.begin_hook_probe()
for _ = 1, 20 do
    Stage.mesh.pack_vertex_ml16(vtx_b, 0, vector.create(1.0, 2.0, 3.0), 0x7F00, 0x00010002, 0xFF112233)
    assert(Stage.mesh.upload_dynamic_mesh(mh, vtx_b, 128, idx_b, 192, vector.create(0,0,0), vector.create(4,4,4)) == nil)
    assert(KernelMath.noise_fill_tile_buf(nreq_b, px_b, 1) == 256)
    assert(Stage.render.upload_texture_rect(th, 0, 0, 16, 16, px_b) == nil)
    assert(Stage.render.dispatch_compute("proc:erosion_normal_dt", 1, 1, 1, bind_ok, param_b) == nil)
    assert(Stage.sim_read.wfc_result_buf(wfc_h, wfc_out, 64) == 64)
    local _mb, _tb, _cs, _cc, _disp, _fb = Stage.render.procgen_gpu_stats_fast()
    assert(_cs == 2 and _cc == 8 and _cs <= _cc and _disp >= 1 and _fb >= 2)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.7 stage procgen steady hook allocated")

-- Wave 3 audit regressions: Stage.define.* cook builders + 64-bit wraparound OOB & atomic batch rejection
Stage.define.material_graph("mat:test_g", { workflow = "stylized_pbr", max_nodes = 8 })
Stage.define.vfx_graph("vfx:test_g", { max_nodes = 8 })
Stage.define.custom_shader("sh:test_s", { tiers = {"DL", "DH"}, mobile_fallback = "stylized_pbr" })
Stage.define.compute_kernel("ck:test_k", { tiers = {"DH"}, mobile_fallback = "stage_job_simd", readback = false })
assert(not pcall(function() Stage.define.compute_kernel("ck:bad_rb", { tiers = {"DH"}, mobile_fallback = "stage_job_simd", readback = true }) end))
assert(not pcall(function() Stage.define.custom_shader("sh:bad_ml", { tiers = {"ML", "DH"}, mobile_fallback = "stylized_pbr" }) end))
assert(not pcall(function() Stage.define.compute_kernel("ck:no_fb", { tiers = {"DH"}, readback = false }) end))

-- Dynamic mesh upload batch: uint32 wraparound OOB & atomic stale-handle rejection (0 partial uploads!)
local _, _, _, ups_before = Stage.mesh.dynamic_mesh_stats_fast()
local mcmd_wrap = buffer.create(32)
Stage.render.pack_handle(mcmd_wrap, 0, mh)
buffer.writeu32(mcmd_wrap, 8, 0xFFFFFFF0) -- vtx_offset wraps u32 if added in 32-bit!
buffer.writeu32(mcmd_wrap, 12, 32)
assert(Stage.mesh.submit_dynamic_uploads_batch(mcmd_wrap, vtx_b, idx_b, 1) == "invalid_arg")
local mcmd_atomic = buffer.create(64)
Stage.render.pack_handle(mcmd_atomic, 0, mh)
buffer.writeu32(mcmd_atomic, 12, 16)
buffer.writeu32(mcmd_atomic, 20, 16)
local mh_tmp, _ = Stage.mesh.create_dynamic_mesh(16, 16)
assert(Stage.mesh.release_dynamic_mesh(mh_tmp) == nil)
Stage.render.pack_handle(mcmd_atomic, 32, mh_tmp) -- cmd #1 stale -> must reject ENTIRE batch!
buffer.writeu32(mcmd_atomic, 44, 16)
buffer.writeu32(mcmd_atomic, 52, 16)
assert(Stage.mesh.submit_dynamic_uploads_batch(mcmd_atomic, vtx_b, idx_b, 2) == "stale_handle")
local _, _, _, ups_after = Stage.mesh.dynamic_mesh_stats_fast()
assert(ups_after == ups_before, "submit_dynamic_uploads_batch partially mutated on error!")

-- Dynamic texture upload batch: atomic OOB rejection on cmd #1
local tcmd_atomic = buffer.create(64)
Stage.render.pack_handle(tcmd_atomic, 0, th)
buffer.writeu16(tcmd_atomic, 12, 16); buffer.writeu16(tcmd_atomic, 14, 16)
buffer.writeu16(tcmd_atomic, 24, 1); buffer.writeu16(tcmd_atomic, 56, 1) -- rgba8_unorm
Stage.render.pack_handle(tcmd_atomic, 32, th)
buffer.writeu16(tcmd_atomic, 40, 12); buffer.writeu16(tcmd_atomic, 44, 16); buffer.writeu16(tcmd_atomic, 46, 16) -- x+w=28 > 16!
assert(Stage.render.submit_texture_uploads_batch(tcmd_atomic, px_b, 2) == "invalid_arg")

assert(Stage.mesh.release_dynamic_mesh(mh) == nil)
assert(Stage.render.release_dynamic_texture(th) == nil)
"""
        proc_st = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "--test-probes", "--stats", "v57_stage_procgen.luau"],
            input=stage_v57_script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc_st.returncode, 0, proc_st.stderr)
        st_stats = json.loads(proc_st.stdout.strip())
        self.assertEqual(st_stats["os_allocs"], 0)
        self.assertEqual(st_stats["hook_onallocate_events"], 0)

        # 2. Strict --@sim v5.7 test: Craft WFC, World.pcg_seed_fast, Politics.stamp_modular_settlement barrier, KernelMath.noise_*
        sim_v57_script = """
assert(Stage == nil, "SAP001: Stage leaked to --@sim")
assert(Craft.WFC_CELL_STRIDE == 16 and KernelMath.NOISE_TILE_REQ_STRIDE == 32)
local ws, ep, tk = World.pcg_seed_fast()
assert(ws ~= 0 and ep == 1 and tk >= 0)
local sess, werr = Craft.solve_wfc("dungeon_ruins", 4242, vector.create(8, 1, 8), 4)
assert(sess ~= nil and werr == nil and typeof(sess) == "WfcSessionHandle" and Handle64.kind(sess) == 154)
local st, ncells, ctick = Craft.wfc_status_fast(sess)
assert(st == "pending" and ncells == 64 and ctick == 4)
local wbuf = buffer.create(64 * 16)
assert(Craft.wfc_result_buf(sess, wbuf, 64) == 0, "a pending session has no cells")
Rule.set_tick(4)
assert(Craft.wfc_status_fast(sess) == "ready")
assert(Craft.wfc_result_buf(sess, wbuf, 64) == 64)

-- Politics.stamp_modular_settlement complete_input_barrier
local p0 = SapphireV5.make_polity(0, 1)
SapphireV5.set_confirmed_tick(false)
assert(Politics.stamp_modular_settlement(p0, "hamlet_v1", vector.create(10, 0, 20), 99) == "unconfirmed_tick")
SapphireV5.set_confirmed_tick(true)
assert(Politics.stamp_modular_settlement(p0, "hamlet_v1", vector.create(10, 0, 20), 99) == nil)

SapphireV5.begin_hook_probe()
for _ = 1, 20 do
    assert(Craft.wfc_result_buf(sess, wbuf, 64) == 64)
    local _s, _n, _t = Craft.wfc_status_fast(sess)
    assert(_n == 64)
    local _a = KernelMath.noise_grad2_q16(4242, 65536, 131072)
    assert(_a >= -131072)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.7 sim procgen steady hook allocated")
"""
        proc_sim = subprocess.run(
            [str(self.runner), "v5-sim", "--strict-sandbox", "--test-probes", "--stats", "v57_sim_procgen.luau"],
            input=sim_v57_script,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(proc_sim.returncode, 0, proc_sim.stderr)
        sim_stats = json.loads(proc_sim.stdout.strip())
        self.assertEqual(sim_stats["os_allocs"], 0)
        self.assertEqual(sim_stats["hook_onallocate_events"], 0)

    def test_v58_pillar2_native_namespaces_security_zero_noop_and_showcases(self):
        # (a1) Verify Bug B1 permanently eradicated: ZERO v5_stage_noop_nil stubs anywhere in luau_runner.cpp
        runner_src = (HERE / "luau_runner.cpp").read_text(encoding="utf-8")
        self.assertNotIn("v5_stage_noop_nil", runner_src)

        # (a2) Grant denial (SAP005) across ALL 6 formerly-stubbed Stage namespaces + ALL 7 new Pillar-02 namespaces!
        sim_grant_deny_cases = [
            ("deny_nav_reach.luau", b"SapphireV5.set_grants(0,0); Nav.reachable(vector.create(0,0,0), vector.create(1,0,0))"),
            ("deny_nav_cut.luau", b"SapphireV5.set_grants(0,0); Nav.request_nav_cut('obb', vector.create(0,0,0), {x=0,y=0,z=0,w=1}, vector.create(1,1,1), 1, 'k')"),
            ("deny_nav_batch.luau", b"SapphireV5.set_grants(0,0); Nav.find_paths_batch(buffer.create(32), buffer.create(16), buffer.create(2), 1)"),
            ("deny_ai_eqs.luau", b"SapphireV5.set_grants(0,0); Ai.eqs_query_batch(buffer.create(32), buffer.create(16), 1)"),
            ("deny_ai_gem.luau", b"SapphireV5.set_grants(0,0); Ai.light_gem_fast(SapphireV5.make_actor(1,1))"),
            ("deny_mounts_spawn.luau", b"SapphireV5.set_grants(0,0); Mounts.spawn_swarm('s', vector.create(0,0,0), 8)"),
            ("deny_mounts_batch.luau", b"SapphireV5.set_grants(0,0); Mounts.submit_swarm_cmds_batch(buffer.create(32), 1)"),
            ("deny_world_water.luau", b"SapphireV5.set_grants(0,0); World.sample_water_fast(1.0, 2.0)"),
            ("deny_world_weather.luau", b"SapphireV5.set_grants(0,0); World.set_weather('rain', 0.5)"),
            ("deny_fields_carve.luau", b"SapphireV5.set_grants(0,0); Fields.carve_sdf_batch(buffer.create(16), 1)"),
        ]
        sim_res = luau_check.run_batch("v5-sim", sim_grant_deny_cases, binary=self.runner)
        for (name, _src), (rc, _out, err) in zip(sim_grant_deny_cases, sim_res):
            with self.subTest(sim_deny=name):
                self.assertNotEqual(rc, 0)
                self.assertIn(b"SAP005", err)

        stage_grant_deny_cases = [
            ("deny_render_lut.luau", b"SapphireV5.set_grants(0,0); Stage.render.set_lut_blend('lut:warm', 0.5)"),
            ("deny_render_splat.luau", b"SapphireV5.set_grants(0,0); Stage.render.submit_interact_splats_batch(buffer.create(32), 1)"),
            ("deny_light_sky.luau", b"SapphireV5.set_grants(0,0); Stage.light.set_sky_atmo({})"),
            ("deny_light_rigs.luau", b"SapphireV5.set_grants(0,0); Stage.light.submit_hero_rigs_batch(buffer.create(8), buffer.create(16), 1)"),
            ("deny_post_bloom.luau", b"SapphireV5.set_grants(0,0); Stage.post.set_bloom(0.5, 1.0)"),
            ("deny_post_strobe.luau", b"SapphireV5.set_grants(0,0); Stage.post.set_strobe_guard(true)"),
            ("deny_mat_aniso.luau", b"local h=Stage.material.create_instance('m'); SapphireV5.set_grants(0,0); Stage.material.set_anisotropy(h, 0, 0.5, 0.2)"),
            ("deny_mesh_swarm.luau", b"SapphireV5.set_grants(0,0); Stage.mesh.submit_swarm_buf('s', buffer.create(32), 1)"),
            ("deny_decal_spawn.luau", b"SapphireV5.set_grants(0,0); Stage.decal.try_spawn('d', vector.create(0,0,0), {x=0,y=0,z=0,w=1}, vector.create(1,1,1))"),
            ("deny_anim_cad.luau", b"SapphireV5.set_grants(0,0); Stage.anim.set_cadence_rational(SapphireV5.make_actor(1,1), 12, 1)"),
            ("deny_anim_batch.luau", b"SapphireV5.set_grants(0,0); Stage.anim.batch_submit(buffer.create(32), 1)"),
            ("deny_vfx_rib.luau", b"SapphireV5.set_grants(0,0); Stage.vfx.try_spawn_ribbon_rail('r', 8, 0.2)"),
            ("deny_vfx_batch.luau", b"SapphireV5.set_grants(0,0); Stage.vfx.spawn_batch(buffer.create(32), 1)"),
            ("deny_cam_lens.luau", b"SapphireV5.set_grants(0,0); Stage.camera.set_physical_lens(35.0, 2.8)"),
            ("deny_cin_seek.luau", b"SapphireV5.set_grants(0,0); Stage.cinema.seek_rational_i64(SapphireV5.make_cinema_seq(0,1), 10, 0, 24000, 1001)"),
        ]
        stg_res = luau_check.run_batch("v5-stage", stage_grant_deny_cases, binary=self.runner)
        for (name, _src), (rc, _out, err) in zip(stage_grant_deny_cases, stg_res):
            with self.subTest(stage_deny=name):
                self.assertNotEqual(rc, 0)
                self.assertIn(b"SAP005", err)

        # Verify Stage-only RibbonHandle (155) is strictly rejected (SAP042) in L4 Sim Ai & Mounts (no pcall in v5-sim!)
        sap042_cases = [
            ("ai_rejects_ribbon.luau", b"Ai.light_gem_fast(SapphireV5.make_ribbon(1, 1))"),
            ("mounts_rejects_ribbon.luau", b"Mounts.flight_state_fast(SapphireV5.make_ribbon(1, 1))"),
            ("nav_rejects_ribbon.luau", b"Nav.release_nav_cut(SapphireV5.make_ribbon(1, 1))"),
        ]
        sap042_res = luau_check.run_batch("v5-sim", sap042_cases, binary=self.runner)
        for (name, _src), (rc, _out, err) in zip(sap042_cases, sap042_res):
            with self.subTest(sap042=name):
                self.assertNotEqual(rc, 0)
                self.assertIn(b"SAP042", err)

        # (a3) Positive Pillar-02 Sim checks: handles (56..59), Nav, Ai, Mounts, World, Fields, Rule.when, SO6, 0 alloc
        sim_v58_script = """
assert(Stage == nil, "SAP001: Stage leaked to --@sim")
assert(pcall == nil, "SAP002: pcall must be omitted in --@sim")
local a0 = SapphireV5.make_actor(1, 1)
local a1 = SapphireV5.make_actor(2, 1)
local ws = SapphireV5.make_waystone(1, 1)
local pt = SapphireV5.make_portal(1, 1)
assert(typeof(ws) == "WaystoneId" and Handle64.kind(ws) == 56)

-- Rule.when chain + NavCutHandle(57) + FlowFieldHandle(58) + SwarmHandle(59)
local got_cut = nil
Rule.when(Events.Nav.nav_cut_result, { key = "cut_k1" }):run(function(ev)
    got_cut = ev.handle
end)
assert(Nav.request_nav_cut("obb", vector.create(1,0,1), {x=0,y=0,z=0,w=1}, vector.create(1,1,1), 1, "cut_k1") == nil)
Rule.emit(Events.Nav.nav_cut_result, { key = "cut_k1", handle = SapphireV5.make_portal(9, 1), error = nil, status = "ready" })

local flow_h, flow_err = Nav.subscribe_flow_field(vector.create(10,0,10), 24.0, 1)
assert(flow_h ~= nil and flow_err == nil and typeof(flow_h) == "FlowFieldHandle" and Handle64.kind(flow_h) == 58)
local sw_h, sw_err = Mounts.spawn_swarm("swarm:tempest_drakes", vector.create(4,12,4), 32, a0)
assert(sw_h ~= nil and sw_err == nil and typeof(sw_h) == "SwarmHandle" and Handle64.kind(sw_h) == 59)

-- ML 300-boid cap enforcement
SapphireV5.set_active_tier("ML")
local ml_h, ml_err = Mounts.spawn_swarm("swarm:too_big", vector.create(0,0,0), 301)
assert(ml_h == nil and ml_err == "pool_exhausted")
SapphireV5.set_active_tier("DH")

-- WaterSurfaceState (4 states) & -0.0 -> +0.0 canon
local ww_b = buffer.create(4 * World.WATER_WIND_SAMPLE_STRIDE)
buffer.writef32(ww_b, 0, -0.0)
buffer.writeu16(ww_b, 28, bit32.lshift(1, 8)) -- dry
buffer.writef32(ww_b, 32, 12.0); buffer.writef32(ww_b, 40, 4.0)
buffer.writeu16(ww_b, 60, bit32.lshift(2, 8)) -- liquid
buffer.writef32(ww_b, 64, 12.0); buffer.writef32(ww_b, 72, -150.0) -- frozen
buffer.writef32(ww_b, 96, 5500.0) -- unready
assert(World.sample_water_batch(ww_b, 4) == 4)
assert(buffer.readu32(ww_b, 0) == 0 and buffer.readu16(ww_b, 28) == 0)
assert(buffer.readu16(ww_b, 60) == 1 and buffer.readu16(ww_b, 92) == 2 and buffer.readu16(ww_b, 124) == 3)

-- SO6 0x8000 rejected in SwarmCmd32 & 5-channel SensoryOcclusionBit
local sw_cmd = buffer.create(Mounts.SWARM_CMD_STRIDE)
Mounts.pack_swarm_cmd(sw_cmd, 0, sw_h, "orbit", vector.create(8,12,8), a1, 15.0)
assert(Mounts.submit_swarm_cmds_batch(sw_cmd, 1) == nil)
buffer.writeu16(sw_cmd, 30, 0x8010)
assert(Mounts.submit_swarm_cmds_batch(sw_cmd, 1) == "so6_denied")
buffer.writeu16(sw_cmd, 30, 16)
local occ = SensoryOcclusionBit.mask(SensoryOcclusionBit.BLOCKS_SIGHT, SensoryOcclusionBit.BLOCKS_SOUND)
assert(Nav.set_portal_occlusion(pt, occ) == nil)

-- Zero-alloc steady batch probe across Nav, Ai, Mounts, World
local nreq = buffer.create(Nav.NAV_PATH_REQ_STRIDE)
local npts = buffer.create(4 * Nav.NAV_PATH_PT_STRIDE)
local ncnt = buffer.create(2)
Nav.pack_path_req(nreq, 0, vector.create(0,0,0), vector.create(8,1,4), 0.5, 1, 4)
local ereq = buffer.create(Ai.EQS_REQ_STRIDE)
local eout = buffer.create(Ai.EQS_SCORE_PT_STRIDE)
local obs = buffer.create(8)
local sout = buffer.create(Ai.SENSORY_REPORT_STRIDE)
Stage_dummy = nil
SapphireV5.begin_hook_probe()
for _ = 1, 20 do
    assert(Nav.find_paths_batch(nreq, npts, ncnt, 1) == 1)
    assert(Ai.eqs_query_batch(ereq, eout, 1) == 1)
    assert(Ai.perception_batch(obs, sout, 1) == 1)
    assert(Mounts.submit_swarm_cmds_batch(sw_cmd, 1) == nil)
    assert(World.sample_water_batch(ww_b, 4) == 4)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.8 pillar02 sim batch allocated")
assert(Mounts.despawn_swarm(sw_h) == nil and Nav.release_flow_field(flow_h) == nil)
"""
        proc_v58_sim = subprocess.run(
            [str(self.runner), "v5-sim", "--strict-sandbox", "--test-probes", "--stats", "v58_p2_sim.luau"],
            input=sim_v58_script, text=True, capture_output=True, timeout=30,
        )
        self.assertEqual(proc_v58_sim.returncode, 0, proc_v58_sim.stderr)
        s58 = json.loads(proc_v58_sim.stdout.strip())
        self.assertEqual(s58["os_allocs"], 0)
        self.assertEqual(s58["hook_onallocate_events"], 0)

        # (a4) Positive Pillar-02 Stage checks: handles (141,142,155..157), all 7+6 namespaces, ST8, zero alloc
        stage_v58_script = """
local actor = SapphireV5.make_actor(1, 1)
local seq = SapphireV5.make_cinema_seq(0, 1)
local rib, rerr = Stage.vfx.try_spawn_ribbon_rail("vfx:arc", 8, 0.3, true)
local strand, sterr = Stage.anim.try_spawn_fluid_strand(actor, "a", actor, "b", "ink")
local pin, perr = Stage.anim.try_attach_cloth_pin(actor, "spine_03", vector.create(0,1,0), 0.9)
local wind, werr = Stage.light.spawn_wind_volume(vector.create(0,2,0), 12.0, vector.create(1,0,0), 1.0)
assert(rib and not rerr and typeof(rib) == "RibbonHandle" and Handle64.kind(rib) == 155)
assert(strand and not sterr and typeof(strand) == "FluidStrandHandle" and Handle64.kind(strand) == 141)
assert(pin and not perr and typeof(pin) == "ClothPinHandle" and Handle64.kind(pin) == 142)
assert(wind and not werr and typeof(wind) == "WindVolumeHandle" and Handle64.kind(wind) == 157)

-- Stage.post.strobe_budget_fast works WITHOUT platform grant; ST8 one-way ratchet + trigger_cutin clamp!
SapphireV5.set_grants(0, 0xFFFFFFFF) -- all Stage grants
local tier, ml, md, cs, caps = Stage.render.caps_fast()
assert(type(tier) == "string" and typeof(caps) == "BitMask64" and BitMask.contains(caps, RenderCapFlag.KUWAHARA))
Stage.anim.set_cloth_pin_mask(actor, ClothPinSlot.mask(ClothPinSlot.CAPE_SHOULDER, ClothPinSlot.HAIR_ROOT), 4)
Stage.camera.set_physical_lens(35.0, 2.8)

local rigs = buffer.create(Stage.light.HERO_LIGHT_RIG_STRIDE)
local acts = buffer.create(8)
local anims = buffer.create(Stage.anim.ANIM_CMD_STRIDE)
local vfxs = buffer.create(Stage.vfx.VFX_SPAWN_CMD_STRIDE)
local splats = buffer.create(Stage.render.INTERACT_SPLAT_STRIDE)
Stage.light.pack_hero_rig(rigs, 0, vector.create(0,1,0), vector.create(1,1,1), 1.0, vector.create(1,1,1), 0.5, true, 0)
Stage.anim.pack_cmd(anims, 0, actor, 1, 0, vector.create(0,1,0), 1.0, 4)
Stage.vfx.pack_cmd(vfxs, 0, 0xA102, vector.create(0,1,0), vector.create(0,1,0), 1.0, 0.3, Color.rgba(255,200,100,255), 0)
Stage.render.pack_interact_splat(splats, 0, vector.create(1,0,1), 1.2, vector.create(1,0,0), 0.8, 0.1, 3)

SapphireV5.begin_hook_probe()
for _ = 1, 20 do
    assert(Stage.light.submit_hero_rigs_batch(acts, rigs, 1) == nil)
    assert(Stage.anim.batch_submit(anims, 1) == nil)
    assert(Stage.vfx.spawn_batch(vfxs, 1) == nil)
    assert(Stage.render.submit_interact_splats_batch(splats, 1) == nil)
    local _f, _c, _r, _d = Stage.post.strobe_budget_fast()
    assert(_c >= 1)
end
local evs, bytes, ext = SapphireV5.end_hook_probe()
assert(evs == 0 and bytes == 0 and ext == 0, "v5.8 pillar02 stage batch allocated")
local c1, ce1 = Stage.cinema.trigger_cutin("cutin:fin", actor, nil, 0.5)
assert(c1 ~= nil and ce1 == nil and typeof(c1) == "CinemaTrackHandle" and Handle64.kind(c1) == 156)
Stage.post.set_strobe_guard(true)
Stage.post.set_strobe_guard(false)
local _f2, _c2, strict_locked, _d2 = Stage.post.strobe_budget_fast()
assert(strict_locked == true)
local c2, ce2 = Stage.cinema.trigger_cutin("cutin:fin", actor, nil, 0.5)
assert(c2 == nil and ce2 == "strobe_clamped")
Stage.vfx.release_ribbon(rib)
Stage.anim.release_fluid_strand(strand)
Stage.anim.release_cloth_pin(pin)
Stage.light.release_wind_volume(wind)
"""
        proc_v58_stg = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "--test-probes", "--stats", "v58_p2_stage.luau"],
            input=stage_v58_script, text=True, capture_output=True, timeout=30,
        )
        self.assertEqual(proc_v58_stg.returncode, 0, proc_v58_stg.stderr)
        t58 = json.loads(proc_v58_stg.stdout.strip())
        self.assertEqual(t58["os_allocs"], 0)
        self.assertEqual(t58["hook_onallocate_events"], 0)

        # (b) The v5.8 showcases and two that need World.beat load, and their event callbacks run.
        v5_dir = HERE.parent / "luau/v5"
        showcases = [
            ("v5-sim", v5_dir / "sim_nav_tactical_ai_batch.luau", """
local a0 = SapphireV5.make_actor(1, 1)
local a1 = SapphireV5.make_actor(2, 1)
Rule.emit(Events.Stealth.anomaly_spotted, { observer = a0, subject = a1, pos = vector.create(4, 0, 8) })
assert(buffer.readu32(eqsReqBuf, 8) == 0x4069935D and buffer.readf32(eqsReqBuf, 28) == 24 and state.attacker == a0)
assert(Ai.attack_token_owner(a1) == a0)
Rule.emit(Events.Stealth.anomaly_spotted, { observer = SapphireV5.make_actor(3, 1), subject = a1, pos = vector.create(4, 0, 8) })
assert(state.attacker == a0, "a held token is not asked for again")
Rule.emit(Events.Nav.nav_cut_result, { key = "breach_cut", handle = nil, error = nil, status = "ready" })
local function perceive(sense, band, expected)
    Rule.emit(Events.Ai.perception_alert, { observer = a0, target = a1, sense = sense, vocal_band = band, alert = "combat" })
    assert(World.counter("p2_perception_alerts") == expected, sense .. "/" .. band)
end
perceive("sight", "silent", 1)
perceive("hearing", "clear", 2)
perceive("hearing", "muffled", 2)
perceive("smell", "clear", 2)
-- Rule.emit can inject a source band that the acoustic receiver would never deliver.
perceive("hearing", "shout", 2)
Rule.emit(Events.Nav.tile_rebuilt, { tile_x = 0, tile_z = 0, status = "ready", active_cuts = 1 })
Rule.emit(Events.Nav.goal_reached, { actor = a0, goal_pos = vector.create(8, 0, 8), blocked = false })
assert(state.attacker == nil and Ai.attack_token_owner(a1) == nil)
"""),
            ("v5-sim", v5_dir / "sim_world_weather_wyvern_swarm.luau", """
local rider = SapphireV5.make_actor(1, 1)
local mount = SapphireV5.make_actor(2, 1)
Rule.emit(Events.World.beat, { tick = 1 })
Rule.emit(Events.World.lightning_strike, { pos = vector.create(0, 4, 0), energy = 1.0 })
assert(state.active_swarm ~= nil)
Rule.set_tick(2)
Rule.emit(Events.World.beat, { tick = 2 })
assert(buffer.readu32(swarmHandleBuf, 4) ~= 0)
Rule.emit(Events.Mounts.tame_complete, { rider = rider, mount = mount })
Rule.emit(Events.Mounts.anatomy_broken, { creature = mount, zone_id = 1, breaker = rider, pos = vector.create(0, 4, 0) })
Rule.emit(Events.Mounts.swarm_event, { swarm = nil, kind = "retreat", alive_count = 0, centroid = vector.create(0, 8, 0) })
"""),
            ("v5-sim", v5_dir / "living_kernel_vm_district.luau", """
Rule.emit(Events.World.beat, { tick = 1 })
assert(World.counter("district_hot_citizens") == 256)
assert(World.counter("district_kernel_cmds") == 0, "the fixture has no buyers at this price")
"""),
            ("v5-sim", v5_dir / "coop_save_liveops_telemetry.luau", """
SapphireV5.set_confirmed_tick(false)
Rule.emit(Events.World.beat, { tick = 1 })
assert(Coop.player_actor(0) ~= nil and Coop.player_actor(4) == nil and World.flag("coop_host_present"))
assert(World.counter("coop_peer_count") == 4, "the beat rule runs on a predicted tick")
"""),
            ("v5-stage", v5_dir / "stage_cinema_anime_hero_rig.luau", """
local actor = SapphireV5.make_actor(1, 1)
local seq = SapphireV5.make_cinema_seq(0, 1)
SapphireV5.emit_stage_event("sequence_ready", { sequence = seq })
SapphireV5.emit_stage_event("anim_notify", { actor = actor, target_pos = vector.create(4, 1, 2), vel = vector.create(1, 0, 0), phase = 0.5 })
SapphireV5.emit_stage_event("cinema_cut", { sequence = seq, shot_id = 0, take_id = 1 })
SapphireV5.emit_stage_event("cinema_cut", { sequence = seq, shot_id = 1, take_id = 1 })
assert(buffer.readu32(trackCmdBuf, 8) == 120 and buffer.readu32(trackCmdBuf, 16) == 24000)
assert(buffer.readu32(trackCmdBuf, 20) == 1001 and buffer.readu16(trackCmdBuf, 24) == 1)
SapphireV5.emit_stage_event("display_changed", { thermal_tier = 3 })
"""),
            ("v5-stage", v5_dir / "stage_openworld_env_crowd_splats.luau", """
SapphireV5.emit_stage_event("waterline_changed", { state = "submerged", submerged_depth_m = 1.2, wet_lens_rem_sec = 2.0 })
SapphireV5.emit_stage_event("drr_tier_changed", { render_scale = 0.65, upscaler = "fsr", thermal_tier = 2, gpu_us = 2400 })
SapphireV5.emit_stage_event("frame_render", { camera_pos = vector.create(64, 4, 128) })
SapphireV5.emit_stage_event("display_changed", { thermal_tier = 3 })
"""),
        ]
        for mode, path, driver in showcases:
            with self.subTest(showcase=path.name, phase="standalone"):
                res = luau_check.run_batch(mode, [(path.name, path.read_bytes())], binary=self.runner)
                self.assertEqual(res[0][0], 0, res[0][2].decode("utf-8", "replace"))
            with self.subTest(showcase=path.name, phase="events"):
                # Strip leading `--!` / `--@` directive lines or append driver after showcase body
                body = path.read_text(encoding="utf-8") + "\n" + driver
                p_ev = subprocess.run(
                    [str(self.runner), mode, "--stats", path.name],
                    input=body, text=True, capture_output=True, timeout=30,
                )
                self.assertEqual(p_ev.returncode, 0, p_ev.stderr)
                st = json.loads(p_ev.stdout.strip())
                self.assertEqual(st["os_allocs"], 0)

    def test_rt3_security_validation_and_abi_regressions(self):
        # P0-1: Unified St8StrobeGuard across post, light, vfx, cinema, and validated Stage.vfx.flash_light
        p0_1_script = """
Stage.post.set_strobe_guard(true)
local _, max_flashes, latched = Stage.post.strobe_budget_fast()
assert(latched == true and max_flashes == 1)

local acts = buffer.create(8)
local rigs = buffer.create(Stage.light.HERO_LIGHT_RIG_STRIDE)
local white, dir = vector.create(1, 1, 1), vector.create(0, 1, 0)
-- No bit of a rig is a strobe flag: an active rig with catchlight 1.0 (bits 24..31 of w3) is accepted.
Stage.light.pack_hero_rig(rigs, 0, dir, white, 1.0, white, 0.5, true, 0)
buffer.writeu32(rigs, 12, 0xFF000000)
assert(Stage.light.submit_hero_rigs_batch(acts, rigs, 1) == nil)
-- pack_hero_rig keeps colour * intensity at the ST8 cap (12 in strict mode), so its rows are accepted.
Stage.light.pack_hero_rig(rigs, 0, dir, vector.create(24, 24, 24), 1.0, white, 0.5, true, 0)
assert(Stage.light.submit_hero_rigs_batch(acts, rigs, 1) == nil)
-- A row written by hand with a key colour of 256 is over the cap.
buffer.writeu32(rigs, 4, bit32.bor(256, bit32.lshift(256, 9), bit32.lshift(256, 18), bit32.lshift(24, 27)))
assert(Stage.light.submit_hero_rigs_batch(acts, rigs, 1) == "strobe_clamped")

local vfxs = buffer.create(Stage.vfx.VFX_SPAWN_CMD_STRIDE)
buffer.writeu32(vfxs, 16, 0x80000000) -- strobe flag bit 7 (0x80)
assert(Stage.vfx.spawn_batch(vfxs, 1) == "strobe_clamped")
"""
        p0_1 = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "--stats", "rt3_p0_1.luau"],
            input=p0_1_script, text=True, capture_output=True, timeout=30,
        )
        self.assertEqual(p0_1.returncode, 0, p0_1.stderr)
        self.assertTrue(json.loads(p0_1.stdout.strip())["strobe_clamped"])

        # Separate run proving Stage.vfx.flash_light validates args AND enforces strict St8StrobeGuard on its own
        p0_1_flash_script = """
Stage.post.set_strobe_guard(true)
local ok_rad = pcall(function() Stage.vfx.flash_light(vector.create(0,1,0), -5.0, 1.0, 0.5) end)
local ok_int = pcall(function() Stage.vfx.flash_light(vector.create(0,1,0), 5.0, -0.2, 0.5) end)
local ok_nan = pcall(function() Stage.vfx.flash_light(vector.create(0,1,0), 5.0, 0/0, 0.5) end)
assert(not ok_rad and not ok_int and not ok_nan, "Stage.vfx.flash_light must reject invalid/NaN args")
-- Exceeding strict max_light_intensity (12.0) clamps and latches strobe_clamped while keeping void () ABI
local ret = Stage.vfx.flash_light(vector.create(0,1,0), 10.0, 50.0, 0.5)
assert(ret == nil)
"""
        p0_1_flash = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "--stats", "rt3_p0_1_flash.luau"],
            input=p0_1_flash_script, text=True, capture_output=True, timeout=30,
        )
        self.assertEqual(p0_1_flash.returncode, 0, p0_1_flash.stderr)
        self.assertTrue(json.loads(p0_1_flash.stdout.strip())["strobe_clamped"])

        # P0-2 (runtime): Stage.audio.pack_cmd rejects QueryBuffer64 (ASLR pointer!) & BitMask64 while accepting Handle64
        p0_2_qbuf_script = """
local qb = Query.batch_actors_near(vector.create(0,0,0), 10.0, 2)
local ab = buffer.create(Stage.audio.AUDIO_CMD_STRIDE)
Stage.audio.pack_cmd(ab, 0, Stage.audio.AUD_OP_POS_VEL, 1, qb, vector.create(0,0,0), 1.0)
"""
        p0_2_qb = subprocess.run(
            [str(self.runner), "v5-stage", "rt3_p0_2_qb.luau"],
            input=p0_2_qbuf_script, text=True, capture_output=True, timeout=30,
        )
        self.assertNotEqual(p0_2_qb.returncode, 0)
        self.assertIn("rejects non-handle lightuserdata (tag 5)", p0_2_qb.stderr)

        p0_2_audio_script = """
local bm = RenderCapFlag.mask(RenderCapFlag.KUWAHARA)
local ab = buffer.create(Stage.audio.AUDIO_CMD_STRIDE)
local sp = Stage.audio.spawn_sound_patch("sfx:ok")
Stage.audio.pack_cmd(ab, 0, Stage.audio.AUD_OP_POS_VEL, 1, sp, vector.create(0,0,0), 1.0)
Stage.audio.pack_cmd(ab, 0, Stage.audio.AUD_OP_POS_VEL, 1, bm, vector.create(0,0,0), 1.0)
"""
        p0_2_audio = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "rt3_p0_2.luau"],
            input=p0_2_audio_script, text=True, capture_output=True, timeout=30,
        )
        self.assertNotEqual(p0_2_audio.returncode, 0)
        self.assertIn("rejects non-handle lightuserdata (tag 8)", p0_2_audio.stderr)

        # P0-3: --strict-sandbox lockdown on mutating/forging SapphireV5.* without --test-probes + Rule.set_tick grant
        p0_3_stage_attacks = [
            "SapphireV5.set_strict_sandbox(false)",
            "SapphireV5.set_dev_mode(true)",
            "SapphireV5.set_grants(0xFFFFFFFF, 0xFFFFFFFF)",
            "SapphireV5.set_confirmed_tick(true)",
            "SapphireV5.set_active_tier('DH')",
            "SapphireV5.make_actor(1, 1)",
            "SapphireV5.make_ribbon(1, 1)",
            "SapphireV5.make_cinema_seq(0, 1)",
        ]
        for idx, atk in enumerate(p0_3_stage_attacks):
            with self.subTest(strict_stage_attack=atk):
                pr = subprocess.run(
                    [str(self.runner), "v5-stage", "--strict-sandbox", "--dev-mode=false", f"atk_s_{idx}.luau"],
                    input=atk, text=True, capture_output=True, timeout=30,
                )
                self.assertNotEqual(pr.returncode, 0)
                self.assertIn("SAP050", pr.stderr)

        p0_3_sim_atk = subprocess.run(
            [str(self.runner), "v5-sim", "--strict-sandbox", "atk_sim.luau"],
            input="SapphireV5.set_grants(0xFFFFFFFF, 0xFFFFFFFF)", text=True, capture_output=True, timeout=30,
        )
        self.assertNotEqual(p0_3_sim_atk.returncode, 0)
        self.assertIn("SAP050", p0_3_sim_atk.stderr)

        # Read-only SapphireV5 probes still work under --strict-sandbox --dev-mode=false
        p0_3_ro = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "--dev-mode=false", "ro_probe.luau"],
            input="assert(SapphireV5.fp_deterministic() == true); SapphireV5.begin_hook_probe(); local e,b,x = SapphireV5.end_hook_probe(); assert(e==0)",
            text=True, capture_output=True, timeout=30,
        )
        self.assertEqual(p0_3_ro.returncode, 0, p0_3_ro.stderr)

        # Rule.set_tick enforces GRANT_RULE and Query.batch_view enforces GRANT_QUERY | GRANT_ACTOR
        p0_3_rule = subprocess.run(
            [str(self.runner), "v5-sim", "--strict-sandbox", "--test-probes", "rule_grant.luau"],
            input="SapphireV5.set_grants(0, 0); Rule.set_tick(5)",
            text=True, capture_output=True, timeout=30,
        )
        self.assertNotEqual(p0_3_rule.returncode, 0)
        self.assertIn("SAP005", p0_3_rule.stderr)

        p1_13_actor = subprocess.run(
            [str(self.runner), "v5-sim", "--strict-sandbox", "--test-probes", "qview_actor_grant.luau"],
            input="SapphireV5.set_grants(bit32.lshift(1, 13), 0); Query.batch_view(vector.create(0,0,0), 10.0)",
            text=True, capture_output=True, timeout=30,
        )
        self.assertNotEqual(p1_13_actor.returncode, 0)
        self.assertIn("SAP005", p1_13_actor.stderr)

        # P0-4: Stage.define.cutin_preset validates real CutinPresetSpec schema fields
        p0_4_bad_cases = [
            "Stage.define.cutin_preset('c:unsafe', { duration_sec = 0.5, max_flashes = 1, strobe_safe = false })",
            "Stage.define.cutin_preset('c:many', { duration_sec = 1.0, max_flashes = 2, strobe_safe = true })",
            "Stage.define.cutin_preset('c:fast', { duration_sec = 0.25, max_flashes = 1, strobe_safe = true })",
            "Stage.define.cutin_preset('c:nan', { duration_sec = 1.0, max_flashes = 0/0, strobe_safe = true })",
            "Stage.define.cutin_preset('c:halo', { duration_sec = 0.5, max_flashes = 1, spatial_halo_px = 32, strobe_safe = true })",
        ]
        for idx, bad_c in enumerate(p0_4_bad_cases):
            with self.subTest(cutin_bad=idx):
                pc = subprocess.run(
                    [str(self.runner), "v5-stage", "--strict-sandbox", f"cutin_bad_{idx}.luau"],
                    input=bad_c, text=True, capture_output=True, timeout=30,
                )
                self.assertNotEqual(pc.returncode, 0)

        pc_ok = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "cutin_ok.luau"],
            input="Stage.define.cutin_preset('c:ok', { duration_sec = 0.65, max_flashes = 1, spatial_halo_px = 12, strobe_safe = true })",
            text=True, capture_output=True, timeout=30,
        )
        self.assertEqual(pc_ok.returncode, 0, pc_ok.stderr)

        # P1-7..P1-13 Runner Runtime Regressions (Sim & Stage)
        p1_sim_script = """
local function finiteVec(v)
    return v.x == v.x and v.y == v.y and v.z == v.z and math.abs(v.x) < 1e30 and math.abs(v.y) < 1e30 and math.abs(v.z) < 1e30
end
-- P1-7: sin_cos_cw extreme coordinate robustness (0 NaN / 0 Inf)
local ws, wh, wn, wflow = World.sample_water_fast(0.0, 1e9)
assert(wh == wh and finiteVec(wn) and finiteVec(wflow), "water_fast NaN/Inf at 1e9")
local wv, wspd = World.sample_wind_fast(vector.create(1e12, 0, 0))
assert(wspd == wspd and math.abs(wspd) < 1e30 and finiteVec(wv), "wind_fast NaN/Inf at 1e12")

-- P1-8 & P1-11 & P1-12: World biome, Nav NaN/UAF, INT_MAX packer bounds
local b0 = World.sample_biome_shelter_fast(vector.create(1e12, 0, -1e12))
assert(b0 >= 0 and b0 <= 7)
assert(Nav.request_nav_cut("obb", vector.create(0,0,0), {x=0,y=0,z=0,w=1}, vector.create(0/0,1,1), 1, "k") == "invalid_arg")
local fh, ferr = Nav.subscribe_flow_field(vector.create(10,0,10), 16.0, 1)
assert(fh and not ferr)
local pbuf = buffer.create(12); local dbuf = buffer.create(12)
assert(Nav.sample_flow_batch(fh, pbuf, dbuf, 1) == 1)
assert(Nav.release_flow_field(fh) == nil)
assert(Nav.sample_flow_batch(fh, pbuf, dbuf, 1) == 0, "flow_field UAF must return 0 after release")

-- P1-10: swarm slot lookup, centroid init, and cumulative ML caps
SapphireV5.set_active_tier("ML")
local s1, e1 = Mounts.spawn_swarm("swarm:one", vector.create(1, 2, 3), 200)
local s2, e2 = Mounts.spawn_swarm("swarm:two", vector.create(99, 88, 77), 100)
assert(s1 ~= nil and e1 == nil and s2 ~= nil and e2 == nil)
local s3, e3 = Mounts.spawn_swarm("swarm:over", vector.create(0, 0, 0), 1)
assert(s3 == nil and e3 == "pool_exhausted", "cumulative ML boid cap bypassed!")
local hbuf = buffer.create(8); local sbuf = buffer.create(Mounts.SWARM_STATE_STRIDE)
local shuf = buffer.create(Mounts.SWARM_CMD_STRIDE)
Mounts.pack_swarm_cmd(shuf, 0, s2, "orbit", vector.create(99, 88, 77), nil, 15.0)
assert(Mounts.read_swarms_batch(hbuf, sbuf, 1) == 0) -- zero handle ignored/0
assert(Mounts.despawn_swarm(s1) == nil)
assert(Mounts.read_swarms_batch(hbuf, sbuf, 1) == 0)
-- Cumulative ML carve cap (346): 200 + 200 must fail!
local cb = buffer.create(200 * 16)
for i = 0, 199 do buffer.writef32(cb, i * 16 + 12, 1.0) end
assert(Fields.carve_sdf_batch(cb, 200) == nil)
assert(Fields.carve_sdf_batch(cb, 200) == "capacity_full")
-- Cumulative ML impulse cap (16): 10 + 10 must fail!
local ib = buffer.create(10 * Fields.SPELL_IMPULSE_CMD_STRIDE)
for i = 0, 9 do Fields.pack_spell_impulse(ib, i, vector.create(0,0,0), 2.0, vector.create(0,1,0), 5.0, 1.0, 1, 4, 0) end
assert(Fields.submit_spell_impulses_batch(ib, 10) == nil)
assert(Fields.submit_spell_impulses_batch(ib, 10) == "capacity_full")

-- P1-13: unified confirmed_tick across World & Coop
SapphireV5.set_confirmed_tick(false)
assert(World.set_weather("rain", 0.5) == "unconfirmed_tick")
assert(World.trigger_lightning(vector.create(0, 0, 0), 0.5) == "unconfirmed_tick")
"""
        p1_sim = subprocess.run(
            [str(self.runner), "v5-sim", "--strict-sandbox", "--test-probes", "rt3_p1_sim.luau"],
            input=p1_sim_script, text=True, capture_output=True, timeout=30,
        )
        self.assertEqual(p1_sim.returncode, 0, p1_sim.stderr)

        # Verify P1-10 read_swarms_batch returns s2 centroid_xyz (99, 88, 77) via Physics.pack_handle
        p1_swarm_idx_script = """
local s1 = Mounts.spawn_swarm("swarm:a", vector.create(1, 2, 3), 8)
local s2 = Mounts.spawn_swarm("swarm:b", vector.create(99, 88, 77), 16)
local hb = buffer.create(8)
local sb = buffer.create(Mounts.SWARM_STATE_STRIDE)
Physics.pack_handle(hb, 0, s2)
assert(Mounts.read_swarms_batch(hb, sb, 1) == 1)
assert(buffer.readf32(sb, 8) == 99 and buffer.readf32(sb, 12) == 88 and buffer.readf32(sb, 16) == 77)
"""
        p1_sw = subprocess.run(
            [str(self.runner), "v5-sim", "--strict-sandbox", "rt3_p1_swarm.luau"],
            input=p1_swarm_idx_script, text=True, capture_output=True, timeout=30,
        )
        self.assertEqual(p1_sw.returncode, 0, p1_sw.stderr)

        p1_stage_script = """
-- P1-11: Stage.render.pack_interact_splat writes dir.z cleanly (NOT dir.y!)
local sp = buffer.create(Stage.render.INTERACT_SPLAT_STRIDE)
Stage.render.pack_interact_splat(sp, 0, vector.create(1, 2, 3), 1.5, vector.create(1, 99, 0), 0.8, 0.2, 1)
assert(buffer.readf32(sp, 16) == 1.0 and buffer.readf32(sp, 20) == 0.0, "pack_interact_splat dir.y leaked into dir_xz[1]!")

-- P1-8 & P1-12: crowd packer handles negative yaw cleanly and rejects INT_MAX/NaN
local cb = buffer.create(Stage.mesh.CROWD_INSTANCE_STRIDE)
Stage.mesh.pack_crowd_instance(cb, 0, vector.create(1, 2, 3), -1.5707963, 1.0, 0, 0.5, 0)
assert(buffer.readu16(cb, 12) > 40000)
local ok_oob, _ = pcall(function()
    Stage.mesh.pack_crowd_instance(cb, 2147483647, vector.create(1, 2, 3), 0.0, 1.0, 0, 0.5, 0)
end)
assert(not ok_oob, "INT_MAX idx must be rejected cleanly")

-- P1-9: Pool free-slot scan & monotonic gen24 (no collision after 64 allocations!)
local w0 = Stage.light.spawn_wind_volume(vector.create(0,0,0), 4.0, vector.create(1,0,0), 1.0)
local idx0 = Handle64.index(w0)
local gen0 = Handle64.gen(w0)
for _ = 1, 65 do
    local wt = Stage.light.spawn_wind_volume(vector.create(1,0,0), 4.0, vector.create(1,0,0), 1.0)
    assert(wt ~= nil and Handle64.index(wt) ~= idx0, "pool slot collided with live handle w0!")
    assert(Stage.light.release_wind_volume(wt) == nil)
end
assert(Stage.light.release_wind_volume(w0) == nil)
local w_reused = Stage.light.spawn_wind_volume(vector.create(0,0,0), 4.0, vector.create(1,0,0), 1.0)
assert(Handle64.index(w_reused) == idx0 and Handle64.gen(w_reused) > gen0, "generation must bump monotonically on reuse!")

-- P1-11: Stage.cinema arg 1 validation
local bad_seq, bad_shot = pcall(function() return Stage.cinema.shot_info_fast(nil) end)
assert(not bad_seq)
"""
        p1_stage = subprocess.run(
            [str(self.runner), "v5-stage", "--strict-sandbox", "rt3_p1_stage.luau"],
            input=p1_stage_script, text=True, capture_output=True, timeout=30,
        )
        self.assertEqual(p1_stage.returncode, 0, p1_stage.stderr)


class LuauV5DispatchTests(unittest.TestCase):
    def test_v5_check_exact_parity_disclosure_v2_router_v2_and_pred_v21(self):
        cxx = os.environ.get("CXX", "c++")
        if not shutil.which(cxx):
            raise unittest.SkipTest("C++17 compiler not available")
        with TemporaryDirectory() as tmp:
            binary = Path(tmp) / "luau_dispatch"
            subprocess.run(
                [cxx, "-std=c++17", "-O3", "-DNDEBUG", "-fno-lto", "-ffp-contract=off",
                 "-Wall", "-Wextra", "-Werror", "-pedantic",
                 str(HERE / "luau_dispatch.cpp"), "-o", str(binary)],
                check=True,
                timeout=30,
            )
            out = subprocess.check_output([str(binary), "--v5-check"], text=True, timeout=30)
            # N-26 fix: --v5-* must reject --gather with exit code 2
            bad = subprocess.run([str(binary), "--v5-check", "--gather"], capture_output=True, timeout=10)
            self.assertEqual(bad.returncode, 2)
            # The validator accepts what the program prints. It checks records and sums, not speed.
            capture = subprocess.check_output([str(binary), "--v5-router"], text=True, timeout=300)
        self.assertEqual(m7_dispatch.validate_v5(capture)["version"], "v5.9 DisclosureMap v2")
        lines = out.splitlines()
        self.assertEqual(sum(l.startswith("v5_rom ") for l in lines), 12)
        self.assertEqual(sum(l.startswith("v5_dyn ") for l in lines), 14)
        disc_lines = [l for l in lines if l.startswith("v5_disclosure ")]
        self.assertEqual(len(disc_lines), 4)
        for line in disc_lines:
            kv = dict(tok.split("=", 1) for tok in line.split()[1:])
            q = int(kv["Q"])
            self.assertLess(int(kv["max_psl"]), 4)
            self.assertEqual(kv["probes_rh"], "12.00")
            self.assertEqual(int(kv["index_bytes"]), 6 * q + 8)
            self.assertEqual(int(kv["total_bytes"]), 6 * q + 8 + 16 * (q + 1))
            self.assertGreater(int(kv["hash_map_bytes"]), 0)
            self.assertEqual(int(kv["drops"]), 0)
        router_line = next(l for l in lines if l.startswith("v5_router_v2 "))
        self.assertIn("parity=ok", router_line)
        rkv = dict(tok.split("=", 1) for tok in router_line.split()[1:] if "=" in tok)
        self.assertEqual((rkv["csr_bytes"], rkv["fixed_bytes"]), ("2430", "10560"))
        pred_line = next(l for l in lines if l.startswith("v5_pred_v21 "))
        self.assertIn("neg_imm24=ok", pred_line)
        self.assertIn("gt_op=ok", pred_line)
        self.assertIn("u32_dist_sq=ok", pred_line)
        v52_line = next(l for l in lines if l.startswith("v5_stage_v52 "))
        v52_kv = dict(tok.split("=", 1) for tok in v52_line.split()[1:] if "=" in tok)
        self.assertEqual(int(v52_kv["hero_rig_bytes"]), 16)
        self.assertLessEqual(float(v52_kv["oct24_max_err"]), 0.00075)
        self.assertLessEqual(float(v52_kv["rgb9e5_max_rel_err"]), 0.004)
        self.assertEqual(v52_kv["st8_one_way"], "ok")
        v53_line = next(l for l in lines if l.startswith("v53_phys_abi "))
        v53_kv = dict(tok.split("=", 1) for tok in v53_line.split()[1:] if "=" in tok)
        self.assertEqual(int(v53_kv["ray_req"]), 32)
        self.assertEqual(int(v53_kv["ray_hit"]), 32)
        self.assertEqual(int(v53_kv["phys_cmd"]), 32)
        self.assertEqual(int(v53_kv["body_state"]), 48)
        self.assertEqual(int(v53_kv["wheel"]), 32)
        self.assertEqual(int(v53_kv["contact"]), 48)
        self.assertEqual(int(v53_kv["kind_zone"]), 33)
        self.assertEqual(v53_kv["canon_f32"], "ok")
        v54_line = next(l for l in lines if l.startswith("v54_jobs_abi "))
        v54_kv = dict(tok.split("=", 1) for tok in v54_line.split()[1:] if "=" in tok)
        self.assertEqual(int(v54_kv["skernel"]), 64)
        self.assertEqual(int(v54_kv["sim_cmd"]), 32)
        self.assertEqual(int(v54_kv["stage_cmd"]), 32)
        self.assertEqual(int(v54_kv["struct_ref_tag"]), 9)
        self.assertEqual(int(v54_kv["kernel_tag"]), 10)
        self.assertEqual(v54_kv["dom_iso"], "shape_only")
        v55_line = next(l for l in lines if l.startswith("v55_lw_abi "))
        v55_kv = dict(tok.split("=", 1) for tok in v55_line.split()[1:] if "=" in tok)
        self.assertEqual(int(v55_kv["citizen"]), 48)
        self.assertEqual(int(v55_kv["edge"]), 32)
        self.assertEqual(int(v55_kv["market"]), 32)
        self.assertEqual(int(v55_kv["order"]), 32)
        self.assertEqual(int(v55_kv["polity"]), 48)
        self.assertEqual(int(v55_kv["sched"]), 32)
        self.assertEqual(int(v55_kv["habitat"]), 32)
        self.assertEqual(int(v55_kv["field"]), 32)
        self.assertEqual(int(v55_kv["lw_cmd"]), 32)
        self.assertEqual(v55_kv["pred24"], "ok")
        self.assertEqual(v55_kv["ct_stash"], "ok")
        self.assertEqual(v55_kv["router256"], "ok")
        v56_line = next(l for l in lines if l.startswith("v56_p5_abi "))
        v56_kv = dict(tok.split("=", 1) for tok in v56_line.split()[1:] if "=" in tok)
        self.assertEqual(int(v56_kv["ui_patch"]), 32)
        self.assertEqual(int(v56_kv["ui_spring"]), 32)
        self.assertEqual(int(v56_kv["audio_cmd"]), 32)
        self.assertEqual(int(v56_kv["audio_rtpc"]), 16)
        self.assertEqual(int(v56_kv["loc_req"]), 32)
        self.assertEqual(int(v56_kv["a11y_node"]), 32)
        self.assertEqual(int(v56_kv["sdh_cue"]), 32)
        self.assertEqual(int(v56_kv["dbg_trace"]), 32)
        self.assertEqual(int(v56_kv["studio_patch"]), 32)
        self.assertEqual(int(v56_kv["coop_peer"]), 32)
        self.assertEqual(v56_kv["st8_ratchet"], "shape_only")
        self.assertEqual(v56_kv["dev_strip"], "shape_only")
        self.assertEqual(v56_kv["barrier"], "shape_only")
        v57_line = next(l for l in lines if l.startswith("v57_procgen_abi "))
        v57_kv = dict(tok.split("=", 1) for tok in v57_line.split()[1:] if "=" in tok)
        self.assertEqual(int(v57_kv["vtx16"]), 16)
        self.assertEqual(int(v57_kv["dyn_mesh"]), 32)
        self.assertEqual(int(v57_kv["dyn_tex"]), 32)
        self.assertEqual(int(v57_kv["custom_disp"]), 32)
        self.assertEqual(int(v57_kv["noise_req"]), 32)
        self.assertEqual(int(v57_kv["wfc_cell"]), 16)
        self.assertEqual(v57_kv["sap024_wgsl"], "shape_only")
        self.assertEqual(v57_kv["tier_caps"], "shape_only")
        self.assertEqual(v57_kv["g8_readback"], "shape_only")

    def test_v5_router_archive_has_zero_persistent_regressions(self):
        res = m7_dispatch.validate_v5()
        self.assertEqual(res["persistent_losses"], 0)
        self.assertEqual(len(res["runs"]), 4)
        for run in res["runs"]:
            self.assertEqual(run["version"], "v5.0 Robin-Hood (historical)")
        # The files are pinned, so these are recorded values and not limits.
        self.assertEqual([str(run["rom"]["DA sparse"][2]) for run in res["runs"]], ["87.74", "87.62", "91.00", "87.73"])
        self.assertEqual([str(run["disclosure"][4096][2]) for run in res["runs"]], ["99.84", "99.83", "99.84", "99.84"])


class LuauV59HostSurfaceTests(unittest.TestCase):
    """Behaviour of the v5.9 host surface: each script fails on the v5.8 runner."""

    @classmethod
    def setUpClass(cls):
        if not _has_luau_toolchain():
            raise unittest.SkipTest("Offline Luau C++17 toolchain not available")
        cls.runner = luau_check.build()

    def run_script(self, mode, script, *flags):
        return subprocess.run([str(self.runner), mode, *flags, "v59.luau"], input=script, text=True,
                              capture_output=True, timeout=60)

    def ok(self, mode, script, *flags):
        proc = self.run_script(mode, script, *flags)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return proc.stdout

    def fails(self, mode, script, text, *flags):
        proc = self.run_script(mode, script, *flags)
        self.assertNotEqual(proc.returncode, 0, proc.stdout)
        self.assertIn(text, proc.stderr)

    # --- language surface -----------------------------------------------------------------------------

    def test_printed_text_has_no_addresses(self):
        script = "print(tostring(print), tostring({}), tostring(buffer.create(4)), Query.batch_view(vector.create(0, 0, 0), 1, 1))"
        first = self.ok("v5-sim", script)
        self.assertNotIn("0x", first)
        self.assertEqual(first.split(), ["function", "table", "buffer", "BatchView"])
        self.assertEqual(first, self.ok("v5-sim", script))
        self.ok("v5-stage", 'assert(string.format("%s %s", print, {}) == "function table")')

    def test_base_library_arguments(self):
        self.ok("v5-sim", """
assert(tonumber("ff", 16) == 255 and tonumber("10", 2) == 2 and tonumber("12", 2) == nil and tonumber("7") == 7)
assert(tonumber("-ff", 16) == -255 and tonumber("-10", 2) == -2) -- stock Luau 740 gives 18446744073709552000 for both
local a, b, c, d = string.byte("abc", 1, 3)
assert(a == 97 and b == 98 and c == 99 and d == nil)
local neg = -0.0
assert(1 / vector.create(neg, 1, 2).x > 0)
""")
        for call in ("buffer.fill(b, -2147483648, 1)", "buffer.copy(b, 0, b, -2147483648)"):
            with self.subTest(call=call):
                self.fails("v5-sim", f"local b = buffer.create(8); {call}", "offset out of range")

    def test_disabled_library_members_are_gone_as_values_and_as_calls(self):
        # The compiler can fold or fastcall a builtin, so each name is tried both ways.
        calls = {
            "table.insert": "({}, 1)", "string.char": "(65)", "bit32.extract": "(255, 0, 4)", "math.ldexp": "(1, 2)",
            "vector.floor": "(vector.create(1, 1, 1))", "setmetatable": "({}, {})", "rawset": "({}, 1, 2)", "rawget": "({}, 1)",
            "getmetatable": '("x")', "bit32.countlz": "(1)", "math.deg": "(1)", "buffer.readi8": "(buffer.create(4), 0)",
        }
        for name, args in calls.items():
            with self.subTest(name=name):
                self.ok("v5-sim", f"assert({name} == nil)")
                self.fails("v5-sim", f"local r = {name}{args}", "attempt to call a nil value")

    def test_every_compiler_builtin_is_registered_or_disabled(self):
        source = (luau_check.luau_source() / "Compiler" / "src" / "Builtins.cpp").read_text(encoding="utf-8")
        start = source.index("static int getBuiltinFunctionId(")
        body = source[start:source.index("if (options.vectorCtor)", start)]
        names, library = set(re.findall(r'isGlobal\("(\w+)"\)', body)), None
        for kind, word in re.findall(r'builtin\.(object|method) == "(\w+)"', body):
            if kind == "object":
                library = word
            else:
                names.add(f"{library}.{word}")
        self.assertGreater(len(names), 130)
        self.assertLessEqual({"assert", "math.abs", "buffer.writeu8", "integer.tonumber"}, names)
        runner = (HERE / "luau_runner.cpp").read_text(encoding="utf-8")
        block = runner[runner.index("kDisabledBuiltins[] = {"):]
        listed = re.findall(r'"([\w.]+)"', re.sub(r"//[^\n]*", "", block[:block.index("nullptr")]))
        disabled = set(listed)
        self.assertEqual(len(listed), len(disabled), "a name is listed twice")
        # The list may hold more names than the compiler folds, such as os.time.
        used = "\n".join(f'check("{name}", {name.split(".")[0]}, {name.partition(".")[2]!r}, {str(name in disabled).lower()})'
                         for name in sorted(names))
        for mode in ("v5-sim", "v5-stage"):
            with self.subTest(mode=mode):
                self.ok(mode, f"""
local function check(name, value, member, disabled)
    if member ~= "" then value = if value == nil then nil else value[member] end
    assert(disabled or type(value) == "function", name .. " is a compiler builtin that is neither registered nor disabled")
end
{used}
""")

    def test_generic_for_needs_ipairs_in_sim(self):
        self.fails("v5-sim", "local t = {}\nfor k, v in t do end", ":2: SAP002")
        self.fails("v5-sim", "local ipairs = function(t) return t end\nfor k, v in ipairs({}) do end", "SAP002")
        self.ok("v5-sim", "local n = 0\nfor _, v in ipairs({ 1, 2, 3 }) do n += v end\nassert(n == 6)")
        self.ok("v5-stage", "local n = 0\nfor _, v in { 1, 2, 3 } do n += v end\nassert(n == 6)")

    def test_endless_loop_runs_out_of_fuel(self):
        self.fails("v5-sim", "while true do end", "SAP_FUEL_EXHAUSTED")
        # The limit belongs to one script: the next one in the batch starts with a full tank.
        spin = b"local n = 0\nfor i = 1, 30000000 do n += 1 end\nassert(n == 30000000)"
        rows = luau_check.run_batch("v5-sim", [("a", b"while true do end"), ("b", spin), ("c", spin)], binary=self.runner)
        self.assertEqual([r[0] == 0 for r in rows], [False, True, True], rows)

    def test_missing_function_is_named(self):
        self.fails("v5-sim", "Physics.create_joint()", "SAP000: Physics.create_joint is not implemented in luau_runner")
        self.ok("v5-sim", "assert(Physics.no_such_name == nil)")
        stats = json.loads(self.ok("v5-sim", "local x = 1", "--stats"))
        self.assertGreater(stats["api_implemented"], 0)
        self.assertGreaterEqual(stats["api_functions"], stats["api_implemented"])

    def test_generated_name_list_is_current(self):
        if sys.version_info < (3, 11):
            proc = subprocess.run([sys.executable, str(HERE / "luau_runner_names.py")], capture_output=True, text=True)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        else:
            import importlib
            self.assertEqual(importlib.import_module("luau_runner_names").main([]), 0)

    # --- rules ----------------------------------------------------------------------------------------

    def test_rule_order_capacity_throttle_and_filters(self):
        self.ok("v5-sim", """
local log = {}
local function add(tag) return function() log[#log + 1] = tag end end
Rule.on("s", { priority = "late" }, add("late"))
Rule.on("s", nil, add("normal"))
Rule.on("s", { priority = 0 }, add("zero"))
Rule.on("s", { priority = "early" }, add("early"))
assert(Rule.emit("s") == 4)
assert(log[1] == "zero" and log[2] == "early" and log[3] == "normal" and log[4] == "late")

-- Without set_tick the tick stands still, so a per_tick rule runs once.
local fired = 0
Rule.on("p", { coalesce = "per_tick" }, function() fired += 1; Rule.emit("p") end)
Rule.emit("p"); Rule.emit("p")
assert(fired == 1)
Rule.set_tick(5)
Rule.emit("p")
assert(fired == 2, "a nested emit must not run the rule again in its own tick")

-- Rule.when: every filter field must match; a numeric key survives a GC.
local hits = {}
Rule.when("field_reaction", { reaction = "arcane_overload" }):run(function() hits[#hits + 1] = "a" end)
Rule.when("field_reaction", { key = 12 }):run(function() hits[#hits + 1] = "k" end)
Rule.emit("field_reaction", { reaction = "freeze", key = 1 })
assert(#hits == 0)
Rule.emit("field_reaction", { reaction = "arcane_overload", key = 12 })
assert(#hits == 2)
""")
        self.fails("v5-sim", 'Rule.on("s", { priority = 3 }, function() end)', "priority")
        self.fails("v5-sim", 'Rule.when("s", { priority = "critical" }):run(function() end)', "priority")
        self.fails("v5-sim", 'Rule.when("' + "x" * 70 + '"):run(function() end)', "63 bytes")
        self.fails("v5-sim", 'for i = 1, 257 do Rule.on("s", {}, function() end) end', "rule_capacity_exceeded")

    def test_input_barrier_undoes_the_hook_and_retries_it(self):
        self.fails("v5-sim", "SapphireV5.set_confirmed_tick(false); Coop.is_confirmed_tick()", "input barrier")
        self.ok("v5-sim", """
SapphireV5.set_confirmed_tick(false)
local seen = {}
Rule.on("s", {}, function(e)
    World.set_counter("hits", World.counter("hits") + 1)
    seen[#seen + 1] = Coop.is_confirmed_tick()
end)
local other = 0
Rule.on("s", {}, function() other += 1 end)
Rule.emit("s", { n = 1 })
assert(#seen == 0 and other == 1, "only the hook that met the barrier waits")
assert(World.counter("hits") == 0, "the staged write of the undone attempt is gone")
assert(Coop.is_predicted_tick() == true)
SapphireV5.set_confirmed_tick(true)
assert(#seen == 1 and seen[1] == true and World.counter("hits") == 1)
SapphireV5.set_confirmed_tick(true)
assert(#seen == 1, "a retry runs once")
""")

    def test_event_lists_match_the_api_file(self):
        events = m7_api.load_idl()["events"]
        aliases = sorted({row["domain_alias"] for row in events if row["mode"] == "sim" and row.get("domain_alias")})
        self.assertGreater(len(aliases), 100)
        checks = "\n".join(f"assert({a} ~= nil, '{a}')" for a in aliases)
        self.ok("v5-sim", checks)

    # --- combat, world, save --------------------------------------------------------------------------

    def test_aoe_returns_an_error_or_nil_and_never_drops_commands(self):
        out = self.ok("v5-sim", """
local bv = Query.batch_view(vector.create(0, 0, 0), 20, 64)
local mask = bv:to_mask64()
local full, applied = 0, 0
for i = 1, 100 do
    local before = SapphireV5.staged_cmds()
    local err = Combat.aoe_apply_batch(bv, mask, { amount = 1, gauge_amount = 0 })
    if err == nil then
        applied += SapphireV5.staged_cmds() - before
    else
        assert(err == "cmd_ring_full" and SapphireV5.staged_cmds() == before)
        full += 1
    end
end
assert(full > 0 and applied == SapphireV5.staged_cmds())
""", "--stats")
        stats = json.loads(out)
        self.assertEqual(stats["total_damage_applied"], stats["batch_targets_applied"])
        for amount in ("-1", "0/0", "1e20", "1.9", "1/0"):
            for call in (f"Combat.aoe_apply_batch(bv, bv:to_mask64(), {{ amount = {amount} }})",
                         f"Combat.aoe_damage_and_gauge(Query.batch_actors_near(vector.create(0, 0, 0), 10, 8), {amount}, 1)"):
                with self.subTest(call=call):
                    self.fails("v5-sim", f"local bv = Query.batch_view(vector.create(0, 0, 0), 20, 4); {call}", "invalid_arg")

    def test_batch_view_holds_at_most_1024_entities(self):
        self.ok("v5-sim", "assert(Query.batch_view(vector.create(0, 0, 0), 1, 1024) ~= nil)")
        self.fails("v5-sim", "local v = Query.batch_view(vector.create(0, 0, 0), 1, 1025)", "at most 1024 entities")

    def test_world_and_save_keys(self):
        self.ok("v5-sim", """
local long = ""
for i = 1, 63 do long ..= "a" end
assert(World.set_counter(long, 7) == nil and World.counter(long) == 7)
assert(World.set_counter(long .. "b", 1) == "invalid_arg" and World.add_counter("", 1) == "invalid_arg")
assert(World.set_flag(long .. "b", true) == "invalid_arg")
for i = 1, 127 do assert(World.set_counter("k" .. i, i) == nil) end
assert(World.set_counter("late", 7) == "cmd_ring_full" and World.add_counter("late", 7) == "cmd_ring_full")
assert(World.set_counter("k5", 50) == nil and World.counter("k5") == 50, "a known key still updates")

assert(Save.kv_get("a") == nil and Save.kv_has("a") == false)
assert(Save.kv_set("a", "b") == nil and Save.kv_get("a") == "b" and Save.kv_has("a") == true)
assert(Save.kv_set("a", "c") == nil and Save.kv_get("a") == "c")
assert(Save.kv_delete("a") == nil and Save.kv_delete("a") == "not_found" and Save.kv_get("a") == nil)
assert(Save.kv_set(long .. "b", "v") == "invalid_arg")

-- desktop_aaa_500k: work units, operators, causal ring events, admitted flow (Q16, 1x)
local a, b, c, d, e = World.governor_budget()
assert(a == 56 and b == 96 and c == 256 and d == 65536 and e == nil)
""")
        rows = luau_check.run_batch("v5-sim", [
            ("set", b'assert(Save.kv_set("a", "b") == nil)'), ("get", b'assert(Save.kv_get("a") == nil)')], binary=self.runner)
        self.assertEqual([r[0] for r in rows], [0, 0], rows)

    # --- physics --------------------------------------------------------------------------------------

    def test_physics_batches_are_atomic_and_check_their_handles(self):
        self.ok("v5-sim", """
local function snap(b, n) local s = ""; for i = 0, n - 4, 4 do s ..= buffer.readu32(b, i) .. "," end; return s end
local cmds, ids, out = buffer.create(3 * 32), buffer.create(8), buffer.create(48)
local body = Handle64.rigid_body(3, 1)
Physics.pack_handle(ids, 0, body)
local function state()
    assert(Physics.read_bodies_batch(ids, out, 1) == 1)
    return snap(out, 48)
end
local start = state()
-- one valid and one NaN impulse: nothing moves
Physics.pack_cmd(cmds, 0, Physics.CMD_IMPULSE, body, vector.create(8, 0, 0), 0, 1)
Physics.pack_cmd(cmds, 1, Physics.CMD_IMPULSE, body, vector.create(0 / 0, 0, 0), 0, 1)
assert(Physics.submit_batch(cmds, 2) == "invalid_arg" and state() == start)
-- one impulse is applied once
assert(Physics.submit_batch(cmds, 1) == nil)
local once = state()
assert(once ~= start)
-- a stale generation, another kind and a null handle move nothing
for i, bad in ipairs({ Handle64.rigid_body(3, 9), Handle64.joint(3, 1), Handle64.rigid_body(3 + 256, 1) }) do
    Physics.pack_cmd(cmds, 0, Physics.CMD_IMPULSE, bad, vector.create(8, 0, 0), 0, 1)
    assert(Physics.submit_batch(cmds, 1) ~= nil and state() == once, "bad handle " .. i)
    Physics.pack_handle(ids, 0, bad)
    local zero = state()
    assert(buffer.readu32(out, 0) == 0 and buffer.readu32(out, 16) == 0)
    Physics.pack_handle(ids, 0, body)
end
-- every exported command constant is taken
for i, op in ipairs({ Physics.CMD_TORQUE, Physics.CMD_MOVE_KINEMATIC_ROT, Physics.CMD_SET_DAMPING, Physics.CMD_SET_LAYER_MASK_LO,
                      Physics.CMD_SET_JOINT_MOTOR, Physics.CMD_SET_ACTUATOR }) do
    Physics.pack_cmd(cmds, 0, op, body, vector.create(0, 0, 1), 0, 1)
    assert(Physics.submit_batch(cmds, 1) == nil, "command " .. op)
end
-- an impulse at a point is a header and a point record; a header alone is refused
Physics.pack_cmd(cmds, 0, Physics.CMD_IMPULSE_AT_PT_HDR, body, vector.create(1, 0, 0), 0, 1)
assert(Physics.submit_batch(cmds, 1) == "invalid_arg")
Physics.pack_cmd(cmds, 1, Physics.CMD_IMPULSE_AT_PT_POINT, body, vector.create(0, 1, 0), 0, 1)
assert(Physics.submit_batch(cmds, 2) == nil)
""")

    def test_rays_use_the_unit_direction(self):
        self.ok("v5-sim", """
local from = vector.create(0, 2, 2)
local mask = CollisionLayer.mask(CollisionLayer.WORLD_STATIC, CollisionLayer.TERRAIN, CollisionLayer.DYNAMIC_PROP)
local h1, d1, x1, y1, z1 = Physics.raycast_fast(from, vector.create(1, 0, 0), 12, mask)
local h2, d2, x2, y2, z2 = Physics.raycast_fast(from, vector.create(4, 0, 0), 12, mask)
assert(h1 ~= nil and h1 ~= false and h1 == h2 and d1 == d2 and x1 == x2 and y1 == y2 and z1 == z2)
""")
        for call in ("Physics.raycast_fast(vector.create(0, 0, 0), vector.create(0, 0, 0), 5)", "Physics.raycast(vector.create(0, 0, 0), vector.create(0, 0, 0), 5)",
                     "Physics.pack_ray(buffer.create(32), 0, vector.create(0, 0, 0), vector.create(0/0, 0, 0), 5)"):
            with self.subTest(call=call):
                self.fails("v5-sim", call, "invalid_arg")

    def test_character_calls_report_bad_input(self):
        self.ok("v5-sim", """
local a = Handle64.actor(1, 1)
local nan = 0 / 0
assert(Character.jump(a, nan) == "invalid_arg" and Character.move_wish(a, vector.create(nan, 0, 0)) == "invalid_arg")
assert(Character.dash(a, vector.create(nan, 0, 0), 1) == "invalid_arg")
assert(Character.jump(a, 1) == nil and Character.move_wish(a, vector.create(1, 1, 1)) == nil)
local n = SapphireV5.staged_cmds()
assert(Character.set_mode(a, "moonwalk") == "invalid_arg" and SapphireV5.staged_cmds() == n)
assert(Character.set_mode(a, "glide") == nil and SapphireV5.staged_cmds() == n + 1)
""")

    def test_wheel_contacts_belong_to_the_vehicle(self):
        self.ok("v5-sim", """
local out = buffer.create(16 * 32)
assert(Vehicles.wheel_contacts(Handle64.vehicle(0, 1), out, 16) == 16)
for i, h in ipairs({ Handle64.actor(0, 1), Handle64.vehicle(1, 1), Handle64.vehicle(0, 9) }) do
    assert(Vehicles.wheel_contacts(h, out, 16) == 0)
end
""")

    def test_overlap_batch_counts_and_limits(self):
        self.ok("v5-sim", """
local req, out = buffer.create(2 * 48), buffer.create(2 * 4 * 48)
assert(Physics.overlap_batch(req, out, 0, 4) == 0)
for i = 0, 1 do -- a 100 m sphere at the origin on every layer; request 1 has a NaN radius
    buffer.writef32(req, i * 48 + 24, if i == 0 then 100 else 0 / 0)
    buffer.writeu32(req, i * 48 + 36, 0xFFFFFFFF)
    buffer.writeu32(req, i * 48 + 40, 0xFFFFFFFF)
end
assert(Physics.overlap_batch(req, out, 2, 4) == 4)
local last = math.huge
for i = 0, 7 do
    local depth, fraction = buffer.readf32(out, i * 48 + 36), buffer.readf32(out, i * 48 + 32)
    if i < 4 then
        assert(depth > 0 and depth <= last and fraction == 0, "deepest first")
        last = depth
    else
        assert(depth == 0 and fraction == -1 and buffer.readu32(out, i * 48) == 0, "a miss row")
    end
end
""")

    def test_force_field_result_and_destroy(self):
        self.ok("v5-sim", """
local desc = { kind = "vortex", pos = vector.create(0, 0, 0), radius_m = 3, strength = 10 }
local got = {}
Rule.on(Events.Physics.force_field_result, { key = "f1" }, function(e) got[#got + 1] = e end)
assert(Physics.request_force_field(desc, "") == "invalid_arg")
assert(Physics.request_force_field({ kind = "tornado", pos = vector.create(0, 0, 0), radius_m = 3, strength = 1 }, "f1") == "invalid_arg")
assert(Physics.request_force_field({ kind = "vortex", pos = vector.create(0, 0, 0), radius_m = 0, strength = 1 }, "f1") == "invalid_arg")
assert(Physics.request_force_field(desc, "f1") == nil and Physics.request_force_field(desc, "f2") == nil)
assert(#got == 0, "the result comes with a later tick")
SapphireV5.set_confirmed_tick(false)
Rule.set_tick(1)
assert(#got == 0, "a predicted tick delivers nothing")
SapphireV5.set_confirmed_tick(true)
Rule.set_tick(2); Rule.set_tick(3)
assert(#got == 1 and got[1].key == "f1" and got[1].outcome == "accepted" and got[1].tick == 1)
local field = got[1].field
assert(typeof(field) == "ForceFieldHandle")
assert(Physics.destroy_force_field(field) == nil and Physics.destroy_force_field(field) == "stale_handle")
""")

    def test_contract_result_needs_a_key(self):
        self.ok("v5-sim", """
local got = {}
Rule.on(Events.Economy.contract_result, {}, function(e) got[#got + 1] = e end)
assert(Economy.create_obligation(1, { amount = 100, rate_q8 = 12 }) == nil)
assert(Economy.post_contract(1, { amount = 100 }, "c1") == nil)
assert(Economy.create_obligation(-1, { amount = 100 }, "c2") == "invalid_arg")
assert(Economy.create_obligation(1, { amount = 0 / 0 }, "c2") == "invalid_arg")
Rule.set_tick(1); Rule.set_tick(2)
assert(#got == 1 and got[1].key == "c1" and typeof(got[1].contract) == "ContractId")
assert(Economy.settle_debt(got[1].contract, { amount = 0 }) == "invalid_arg")
assert(Economy.settle_debt(got[1].contract, { amount = 40 }) == nil)
assert(Economy.settle_debt(Handle64.object(1, 1), { amount = 40 }) == "stale_handle")
""")

    # --- living world, struct views, procgen, nav ------------------------------------------------------

    def test_each_living_domain_takes_only_its_own_commands(self):
        self.ok("v5-sim", """
local buf = buffer.create(2 * Social.LIVING_CMD_STRIDE)
local c = SapphireV5.make_citizen(1, 1)
local kind = { 192, 192, 192, 192, 71, 33, 33, 50 } -- citizen, polity, zone (habitat and field cell), district
local owned = {
    { Social.submit_batch, { [1] = true, [2] = true, [3] = true } },
    { Living.submit_batch, { [4] = true, [6] = true } },
    { Politics.submit_batch, { [5] = true } },
    { Fields.inject_batch, { [7] = true } },
    { Economy.submit_batch, { [8] = true } },
}
for d, row in ipairs(owned) do
    for op = 1, 8 do
        Social.pack_cmd(buf, 0, op, 0, 0, c, c, 1, 0)
        buffer.writeu32(buf, 12, bit32.lshift(kind[op], 24) + 1) -- the subject: row 1, generation 1
        local want = if row[2][op] then nil else "invalid_arg"
        assert(row[1](buf, 1) == want, "domain " .. d .. " op " .. op)
    end
    Social.pack_cmd(buf, 0, 0x8001, 0, 0, c, c, 1, 0)
    assert(row[1](buf, 1) == "so6_denied")
    assert(row[1](buffer.create(513 * 32), 513) == "batch_overflow")
end
Social.pack_cmd(buf, 0, 7, 0, 0, c, c, 1, 0)
buffer.writeu32(buf, 12, bit32.lshift(kind[7], 24) + 1)
buffer.writeu32(buf, 24, 0x7FC00000) -- both payload words start after the two handles
buffer.writeu32(buf, 28, 0x7FC00000)
assert(Fields.inject_batch(buf, 1) == "invalid_arg", "a NaN injection is refused")
""")

    def test_soa_table_view_refuses_a_forged_table(self):
        for count in ("4", "257", "300", "4294967295", "0/0", "-1", "'9'"):
            with self.subTest(count=count):
                self.fails("v5-sim", f"Struct.find_by_id({{row0=Struct.ref_sim(10,1,0),count={count}}},-1)", "expected SoaTableView")
        self.fails("v5-sim", "Struct.len({count=1})", "expected SoaTableView")

    def test_batches_refuse_bad_records_with_the_listed_code(self):
        self.ok("v5-sim", """
local b = buffer.create(64)
buffer.writeu16(b, 0, 8); buffer.writeu32(b, 8, 0xFFFFFFC3); buffer.writeu32(b, 12, 0xDEADBEEF)
assert(Economy.submit_batch(b, 1) == "invalid_arg")
local c = SapphireV5.make_citizen(3, 1)
local function order(at, district, gen) Economy.pack_trade_order(b, at, c, district, 1, 0, 2, 65536, gen, 5, 1) end
local keys, row = buffer.create(4), buffer.create(32)
buffer.writeu16(keys, 0, 1); buffer.writeu8(keys, 2, 1)
assert(Economy.read_markets_batch(keys, row, 1) == 1)
local gen, before = buffer.readu32(row, 24), {}
for i = 1, 8 do before[i] = buffer.readu32(row, i * 4 - 4) end
order(0, 1, gen); order(1, 8, gen)
assert(Economy.submit_orders_batch(b, 2) == "invalid_arg")
order(1, 1, gen + 1)
assert(Economy.submit_orders_batch(b, 2) == "invalid_arg")
assert(Economy.read_markets_batch(keys, row, 1) == 1)
for i, word in ipairs(before) do assert(buffer.readu32(row, i * 4 - 4) == word, "a refused batch trades nothing") end
order(1, 1, gen)
assert(Economy.submit_orders_batch(b, 2) == nil and Economy.submit_orders_batch(b, 3) == "invalid_arg")
assert(Economy.submit_orders_batch(buffer.create(513 * 32), 513) == "batch_overflow")
buffer.fill(b, 0, 0)
Social.pack_cmd(b, 0, 8, 0, 0, SapphireV5.make_district(9, 1), c, 2147483647, 0)
assert(Economy.submit_batch(b, 1) == nil and Economy.submit_batch(b, 1) == nil)
assert(Economy.read_markets_batch(keys, row, 1) == 1 and buffer.readu16(row, 20) == 10000, "the tariff is clamped, it does not wrap")
buffer.writeu16(keys, 0, 8)
assert(Economy.read_markets_batch(keys, row, 1) == 1)
for off = 0, 28, 4 do assert(buffer.readu32(row, off) == 0, "a key of no market gives a zero row") end
local k = Jobs.define("k")
for _, n in ipairs({ 0, 3, 11 }) do
    local rows, code = Jobs.dispatch_living_batch(k, buffer.create(n), buffer.create(32), 1)
    assert(rows == 0 and code == "invalid_arg")
end
local rows, code = Jobs.dispatch_living_batch(k, buffer.create(12), buffer.create(63), 2)
assert(rows == 0 and code == "invalid_arg")
""")
        self.ok("v5-stage", """
local b = buffer.create(64)
local function refused(submit, n) assert(submit(b, n or 1) == "invalid_arg"); buffer.fill(b, 0, 0) end
buffer.writef32(b, 12, 8); buffer.writeu32(b, 28, 0xFFFFFF05); refused(Stage.light.submit_batch)
buffer.writeu32(b, 28, 1); refused(Stage.map.submit_pins_batch)
buffer.writeu32(b, 60, 1); refused(Stage.debug.draw_living_batch, 2)
Stage.ui.pack_spring_cmd(b, 0, 128, 0, 1, 0, 120, 14, 2); refused(Stage.ui.submit_spring_batch)
Stage.ui.pack_patch_cmd(b, 0, 0xFFFFFFFF, 1, 0, 0, 1, 1); refused(Stage.ui.submit_patch_batch)
for op = 2, 4 do
    for _, value in ipairs({ 0/0, 1/0, -1/0 }) do
        Stage.ui.pack_patch_cmd(b, 0, 0, op, 0, 0, 1, 1, value); refused(Stage.ui.submit_patch_batch)
    end
end
Stage.ui.pack_patch_cmd(b, 0, 0, 5, 0, 0, 1, 1); buffer.writeu32(b, 24, 0x7F800000) -- a LocId, not an f32
assert(Stage.ui.submit_patch_batch(b, 1) == nil); buffer.fill(b, 0, 0)
Stage.audio.pack_cmd(b, 0, 3, 1, 64, vector.zero, 1); refused(Stage.audio.submit_batch)
Stage.audio.pack_cmd(b, 0, 1, 1, nil, vector.zero, 1); refused(Stage.foley.submit_batch)
Stage.audio.pack_rtpc(b, 0, 64, 0, 1); refused(Stage.audio.submit_rtpc_batch)
Stage.a11y.pack_node_cmd(b, 0, 128, 0, 1, 2, 1, 0, 0, 1, 1, 0, 1); refused(Stage.a11y.submit_nodes_batch)
buffer.writeu16(b, 8, 65535); refused(Stage.anim.batch_submit)
local big = buffer.create(1025 * 32)
for _, submit in ipairs({ Stage.light.submit_batch, Stage.map.submit_pins_batch, Stage.debug.draw_living_batch, Stage.ui.submit_spring_batch,
    Stage.ui.submit_patch_batch, Stage.audio.submit_batch, Stage.audio.submit_rtpc_batch, Stage.foley.submit_batch,
    Stage.a11y.submit_nodes_batch, Stage.a11y.submit_sdh_batch }) do
    assert(submit(big, 1025) == "batch_overflow" and submit(big, -1) == "invalid_arg" and submit(big, 2051) == "invalid_arg")
end
-- A finite spring that leaves the f32 range rests at its target.
Stage.ui.pack_spring_cmd(b, 0, 5, 0, 1e30, 0, 1e30, 14, 1)
assert(Stage.ui.submit_spring_batch(b, 1) == nil)
-- A light update names a light that exists.
buffer.fill(b, 0, 0)
buffer.writeu16(b, 0, 0x9408); buffer.writeu32(b, 4, 200); buffer.writef32(b, 8, 5); buffer.writef32(b, 12, 2)
assert(Stage.render.submit_batch(b, 1) == "stale_handle")
buffer.fill(b, 0, 0)
-- A voice that post_event_handle gives is a target of the batch.
local voice = Stage.audio.post_event_handle("sfx:a", vector.zero)
Stage.audio.pack_cmd(b, 0, 3, 1, voice, vector.zero, 1)
assert(Stage.audio.submit_batch(b, 1) == nil)
local bind, params = buffer.create(32), buffer.create(0)
for _, g in ipairs({ { 4194304, 2097152, 2097152 }, { 65536, 1, 1 }, { 1, 0, 1 }, { 1, 1, -1 }, { 0/0, 1, 1 }, { 1, 1.5, 1 } }) do
    assert(Stage.render.dispatch_compute("proc:a", g[1], g[2], g[3], bind, params) == "invalid_arg")
end
assert(Stage.render.dispatch_compute("proc:a", 1, 1, 1, buffer.create(31), params) == "invalid_arg")
assert(Stage.render.dispatch_compute("proc:a", 1, 1, 1, bind, buffer.create(4)) == "invalid_arg")
local m = Stage.mesh.create_dynamic_mesh(3, 3)
assert(Stage.render.submit_custom_pass("proc:a", m, bind, params) == "invalid_arg", "a compute record")
buffer.writeu32(bind, 8, 2)
assert(Stage.render.dispatch_compute("proc:a", 2, 1, 1, bind, params) == nil)
assert(Stage.render.dispatch_compute("proc:a", 1, 1, 1, bind, params) == "invalid_arg", "the record names other groups")
buffer.writeu32(bind, 8, 0); buffer.writeu16(bind, 26, 4)
assert(Stage.render.dispatch_compute("proc:a", 1, 1, 1, bind, params) == "invalid_arg", "a flag bit with no meaning")
buffer.writeu16(bind, 26, 0); buffer.writeu16(bind, 24, 2)
assert(Stage.render.submit_custom_pass("proc:a", m, bind, params) == nil)
local t = Stage.render.create_dynamic_texture(4, 4, "rgba8_unorm")
for _, bad in ipairs({ 0/0, 1.5, 1/0 }) do
    assert(Stage.render.upload_texture_rect(t, bad, 0, 1, 1, b) == "invalid_arg" and Stage.render.upload_texture_rect(t, 0, 0, 1, bad, b) == "invalid_arg")
end
local idx = buffer.create(6)
buffer.writeu16(idx, 2, 1); buffer.writeu16(idx, 4, 3)
assert(Stage.mesh.upload_dynamic_mesh(m, buffer.create(48), 3, idx, 3, vector.zero, vector.one) == "invalid_arg")
buffer.writeu16(idx, 4, 2)
assert(Stage.mesh.upload_dynamic_mesh(m, buffer.create(48), 3, idx, 3, vector.zero, vector.one) == nil)
""")

    def test_every_batch_call_checks_its_row_count(self):
        """D35 batch rule: cap + 1, a negative count, a count that is no whole number and a short buffer."""
        absent = {"Entity.set_transforms_batch", "Physics.raycast_batch_ex", "Stage.jobs.submit_cmds"} # not in the runner
        checked = 0
        for m in m7_api.load_idl()["members"]:
            name, cap = m["name"], m.get("max_rows")
            if not cap or name in absent:
                continue
            checked += 1

            def call(count, size):
                args = []
                for param in m["params"]:
                    arg, kind = (part.strip() for part in param.split(":", 1))
                    if arg in ("count", "tile_count", "bind_count", "district_count", "patch_count"):
                        args.append(count)
                    elif kind.startswith("buffer"):
                        args.append(f"buffer.create({size})")
                    elif kind.startswith("string"):
                        args.append('"a"')
                    elif kind == "DynamicMeshHandle":
                        args.append("(Stage.mesh.create_dynamic_mesh(4, 6))")
                    elif kind == "RibbonHandle":
                        args.append("SapphireV5.make_ribbon(1, 1)")
                    elif kind == "FlowFieldHandle":
                        args.append("(Nav.subscribe_flow_field(vector.zero, 16, 1))")
                    elif kind == "StudioTxHandle":
                        args.append('Stage.studio.begin_tx("a")')
                    elif kind in ("Actor", "Entity", "Handle64", "MeshBatchHandle"):
                        args.append("SapphireV5.make_actor(1, 1)")
                    else:
                        args.append("4")
                return f"{name}({', '.join(args)})"

            above = call(str(cap + 1), (cap + 1) * 64)
            bad = [call("-1", 4096), call("1.5", 4096), call("0/0", 4096), call("1/0", 4096), call(str(cap), 8)]
            mode = "v5-stage" if name.startswith("Stage.") else "v5-sim"
            dev = "SapphireV5.set_dev_mode(true) " if name.startswith(("Stage.debug.", "Stage.studio.")) else ""
            code = "batch_overflow" if "batch_overflow" in m.get("error_codes", ()) else "invalid_arg"
            with self.subTest(call=name):
                if "SapphireError?" in m["returns"]:
                    pick = "select(-1, {})".format if m["returns"].startswith("(") else "({})".format
                    self.ok(mode, f'{dev}assert({pick(above)} == "{code}", "cap")')
                    self.ok(mode, dev + " ".join(f'assert({pick(c)} == "invalid_arg", "count {i}")' for i, c in enumerate(bad)))
                    continue
                for c in bad + [above]:
                    run = self.run_script(mode, dev + "local _ = " + c)
                    self.assertNotEqual(run.returncode, 0, c)
                    self.assertRegex(run.stderr, "out of range|too small|buffer bounds", c)
        self.assertGreater(checked, 60)

    def test_field_sample_masks_and_packing(self):
        for mask in ("0", "0x100", "0x1F", "0xFFFFFFFF"):
            with self.subTest(mask=mask):
                self.fails("v5-sim", f"local b = buffer.create(32) buffer.writeu32(b, 12, {mask}) Fields.sample_batch(b, 1)", "channel_mask")
        self.ok("v5-sim", """
local b = buffer.create(64)
buffer.writeu32(b, 12, 0x0F); buffer.writeu32(b, 44, 0x2A) -- channels 1, 3 and 5
assert(Fields.sample_batch(b, 2) == 2)
assert(buffer.readu32(b, 12) == 0x0F and buffer.readu32(b, 44) == 0x2A)
assert(buffer.readf32(b, 48) == buffer.readf32(b, 20) and buffer.readf32(b, 52) == buffer.readf32(b, 28))
assert(buffer.readf32(b, 56) == 0 and buffer.readf32(b, 60) == 0)
""")

    def test_field_sample_outside_the_window_is_the_canonical_nan(self):
        self.ok("v5-sim", """
for _, at in ipairs({ vector.create(1000, 0, 0), vector.create(0, 0, -17), vector.create(0, math.huge, 0), vector.create(0/0, 0, 0) }) do
    local b = buffer.create(64)
    buffer.writef32(b, 0, at.x); buffer.writef32(b, 4, at.y); buffer.writef32(b, 8, at.z)
    buffer.writeu32(b, 12, 0x21); buffer.writeu32(b, 44, 1)
    assert(Fields.sample_batch(b, 2) == 2)
    assert(buffer.readu32(b, 12) == 0x21 and buffer.readu32(b, 16) == 0x7FC00000 and buffer.readu32(b, 20) == 0x7FC00000)
    assert(buffer.readu32(b, 24) == 0 and buffer.readu32(b, 28) == 0, "an unused value is 0")
    assert(buffer.readf32(b, 48) == buffer.readf32(b, 48), "the next row is inside")
end
""")

    def test_weather_fast_gives_the_kind_that_set_weather_stored(self):
        kinds = next(e["values"] for e in m7_api.load_idl()["enums"] if e["name"] == "WeatherPreset")
        for ordinal, kind in enumerate(kinds):
            with self.subTest(kind=kind):
                self.ok("v5-sim", f"""
assert(World.set_weather("{kind}", 0.5) == nil)
local at, intensity = World.weather_fast()
assert(at == {ordinal} and intensity == 0.5, at)
""")

    def test_a_ray_miss_keeps_its_row(self):
        self.ok("v5-sim", """
local req, out = buffer.create(96), buffer.create(96)
local mask = CollisionLayer.mask(CollisionLayer.WORLD_STATIC, CollisionLayer.TERRAIN, CollisionLayer.DYNAMIC_PROP)
local from = vector.create(0, 2, 2)
Physics.pack_ray(req, 0, from, vector.create(-1, 0, 0), 12, mask)
Physics.pack_ray(req, 1, from, vector.create(0, 1, 0), 0, mask)
Physics.pack_ray(req, 2, from, vector.create(1, 0, 0), 12, mask) -- only the last ray has a body in its way
assert(Physics.raycast_batch(req, out, 3) == 3, "one row for each ray")
for i = 0, 1 do
    assert(buffer.readu32(out, i * 32) == 0 and buffer.readu32(out, i * 32 + 4) == 0 and buffer.readf32(out, i * 32 + 8) == -1)
    assert(not Physics.unpack_ray_hit(out, i))
end
assert(Physics.unpack_ray_hit(out, 2) and buffer.readf32(out, 72) > 0)
""")

    def test_contested_claims(self):
        """D35 "Contested claims": one outstanding key across both domains, u16 ordinals and one keyed result."""
        self.ok("v5-sim", """
local a, b = SapphireV5.make_actor(1, 1), SapphireV5.make_actor(2, 1)
local got = {}
Rule.on(Events.Mounts.mount_result, {}, function(e) got[#got + 1] = e end)
Rule.on(Events.Ai.affordance_result, {}, function(e) got[#got + 1] = e end)
assert(Mounts.mount(a, b, 65535, "s") == nil)
assert(Mounts.mount(a, b, 1, "s") == "cooldown" and Mounts.dismount(a, b, 1, "s") == "cooldown")
assert(Ai.reserve_affordance(a, b, 1, "s") == "cooldown", "the key is busy in both domains")
for _, bad in ipairs({ -1, 65536, 1.5, 0 / 0 }) do
    assert(Mounts.mount(a, b, bad, "t") == "invalid_arg" and Ai.reserve_affordance(a, b, bad, "t") == "invalid_arg")
end
assert(Mounts.dismount(a, b, 1, "") == "invalid_arg")
local long = "" -- 96 characters, the longest key that m7_needs.py accepts
for _ = 1, 96 do long ..= "k" end
for _, claim in ipairs({ Mounts.mount, Mounts.dismount, Ai.reserve_affordance }) do
    assert(claim(a, b, 1, long .. "k") == "invalid_arg", "97 characters")
end
assert(Ai.reserve_affordance(a, b, 4, "u") == nil and #got == 0)
Rule.set_tick(1)
Rule.set_tick(2)
assert(#got == 2, #got)
assert(got[1].key == "s" and got[1].operation == "mount" and got[1].outcome == "accepted" and got[1].current == true)
assert(got[1].seat == 65535 and got[1].rider == a and got[1].mount == b)
assert(got[2].operation == "reserve" and got[2].slot == 4 and got[2].actor == a and got[2].object == b)
assert(Mounts.dismount(a, b, 1, "s") == nil, "the key is free after its result")
assert(Mounts.mount(a, b, 1, long) == nil and Ai.reserve_affordance(a, b, 1, long) == "cooldown")
assert(Ai.reserve_affordance(a, b, 1, string.sub(long, 1, 95) .. "x") == nil, "the last character counts")
Rule.set_tick(3)
Rule.set_tick(4)
assert(#got == 5 and got[4].key == long and got[5].key == string.sub(long, 1, 95) .. "x")
assert(Mounts.dismount(a, b, 1, "s") == nil)
for i = 2, 14 do assert(Mounts.mount(a, b, 1, "k" .. i) == nil) end
assert(Mounts.mount(a, b, 1, "k15") == "cmd_ring_full", "14 credits for durable results")
""")
        self.fails("v5-sim", 'Mounts.mount(1, 2, 1, "s")', "")

    def test_time_skip_modes(self):
        modes = next(e["values"] for e in m7_api.load_idl()["enums"] if e["name"] == "TimeSkipMode")
        for mode in modes:
            self.ok("v5-sim", f'assert(World.time_skip_checked(1, "{mode}") == nil and Coop.request_calendar_vote(3, "{mode}") == nil)')
        self.ok("v5-sim", """
assert(World.time_skip_checked(1) == nil)
for _, bad in ipairs({ "fast", "", "bounded_days\\0" }) do
    assert(World.time_skip_checked(3, bad) == "invalid_arg" and Coop.request_calendar_vote(3, bad) == "invalid_arg", bad)
end
local _, votes = Coop.time_vote_state_fast()
assert(votes == 0, "a refused vote does not count")
SapphireV5.set_confirmed_tick(false)
assert(World.time_skip_checked(3, "fast") == "unconfirmed_tick" and Coop.request_calendar_vote(3, "fast") == "unconfirmed_tick")
""")

    def test_a_batch_of_max_rows_is_not_refused_for_its_size(self):
        """The cap itself is legal: no overflow code and no size error for a buffer that holds every row."""
        self.ok("v5-stage", """
local b = buffer.create(1025 * 32)
for i = 0, 1024 do buffer.writeu16(b, i * 32, 3) end
assert(Stage.audio.submit_batch(b, 1024) == nil and Stage.audio.submit_batch(b, 1025) == "batch_overflow")
""")
        self.ok("v5-sim", """
local c = SapphireV5.make_citizen(1, 1)
local b = buffer.create(513 * 32)
for i = 0, 512 do Social.pack_cmd(b, i, 1, 0, 0, c, c, 0, 0) end
assert(Social.submit_batch(b, 512) == nil and Social.submit_batch(b, 513) == "batch_overflow")
""")

    def test_reserved_words_of_a_record_are_zero(self):
        """D35: a flags word without a defined bit, an unknown animation op and a binding checksum are refused."""
        self.ok("v5-sim", """
local b, c = buffer.create(64), SapphireV5.make_citizen(1, 1)
for i = 0, 1 do Social.pack_cmd(b, i, 1, 0, 0, c, c, 1, 0) end
assert(Social.submit_batch(b, 2) == nil)
for bit = 0, 15 do
    Social.pack_cmd(b, 1, 1, bit32.lshift(1, bit), 0, c, c, 1, 0)
    assert(Social.submit_batch(b, 2) == "invalid_arg", "living flag bit " .. bit)
end
""")
        self.ok("v5-stage", """
local b = buffer.create(64)
local function each(submit, pack)
    pack(0, 0) pack(1, 0)
    assert(submit(b, 2) == nil)
    for bit = 0, 15 do
        pack(1, bit32.lshift(1, bit))
        assert(submit(b, 2) == "invalid_arg", "flag bit " .. bit)
    end
end
each(Stage.audio.submit_batch, function(i, flags) Stage.audio.pack_cmd(b, i, 3, 1, nil, vector.zero, 1, flags) end)
each(Stage.ui.submit_patch_batch, function(i, flags) Stage.ui.pack_patch_cmd(b, i, 1, 1, 0, 0, 1, 1, 0, 0, flags) end)
local actor = SapphireV5.make_actor(1, 1)
for op = 0, 8 do
    Stage.anim.pack_cmd(b, 0, actor, 1, 0, vector.zero, 1, 4)
    Stage.anim.pack_cmd(b, 1, actor, op, 0, vector.zero, 1, 65535)
    assert(Stage.anim.batch_submit(b, 2) == if op >= 1 and op <= 4 then nil else "invalid_arg", "anim op " .. op)
end
for bit = 16, 31 do
    Stage.anim.pack_cmd(b, 1, actor, 2, 0, vector.zero, 1, 4)
    buffer.writeu32(b, 44, bit32.bor(buffer.readu32(b, 44), bit32.lshift(1, bit)))
    assert(Stage.anim.batch_submit(b, 2) == if bit == 30 then "so6_denied" else "invalid_arg", "anim flag bit " .. bit)
end
local bind, params = buffer.create(32), buffer.create(0)
local m = Stage.mesh.create_dynamic_mesh(3, 3)
assert(Stage.render.dispatch_compute("proc:a", 1, 1, 1, bind, params) == nil)
buffer.writeu32(bind, 20, 1)
assert(Stage.render.dispatch_compute("proc:a", 1, 1, 1, bind, params) == "invalid_arg", "bind_crc32 of a dispatch")
buffer.writeu16(bind, 24, 1)
assert(Stage.render.submit_custom_pass("proc:a", m, bind, params) == "invalid_arg", "bind_crc32 of a pass")
buffer.writeu32(bind, 20, 0)
assert(Stage.render.submit_custom_pass("proc:a", m, bind, params) == nil)
""")

    def test_text_ranges_are_checked_before_the_first_byte(self):
        self.ok("v5-stage", """
local function same(out, text)
    for i = 1, buffer.len(out) do
        if buffer.readu8(out, i - 1) ~= string.byte(text, i) then return false end
    end
    return true
end
local function run(offset, cap, size)
    local req, out = buffer.create(64), buffer.create(size)
    buffer.fill(out, 0, 35)
    for i = 0, 1 do buffer.writeu32(req, i * 32, 12) buffer.writeu16(req, i * 32 + 6, 8) end
    buffer.writeu32(req, 40, offset)
    buffer.writeu16(req, 38, cap)
    local ok, bytes = pcall(Stage.loc.format_batch_buf, req, 2, out)
    return ok, bytes, out
end
for _, bad in ipairs({ { 0xFFFFFFF0, 32, 16 }, { 9, 8, 16 }, { 8, 8, 15 }, { 7, 8, 16 }, { 0, 8, 16 }, { 17, 0, 16 } }) do
    local ok, message, out = run(bad[1], bad[2], bad[3])
    assert(not ok and string.sub(message, -9) == "last one)" and same(out, "################"))
end
local ok, bytes, out = run(8, 8, 16)
assert(ok and bytes == 10 and same(out, "L12:0###L12:0###"))
""")

    def test_job_options_without_an_executor_are_refused(self):
        """SAP039 is an error in the linter. At run time the same options raise an argument error."""
        accepted = ("", ", {}", ", { overflow = 'clamp_canonical' }", ", { double_buffered = false }")
        refused = {", { overflow = 'fail_deterministic' }": "SAP039", ", { double_buffered = true }": "SAP039",
                   ", { overflow = 'clamp_canonical\\0evil' }": "JobOverflowPolicy",
                   ", { overflow = 'other' }": "JobOverflowPolicy", ", { overflow = 1 }": "JobOverflowPolicy",
                   ", { double_buffered = 1 }": "not a boolean", ", 1": "table expected"}
        for mode, name in (("v5-sim", "Jobs.define"), ("v5-stage", "Stage.jobs.define")):
            for options in accepted:
                self.ok(mode, f'assert(typeof({name}("k"{options})) == "KernelHandle64")')
            for options, text in refused.items():
                with self.subTest(call=name, options=options):
                    self.fails(mode, f'local _ = {name}("k"{options})', text)
        for mode, name in (("v5-sim", "Define.soa_table"), ("v5-stage", "Stage.define.soa_table")):
            for options in accepted[1:]:
                self.ok(mode, f'{name}("t"{options})')
            for options, text in list(refused.items())[:6]:
                with self.subTest(call=name, options=options):
                    self.fails(mode, f'{name}("t"{options})', text)

    def test_struct_writes_return_the_listed_code(self):
        self.ok("v5-sim", """
local row = Struct.ref_sim(1, 1, 5)
for field = 0, 10 do
    assert(Struct.set_f32(row, field, 20 + field) == nil and Struct.get_f32(row, field) == 20 + field)
end
assert(Struct.set_f32(row, 11, 1) == "invalid_arg", "the row key is u32")
assert(Struct.set_f32(row, 0, 0 / 0) == "invalid_arg" and Struct.set_f32(row, 0, 1 / 0) == "invalid_arg")
assert(Struct.get_f32(row, 0) == 20)
assert(Struct.set_f32(Struct.ref_sim(1, 1, 65535), 0, 1) == "stale_handle")
local view = Struct.bind_world_table("ws/citizens_hot")
assert(Struct.set_f32(view.row0, 0, 1) == "invalid_arg", "a world row is read-only")
""")
        for name in ("ws/other", "ws/citizens_hot\\0x"):
            self.fails("v5-sim", f'local _ = Struct.bind_world_table("{name}")', "unknown world table")
        self.ok("v5-stage", """
local row = Stage.jobs.ref_stage(1, 1, 5)
assert(Stage.jobs.set_f32(row, 0, 3) == nil and Stage.jobs.get_f32(row, 0) == 3)
assert(Stage.jobs.set_f32(row, 99, 3) == "invalid_arg" and Stage.jobs.set_f32(row, 0, 0 / 0) == "invalid_arg")
assert(Stage.jobs.set_f32(Stage.jobs.ref_stage(1, 1, 65535), 0, 1) == "stale_handle")
""")

    def test_a_zero_byte_does_not_end_a_name(self):
        """A name is compared in its full length, so "rain\\0x" is not "rain"."""
        self.ok("v5-sim", """
assert(World.set_weather("rain", 1) == nil and World.set_weather("rain\\0x", 1) == "invalid_arg")
assert(Nav.waystone("harbor") ~= nil and Nav.waystone("harbor\\0x") == nil)
""")
        self.fails("v5-sim", 'Rule.on(Events.beat, { priority = "early\\0x" }, function() end)', "Rule priority must be")
        self.ok("v5-stage", """
assert(Stage.render.set_workflow_defaults("standard_pbr") == nil and Stage.render.set_workflow_defaults("standard_pbr\\0x") == "invalid_arg")
assert(Stage.post.set_upscaler("auto") == nil and Stage.post.set_upscaler("auto\\0x") == "invalid_arg" and Stage.post.set_upscaler("") == "invalid_arg")
local tex, code = Stage.render.create_dynamic_texture(4, 4, "r8_unorm\\0x")
assert(tex == nil and code == "invalid_arg")
""")

    def test_living_subjects_name_the_row_by_their_index(self):
        """Op 8: a DistrictId whose index is the market row, district * 8 + commodity. Op 7: a ZoneId with the field cell."""
        self.ok("v5-sim", """
local keys, rows = buffer.create(64 * 4), buffer.create(64 * 32)
for i = 0, 63 do
    buffer.writeu16(keys, i * 4, i // 8)
    buffer.writeu8(keys, i * 4 + 2, i % 8)
end
local function tariffs()
    assert(Economy.read_markets_batch(keys, rows, 64) == 64)
    local out = {}
    for i = 0, 63 do out[i + 1] = buffer.readu16(rows, i * 32 + 20) end
    return out
end
local cmd = buffer.create(32)
local none = SapphireV5.make_citizen(0, 1)
for _, row in ipairs({ 0, 3, 3 * 8 + 1, 63 }) do
    local before = tariffs()
    Social.pack_cmd(cmd, 0, 8, 0, 0, SapphireV5.make_district(row, 1), none, 100, 0)
    assert(Economy.submit_batch(cmd, 1) == nil)
    for i, now in ipairs(tariffs()) do assert(now == before[i] + (if i == row + 1 then 100 else 0)) end
end
Social.pack_cmd(cmd, 0, 8, 0, 0, SapphireV5.make_district(64, 1), none, 100, 0)
assert(Economy.submit_batch(cmd, 1) == "invalid_arg")
Social.pack_cmd(cmd, 0, 7, 0, 0, SapphireV5.make_district(3, 1), none, 0, 0)
assert(Fields.inject_batch(cmd, 1) == "invalid_arg", "op 7 takes a ZoneId")
""")

    def test_stage_has_sine_and_cosine_and_sim_has_not(self):
        self.ok("v5-stage", """
assert(math.sin(0) == 0 and math.cos(0) == 1 and math.abs(math.sin(math.pi / 6) - 0.5) < 1e-15)
assert(math.abs(math.sin(2) ^ 2 + math.cos(2) ^ 2 - 1) < 1e-15)
""")
        self.ok("v5-sim", 'assert(math["sin"] == nil and math["cos"] == nil and math["fmod"] == nil)')

    def test_the_type_probe_offers_the_library_of_the_runner(self):
        """probe.h lists the value globals of the v5 modes: no name more, no name less than the runner registers."""
        text = (HERE / "luau_types/probe.h").read_text(encoding="utf-8")
        body = text[text.index("Library names = {"):text.index("return names;")]
        common, stage = body.split("if (stage)")
        sim = {name: set(re.findall(r'"(\w+)"', members)) for name, members in re.findall(r'\{"(\w+)", \{([^{}]*)\}\}', common)}
        full = {name: set(members) for name, members in sim.items()}
        full.update((name, set()) for name in re.findall(r'"(\w+)"', re.search(r"for \(const char\* name : \{(.*?)\}", stage)[1]))
        for name, names in re.findall(r'names\["(\w+)"\]\.insert\((.*?)\);', stage):
            full[name] |= set(re.findall(r'"(\w+)"', names))
        for name, names in re.findall(r'names\["(\w+)"\] = \{(".*?)\};', stage):
            full[name] = set(re.findall(r'"(\w+)"', names))
        self.assertEqual({"next", "pairs", "pcall", "utf8"}, set(full) - set(sim))
        standard = {"assert", "error", "ipairs", "print", "select", "tonumber", "tostring", "type", "typeof", "next", "pairs",
                    "pcall", "xpcall", "require", "rawget", "rawset", "rawequal", "rawlen", "getmetatable", "setmetatable", "newproxy",
                    "unpack", "gcinfo", "collectgarbage", "getfenv", "setfenv", "loadstring", "_G", "_VERSION", "math", "table",
                    "string", "coroutine", "bit32", "utf8", "os", "debug", "buffer", "vector", "integer"}
        members = {
            "math": "abs acos asin atan atan2 ceil clamp cos cosh deg exp floor fmod frexp huge isfinite isinf isnan ldexp lerp log log10 "
                    "map max min modf noise pi pow rad random randomseed round sign sin sinh sqrt tan tanh",
            "table": "clear clone concat create find foreach foreachi freeze getn insert isfrozen maxn move pack remove sort unpack",
            "string": "byte char find format gmatch gsub len lower match pack packsize rep reverse split sub unpack upper",
            "bit32": "arshift band bnot bor btest bxor byteswap countlz countrz extract lrotate lshift replace rrotate rshift",
            "buffer": "copy create fill fromstring len readbits readf32 readf64 readi16 readi32 readi8 readstring readu16 readu32 readu8 "
                      "tostring writebits writef32 writef64 writei16 writei32 writei8 writestring writeu16 writeu32 writeu8",
            "vector": "abs angle ceil clamp create cross dot floor lerp magnitude max min normalize one sign zero",
            "utf8": "char charpattern codepoint codes graphemes len nfcnormalize nfdnormalize offset"}
        for mode, listed in (("v5-sim", sim), ("v5-stage", full)):
            self.assertLessEqual(set(listed), standard)
            lines = [f'print("{name}", {name} ~= nil)' for name in sorted(standard)]
            for name, text in members.items():
                self.assertLessEqual(listed.get(name, set()), set(text.split()))
                if name in listed:
                    lines += [f'print("{name}.{member}", {name}["{member}"] ~= nil)' for member in text.split()]
            found = {line.split()[0] for line in self.ok(mode, "\n".join(lines)).splitlines() if line.endswith("true")}
            wanted = set(listed) | {f"{name}.{member}" for name in listed for member in listed[name]}
            self.assertEqual(found, wanted, mode)
        # In Stage the tables can be read out, so a member outside the names above cannot hide either.
        for name in sorted(n for n in full if full[n]):
            out = self.ok("v5-stage", f"for k in pairs({name}) do print(k) end").split()
            self.assertEqual(set(out), full[name], name)

    def test_batch_readers_need_two_buffers(self):
        for call in ("Social.read_citizens_batch(b, b, 2)", "Living.read_schedules_batch(b, b, 2)", "Living.read_habitats_batch(b, b, 2)",
                     "Politics.read_polities_batch(b, b, 2)", "Economy.read_markets_batch(b, b, 2)", "Physics.read_bodies_batch(b, b, 2)",
                     "Ai.perception_batch(b, b, 2)", "Mounts.read_swarms_batch(b, b, 2)", "Nav.find_paths_batch(b, b, c, 2)",
                     "Nav.find_paths_batch(b, c, b, 2)", "Nav.find_paths_batch(b, c, c, 2)"):
            with self.subTest(call=call):
                self.fails("v5-sim", f"local b, c = buffer.create(256), buffer.create(256) {call}", "need two buffers")
        self.fails("v5-stage", "local b = buffer.create(256) Stage.loc.format_batch_buf(b, 2, b)", "need two buffers")
        # A request that is as large as its row can be answered in place: each request is read before its row is written.
        self.ok("v5-sim", """
local b, req, out = buffer.create(96), buffer.create(96), buffer.create(96)
for i = 0, 2 do
    buffer.writef32(req, i * 32, i * 4); buffer.writef32(req, i * 32 + 4, 20); buffer.writef32(req, i * 32 + 16, -40)
    buffer.writeu32(req, i * 32 + 24, 0xFFFFFFFF); buffer.writeu32(req, i * 32 + 28, 0xFFFFFFFF)
end
buffer.copy(b, 0, req)
assert(Physics.raycast_batch(req, out, 3) == Physics.raycast_batch(b, b, 3))
for off = 0, 92, 4 do assert(buffer.readu32(b, off) == buffer.readu32(out, off)) end
""")

    def test_swarm_command_kinds(self):
        self.ok("v5-sim", """
local h = Mounts.spawn_swarm("swarm:a", vector.zero, 8)
local b = buffer.create(32)
for kind, name in ipairs({ "move_to", "attack_target", "scatter", "orbit", "regroup", "retreat" }) do
    Mounts.pack_swarm_cmd(b, 0, h, name, vector.zero, nil, 1)
    assert(Mounts.submit_swarm_cmds_batch(b, 1) == nil)
end
for off = 0, 30, 2 do
    if buffer.readu16(b, off) == 5 then
        buffer.writeu16(b, off, 6)
        assert(Mounts.submit_swarm_cmds_batch(b, 1) == "invalid_arg")
        buffer.writeu16(b, off, 65535)
        assert(Mounts.submit_swarm_cmds_batch(b, 1) == "invalid_arg")
        return
    end
end
error("no field holds retreat")
""")
        self.fails("v5-sim", 'Mounts.pack_swarm_cmd(buffer.create(32), 0, SapphireV5.make_actor(1, 1), "flee", vector.zero, nil, 1)', "SwarmCmdKind")

    def test_soa_table_view(self):
        self.ok("v5-sim", """
local t = Struct.bind_world_table("ws/citizens_hot")
assert(t.count == 256 and t:len() == 256 and Struct.len(t) == 256)
assert(typeof(t:at(1)) == "StructRef64" and typeof(t:at(255)) == "StructRef64" and t:at(256) == nil)
assert(typeof(t:find_by_id(5)) == "StructRef64" and t:find_by_id(100000) == nil)
local seekers = Struct.table("Seeker")
assert(seekers:len() == seekers.count and seekers:at(seekers.count) == nil)
""")

    def test_wfc_runs_one_operation_at_a_time_and_keeps_each_result(self):
        self.ok("v5-sim", """
local dims, a_buf, b_buf = vector.create(8, 1, 8), buffer.create(64 * 16), buffer.create(64 * 16)
local function differ(x, y)
    local n = 0
    for i = 0, 1020, 4 do if buffer.readu32(x, i) ~= buffer.readu32(y, i) then n += 1 end end
    return n
end
local a = Craft.solve_wfc("dungeon_ruins", 1, dims, 4)
assert(Craft.wfc_status_fast(a) == "pending" and Craft.wfc_result_buf(a, a_buf, 64) == 0)
local none, err = Craft.solve_wfc("dungeon_ruins", 2, dims, 1)
assert(none == nil and err == "floor_pending")
Rule.set_tick(3)
none, err = Craft.solve_wfc("dungeon_ruins", 2, dims, 1)
assert(none == nil and err == "floor_pending" and Craft.wfc_status_fast(a) == "pending")
Rule.set_tick(4)
assert(Craft.wfc_status_fast(a) == "ready" and Craft.wfc_result_buf(a, a_buf, 64) == 64)
local b = Craft.solve_wfc("dungeon_ruins", 2, dims, 4)
assert(Craft.wfc_status_fast(b) == "pending" and Craft.wfc_status_fast(a) == "ready")
Rule.set_tick(8)
assert(Craft.wfc_result_buf(b, b_buf, 64) == 64 and differ(a_buf, b_buf) > 0)
local again = buffer.create(64 * 16)
assert(Craft.wfc_result_buf(a, again, 64) == 64 and differ(a_buf, again) == 0, "session 2 left session 1 alone")
""")

    def test_noise_needs_no_grant(self):
        self.ok("v5-sim", "SapphireV5.set_grants(0, 0); assert(KernelMath.noise_hash2_u32(1, 2, 3) == KernelMath.noise_hash2_u32(1, 2, 3))")

    def test_nav_waystones_and_cut_release(self):
        self.ok("v5-sim", """
assert(typeof(Nav.waystone("harbor")) == "WaystoneId" and Nav.waystone("nowhere") == nil)
local cut = Handle64.nav_cut(0, 1)
assert(Nav.release_nav_cut(cut) == "stale_handle")
local q = { x = 0, y = 0, z = 0, w = 1 }
assert(Nav.request_nav_cut("obb", vector.create(0, 0, 0), q, vector.create(1, 1, 1), 1, "gate") == nil)
local n = 0
for gen = 1, 3 do if Nav.release_nav_cut(Handle64.nav_cut(0, gen)) == nil then n += 1 end end
assert(n == 1, "one cut is released once")
""")

    # --- stage ---------------------------------------------------------------------------------------

    def test_material_parameters_are_separate(self):
        self.ok("v5-stage", """
local at = SapphireV5.mat_param_at
local M = Stage.material
local inst = M.create_instance("mat:a")
local s = Handle64.index(inst)
local function near(p, want) assert(math.abs(at(s, p) - want) < 1e-6, "param " .. p .. " is " .. at(s, p)) end
-- Runs one setter and checks that it changed only the parameters it names.
local step = 0
local function only(params, f)
    step += 1
    local before = {}
    for p = 0, 27 do before[p] = at(s, p) end
    assert(f() == nil)
    for p = 0, 27 do
        if params[p] ~= nil then near(p, params[p]) else assert(at(s, p) == before[p], step .. ": param " .. p .. " changed to " .. at(s, p)) end
    end
end
local rgb = vector.create(0.25, 0.5, 0.75)
only({ [8] = 0.75 }, function() return M.set_scalar(inst, 0, 8, 0.75) end)
only({ [9] = 0.5 }, function() return M.set_scalar(inst, 0, 9, 0.5) end)
near(8, 0.75)
only({ [4] = 0.5, [5] = 1, [6] = 1.5 }, function() return M.set_emissive(inst, 0, rgb, 2) end)
only({ [0] = 0.25, [1] = 0.5, [2] = 0.75, [3] = 0.5 }, function() return M.set_color_id(inst, 0, 0, rgb, 0.5) end)
only({ [4] = 0.25, [5] = 0.5, [6] = 0.75 }, function() return M.set_color_id(inst, 0, 1, rgb, 0.5) end)
only({ [20] = 0.25, [21] = 0.5, [22] = 0.75 }, function() return M.set_color_id(inst, 0, 5, rgb, 0.5) end)
assert(M.set_color_id(inst, 0, 2, rgb, 0.5) == "invalid_arg")
only({ [12] = 0.04, [24] = 0.5, [25] = 0.125 }, function() return M.set_transmission(inst, 0, 0.5, 1.5, 0.125) end) -- 12 is F0 of the ior
only({ [15] = 0.5, [16] = 1, [17] = 0 }, function() return M.set_anisotropy(inst, 0, 0.5, 0) end)
only({ [13] = 0.125, [14] = 0.25, [20] = 1, [21] = 0.5, [22] = 0.25 }, function()
    return M.set_hair_marschner(inst, 0, 0.125, 0.25, vector.create(1, 0.5, 0.25))
end)
only({ [7] = 0.375 }, function() return M.set_dissolve(inst, 0.375) end)
-- Wetness pulls the roughness down and gives it back.
M.set_wetness(inst, 1)
assert(at(s, 9) < 0.5)
M.set_wetness(inst, 0)
near(9, 0.5)
near(26, at(s, 26))
-- A value that is not finite and an instance that was never made change nothing.
only({}, function() return if M.set_scalar(inst, 0, 8, 0 / 0) == "invalid_arg" then nil else "taken" end)
assert(M.set_scalar(Stage.light.spawn_point(vector.create(0, 0, 0), vector.create(1, 1, 1), 1, 5), 0, 8, 1) ~= nil)
""")

    def test_material_sections_are_keys(self):
        self.ok("v5-stage", """
local at, M = SapphireV5.mat_param_at, Stage.material
local buf = buffer.create(16)
-- A direct instance has no section: 0xFFFF is its documented form and every other number is ignored.
local inst = M.create_instance("mat:a")
local slot = Handle64.index(inst)
assert(M.set_scalar(inst, 65535, 8, 0.5) == nil and at(slot, 8) == 0.5)
assert(M.set_scalar(inst, 300, 8, 0.25) == nil and at(slot, 8) == 0.25)
M.pack_param_cmd(buf, 0, inst, 65535, 8, 0.75)
assert(buffer.readu16(buf, 8) == 65535 and M.set_batch(buf, 1) == nil and at(slot, 8) == 0.75)
-- A mesh takes sections 0 to 65534, and each has its own instance (slots 1, 2 and 3 here).
local a = SapphireV5.make_actor(1, 1)
for i, section in ipairs({ 0, 256, 65534 }) do
    assert(M.set_scalar(a, section, 8, i / 4) == nil)
    assert(at(slot + i, 8) == i / 4)
end
M.pack_param_cmd(buf, 0, a, 65534, 8, 0.125)
assert(M.set_batch(buf, 1) == nil and at(slot + 3, 8) == 0.125 and at(slot + 1, 8) == 0.25)
assert(Stage.mesh.set_material_override(a, 65534, inst) == nil and M.set_scalar(a, 65534, 8, 1) == nil and at(slot, 8) == 1)
-- 0xFFFF names no section of a mesh.
assert(M.set_scalar(a, 65535, 8, 1) == "invalid_arg" and Stage.mesh.set_material_override(a, 65535, inst) == "invalid_arg")
assert(not pcall(M.pack_param_cmd, buf, 0, a, 65535, 8, 1) and not pcall(M.pack_param_cmd, buf, 0, inst, 65536, 8, 1))
buffer.writeu16(buf, 8, 65535)
assert(M.set_batch(buf, 1) == "invalid_arg")
""")

    def test_refused_material_batch_changes_nothing(self):
        self.ok("v5-stage", """
local at, M = SapphireV5.mat_param_at, Stage.material
local inst = M.create_instance("mat:a")
local slot = Handle64.index(inst)
assert(M.set_scalar(inst, 0, 8, 0.75) == nil and M.set_scalar(inst, 0, 9, 0.5) == nil)
local buf = buffer.create(64 * 16)
for _, bad in ipairs({ 0 / 0, 1 / 0, -1 / 0 }) do
    M.pack_param_cmd(buf, 0, inst, 0, 9, 0.7)
    M.pack_param_cmd(buf, 1, inst, 0, 8, 0)
    buffer.writef32(buf, 16 + 12, bad)
    assert(M.set_batch(buf, 2) == "invalid_arg")
    assert(at(slot, 9) == 0.5 and at(slot, 8) == 0.75)
end
-- 32 new actors and one bad record: no instance is created.
for i = 0, 31 do M.pack_param_cmd(buf, i, SapphireV5.make_actor(i + 1, 1), 0, 8, 0.5) end
M.pack_param_cmd(buf, 32, inst, 0, 8, 0.5)
buffer.writeu8(buf, 32 * 16 + 10, 28)
assert(M.set_batch(buf, 33) == "invalid_arg")
local left = {}
while true do
    local h = M.try_create_instance("mat:b")
    if h == nil then break end
    left[#left + 1] = h
end
assert(#left == 255, #left)
-- Two free instances: three new actors are refused whole. Two fit, and a repeated actor needs no second one.
M.release_instance(left[1]); M.release_instance(left[2])
assert(M.set_batch(buf, 3) == "batch_overflow")
local h1, h2 = M.try_create_instance("mat:c"), M.try_create_instance("mat:c")
assert(h1 ~= nil and h2 ~= nil)
M.release_instance(h1); M.release_instance(h2)
buffer.copy(buf, 32, buf, 0, 16)
assert(M.set_batch(buf, 3) == nil and at(Handle64.index(h1), 8) == 0.5)
assert(M.try_create_instance("mat:d") == nil)
""")

    def test_full_pools_return_listed_codes(self):
        script = """
local M, rgb = Stage.material, vector.create(0.5, 0.5, 0.5)
while M.try_create_instance("mat:a") ~= nil do end
local a, buf = SapphireV5.make_actor(1, 1), buffer.create(16)
M.pack_param_cmd(buf, 0, a, 0, 8, 0.5)
local function row(name, code) print(name .. " " .. tostring(code)) end
row("set_scalar", M.set_scalar(a, 0, 8, 1))
row("set_color", M.set_color(a, "tint", 1, 1, 1))
row("set_color_id", M.set_color_id(a, 0, 0, rgb, 1))
row("set_pbr", M.set_pbr(a, 0, rgb, 0, 1))
row("set_emissive", M.set_emissive(a, 0, rgb, 1))
row("set_clearcoat", M.set_clearcoat(a, 0, 1, 0.5))
row("set_sss", M.set_sss(a, 0, 0.5, rgb))
row("set_cel_rim", M.set_cel_rim(a, 0, 0.5, 1, rgb))
row("set_anisotropy", M.set_anisotropy(a, 0, 0.5, 0))
row("set_transmission", M.set_transmission(a, 0, 0.5, 1.5, 0))
row("set_hair_marschner", M.set_hair_marschner(a, 0, 0.1, 0.2, rgb))
row("drive_character", M.drive_character(a, "metallic", 1))
row("set_batch", M.set_batch(buf, 1))
"""
        got = dict(line.split() for line in self.ok("v5-stage", script).splitlines())
        self.assertEqual(len(got), 13)
        listed = {m["name"]: m.get("error_codes") or () for m in m7_api.load_idl()["members"]}
        for name, code in got.items():
            with self.subTest(name=name):
                self.assertIn(code, listed[f"Stage.material.{name}"])
        self.assertEqual({got[n] for n in ("set_scalar", "set_color", "set_color_id")}, {"cmd_ring_full"})
        self.assertEqual(got["set_batch"], "batch_overflow")
        self.ok("v5-stage", """
SapphireV5.set_active_tier("ML")
local a, inst = SapphireV5.make_actor(1, 1), Stage.material.create_instance("mat:a")
for section = 0, 255 do assert(Stage.mesh.set_material_override(a, section, inst) == nil) end
assert(Stage.mesh.set_material_override(a, 256, inst) == "invalid_arg")
local h, err = Stage.material.try_create_instance("")
assert(h == nil and err == "not_found")
local one, cap = buffer.create(48), Stage.decal.stats().tier_cap
for _, off in ipairs({ 12, 28, 32, 36, 40, 44 }) do buffer.writef32(one, off, 1) end
for _ = 1, cap do assert(Stage.decal.try_spawn("decal:a", vector.create(0, 0, 0), nil, nil) ~= nil) end
assert(Stage.decal.spawn_batch(one, 1) == "capacity_full")
""")
        self.ok("v5-sim", """
local at, q, err = vector.create(0, 0, 0), { x = 0, y = 0, z = 0, w = 1 }, nil
for i = 1, 65 do err = Nav.request_nav_cut("obb", at, q, vector.create(1, 1, 1), 1, "cut" .. i) end
assert(err == "capacity_full")
local a, fx = SapphireV5.make_actor(1, 1), SapphireV5.make_cinema_seq(1, 1)
assert(World.set_flight_stream_hint(fx, 5) == "invalid_arg" and World.set_flight_stream_hint(a, 5) == nil)
local h, code = Mounts.spawn_swarm("swarm:a", at, 8, fx)
assert(h == nil and code == "invalid_arg")
assert(Nav.travel_waystone_id(a, a) == "stale_handle")
""")

    def test_returned_codes_are_listed_in_the_api_file(self):
        idl = m7_api.load_idl()
        members = {m["name"]: m for m in idl["members"]}
        codes = set(next(e for e in idl["enums"] if e["name"] == "SapphireError")["values"])
        returned = _codes_in_source(set(members), codes)
        stats = json.loads(self.ok("v5-stage", "local x = 1", "--stats"))
        self.assertEqual(len(returned), stats["api_implemented"])  # the scan finds every function of the runner
        self.assertEqual(returned["World.set_flight_stream_hint"], {"invalid_arg"})
        self.assertIn("stale_handle", returned["Stage.material.set_pbr"])  # found through three helpers
        for name, found in returned.items():
            if "SapphireError" in members[name]["returns"]:
                with self.subTest(name=name):
                    self.assertLessEqual(found, set(members[name].get("error_codes") or ()))

    def test_contact_seal_refuses_character_materials(self):
        self.ok("v5-stage", """
local a = SapphireV5.make_actor(1, 1)
assert(Stage.material.drive_character(a, "metallic", 0.5) == nil)
SapphireV5.set_contact_seal(a, true)
assert(Stage.material.drive_character(a, "metallic", 1) == "so6_denied")
SapphireV5.set_contact_seal(a, false)
assert(Stage.material.drive_character(a, "metallic", 1) == nil)
assert(Stage.material.drive_character(a, "metallic", 0 / 0) == "invalid_arg")
""")

    def test_contact_seal_refuses_every_sealed_call(self):
        self.ok("v5-stage", """
local a = SapphireV5.make_actor(1, 1)
local actors, rigs = buffer.create(8), buffer.create(16)
Stage.render.pack_handle(actors, 0, a)
local function calls()
    return Stage.light.set_hero_rig(a, {}), Stage.mesh.set_visibility(a, false),
        Stage.anim.play_combat_contact(a, "arm", 1), Stage.light.submit_hero_rigs_batch(actors, rigs, 1)
end
local r1, r2, r3, r4 = calls()
assert(r1 == nil and r2 == nil and r3 == nil and r4 == nil)
SapphireV5.set_contact_seal(a, true)
r1, r2, r3, r4 = calls()
assert(r1 == "so6_denied" and r2 == "so6_denied" and r3 == "so6_denied" and r4 == "so6_denied")
SapphireV5.set_contact_seal(a, false)
assert(calls() == nil)
""")
        self.ok("v5-sim", """
local rider, mount = SapphireV5.make_actor(1, 1), SapphireV5.make_actor(2, 1)
assert(Mounts.bond_action_v2(rider, mount, "ride") == nil)
SapphireV5.set_contact_seal(mount, true)
assert(Mounts.bond_action_v2(rider, mount, "ride") == "so6_denied")
assert(Mounts.bond_action(rider, mount, "ride") == "so6_denied")
""")

    def test_speculative_diff_receipt_is_64_bytes(self):
        self.ok("v5-stage", """
local patch = buffer.create(32)
local n, err = Stage.debug.mcp_speculative_diff(patch, 1, 10, buffer.create(63))
assert(n == 0 and err == "invalid_arg")
local out = buffer.create(64)
n, err = Stage.debug.mcp_speculative_diff(patch, 1, 10, out)
assert(n == 64 and err == nil and buffer.readu32(out, 60) == 1)
for i = 0, 4, 4 do assert(buffer.readu32(out, i) == buffer.readu32(out, 8 + i)) end
""")

    def test_command_ids_come_from_the_api_file(self):
        # The retired AoE id 0xF001 is in no table of the API file.
        for name in ("luau_runner.cpp", "luau_vm/v5_bench.cpp"):
            self.assertNotIn("0xF001", (HERE / name).read_text(encoding="utf-8"), name)
        wire = {row["name"]: row["wire_cmd_id"] for row in m7_api.load_idl()["members"] if row.get("wire_cmd_id")}
        self.assertEqual((int(str(wire["Combat.aoe_apply_batch"]), 0), int(str(wire["Combat.aoe_damage_and_gauge"]), 0)), (0x1602, 0x0618))
        source = (HERE / "luau_runner.cpp").read_text(encoding="utf-8")
        for wire_id in ("0x1602u", "0x0618u", "0x130Au"):
            self.assertIn(wire_id, source)

    def test_mixed_render_batches_need_every_grant(self):
        self.ok("v5-stage", """
local inst = Stage.material.create_instance("mat:a")
local s = Handle64.index(inst)
local buf = buffer.create(32)
buffer.writeu16(buf, 0, 0x9605)          -- mesh visibility
buffer.writeu16(buf, 16, 0x8E02)         -- material scalar, METALLIC
buffer.writeu16(buf, 18, 8)
buffer.writeu32(buf, 20, s)
buffer.writef32(buf, 24, 0.75)
local before = SapphireV5.mat_param_at(s, 8)
SapphireV5.set_grants(0, 0x400000)       -- Stage.mesh only
assert(Stage.mesh.submit_batch(buf, 2) == "invalid_arg" and SapphireV5.mat_param_at(s, 8) == before)
SapphireV5.set_grants(0, 0x404000)       -- Stage.mesh and Stage.material
assert(Stage.mesh.submit_batch(buf, 2) == nil and SapphireV5.mat_param_at(s, 8) == 0.75)
""")

    def test_texture_override_needs_a_live_texture_and_an_instance(self):
        self.ok("v5-stage", """
local inst = Stage.material.create_instance("mat:a")
local tex = Stage.render.create_dynamic_texture(16, 16, "rgba8_unorm")
assert(tex ~= nil)
assert(Stage.material.set_texture_override(inst, 0, tex) == nil)
local light = Stage.light.spawn_point(vector.create(0, 0, 0), vector.create(1, 1, 1), 1, 5)
assert(Stage.material.set_texture_override(light, 0, tex) == "stale_handle")
assert(Stage.material.set_texture_override(inst, 4, tex) == "invalid_arg")
local last = inst
for _ = 1, 255 do last = Stage.material.create_instance("mat:b") end -- all 256 material slots have a row
assert(Stage.material.set_texture_override(last, 0, tex) == nil and Stage.material.clear_texture_override(last, 0) == nil)
assert(Stage.render.generate_texture_mips(tex) == nil)
Stage.render.release_dynamic_texture(tex)
assert(Stage.material.set_texture_override(inst, 0, tex) == "stale_handle")
assert(Stage.render.generate_texture_mips(tex) == "stale_handle")
""")

    def test_lights_and_decals_are_counted_once(self):
        self.ok("v5-stage", """
local L, D, z, one = Stage.light, Stage.decal, vector.create(0, 0, 0), vector.create(1, 1, 1)
for i = 1, 5 do Stage.material.create_instance("mat:" .. i) end
assert(L.cluster_stats().active_lights == 0 and L.cluster_stats_fast() == 0)
local a, b = L.spawn_point(z, one, 1, 5), L.spawn_point(z, one, 1, 5)
assert(L.cluster_stats_fast() == 2)
L.remove_light(a); L.remove_light(a)
assert(L.cluster_stats().active_lights == 1 and L.cluster_stats_fast() == 1)

local q = { x = 0, y = 0, z = 0, w = 1 }
local first = D.try_spawn("decal:a", z, q, one)
assert(first ~= nil)
local spawned = 1
while true do
    local h, err = D.try_spawn("decal:a", z, q, one)
    if h == nil then assert(err == "pool_exhausted"); break end
    spawned += 1
end
assert(spawned == 256 and D.stats_fast() == 256)
D.remove(first); D.remove(first); D.remove(first)
assert(D.stats_fast() == 255)
""")
        for call in ("spawn_spot(vector.create(0, 0, 0), vector.create(1, 1, 1), vector.create(1, 1, 1), 1e6, 5, 10, 20)",
                     "spawn_area(vector.create(0, 0, 0), { x = 0, y = 0, z = 0, w = 1 }, vector.create(1, 1, 1), 1e6, 1, 1, 5)",
                     "try_spawn_point(vector.create(0, 0, 0), vector.create(1, 1, 1), 1e6, 5)",
                     "try_spawn_spot(vector.create(0, 0, 0), vector.create(1, 1, 1), vector.create(1, 1, 1), 1e6, 5, 10, 20)"):
            with self.subTest(call=call):
                stats = json.loads(self.ok("v5-stage", f"Stage.light.{call}", "--stats"))
                self.assertTrue(stats["strobe_clamped"])

    def test_graphics_tier_does_not_leak_into_the_next_script(self):
        rows = luau_check.run_batch("v5-stage", [
            ("low", b"SapphireV5.set_active_tier('ML'); local _, cap = Stage.decal.stats_fast(); assert(cap == 64)"),
            ("next", b"local _, cap = Stage.decal.stats_fast(); assert(cap == 256)"),
        ], binary=self.runner)
        self.assertEqual([r[0] for r in rows], [0, 0], rows)

    def test_accessibility_bits_match_the_enum(self):
        self.ok("v5-stage", """
local function has(flag) return Handle64.bitmask_has((Stage.a11y.prefs_fast()), flag) end
assert(not has(A11yFlag.SCREEN_READER) and not has(A11yFlag.PHOTOSENSITIVE_SAFE))
Stage.post.set_strobe_guard(true)
assert(has(A11yFlag.PHOTOSENSITIVE_SAFE) and not has(A11yFlag.SCREEN_READER) and not has(A11yFlag.REDUCE_MOTION))
Stage.a11y.set_comfort_sliders(0, 0, 0, 0, true)
assert(has(A11yFlag.REDUCE_MOTION) and not has(A11yFlag.SCREEN_READER))
""")

    def test_cinema_handles_stop_once(self):
        self.ok("v5-stage", """
local a = SapphireV5.make_actor(1, 1)
local cut, err = Stage.cinema.trigger_cutin("cutin:a", a)
assert(cut ~= nil and err == nil)
assert(Stage.cinema.stop(cut) == nil and Stage.cinema.stop(cut) == "stale_handle")
""")

    def test_cinema_state_is_stored_and_moves_with_the_frame(self):
        self.ok("v5-stage", """
local a = SapphireV5.make_actor(1, 1)
local seq = SapphireV5.make_cinema_seq(0, 1)
assert(Stage.cinema.set_playback_rate(seq, 0.5) == nil and Stage.cinema.set_shutter_angle(90) == nil)
assert(Stage.cinema.set_camera_grammar_shot("whip_pan", a, nil, 0.5) == nil)
assert(Stage.cinema.set_camera_grammar_shot("no_such_shot", a) == "invalid_arg")
assert(Stage.cinema.set_camera_grammar_shot("ots", a, nil, 0) == "invalid_arg")
local cut = Stage.cinema.trigger_cutin("cutin:a", a, nil, 0.5)
local rate, shutter, shot, left, tracks = SapphireV5.cinema_state()
assert(rate == 0.5 and shutter == 90 and shot == 5 and left == 0.5 and tracks == 1)
SapphireV5.emit_stage_event("frame_render", { dt_sec = 0.25 })
_, _, _, left, tracks = SapphireV5.cinema_state()
assert(left == 0.25 and tracks == 1)
SapphireV5.emit_stage_event("frame_render", { dt_sec = 0.25 })
_, _, _, left, tracks = SapphireV5.cinema_state()
assert(left == 0 and tracks == 0 and Stage.cinema.stop(cut) == "stale_handle")
""")

    def test_trigger_effects_take_only_the_listed_names(self):
        self.ok("v5-stage", """
for _, mode in { "off", "feedback", "weapon", "vibration" } do
    assert(Stage.input.set_local_trigger_effect("right", mode, 0.2, 0.8) == nil and Stage.input.set_trigger_effect(0, "left", mode, 0.2, 0.8) == nil)
end
assert(Stage.input.set_local_trigger_effect("right", "resistance", 0.2, 0.8) == "invalid_arg")
assert(Stage.input.set_local_trigger_effect("up", "weapon", 0.2, 0.8) == "invalid_arg")
assert(Stage.input.set_trigger_effect(0, "right", "resistance", 0.2, 0.8) == "invalid_arg")
assert(Stage.input.set_trigger_effect(0, "right", "weapon", 0.2, 0 / 0) == "invalid_arg")
assert(Stage.input.set_trigger_effect(1, "right", "weapon", 0.2, 0.8) == "so6_denied")
""")

    def test_seal_2_covers_every_haptic_call(self):
        self.ok("v5-stage", """
local input, curve = Stage.input, buffer.create(16)
local calls = {
    function() return input.play_local_haptic_curve(curve) end,
    function() return input.set_local_trigger_effect("right", "weapon", 0.2, 0.8) end,
    function() return input.play_haptic_curve(0, curve) end,
    function() return input.set_trigger_effect(0, "right", "weapon", 0.2, 0.8) end,
}
for _, sealed in { false, true, false } do
    SapphireV5.set_haptic_seal(sealed)
    for i, call in calls do
        local got, want = call(), if sealed then "so6_denied" else nil
        assert(got == want, "haptic call " .. tostring(i) .. " with the seal " .. tostring(sealed))
    end
end
""")

    def test_attack_tokens_have_an_owner_and_two_places(self):
        self.ok("v5-sim", """
local a, b, c = SapphireV5.make_actor(1, 1), SapphireV5.make_actor(2, 1), SapphireV5.make_actor(3, 1)
local target, other = SapphireV5.make_actor(9, 1), SapphireV5.make_actor(10, 1)
assert(Ai.attack_token_owner(target) == nil)
assert(Ai.request_attack_token(a, target) and Ai.request_attack_token(b, target, 1))
assert(Ai.request_attack_token(a, target), "asking again keeps the token")
assert(not Ai.request_attack_token(c, target), "two attackers at most for one target")
assert(Ai.request_attack_token(c, other) and Ai.attack_token_owner(other) == c)
assert(Ai.attack_token_owner(target) == a)
Ai.release_attack_token(c, target) -- not an owner
assert(Ai.attack_token_owner(target) == a)
Ai.release_attack_token(a, target)
assert(Ai.attack_token_owner(target) == b and Ai.request_attack_token(c, target))
Ai.release_attack_token(b, target)
Ai.release_attack_token(c, target)
assert(Ai.attack_token_owner(target) == nil and Ai.attack_token_owner(other) == c)
""")

    def test_receipt_contacts_check_batch_control_and_ordinal(self):
        self.ok("v5-stage", """
local F, seen, kept = Stage.foley, {}, nil
Stage.events.tick_receipts(function(ev)
    kept = ev.batch
    assert(typeof(ev.batch) == "ReceiptBatch")
    seen[#seen + 1] = ev.control_count
    for i = 1, ev.control_count do
        local n = F.contact_count_fast(ev.batch, i)
        seen[#seen + 1] = n
        for ordinal = 1, n do
            local mat_a, mat_b, cue, impulse_ns = F.contact_at_fast(ev.batch, i, ordinal)
            assert(mat_a and mat_b and cue and impulse_ns > 0)
        end
        assert(not pcall(F.contact_at_fast, ev.batch, i, 0) and not pcall(F.contact_at_fast, ev.batch, i, n + 1))
    end
    assert(not pcall(F.contact_count_fast, ev.batch, 0) and not pcall(F.contact_count_fast, ev.batch, ev.control_count + 1))
    assert(not pcall(F.contact_count_fast, 7, 1) and not pcall(F.contact_at_fast, {}, 1, 1))
end)
SapphireV5.emit_stage_event("tick_receipts", { controls = { 2, 0, 16 } })
local first = kept
assert(not pcall(F.contact_count_fast, first, 1)) -- expired with its event
SapphireV5.emit_stage_event("tick_receipts")
local want = { 3, 2, 0, 16, 1, 1 }
assert(#seen == #want)
for i, n in ipairs(want) do assert(seen[i] == n) end
-- A batch of an earlier event stays foreign inside a later one, and a failing hook ends its event too.
Stage.events.tick_receipts(function(ev)
    assert(ev.batch ~= first and not pcall(F.contact_count_fast, first, 1))
    error("hook failed")
end)
assert(not pcall(SapphireV5.emit_stage_event, "tick_receipts", {}))
assert(not pcall(F.contact_count_fast, kept, 1))
for _, controls in ipairs({ {}, { 1, 1, 1, 1, 1 }, { 17 } }) do
    assert(not pcall(SapphireV5.emit_stage_event, "tick_receipts", { controls = controls }))
end
""")

    def test_impostor_crowd_needs_its_archetype(self):
        self.ok("v5-stage", 'assert(Stage.mesh.set_impostor_crowd_buf("crowd:citizen", buffer.create(64), 1) == nil)')
        self.fails("v5-stage", "Stage.mesh.set_impostor_crowd_buf(buffer.create(64), 1)", "string expected")

    def test_every_starter_loads_or_names_what_is_missing(self):
        """A starter may stop only at a function that the runner says it does not implement."""
        loaded = 0
        for path in sorted((HERE.parent / "luau/v5").glob("*.luau")):
            text = path.read_text(encoding="utf-8")
            mode = {"--@sim": "v5-sim", "--@stage": "v5-stage"}.get(text.splitlines()[1].strip())
            if mode is None:
                continue
            with self.subTest(starter=path.name):
                proc = self.run_script(mode, text)
                if proc.returncode:
                    self.assertRegex(proc.stderr, r"SAP000: \S+ is not implemented in luau_runner")
                else:
                    loaded += 1
        self.assertGreaterEqual(loaded, 20)


class LuauV5OnallocateProbeTests(unittest.TestCase):
    def test_onallocate_catches_page_internal_and_proves_zero_steady_hooks(self):
        if not _has_luau_toolchain():
            raise unittest.SkipTest("Offline Luau C++17 toolchain not available")
        root = luau_check.luau_source()
        cxx = os.environ.get("CXX", "c++")
        with TemporaryDirectory() as tmp:
            work = Path(tmp)
            flags = [cxx, "-std=c++17", "-O2", "-DNDEBUG", "-ffp-contract=off",
                     *(f"-I{root / part / 'include'}" for part in luau_check.PARTS),
                     f"-I{HERE / 'luau_vm'}"]
            units = sorted(p for part in luau_check.PARTS for p in (root / part / "src").glob("*.cpp"))

            def compile_unit(src):
                obj = work / f"{src.parent.parent.name}-{src.stem}.o"
                subprocess.run([*flags, "-c", str(src), "-o", str(obj)], check=True)
                return obj

            with ThreadPoolExecutor(max_workers=6) as pool:
                objs = list(pool.map(compile_unit, [*units, HERE / "vm_alloc/onallocate_probe.cpp"]))
            binary = work / "onallocate_probe"
            subprocess.run([cxx, *map(str, objs), "-o", str(binary)], check=True)
            out = subprocess.check_output([str(binary)], text=True, timeout=30)
        data = json.loads(out.strip())
        # Page-internal control: external lua_Alloc missed the page-internal allocation; onallocate caught it!
        self.assertEqual(data["phase1_page_internal"]["ext_allocs"], 0)
        self.assertGreaterEqual(data["phase1_page_internal"]["onallocate_events"], 1)
        self.assertGreater(data["phase1_page_internal"]["onallocate_bytes"], 0)
        # Clone leak caught by onallocate
        self.assertGreaterEqual(data["phase2_clone_leak"]["onallocate_events"], 1)
        # v5 steady 1,000 hooks: strictly zero allocations everywhere
        p3 = data["phase3_v5_steady_1000_hooks"]
        self.assertEqual(p3["ext_allocs"], 0)
        self.assertEqual(p3["onallocate_events"], 0)
        self.assertEqual(p3["onallocate_bytes"], 0)
        self.assertEqual(p3["os_allocs"], 0)


class LuauV5BenchAndSlotReadsTests(unittest.TestCase):
    def test_v5_vm_bench_exact_counts_digests_and_controls(self):
        if not _has_luau_toolchain():
            raise unittest.SkipTest("Offline Luau C++17 toolchain not available")
        data = v5_bench.run_bench()
        v5_bench.verify_gates(data)  # exact FFI, hit, probe and byte counts, digests and negative controls
        self.assertEqual(set(data) - {"savings_target_pct"}, set(v5_bench.BASELINES))
        # A CPU or memory saving is a label against the target; it never decides the run.
        self.assertEqual(data["savings_target_pct"], v5_bench.SAVINGS_TARGET_PCT)
        for gate, baseline in v5_bench.BASELINES.items():
            with self.subTest(gate=gate):
                row = data[gate]
                self.assertEqual(row["baseline"], baseline)
                if baseline.startswith("synthetic"):
                    want = "no fair baseline"
                else:
                    smallest = min(row[key] for key in v5_bench.CUTS if key in row)
                    want = "meets target" if smallest >= v5_bench.SAVINGS_TARGET_PCT else "below target"
                self.assertEqual(row["savings"], want)
        slow = copy.deepcopy(data)
        for gate in v5_bench.BASELINES:
            slow[gate]["saved_pct"] = -50.0
        v5_bench.verify_gates(slow)
        # The boundary-call counts are exact, so their share is too: Gate 10 is 400 -> 3 calls.
        g10 = data["physics_batch_push_and_query"]
        self.assertGreaterEqual(100.0 * (1.0 - g10["v53_ffi"] / g10["v52_ffi"]), 99.0)
        # Every exact value is really compared: a changed one fails the run.
        for gate, wants in v5_bench.EXACT.items():
            for key, want in wants.items():
                bad = copy.deepcopy(data)
                bad[gate][key] = (not want) if isinstance(want, bool) else want + 1 if isinstance(want, int) else want + "0"
                with self.subTest(gate=gate, key=key), self.assertRaises(AssertionError):
                    v5_bench.verify_gates(bad)

        # Verify 0 Sapphire FMA instructions in BOTH v5_bench binary and v5_bench.o (-O2 -ffp-contract=off)
        if shutil.which("objdump"):
            fma_ops = ("\tfmadd", "\tfmsub", "\tfnmadd", "\tfnmsub", "\tfmla", "\tfmls", "\tvfmadd")

            def _scan_fma(obj_path: Path) -> list:
                dis = subprocess.check_output(["objdump", "-d", "--demangle", str(obj_path)], text=True, timeout=60)
                in_sap = False
                hits = []
                for line in dis.splitlines():
                    if line.endswith(">:"):
                        in_sap = any(tok in line for tok in ("sapphire_v5::", "bench_procgen", "bench_pillar02", "g15_", "luauF_sapphire_"))
                    elif in_sap and any(op in line.lower() for op in fma_ops):
                        hits.append(line.strip())
                return hits

            binary = v5_bench._build_or_get_cached_binary()
            self.assertEqual(_scan_fma(binary), [], "Found unexpected Sapphire FMA instructions in v5_bench binary")

            cxx = os.environ.get("CXX", "c++")
            luau_src = luau_check.luau_source()
            with TemporaryDirectory() as tmp:
                work = Path(tmp)
                for part in luau_check.PARTS:
                    shutil.copytree(luau_src / part, work / part)
                v5_bench._patch_luau_v54_builtins(work)
                obj_o = work / "v5_bench.o"
                subprocess.run(
                    [cxx, "-std=c++17", "-O2", "-DNDEBUG", "-ffp-contract=off",
                     "-DLUA_UTAG_LIMIT=16", "-DLUA_LUTAG_LIMIT=16", "-DLUA_EXECUTION_CALLBACK_STORAGE=64",
                     f"-I{HERE / 'luau_vm'}", f"-I{work / 'VM/src'}",
                     *(f"-I{work / part / 'include'}" for part in luau_check.PARTS),
                     "-c", str(HERE / "luau_vm/v5_bench.cpp"), "-o", str(obj_o)],
                    check=True, timeout=60,
                )
                self.assertEqual(_scan_fma(obj_o), [], "Found unexpected Sapphire FMA instructions in v5_bench.o")

    def test_rt3_fastcall_dispatch_and_procgen_tag_guards(self):
        # P0-2 (v5.7 ProcGen fastcalls) + P0-5 (slot 236 & slot 255 real Luau 0.740 fastcall dispatch & tuple/type parity)
        import sys as _sys
        sys_vm = str(HERE / "luau_vm")
        if sys_vm not in _sys.path:
            _sys.path.insert(0, sys_vm)
        import v5_bench

        cxx = os.environ.get("CXX", "c++")
        luau_src = luau_check.luau_source()
        test_cpp = r"""
#include "lua.h"
#include "lualib.h"
#include "luacode.h"
#include "slab_alloc.hpp"
#include <cstdio>
#include <cstdlib>
#include <cstring>
using namespace sapphire_v5;
// The build sets NDEBUG, so <cassert> would drop the checks and the calls inside them.
#define CHECK(c) ((c) ? (void)0 : (std::printf("line %d: %s\n", __LINE__, #c), std::exit(1)))

static int fb_ok_zero(lua_State* L) { lua_pushunsigned(L, 0u); return 1; }
static int fb_err_tag(lua_State* L) { luaL_error(L, "SAP042: invalid tag"); return 0; }
static int fb_render_mat(lua_State* L) {
    auto* r = static_cast<StageRenderCmdRing*>(lua_callbacks(L)->userdata);
    if (!check_grant_branchless(r->grant_mask, StageRenderCmdRing::kGrantStageMaterial))
        luaL_error(L, "SAP005: Stage.material denied");
    lua_pushnil(L); return 1;
}
static int fb_interior(lua_State* L) {
    lua_pushboolean(L, 0); lua_pushunsigned(L, 0u); lua_pushliteral(L, "open_sky"); return 3;
}
static int fb_swim(lua_State* L) {
    lua_pushunsigned(L, 0u); lua_pushunsigned(L, 0u); lua_pushnumber(L, 0.0); lua_pushvector(L, 0.0f, 0.0f, 0.0f); return 4;
}
static int fb_weather(lua_State* L) {
    lua_pushliteral(L, "clear"); lua_pushnumber(L, 0.25); lua_pushvector(L, 4.0f, 0.0f, 2.0f); lua_pushliteral(L, "open_sky"); return 4;
}
static int fb_cal(lua_State* L) { for (int i = 1; i <= 6; ++i) lua_pushinteger(L, i); return 6; }
static int fb_strobe(lua_State* L) { lua_pushinteger(L, 0); lua_pushinteger(L, 3); lua_pushboolean(L, 0); lua_pushinteger(L, 0); return 4; }
static int fb_drr(lua_State* L) { lua_pushnumber(L, 1.0); lua_pushliteral(L, "auto"); lua_pushinteger(L, 0); lua_pushinteger(L, 1800); lua_pushboolean(L, 0); return 5; }

int main() {
    SapphireVmSlab slab;
    lua_State* L = lua_newstate(&SapphireVmSlab::alloc_cb, &slab);
    SapphireVmSlab::attach_callbacks(L);
    luaL_openlibs(L);
    register_handle64_tags(L);

    Pillar02BatchHost p2; p2.init_scene();
    LivingWorldBatchHost lw; lw.init_scene();
    ProcGenBatchHost pg; pg.init_scene();
    StageRenderCmdRing sr; sr.clear_state();

    lua_createtable(L, 0, 4);
    lua_createtable(L, 0, 4);
    lua_pushcfunction(L, fb_cal, "calendar_fast"); lua_setfield(L, -2, "calendar_fast");
    lua_pushcfunction(L, fb_interior, "interior_state_fast"); lua_setfield(L, -2, "interior_state_fast");
    lua_pushcfunction(L, fb_swim, "swim_state_fast"); lua_setfield(L, -2, "swim_state_fast");
    lua_pushcfunction(L, fb_weather, "weather_env_fast"); lua_setfield(L, -2, "weather_env_fast");
    lua_pushcfunction(L, fb_err_tag, "wfc_result_buf"); lua_setfield(L, -2, "wfc_result_buf");
    lua_setfield(L, -2, "sim_read");
    lua_createtable(L, 0, 2);
    lua_pushcfunction(L, fb_strobe, "strobe_budget_fast"); lua_setfield(L, -2, "strobe_budget_fast");
    lua_pushcfunction(L, fb_drr, "drr_stats_fast"); lua_setfield(L, -2, "drr_stats_fast");
    lua_setfield(L, -2, "post");
    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, fb_render_mat, "set_batch"); lua_setfield(L, -2, "set_batch");
    lua_pushcfunction(L, fb_err_tag, "set_texture_override"); lua_setfield(L, -2, "set_texture_override");
    lua_setfield(L, -2, "material");
    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, fb_ok_zero, "submit_batch"); lua_setfield(L, -2, "submit_batch");
    lua_pushcfunction(L, fb_err_tag, "upload_texture_rect"); lua_setfield(L, -2, "upload_texture_rect");
    lua_setfield(L, -2, "render");
    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, fb_err_tag, "upload_dynamic_mesh"); lua_setfield(L, -2, "upload_dynamic_mesh");
    lua_setfield(L, -2, "mesh");
    lua_setglobal(L, "Stage");

    lua_createtable(L, 0, 1);
    lua_pushcfunction(L, fb_err_tag, "wfc_result_buf"); lua_setfield(L, -2, "wfc_result_buf");
    lua_setglobal(L, "Craft");

    luaL_sandbox(L);
    luaL_sandboxthread(L);
    // A fastcall that makes a string hands over to the C function when a GC step is due. Stopping the GC
    // makes the hit counts below exact.
    lua_gc(L, LUA_GCSTOP, 0);
    lua_CompileOptions copts{}; copts.optimizationLevel = 2; copts.debugLevel = 0;

    // 1. Test slot 236 + slot 255 on Pillar02BatchHost
    lua_callbacks(L)->userdata = &p2;
    const char* s_p2 =
        "return function(a0)\n"
        "  local i1, i2, i3 = Stage.sim_read.interior_state_fast()\n"
        "  local sw1, sw2, sw3, sw4 = Stage.sim_read.swim_state_fast(a0)\n"
        "  local w1, w2, w3, w4 = Stage.sim_read.weather_env_fast()\n"
        "  local s_fl, s_max, s_lat, s_dal = Stage.post.strobe_budget_fast()\n"
        "  local d_sc, d_up, d_t, d_us, d_r = Stage.post.drr_stats_fast()\n"
        "  assert(i1 == false and i2 == 0 and i3 == 'open_sky')\n"
        "  assert(sw1 == 0 and sw2 == 0 and sw3 == 0 and sw4 == vector.create(0,0,0))\n"
        "  assert(w1 == 'clear' and w2 == 0.25 and w4 == 'open_sky')\n"
        "  assert(s_fl == 0 and s_max == 3 and s_lat == false and s_dal == 0)\n"
        "  assert(d_sc == 1.0 and d_up == 'auto' and type(d_up) == 'string' and d_t == 0 and d_r == false)\n"
        "  return 1\n"
        "end\n";
    size_t sz = 0; char* bc = luau_compile(s_p2, std::strlen(s_p2), &copts, &sz);
    CHECK(bc && luau_load(L, "=p2", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    free(bc);
    const uint64_t act_h = pack_handle64(1u, 1u, KIND_ACTOR);
    lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(act_h)), TAG_ENTITY);
    CHECK(lua_pcall(L, 1, 1, 0) == LUA_OK);
    lua_pop(L, 1);
    CHECK(p2.fastcall_hits == 5u);

    // 2. Test slot 236 on LivingWorldBatchHost: calendar_fast hits fastcall; interior_state_fast does NOT hit calendar!
    lua_callbacks(L)->userdata = &lw;
    const char* s_lw =
        "return function()\n"
        "  local y = Stage.sim_read.calendar_fast()\n"
        "  local i1, i2, i3 = Stage.sim_read.interior_state_fast()\n"
        "  assert(y == 1 and i1 == false and i2 == 0 and i3 == 'open_sky')\n"
        "end\n";
    bc = luau_compile(s_lw, std::strlen(s_lw), &copts, &sz);
    CHECK(bc && luau_load(L, "=lw", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    free(bc);
    CHECK(lua_pcall(L, 0, 0, 0) == LUA_OK);
    CHECK(lw.fastcall_hits == 1u);

    // 3. Test slot 255 grant enforcement on StageRenderCmdRing (Stage.material.set_batch denied without kGrantStageMaterial)
    lua_callbacks(L)->userdata = &sr;
    sr.grant_mask = StageRenderCmdRing::kGrantStageRender; // NO kGrantStageMaterial!
    const char* s_mat =
        "return function(b)\n"
        "  Stage.material.set_batch(b, 1)\n"
        "end\n";
    bc = luau_compile(s_mat, std::strlen(s_mat), &copts, &sz);
    CHECK(bc && luau_load(L, "=mat", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
    free(bc);
    void* rb = lua_newbuffer(L, 16); std::memset(rb, 0, 16);
    CHECK(lua_pcall(L, 1, 0, 0) != LUA_OK);
    CHECK(std::strstr(lua_tostring(L, -1), "SAP005") != nullptr);
    lua_pop(L, 1);
    CHECK(sr.fastcall_hits == 0u);

    // 4. Test P0-2 ProcGen fastcalls reject BitMask64 spoofing KIND_WFC_SESSION (154) & KIND_DYNAMIC_TEX (151)
    lua_callbacks(L)->userdata = &pg;
    pg.tex_alloc_bytes[0] = 64u; pg.tex_dim_w[0] = 4u; pg.tex_dim_h[0] = 4u; pg.tex_fmt[0] = 1u;
    const uint64_t spoof_wfc = pack_handle64(0u, 1u, KIND_WFC_SESSION);
    const uint64_t spoof_tex = pack_handle64(0u, 1u, KIND_DYNAMIC_TEX);
    const char* pg_cases[5] = {
        "return function(bm, ob) return Craft.wfc_result_buf(bm, ob, 1) end",
        "return function(bm, ob) return Stage.sim_read.wfc_result_buf(bm, ob, 1) end",
        "return function(bm, px) return Stage.render.upload_texture_rect(bm, 0, 0, 4, 4, px) end",
        "return function(bm, vb) return Stage.mesh.upload_dynamic_mesh(bm, vb, 1, vb, 0, vector.create(0,0,0), vector.create(1,1,1)) end",
        "return function(bm, dummy) return Stage.material.set_texture_override(bm, 0, dummy) end",
    };
    for (int ci = 0; ci < 5; ++ci) {
        bc = luau_compile(pg_cases[ci], std::strlen(pg_cases[ci]), &copts, &sz);
        CHECK(bc && luau_load(L, "=pg", bc, sz, 0) == LUA_OK && lua_pcall(L, 0, 1, 0) == LUA_OK);
        free(bc);
        const uint64_t spoof = (ci <= 1) ? spoof_wfc : spoof_tex;
        lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(spoof)), TAG_BITMASK64);
        if (ci == 4) {
            lua_pushlightuserdatatagged(L, reinterpret_cast<void*>(static_cast<uintptr_t>(spoof_tex)), TAG_BITMASK64);
        } else {
            void* pb = lua_newbuffer(L, 64); std::memset(pb, 0, 64);
        }
        CHECK(lua_pcall(L, 2, 1, 0) != LUA_OK);
        CHECK(std::strstr(lua_tostring(L, -1), "SAP042") != nullptr);
        lua_pop(L, 1);
    }
    CHECK(pg.fastcall_hits == 0u);

    lua_close(L);
    std::printf("OK\n");
    return 0;
}
"""
        from concurrent.futures import ThreadPoolExecutor
        with TemporaryDirectory() as tmp:
            work = Path(tmp)
            for part in luau_check.PARTS:
                shutil.copytree(luau_src / part, work / part)
            v5_bench._patch_luau_v54_builtins(work)
            driver = work / "rt3_fc_test.cpp"
            driver.write_text(test_cpp, encoding="utf-8")
            flags = [
                cxx, "-std=c++17", "-O2", "-DNDEBUG", "-ffp-contract=off",
                '-DLUA_API=extern "C"', "-DLUAI_MAXCSTACK=1000000", "-DLUA_USE_LONGJMP=1",
                "-DLUA_UTAG_LIMIT=16", "-DLUA_LUTAG_LIMIT=16", "-DLUA_MEMORY_CATEGORIES=16",
                "-DLUA_EXECUTION_CALLBACK_STORAGE=64",
                f"-I{work / 'VM/src'}", f"-I{HERE / 'luau_vm'}",
                *(f"-I{work / part / 'include'}" for part in luau_check.PARTS),
            ]
            units = sorted(p for part in luau_check.PARTS for p in (work / part / "src").glob("*.cpp"))
            def _comp(src: Path) -> Path:
                obj = work / f"{src.parent.name}-{src.stem}.o"
                subprocess.run([*flags, "-c", str(src), "-o", str(obj)], check=True, cwd=work)
                return obj
            with ThreadPoolExecutor(max_workers=6) as pool:
                objs = list(pool.map(_comp, [*units, driver]))
            exe = work / "rt3_fc_test"
            subprocess.run([cxx, *map(str, objs), "-o", str(exe)], check=True, cwd=work)
            out = subprocess.run([str(exe)], text=True, capture_output=True, timeout=30)
            self.assertEqual((out.returncode, out.stdout.strip()), (0, "OK"), out.stderr)

    def test_slot_reads_arm64_v5_capture_meets_latency_and_buffer_targets(self):
        capture = (HERE / "slot_reads/arm64_v5.txt").read_text(encoding="utf-8").splitlines()
        stress_idx = next(i for i, l in enumerate(capture) if l.startswith("Stress n=16777216 "))
        self.assertIn("buffer=203181", capture[stress_idx + 2])
        reused_idx = stress_idx + 4
        fresh_idx = stress_idx + 17
        reused_bounded_ms = [int(capture[reused_idx + k].split()[2]) / 1e6 for k in range(12)]
        fresh_bounded_ms = [int(capture[fresh_idx + k].split()[2]) / 1e6 for k in range(12)]
        self.assertLessEqual(statistics.median(reused_bounded_ms), 10.5)
        self.assertLessEqual(statistics.median(fresh_bounded_ms), 10.5)
        lease_line = next(l for l in capture if "immutable_lease_median_ns=" in l)
        lease_ms = int(lease_line.split("immutable_lease_median_ns=")[1].split()[0]) / 1e6
        self.assertLessEqual(lease_ms, 10.0)


if __name__ == "__main__":
    unittest.main()
