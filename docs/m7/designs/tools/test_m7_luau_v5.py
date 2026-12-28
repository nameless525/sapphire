#!/usr/bin/env python3
"""Tests for the SapphireHostApi v5 showcases, zero-any harnesses, SARIF lint, grants, and ergonomics."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7, m7_api, m7_migrate_v5, m7_needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7
    import m7_api
    import m7_migrate_v5
    import m7_needs


LUAU_DIR = m7.D / "luau"
V5_DIR = LUAU_DIR / "v5"
TESTS_DIR = LUAU_DIR / "tests"

EXPECTED_SHOWCASES = {
    "combat_boss": "sim",
    "physics_grapple": "sim",
    "ai_squad": "sim",
    "inventory_trade": "sim",
    "dialogue_quest": "sim",
    "coop_raid": "sim",
    "anim_character_batch": "sim",
    "physics_batch_sensors": "sim",
    "physics_vehicles_contraption": "sim",
    "sim_jobs_seekers_struct": "sim",
    "living_society_economy_batch": "sim",
    "living_kernel_vm_district": "sim",
    "coop_save_liveops_telemetry": "sim",
    "sim_pcg_wfc_settlement": "sim",
    "sim_nav_tactical_ai_batch": "sim",
    "sim_world_weather_wyvern_swarm": "sim",
    "stage_hud_vfx": "stage",
    "stage_profiler_debug": "stage",
    "stage_anim_v51": "stage",
    "stage_pbr_lighting_post": "stage",
    "stage_render_batch_256": "stage",
    "stage_physics_debug_fx": "stage",
    "stage_parallel_visual_flock": "stage",
    "stage_living_world_map_debug": "stage",
    "stage_kinetic_ui_audio_a11y_batch": "stage",
    "stage_studio_causal_debug_mcp": "stage",
    "stage_procgen_mesh_tex_wfc": "stage",
    "stage_cinema_anime_hero_rig": "stage",
    "stage_openworld_env_crowd_splats": "stage",
    "cook_action_bundle": "cook",
    "cook_living_world_valley": "cook",
    "cook_ux_audio_a11y_studio": "cook",
    "cook_procgen_world_shaders": "cook",
    "test_combat_suite": "test",
}


# Each case damages one field of a good record. host_checks.cpp holds the same cases for the C++ host.
HARNESS_REFUSALS = """
local function u32(b: buffer, off: number, v: number) buffer.writeu32(b, off, v) end
local function u16(b: buffer, off: number, v: number) buffer.writeu16(b, off, v) end
local function f32(b: buffer, off: number, v: number) buffer.writef32(b, off, v) end
type Case = { put: (buffer, number, number) -> (), off: number, value: number, code: string? }
-- The good record passes. A batch of the good record and a damaged copy returns the code of the case.
local function check(name: string, submit: (buffer, number) -> string?, good: buffer, cases: { Case })
    local size = buffer.len(good)
    assert(submit(good, 1) == nil, name .. " good record")
    for i, case in cases do
        local two = buffer.create(2 * size)
        buffer.copy(two, 0, good)
        buffer.copy(two, size, good)
        case.put(two, size + case.off, case.value)
        local got = submit(two, 2)
        assert(got == (case.code or "invalid_arg"), name .. " case " .. i .. " gave " .. tostring(got))
    end
    assert(submit(good, -1) == "invalid_arg" and submit(good, 2) == "invalid_arg", name .. " size")
end
local nan = 0 / 0

local env = V5.createSimHost({}).env
local citizen = V5.makeHandle("CitizenId", 3, 1)
local order = buffer.create(32)
env.Economy.pack_trade_order(order, 0, citizen, 7, 7, 3, 5, 65536, 1, 10, 1, 1)
check("orders", env.Economy.submit_orders_batch, order, {
    { put = u16, off = 8, value = 8 }, { put = buffer.writeu8, off = 10, value = 8 },
    { put = buffer.writeu8, off = 11, value = 2 }, { put = u16, off = 12, value = 4 }, { put = u32, off = 20, value = 2 },
    { put = u32, off = 4, value = 0 },
})
assert(env.Economy.submit_orders_batch(buffer.create(513 * 32), 513) == "batch_overflow")
buffer.writeu32(order, 8, 0)
assert(env.Economy.submit_orders_batch(order, 1) == nil, "district 0 and commodity 0 are rows")
local keys, rows = buffer.create(8), buffer.create(64)
buffer.fill(rows, 0, 0xEE)
u16(keys, 0, 7)
u16(keys, 4, 8) -- no market: a zero row
assert(env.Economy.read_markets_batch(keys, rows, 2) == 2 and buffer.readu32(rows, 24) == 1 and buffer.readu16(rows, 16) == 7)
for off = 32, 60, 4 do assert(buffer.readu32(rows, off) == 0) end
local living = buffer.create(32)
env.Social.pack_cmd(living, 0, 5, 0, 0, V5.makeHandle("PolityId", 31, 1), citizen, 1, 0)
assert(env.Politics.submit_batch(living, 1) == nil)
u32(living, 8, 32)
assert(env.Politics.submit_batch(living, 1) == "invalid_arg", "a polity outside the table")
u32(living, 8, 0xFFFFFFC3)
u32(living, 12, 0xDEADBEEF)
assert(env.Politics.submit_batch(living, 1) == "invalid_arg", "a forged subject")
local act = buffer.create(32)
env.Social.pack_cmd(act, 0, 4, 0, 0, citizen, citizen, 65535, 0)
check("schedules", env.Living.submit_batch, act, {
    { put = u32, off = 24, value = 65536 }, { put = u32, off = 24, value = 0xFFFFFFFF }, { put = u16, off = 2, value = 1 },
    { put = u16, off = 2, value = 0x8000 }, { put = u32, off = 12, value = 0 }, { put = u32, off = 8, value = 256 },
})
local simBatches: { [string]: (buffer, number) -> string? } = { economy = env.Economy.submit_batch, social = env.Social.submit_batch,
    politics = env.Politics.submit_batch, living = env.Living.submit_batch, inject = env.Fields.inject_batch,
    physics = env.Physics.submit_batch, moves = env.Character.move_batch, orders = env.Economy.submit_orders_batch }
local wide = buffer.create(513 * 32)
for name, submit in simBatches do
    assert(submit(wide, 513) == "batch_overflow", name)
    for _, n in { -1, 514, 1.5, nan, math.huge } do assert(submit(wide, n) == "invalid_arg", name) end
end
local one = buffer.create(256)
local readers: { [string]: (buffer, buffer, number) -> number } = { citizens = env.Social.read_citizens_batch,
    schedules = env.Living.read_schedules_batch, polities = env.Politics.read_polities_batch,
    habitats = env.Living.read_habitats_batch, markets = env.Economy.read_markets_batch, bodies = env.Physics.read_bodies_batch }
for name, read in readers do
    local ok, why = pcall(read, one, one, 1)
    assert(not ok and string.find(tostring(why), "needs two buffers", 1, true), name)
end
-- The options that no executor has yet, and a world table that the host does not have, are argument errors.
local function raises(text: string, f: () -> ())
    local ok, why = pcall(f)
    assert(not ok and string.find(tostring(why), text, 1, true), text)
end
local function define(overflow: string?, double: boolean?)
    env.Jobs.define("options", { max_cmds_per_chunk_mc = 1, max_cmds_per_chunk_da = 1, overflow = overflow, double_buffered = double }, function() end)
end
define(nil, nil)
define("clamp_canonical", false)
raises("SAP039: overflow", function() define("fail_deterministic", nil) end)
raises("SAP039: double_buffered", function() define(nil, true) end)
raises("JobOverflowPolicy", function() define("other", nil) end)
raises("unknown world table", function() env.Struct.bind_world_table("ws/other") end)
local kernel = env.Jobs.define("limits", { max_cmds_per_chunk_mc = 1, max_cmds_per_chunk_da = 1 }, function() end)
for _, sizes in { { 11, 32, 1 }, { 12, 31, 1 }, { 12, 32, 0 }, { 12, 32, -1 } } do
    local done, code = env.Jobs.dispatch_living_batch(kernel, buffer.create(sizes[1]), buffer.create(sizes[2]), sizes[3])
    assert(done == 0 and code == "invalid_arg")
end

local Stage = V5.createStageHost({ isDev = true, activeTier = "DH" }).Stage
local pin = buffer.create(32)
local pinCases: { Case } = { { put = u32, off = 28, value = 1 }, { put = f32, off = 8, value = nan }, { put = f32, off = 0, value = math.huge } }
check("pins", Stage.map.submit_pins_batch, pin, pinCases)
check("living pins", Stage.debug.draw_living_batch, pin, pinCases)
assert(Stage.map.submit_pins_batch(buffer.create(1025 * 32), 1025) == "batch_overflow")
local spring = buffer.create(32)
Stage.ui.pack_spring_cmd(spring, 0, 127, 6, 1, 0, 120, 14, 2)
check("springs", Stage.ui.submit_spring_batch, spring, {
    { put = u32, off = 0, value = 128 }, { put = u16, off = 4, value = 7 }, { put = u16, off = 6, value = 4 },
    { put = f32, off = 8, value = nan }, { put = f32, off = 24, value = 0 }, { put = u16, off = 6, value = 0x8000, code = "strobe_clamped" },
})
local patch = buffer.create(32)
Stage.ui.pack_patch_cmd(patch, 0, 127, 8, 0, 0, 1, 1)
check("patches", Stage.ui.submit_patch_batch, patch, {
    { put = u32, off = 0, value = 128 }, { put = u32, off = 0, value = 0xFFFFFFFF }, { put = u16, off = 4, value = 0 },
    { put = u16, off = 4, value = 9 }, { put = u16, off = 6, value = 1 }, { put = u16, off = 6, value = 0x8000 },
    { put = u16, off = 4, value = 0x8000, code = "so6_denied" },
})
for op = 2, 4 do -- opacity, scale and rotation have a finite f32 in val0
    Stage.ui.pack_patch_cmd(patch, 0, 127, op, 0, 0, 1, 1, 1)
    check("patch values", Stage.ui.submit_patch_batch, patch, {
        { put = f32, off = 24, value = nan }, { put = f32, off = 24, value = math.huge }, { put = f32, off = 24, value = -math.huge },
    })
end
Stage.ui.pack_patch_cmd(patch, 0, 127, 5, 0, 0, 1, 1)
u32(patch, 24, 0x7F800000)
assert(Stage.ui.submit_patch_batch(patch, 1) == nil, "val0 of op 5 is a LocId, not an f32")
type Cap = { submit: (buffer, number) -> string?, cap: number, stride: number }
local caps: { Cap } = {
    { submit = Stage.ui.submit_spring_batch, cap = 1024, stride = 32 }, { submit = Stage.ui.submit_patch_batch, cap = 1024, stride = 32 }, { submit = Stage.audio.submit_batch, cap = 1024, stride = 32 },
    { submit = Stage.audio.submit_rtpc_batch, cap = 1024, stride = 16 }, { submit = Stage.foley.submit_batch, cap = 1024, stride = 32 }, { submit = Stage.a11y.submit_nodes_batch, cap = 1024, stride = 32 },
    { submit = Stage.a11y.submit_sdh_batch, cap = 1024, stride = 32 }, { submit = Stage.material.set_batch, cap = 1024, stride = 16 }, { submit = Stage.decal.spawn_batch, cap = 256, stride = 48 },
    { submit = Stage.debug.submit_trace_batch, cap = 1024, stride = 32 },
    { submit = function(b: buffer, n: number): string? return Stage.render.submit_texture_uploads_batch(b, b, n) end, cap = 256, stride = 32 },
    { submit = function(b: buffer, n: number): string? return Stage.mesh.submit_dynamic_uploads_batch(b, b, b, n) end, cap = 256, stride = 32 },
    { submit = function(b: buffer, n: number): string? return Stage.mesh.submit_instances_buf("mesh:a", b, n) end, cap = 1024, stride = 48 },
}
for i, row in caps do
    local submit, cap, stride = row.submit, row.cap, row.stride
    local full = buffer.create((cap + 1) * stride)
    assert(submit(full, cap + 1) == "batch_overflow", "cap of " .. i)
    for _, n in { -1, cap + 2, 1.5, nan, math.huge } do assert(submit(full, n) == "invalid_arg", "count of " .. i) end
end
local audio = buffer.create(32)
Stage.audio.pack_cmd(audio, 0, 4, 15, nil, nil, 1)
check("audio", Stage.audio.submit_batch, audio, {
    { put = u16, off = 0, value = 0 }, { put = u16, off = 0, value = 6 }, { put = u16, off = 0, value = 11 },
    { put = u32, off = 4, value = 16 }, { put = f32, off = 28, value = nan }, { put = u16, off = 2, value = 1 },
    { put = u16, off = 2, value = 0x8000 },
})
Stage.audio.pack_cmd(audio, 0, 3, 1, V5.makeHandle("AudioHandle", 5, 1), nil, 1)
check("audio target", Stage.audio.submit_batch, audio, { { put = u32, off = 12, value = 0 } })
Stage.audio.pack_cmd(audio, 0, 10, 1, V5.makeHandle("Actor", 5, 1), nil, 1)
check("foley", Stage.foley.submit_batch, audio, {
    { put = f32, off = 16, value = nan }, { put = f32, off = 28, value = math.huge }, { put = u32, off = 12, value = 0 },
    { put = u16, off = 0, value = 3 }, { put = u16, off = 2, value = 1 },
})
local rtpc = buffer.create(16)
Stage.audio.pack_rtpc(rtpc, 0, 63, 0, 1)
check("rtpc", Stage.audio.submit_rtpc_batch, rtpc, { { put = u32, off = 0, value = 64 }, { put = f32, off = 8, value = nan } })
local node = buffer.create(32)
Stage.a11y.pack_node_cmd(node, 0, 127, 127, 1, 12, 0x3F, 0, 0, 1, 1)
check("nodes", Stage.a11y.submit_nodes_batch, node, {
    { put = u32, off = 0, value = 128 }, { put = u32, off = 4, value = 128 }, { put = u16, off = 12, value = 13 },
    { put = u16, off = 14, value = 0x40 }, { put = u16, off = 14, value = 0x8000, code = "so6_denied" },
})
local cue = buffer.create(32)
u16(cue, 16, 3)
check("cues", Stage.a11y.submit_sdh_batch, cue, { { put = u16, off = 16, value = 4 }, { put = f32, off = 24, value = -1 } })
local anim = buffer.create(32)
u32(anim, 4, 1) -- the generation of the target
u32(anim, 12, 65535) -- blend ticks, flags 0
for op = 1, 4 do
    u16(anim, 8, op)
    check("anim", Stage.anim.batch_submit, anim, {
        { put = f32, off = 16, value = nan }, { put = f32, off = 28, value = nan }, { put = u32, off = 4, value = 0 },
        { put = u16, off = 8, value = 0 }, { put = u16, off = 8, value = 5 }, { put = u16, off = 8, value = 65535 },
        { put = u16, off = 14, value = 1 }, { put = u16, off = 14, value = 0x8000 }, { put = u16, off = 14, value = 0x4000, code = "so6_denied" },
    })
end

-- Text ranges lie in the buffer, one after the other, and are checked before the first byte is written.
local function format(offset: number, cap: number, size: number): (boolean, buffer)
    local req, out = buffer.create(64), buffer.create(size)
    for i = 0, 1 do
        u32(req, i * 32, 0x23232323)
        u16(req, i * 32 + 6, 8)
    end
    u32(req, 40, offset)
    u16(req, 38, cap)
    return pcall(function() Stage.loc.format_batch_buf(req, 2, out) end), out
end
for _, bad in { { 0xFFFFFFF0, 32, 16 }, { 9, 8, 16 }, { 8, 8, 15 }, { 7, 8, 16 }, { 0, 8, 16 }, { 17, 0, 16 } } do
    local ok, out = format(bad[1], bad[2], bad[3])
    assert(not ok and buffer.tostring(out) == string.rep("\\0", bad[3]))
end
local fits, text = format(8, 8, 16)
assert(fits and buffer.readu32(text, 0) == 0x23232323 and buffer.readu32(text, 8) == 0x23232323)
-- A request or vector buffer one byte short writes no texel and no vector.
local math2 = env.KernelMath
for _, sizes in { { 23, 24 }, { 24, 23 } } do
    local from, to = buffer.create(sizes[1]), buffer.create(sizes[2])
    raises("overflow", function() math2.noise_curl3_buf(7, from, to, 2, 65536) end)
    assert(buffer.tostring(to) == string.rep("\\0", sizes[2]))
end
raises("too small", function() math2.noise_fill_tile_buf(buffer.create(63), buffer.create(64), 2) end)

local bind, params = buffer.create(32), buffer.create(16)
u32(bind, 28, 16)
local function groups(x: number, y: number, z: number): string? return Stage.render.dispatch_compute("proc:a", x, y, z, bind, params) end
assert(groups(65535, 1, 1) == nil and groups(256, 256, 1) == nil)
for _, g in { { 65536, 1, 1 }, { 4194304, 2097152, 2097152 }, { 0, 1, 1 }, { 1, -1, -1 }, { 256, 257, 1 }, { nan, 1, 1 }, { 1, 1.5, 1 }, { 1, 1, math.huge } } do
    assert(groups(g[1], g[2], g[3]) == "invalid_arg")
end
local mesh = assert((Stage.mesh.create_dynamic_mesh(4, 6)))
local function pass(b: buffer, p: buffer): string? return Stage.render.submit_custom_pass("proc:a", mesh, b, p) end
assert(Stage.render.dispatch_compute("proc:a", 1, 1, 1, buffer.create(31), params) == "invalid_arg" and pass(buffer.create(31), params) == "invalid_arg")
assert(Stage.render.dispatch_compute("proc:a", 1, 1, 1, bind, buffer.create(257)) == "invalid_arg" and pass(bind, buffer.create(15)) == "invalid_arg")
u16(bind, 24, 1)
assert(groups(1, 1, 1) == "invalid_arg" and pass(bind, params) == nil)
u16(bind, 24, 3)
assert(pass(bind, params) == "invalid_arg")
u16(bind, 26, 0x4000)
assert(pass(bind, params) == "so6_denied")
-- A word that repeats an argument is 0 or its value; a target has a generation; flag bits 2..13 are not defined.
local function custom(isPass: boolean, off: number, value: number, flags: number?): string?
    local rec, p = buffer.create(32), buffer.create(16)
    u32(rec, 28, 16)
    u16(rec, 24, if isPass then 1 else 0)
    u16(rec, 26, flags or 0)
    u32(rec, off, value)
    return if isPass then pass(rec, p) else Stage.render.dispatch_compute("proc:a", 2, 3, 4, rec, p)
end
for i = 0, 2 do
    local value = if i == 0 then mesh.idx else 0
    assert(custom(false, 8 + i * 4, 2 + i) == nil and custom(false, 8 + i * 4, 3 + i) == "invalid_arg")
    assert(custom(true, 8 + i * 4, value) == nil and custom(true, 8 + i * 4, value + 1) == "invalid_arg")
end
for _, isPass in { true, false } do
    assert(custom(isPass, 0, 5) == "invalid_arg" and custom(isPass, 4, 1) == nil and custom(isPass, 0, 0, 3) == nil)
    for bit = 2, 13 do assert(custom(isPass, 0, 0, bit32.lshift(1, bit)) == "invalid_arg") end
    assert(custom(isPass, 20, 1) == "invalid_arg", "bind_crc32 is 0")
    assert(custom(isPass, 28, 0) == "invalid_arg" and custom(isPass, 28, 15) == "invalid_arg", "param_bytes is the length of the parameters")
end
do
    local rec, p = buffer.create(32), buffer.create(0)
    assert(pass(rec, p) == "invalid_arg", "pass_kind 0 is a compute kernel")
end

local vtx, idx = buffer.create(5 * 16), buffer.create(8 * 4)
local lo, hi = V5.vec3(0, 0, 0), V5.vec3(1, 1, 1)
local function direct(nv: number, ni: number): string? return Stage.mesh.upload_dynamic_mesh(mesh, vtx, nv, idx, ni, lo, hi) end
assert(direct(4, 6) == nil and direct(5, 6) == "invalid_arg" and direct(4, 7) == "invalid_arg" and direct(0, 0) == "invalid_arg")
u16(idx, 4, 4)
assert(direct(4, 3) == "invalid_arg", "index 4 of 4 vertices")
local up = buffer.create(32)
local function record(nv: number, ni: number, flags: number): string?
    Stage.render.pack_handle(up, 0, mesh)
    u32(up, 12, nv)
    u32(up, 20, ni)
    u16(up, 24, flags)
    return Stage.mesh.submit_dynamic_uploads_batch(up, vtx, idx, 1)
end
assert(record(4, 2, 0) == nil and record(4, 3, 0) == "invalid_arg" and record(4, 2, 0x10) == "invalid_arg" and record(5, 2, 0) == "invalid_arg")
buffer.fill(idx, 0, 0)
u32(idx, 8, 0x10000)
assert(record(4, 2, 1) == nil and record(4, 3, 1) == "invalid_arg", "a 4-byte index is not cut to 16 bits")

local tex = assert((Stage.render.create_dynamic_texture(4, 4, "rgba8_unorm")))
local px = buffer.create(64)
local function rect(x: number, y: number, w: number, h: number): string? return Stage.render.upload_texture_rect(tex, x, y, w, h, px) end
assert(rect(0, 0, 4, 4) == nil and rect(1, 0, 4, 4) == "invalid_arg" and rect(-1, 0, 1, 1) == "invalid_arg" and rect(0, 0, 0, 1) == "invalid_arg")
for _, bad in { nan, 1.5, math.huge } do
    assert(rect(bad, 0, 1, 1) == "invalid_arg" and rect(0, bad, 1, 1) == "invalid_arg" and rect(0, 0, bad, 1) == "invalid_arg" and rect(0, 0, 1, bad) == "invalid_arg")
end
assert(Stage.render.upload_texture_rect(tex, 0, 0, 4, 4, buffer.create(63)) == "invalid_arg", "4 bytes for each texel")
local texUp = buffer.create(32)
Stage.render.pack_handle(texUp, 0, tex)
u16(texUp, 12, 1)
u16(texUp, 14, 1)
u16(texUp, 24, 1)
local function texture(b: buffer, n: number): string? return Stage.render.submit_texture_uploads_batch(b, px, n) end
assert(texture(texUp, 1) == nil)
u32(texUp, 28, 1)
assert(texture(texUp, 1) == "invalid_arg", "only level 0 is written")
u32(texUp, 28, 0)
u16(texUp, 26, 4)
assert(texture(texUp, 1) == "invalid_arg", "an undefined flag bit")
assert(Stage.render.release_dynamic_texture(tex) == nil and rect(0, 0, 1, 1) == "stale_handle")
assert(Stage.mesh.release_dynamic_mesh(mesh) == nil)
u16(bind, 24, 1)
u16(bind, 26, 0)
assert(pass(bind, params) == "stale_handle")
print("refusals OK")
"""


def _program(variable: str, what: str) -> str:
    """The program that `variable` names. An unset variable skips the test; a value that names no program fails it."""
    value = os.environ.get(variable)
    if not value:
        raise unittest.SkipTest(f"{variable} is not set. Set it to {what}")
    path = shutil.which(value)
    if not path:
        raise AssertionError(f"{variable} is set, but {value!r} is no executable program")
    return path


def _type_aliases(text: str) -> dict:
    """Each `type Name<...> = body` of a Luau file, as (parameters, body) with single spaces."""
    rows = re.finditer(r"^(?:export )?type (\w+)(<[^=\n]*>)? =(.*(?:\n(?:[ \t]|\}).*)*)", text, re.M)
    return {row[1]: (row[2] or "", " ".join(row[3].split())) for row in rows}


DOCUMENTED = ("subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md",
              "subsystems/01-character-and-physics/m7-d2-multi-actor-scenes.md", "luau/README.md")


def documented_scripts(path) -> list:
    """(line, mode, script) of each fence of a page that starts with --!strict and a mode."""
    text = (m7.D / path).read_text(encoding="utf-8")
    fences = re.finditer(r"^```\w+\n(--!strict\n--@(sim|stage|cook|test)\n.*?)^```$", text, re.M | re.S)
    return [(text.count("\n", 0, fence.start()) + 1, fence[2], fence[1]) for fence in fences]


EVENT_SITE = re.compile(r"\b(?:Rule\.(?:on|when)|Stage\.events\.when)\s*\(\s*((?:Stage\.events|Events)(?:\.\w+)+)"
                        r"|\b(Stage\.events\.\w+|Rule\.(?:on|when))\s*\(")


def event_payloads(idl) -> dict:
    """Each published signal, under every spelling, with its payload as {field: type}."""
    out = {}
    for event in idl["events"]:
        fields = {name.strip(): kind.strip() for name, _, kind in (row.partition(":") for row in event["payload_fields"])}
        for name in (event["name"], event["domain_alias"]):
            out[name] = fields
    return out


def event_field_errors(text, payloads):
    """(line, signal, problem) for each use of an event payload that the IDL does not have.

    Luau 0.740 accepts a misspelled payload field in Rule.on and Stage.events.when when the field is only tested, compared
    or passed to an optional parameter, and a written payload type with a misspelled optional field. This check needs no
    analyzer. The payload parameter is named `ev` or `_ev`, and a script reads its fields only."""
    code, out, seen = m7_api.starter_code(text), [], 0

    def add(at, signal, problem):
        out.append((text.count("\n", 0, at) + 1, signal, problem))

    def rest(start, end):
        """Uses of ev outside every registration."""
        for use in re.finditer(r"\b_?ev\b", code[start:end]):
            add(start + use.start(), "", "ev outside a registration")

    for site in EVENT_SITE.finditer(code):
        if site.start() < seen:
            raise ValueError(f"nested registration: {site[0]}")
        signal, end = site[1] or site[2], code.index("(", site.start())
        while True:  # the call, then each step of a Rule.when chain
            depth = 0
            for end in range(end, len(code)):
                depth += (code[end] in "({[") - (code[end] in ")}]")
                if not depth:
                    break
            step = re.compile(r"\s*:\w+\s*\(").match(code, end + 1)
            if not step:
                break
            end = step.end() - 1
        rest(seen, site.start())
        seen = end + 1
        payload = payloads.get(signal)
        if payload is None:
            add(site.start(), signal, "unknown signal")
            continue
        span = code[site.start():seen]
        # The predicates and the handler: `where = function` and each function that is itself an argument of a call.
        handlers = []
        for part in re.finditer(r"\bfunction\s*\(\s*(\w*)", span):
            head = span[:part.start()]
            depth = sum(char in "({[" for char in head) - sum(char in ")}]" for char in head)
            if depth == 1 or re.search(r"\bwhere\s*=\s*$", head):
                handlers.append(part[1])
        if not handlers or not set(handlers) <= {"ev", "_ev", ""}:
            add(site.start(), signal, "no handler with the parameter ev")
        for use in re.finditer(r"\b_?ev\b", span):
            at = site.start() + use.start()
            field = re.compile(r"\s*\.\s*(\w+)").match(span, use.end())
            if field:
                if field[1] not in payload:
                    add(at, signal, f"no field {field[1]}")
            elif not re.search(r"\bfunction\s*\(\s*$", span[:use.start()]):
                add(at, signal, "ev is used as a whole")
            elif written := re.compile(r"\s*:\s*\{([^{}]*)\}").match(span, use.end()):
                for row in filter(None, (row.strip() for row in written[1].split(","))):
                    name, _, kind = row.removeprefix("read ").partition(":")
                    if payload.get(name.strip()) != kind.strip():
                        add(at, signal, f"no field {row}")
    rest(seen, len(code))
    return out


def _strip_header(source: str) -> str:
    lines = source.splitlines()
    out = []
    in_header = True
    for line in lines:
        if in_header and (line.startswith("--!") or line.startswith("--@") or not line.strip()):
            continue
        in_header = False
        out.append(line)
    return "\n".join(out)


def _assemble_v5_suite(suite_name: str) -> str:
    harness = (TESTS_DIR / "v5_harness.luau").read_text(encoding="utf-8")
    suite = (TESTS_DIR / f"{suite_name}.luau").read_text(encoding="utf-8")

    def splice(match):
        name = match.group(1)
        starter_path = V5_DIR / f"{name}.luau"
        return _strip_header(starter_path.read_text(encoding="utf-8"))

    suite_spliced = re.sub(r"    -- <starter:([a-z0-9_]+)>", splice, suite)
    if "-- <starter:" in suite_spliced:
        raise AssertionError(f"unresolved starter marker in {suite_name}")
    body = suite_spliced.replace("--!strict\n", "", 1)
    return harness.replace("-- <suite>", body)


def call_mismatches(text, members, enums):
    """Argument counts and enum literals that no published form of a member accepts."""
    out = []
    masked = m7_api.STARTER_LITERAL.sub(lambda m: m[0][0] + re.sub(r"[^\n]", " ", m[0][1:-1]) + m[0][-1]
                                     if m[0][0] in "'\"" else re.sub(r"[^\n]", " ", m[0]), text)
    for call in re.finditer(r"(?<![\w.:])((?:Stage\.\w+|[A-Z]\w*)\.\w+)\s*\(", masked):
        member = members.get(call[1])
        if not member:
            continue
        depth, start, args, ifs = 1, call.end(), [], m7_api.IfScanner()
        ifs.feed("(")
        for token in m7_api.LUAU_TOKEN.finditer(masked, call.end()):
            word, at = token[0], token.start()
            is_expr = ifs.feed(word)
            if word in ("function", "do", "repeat") or word == "if" and not is_expr:
                ifs.push()
                depth += 1
            elif word in ("end", "until"):
                ifs.pop()
                depth -= 1
            depth += (word in ("(", "{", "[")) - (word in (")", "}", "]"))
            if depth == 0 or word == "," and depth == 1:
                args.append(text[start:at].strip())
                start = at + 1
            if depth == 0:
                break
        args = [] if args == [""] else args
        reasons = []
        for form in (member["signature"], *member.get("overloads", ())):
            inner = form[form.index("(") + 1:form.rindex(") -> ")]
            params = [p.partition(":")[2].strip() for p in m7_api._split_top_level(inner)] if inner else []
            least = max((i + 1 for i, p in enumerate(params) if not p.endswith("?") and p), default=0)
            if not least <= len(args) <= len(params) and not any(p.endswith("...") for p in params):
                reasons.append(f"{len(args)} arguments for {form}")
                continue
            bad = [f"{a} is not a {p.rstrip('?')}" for a, p in zip(args, params)
                   if p.rstrip("?") in enums and re.fullmatch(r"""(["'])[^"']*\1""", a) and a[1:-1] not in enums[p.rstrip("?")]]
            if not bad:
                break
            reasons += bad
        else:
            out.append((text.count("\n", 0, call.start()) + 1, call[1], reasons[0]))
    return out


class LuauV5ShowcasesTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Offline Luau needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as err:
            raise unittest.SkipTest(str(err))
        cls.runner = luau_check.build()
        cls.parser = m7_needs.parser_binary()

    def test_all_34_v5_showcases_present_with_strict_headers_zero_sarif_and_grants(self):
        actual = sorted(p.stem for p in V5_DIR.glob("*.luau"))
        self.assertEqual(actual, sorted(EXPECTED_SHOWCASES.keys()))

        for name, mode in EXPECTED_SHOWCASES.items():
            path = V5_DIR / f"{name}.luau"
            text = path.read_text(encoding="utf-8")
            lines = text.splitlines()
            with self.subTest(showcase=name):
                self.assertEqual(lines[0], "--!strict")
                self.assertEqual(lines[1], f"--@{mode}")
                self.assertTrue(lines[2].startswith("--@grants "), f"missing --@grants in {name}")
                # Verify real Luau 0.740 compilation and m7_needs AST parse.
                comp = subprocess.run([self.runner, "compile", path.name], input=text,
                                      capture_output=True, text=True, timeout=30)
                self.assertEqual(comp.returncode, 0, comp.stderr)
                root = m7_migrate_v5._parse_ast(text, binary=self.parser)
                self.assertEqual(root.kind, "root")
                # Zero SARIF SAP001-SAP072 warnings or errors across ALL 34 showcases!
                findings = m7_api.lint_source(text, filename=path.name)
                self.assertEqual(findings, [], f"SARIF findings in {name}: {findings}")
                # Unified short & full grants parser accepts header cleanly.
                parsed_mode, parsed_grants = m7_api.parse_grants_header(text)
                self.assertEqual(parsed_mode, mode)
                self.assertTrue(parsed_grants, f"empty grants in {name}")
                if name == "sim_nav_tactical_ai_batch":
                    self.assertIn("sapphire.actor", parsed_grants)
                if name == "stage_profiler_debug":
                    self.assertIn("Stage.debug.draw_polyline_buf(", text)
                    self.assertNotIn("draw_nav_path", text)

    def test_zero_any_escapes_in_v5_harnesses_and_showcases(self):
        files = [
            *(V5_DIR / f"{name}.luau" for name in EXPECTED_SHOWCASES),
            TESTS_DIR / "v5_harness.luau",
            TESTS_DIR / "v5_sim_suite.luau",
            TESTS_DIR / "v5_stage_suite.luau",
            TESTS_DIR / "v5_cook_test_suite.luau",
        ]
        for path in files:
            code_only = "\n".join(re.sub(r"--.*$", "", ln) for ln in path.read_text(encoding="utf-8").splitlines())
            self.assertNotRegex(code_only, r"\bany\b", f"forbidden `any` escape in {path.name}")

    def test_v5_harness_standalone_pilot_execution(self):
        harness_path = TESTS_DIR / "v5_harness.luau"
        run = subprocess.run(
            [self.runner, "pilot", harness_path.name],
            input=harness_path.read_text(encoding="utf-8"),
            capture_output=True, text=True, timeout=30,
        )
        self.assertEqual(run.returncode, 0, run.stderr)

    def test_all_three_v5_suites_execute_all_30_showcases_end_to_end(self):
        expected_outputs = {
            "v5_sim_suite": "v5_sim_suite OK\t14",
            "v5_stage_suite": "v5_stage_suite OK\t11",
            "v5_cook_test_suite": "v5_cook_test_suite OK\t5",
        }
        for suite_name, expected_stdout in expected_outputs.items():
            with self.subTest(suite=suite_name):
                assembled = _assemble_v5_suite(suite_name)
                run = subprocess.run(
                    [self.runner, "pilot", f"{suite_name}.luau"],
                    input=assembled, capture_output=True, text=True, timeout=30,
                )
                self.assertEqual(run.returncode, 0, f"{suite_name} failed:\n{run.stderr}")
                self.assertEqual(run.stdout.strip(), expected_stdout)

    def test_harness_refuses_the_records_that_the_host_refuses(self):
        harness = (TESTS_DIR / "v5_harness.luau").read_text(encoding="utf-8")
        run = subprocess.run([self.runner, "pilot", "refusals.luau"], input=harness.replace("-- <suite>", HARNESS_REFUSALS),
                             capture_output=True, text=True, timeout=30)
        self.assertEqual((run.returncode, run.stdout.strip()), (0, "refusals OK"), run.stderr)

    def test_harness_returns_only_listed_codes(self):
        """The rule for a host holds for the harness too: a code that the IDL does not list for a call is a defect."""
        idl = m7_api.load_idl()
        members = {m["name"]: m for m in idl["members"]}
        codes = set(next(e for e in idl["enums"] if e["name"] == "SapphireError")["values"])
        lines = [line.split(" --")[0] for line in (TESTS_DIR / "v5_harness.luau").read_text(encoding="utf-8").splitlines()]

        def body(at, indent):
            if re.search(r"\bend\b\)?,?\s*$", lines[at]):
                return lines[at]
            last = next(i for i in range(at + 1, len(lines)) if re.match(rf" {{{indent}}}end\b", lines[i]))
            return "\n".join(lines[at:last + 1])
        helpers, calls, tables = {}, {}, []
        for at, line in enumerate(lines):
            if not line.strip():
                continue
            indent = len(line) - len(line.lstrip())
            while tables and indent <= tables[-1][0]:
                tables.pop()
            if found := re.match(r" *local function (\w+)", line):
                helpers[found[1]] = body(at, indent)
            elif found := re.match(r" *(?:local )?(\w+)(?:: [\w.]+)? = (?:table\.freeze\()?\{\s*$", line):
                tables.append((indent, found[1]))
            elif tables and (found := re.match(r" *(\w+) = function\b", line)):
                calls[".".join([name for _, name in tables] + [found[1]])] = body(at, indent)

        def returned(text, seen=()):
            found = set(re.findall(r'"([a-z0-9_]+)"', text)) & codes
            for name in set(re.findall(r"\b(\w+)\(", text)) & set(helpers) - set(seen):
                found |= returned(helpers[name], (*seen, name))
            return found
        # These two turn the size fault of the shared helper into "invalid_arg", because they list no batch_overflow.
        mapped = {"Stage.anim.batch_submit": {"batch_overflow"}, "Stage.debug.mcp_speculative_diff": {"batch_overflow"}}
        checked, wrong = 0, {}
        for call, text in calls.items():
            name = next((n for n in (call, "Stage." + call) if n in members), None)
            if name and "SapphireError" in members[name]["returns"]:
                checked += 1
                extra = returned(text) - set(members[name].get("error_codes") or ()) - mapped.get(name, set())
                if extra:
                    wrong[name] = sorted(extra)
        self.assertGreater(checked, 130)
        self.assertEqual(wrong, {})

    def test_starter_calls_match_the_idl(self):
        idl = m7_api.load_idl()
        members = {m["name"]: m for m in idl["members"]}
        enums = {e["name"]: set(e["values"]) for e in idl["enums"]}
        found = [(name, row) for name in m7_api.V5_STARTERS
                 for row in call_mismatches(m7_api.starter(name), members, enums)]
        self.assertEqual(found, [])
        for call, clean in (('Quest.start("a")', True), ("Quest.start()", False), ("Quest.start(q, 1)", False),
                            ("Define.action({key = 'a', op = f(1, 2)})", True), ("Define.action(1, 2, 3)", False),
                            ('Stage.anim.set_response_level(a, "springs")', True),
                            ('Stage.anim.set_response_level(a, "spring")', False),
                            ("Rule.on(e, nil, function(ev) if a then f(1, 2) end local b = if a then 1 else 2 end)", True),
                            ("Rule.on(e, {}, function(ev) local b = if p then 1 else if q then 2 else 3 end)", True),
                            ("Rule.on(e, {}, function(ev) local m = x :: BitMask64<Actor>\nif m then f() end end)", True),
                            ("Rule.on(e, function(ev) end)", False),
                            ('Quest.start("a, b" --[[ c, d ]])', True)):
            with self.subTest(call=call):
                self.assertEqual(call_mismatches(call, members, enums) == [], clean)

    def test_starters_pass_strict_types_when_a_probe_is_configured(self):
        probe = _program("LUAU_TYPE_PROBE", "the type_probe built from designs/tools/luau_types to type-check the v5 starters")
        for name, spec in m7_api.V5_STARTERS.items():
            run = subprocess.run([probe, f"v5_{spec.mode}"], input=m7_api.starter(name),
                                 capture_output=True, text=True, timeout=60)
            with self.subTest(starter=name):
                self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            # The same starter with one wrong line is refused, so the probe does check it.
            bad = subprocess.run([probe, f"v5_{spec.mode}"], input=m7_api.starter(name) + "\nlocal _wrong: number = \"text\"\n",
                                 capture_output=True, text=True, timeout=60)
            with self.subTest(damaged=name):
                self.assertEqual(bad.returncode, 1, bad.stdout + bad.stderr)
                self.assertEqual(bad.stderr.count("example:"), 1, bad.stderr)
                self.assertIn("Expected this to be 'number', but got 'string'", bad.stderr)

    def test_starters_read_only_published_event_fields(self):
        """The analyzer accepts some misspelled payload fields, so each `ev.field` is compared with the IDL here."""
        payloads, sites = event_payloads(m7_api.load_idl()), 0
        for name in m7_api.V5_STARTERS:
            text = m7_api.starter(name)
            with self.subTest(starter=name):
                self.assertEqual(event_field_errors(text, payloads), [])
            # Misspell every field in the code of the same starter: each one is found on its line.
            uses = list(re.finditer(r"\bev\.(\w+)", m7_api.starter_code(text)))
            sites += len(uses)
            damaged = text
            for use in reversed(uses):
                damaged = damaged[:use.end()] + "zz" + damaged[use.end():]
            with self.subTest(damaged=name):
                self.assertEqual([(line, problem) for line, _signal, problem in event_field_errors(damaged, payloads)],
                                 [(text.count("\n", 0, use.start()) + 1, f"no field {use[1]}zz") for use in uses])
        self.assertGreater(sites, 200)
        documented = 0
        for path in DOCUMENTED:
            for line, _mode, script in documented_scripts(path):
                if "Rule.on(" in script or "Stage.events.when(" in script:
                    documented += 1
                    with self.subTest(file=path, line=line):
                        self.assertEqual(event_field_errors(script, payloads), [])
        self.assertGreater(documented, 0)
        phase = "Rule.on(Events.Combat.phase, nil, function(ev%s) %s end)"
        for script, found in (
            (phase % ("", "if ev.health ~= nil then print(ev.phase) end"), []),
            (phase % ("", "if ev.heath ~= nil then print(1) end"), ["no field heath"]),
            (phase % (": { read health: number }", "print(ev.health)"), []),
            (phase % (": { read heath: number? }", "print(ev.health)"), ["no field read heath: number?"]),
            (phase % (": { read health: string }", "print(ev.health)"), ["no field read health: string"]),
            (phase % ("", "print(ev)"), ["ev is used as a whole"]),
            ("Rule.on(Events.Combat.phaze, nil, function(ev) end)", ["unknown signal"]),
            ("Rule.on(Events.Combat.phase, nil, function(e) print(e.heath) end)", ["no handler with the parameter ev"]),
            ("Rule.when(Events.Combat.phase):where(function(ev) return ev.heath end):run(function(ev) end)", ["no field heath"]),
            ("local signal = Events.Combat.phase\nRule.on(signal, nil, function(ev) print(ev.heath) end)", ["unknown signal"]),
            ("Stage.events.when(Stage.events.display_changed, function(ev) if ev.heath then end end)", ["no field heath"]),
            ("local function read(ev) return ev.heath end", ["ev outside a registration"] * 2),
        ):
            with self.subTest(script=script):
                self.assertEqual([row[2] for row in event_field_errors(script, payloads)], found)

    def test_documented_v5_scripts_pass_strict_types_when_a_probe_is_configured(self):
        """The complete scripts of D35, D2 and the guide: each fence that starts with --!strict and a mode."""
        probe = _program("LUAU_TYPE_PROBE", "the type_probe built from designs/tools/luau_types to type-check the documented scripts")
        checked = {}
        for path in DOCUMENTED:
            scripts = documented_scripts(path)
            checked[path] = len(scripts)
            for line, mode, script in scripts:
                results = [subprocess.run([probe, shard], input=script, capture_output=True, text=True, timeout=60)
                           for shard in ([f"v5_{mode}", mode] if mode in ("sim", "stage") else [f"v5_{mode}"])]
                with self.subTest(file=path, line=line):
                    self.assertIn(0, [run.returncode for run in results], results[0].stderr)
        self.assertTrue(all(checked.values()), checked)

    def test_harness_types_are_the_generated_types(self):
        """An alias of the harness with a published name has the published type, apart from the four host models."""
        text = (TESTS_DIR / "v5_harness.luau").read_text(encoding="utf-8")
        harness, published = _type_aliases(text), {}
        for shard in ("sim", "stage", "cook", "test"):
            published.update(_type_aliases((m7.D / f"tools/luau_types/v5_{shard}.d.luau").read_text(encoding="utf-8")))
        common = set(harness) & set(published)
        self.assertGreater(len(common), 35)
        self.assertEqual({name for name in common if harness[name] != published[name]},
                         {"Handle64", "Signal", "StageJobUniforms", "StageSignal"})
        codes = {name: set(re.findall(r'"(\w+)"', aliases[name][1])) for name, aliases in
                 (("Fault", harness), ("SapphireError", published))}
        self.assertTrue(codes["Fault"])
        self.assertLessEqual(codes["Fault"], codes["SapphireError"])

    def test_optional_luau_analyzer_if_configured(self):
        analyzer = _program("LUAU_ANALYZER", "the Luau 0.740 luau-analyze to type-check the harness and the assembled v5 suites")
        harness = (TESTS_DIR / "v5_harness.luau").read_text(encoding="utf-8")
        sources = {name: _assemble_v5_suite(name) for name in ("v5_sim_suite", "v5_stage_suite", "v5_cook_test_suite")}
        sources.update(v5_harness=harness, refusals=harness.replace("-- <suite>", HARNESS_REFUSALS))
        # The analyzer prints a finding and keeps exit code 0 for a lint, so the whole output must be empty.
        with tempfile.TemporaryDirectory() as work:
            def analyze(name, text):
                path = Path(work) / f"{name}.luau"
                path.write_text(text, encoding="utf-8")
                run = subprocess.run([analyzer, "--mode=strict", "--solver=new", path.name], cwd=work,
                                     capture_output=True, text=True, timeout=120)
                return run.returncode, (run.stdout + run.stderr).strip()

            for name, text in sources.items():
                with self.subTest(source=name):
                    self.assertEqual(analyze(name, text), (0, ""))
            # One wrong line gives one error, so the analyzer does check the file in strict mode.
            code, report = analyze("damaged", harness.replace("-- <suite>", 'local _wrong: number = "text"'))
            self.assertEqual((code, len(report.splitlines())), (1, 1), report)
            self.assertIn("TypeError: Expected this to be 'number', but got 'string'", report)

    def test_a_missing_checker_skips_and_a_wrong_path_fails(self):
        for variable in ("LUAU_ANALYZER", "LUAU_TYPE_PROBE"):
            with patch.dict(os.environ, {variable: ""}), self.assertRaisesRegex(unittest.SkipTest, f"{variable} is not set"):
                _program(variable, "a program")
            with patch.dict(os.environ, {variable: "/no/such/program"}), self.assertRaisesRegex(AssertionError, "no executable program"):
                _program(variable, "a program")
            with patch.dict(os.environ, {variable: sys.executable}):
                self.assertEqual(_program(variable, "a program"), sys.executable)

    def test_v51_feature_coverage_across_showcases(self):
        corpus = "\n".join((V5_DIR / f"{name}.luau").read_text(encoding="utf-8") for name in EXPECTED_SHOWCASES)
        required_tokens = (
            "Rule.on(",
            "Events.Combat.phase",
            "Events.Fields.field_reaction",
            "Events.Coop.action_pressed",
            "Events.Stealth.anomaly_spotted",
            "Events.Economy.trade_closed",
            "Events.Mounts.tame_complete",
            "Events.Narrative.dialogue_choice",
            "Events.Actor.anim_window",
            "Save.state_v2(",
            "Query.batch_actors_near(",
            "Query.batch_view(",
            ":to_mask64()",
            "Combat.aoe_damage_and_gauge(",
            "Combat.aoe_apply_batch(",
            "Combat.apply_hitstop(",
            "Character.ground_state(",
            "Character.mantle_probe(",
            "Character.dash(",
            "Physics.raycast_batch(",
            "Timer.define(",
            "Timer.arm(",
            "World.counter(",
            "World.set_counter(",
            "World.add_counter(",
            "World.set_flag(",
            "Inventory.has(",
            "Inventory.add(",
            "Inventory.remove(",
            "Inventory.equip(",
            "Entity.object_core(",
            "wear_q8",
            "residue_mask",
            "Math.lerp(",
            "Math.normalize(",
            "Physics.sweep_capsule(",
            "Physics.request_joint(",
            "Events.Physics.joint_result",
            "Events.Craft.item_synthesized",
            "Events.Social.fact_result",
            'coalesce = "per_tick"',
            "on_result = function",
            "Progression.delta_resource_pool(",
            "Progression.create_rollback_anchor(",
            "World.realm_hop(",
            "Stage.anim.set_motion_db(",
            "Stage.anim.set_chooser_tags(",
            "Stage.anim.set_warp_target(",
            "Stage.anim.crossfade_inertial(",
            "Stage.anim.play_montage(",
            "Stage.anim.set_ik_target(",
            "Stage.anim.set_foot_lock(",
            "Stage.anim.set_facial_weights_buf(",
            "Stage.anim.set_cadence(",
            "Stage.anim.trigger_smear(",
            "Stage.anim.set_physics_profile(",
            "Stage.anim.batch_submit(",
            "Stage.ui.bind_viewmodel(",
            "Stage.loc.format_args(",
            "Stage.profiler.begin_zone(",
            "Stage.profiler.scope_begin(",
            "Stage.profiler.assert_zero_allocs()",
            "Stage.profiler.render_graph_stats_fast()",
            "Stage.profiler.vm_stats_fast()",
            "Stage.profiler.counter_id(",
            "Stage.debug.draw_text_id(",
            "Stage.IS_DEV",
            "Stage.foley.contacts(",
            "Stage.render.capabilities()",
            "Stage.render.set_workflow_defaults(",
            "Stage.render.pack_handle(",
            "Stage.light.set_sky_atmo(",
            "Stage.light.set_hero_rig(",
            "Stage.post.set_tonemap(",
            "Stage.post.strobe_budget()",
            "Stage.post.trigger_impact_frame(",
            "Stage.material.set_batch(",
            "Stage.mesh.submit_instances_buf(",
            "Stage.decal.spawn_batch(",
            "Stage.events.frame_render(",
            "Stage.events.display_changed",
            "MaterialParam.EMISSIVE_R",
            "MaterialParam.ROUGHNESS",
            "Define.action(",
            "Define.experience_dials(",
            "Define.event(",
            'Ref.actor("core:knell_colossus")',
            "Test.case(",
            "t:assert_rule_ir_lowered(",
            "t:assert_mobile_budget(",
            "t:assert_so6_rejected(",
            # SapphireHostApi v5.3 Physics Excellence Edition coverage:
            "CollisionLayer.mask(",
            "Physics.pack_ray(",
            "Physics.unpack_ray_hit(",
            "Physics.pack_cmd(",
            "Physics.submit_batch(",
            "Physics.sample_water(",
            "Physics.set_contact_monitor(",
            "Physics.request_sensor(",
            "Physics.sensor_occupants(",
            "Physics.set_joint_drive(",
            "Physics.set_joint_break_threshold(",
            "Physics.damage_destructible(",
            "Vehicles.platform_pose_dvec3(",
            "Vehicles.set_wheeled_controls(",
            "Vehicles.wheel_contacts(",
            "Vehicles.drivetrain_state(",
            "Vehicles.set_traffic_tier_pin(",
            "Character.wall_state(",
            "Character.swing_attach(",
            "Character.swing_release(",
            "PhysicsDebugFlag.mask(",
            "Stage.debug.set_physics_overlay(",
            "Stage.debug.draw_physics_body(",
            "Stage.debug.draw_polyline_buf(",
            "Stage.sim_read.physics_stats(",
            "Stage.anim.set_response_level(",
            "Stage.anim.set_cloth_pin_mask(",
            "Stage.anim.apply_soft_tissue_impulse(",
            "Stage.anim.spawn_fluid_strand(",
            "Events.Physics.contact_enter",
            "Events.Physics.post_step",
            "Events.Physics.body_result",
            "Events.Physics.sensor_result",
            "Events.Vehicles.wheel_skid",
            "Stage.events.physics_contact_fx",
            # SapphireHostApi v5.4 Compute Kernels, Zero-GC Value Structs & L4/L5 Parallel Jobs coverage:
            "Struct.table(",
            "Jobs.define(",
            "Jobs.enqueue_s2(",
            "Jobs.reduce_sum_f32(",
            "Jobs.reduce_sum_exact_f32(",
            "Jobs.CMD_DAMAGE",
            "KernelMath.rcp_sqrt(",
            "KernelMath.trunc_sat_i32(",
            "KernelMath.philox_unit_f32(",
            "Stage.jobs.table(",
            "Stage.jobs.define(",
            "Stage.jobs.enqueue(",
            "Stage.jobs.STG_MESH_INSTANCE",
            "Stage.jobs.STG_VFX_SPAWN_PARTICLE",
            "Stage.jobs.STG_LIGHT_UPDATE",
            # SapphireHostApi v5.5 Living-World Excellence coverage:
            "Define.society(",
            "Define.deontic_rule(",
            "Define.routine(",
            "Define.commodity(",
            "Define.market(",
            "Define.treaty_template(",
            "Define.biome(",
            "Define.species(",
            "Define.field_channel(",
            "Define.worldforge_preset(",
            "Define.emergent_quest(",
            "World.calendar_fast(",
            "World.time_skip_checked(",
            "Social.read_citizens_batch(",
            "Social.read_edges_batch(",
            "Social.dyadic_axes_fast(",
            "Social.pack_cmd(",
            "Social.submit_batch(",
            "Social.request_record_fact(",
            "Events.Social.fact_result",
            "Economy.read_markets_batch(",
            "Economy.pack_trade_order(",
            "Economy.submit_orders_batch(",
            "Politics.jurisdiction_at_fast(",
            "Politics.read_polities_batch(",
            "Politics.eval_deontic_law(",
            "Living.read_schedules_batch(",
            "Living.read_habitats_batch(",
            "Fields.sample_batch(",
            "Quest.spawn_emergent(",
            "Events.Quest.emergent_result",
            "Struct.bind_world_table(",
            "Jobs.dispatch_living_batch(",
            "Stage.sim_read.calendar_fast(",
            "Stage.sim_read.market_ticker_buf(",
            "Stage.sim_read.polity_summary_buf(",
            "Stage.map.set_territory_overlay(",
            "Stage.map.submit_pins_batch(",
            "Stage.events.living_world_receipts",
            "Stage.debug.set_living_world_overlay(",
            "Stage.debug.draw_living_batch(",
            "Stage.profiler.worldsim_stats_fast(",
            "LivingDebugFlag.mask(",
            # SapphireHostApi v5.6 UX/Audio/Loc/A11y/Studio/Co-op/LiveOps coverage:
            "Stage.define.ui_theme(",
            "Stage.define.motion_graph(",
            "Stage.define.audio_bus(",
            "Stage.define.mix_snapshot(",
            "Stage.define.music_graph(",
            "Stage.define.sound_patch(",
            "Stage.define.a11y_preset(",
            "Stage.define.studio_panel(",
            "Define.save_schema(",
            "Define.coop_policy(",
            "Define.liveops_schedule(",
            "Stage.ui.pack_patch_cmd(",
            "Stage.ui.submit_patch_batch(",
            "Stage.ui.pack_spring_cmd(",
            "Stage.ui.submit_spring_batch(",
            "Stage.ui.show_toast_id(",
            "Stage.audio.pack_cmd(",
            "Stage.audio.submit_batch(",
            "Stage.audio.pack_rtpc(",
            "Stage.audio.submit_rtpc_batch(",
            "Stage.audio.beat_info_fast(",
            "Stage.foley.contact_count_fast(",
            "Stage.loc.resolve_id(",
            "Stage.loc.format_batch_buf(",
            "Stage.a11y.pack_node_cmd(",
            "Stage.a11y.submit_nodes_batch(",
            "Stage.a11y.speak_menu(",
            "Stage.a11y.strobe_budget_fast(",
            "Stage.input.play_local_haptic_curve(",
            "Stage.input.set_local_trigger_effect(",
            "Stage.studio.begin_tx(",
            "Stage.studio.submit_field_patch_batch(",
            "Stage.studio.commit_tx(",
            "Stage.debug.submit_trace_batch(",
            "Stage.debug.causal_trace_buf(",
            "Stage.debug.mcp_query_ccs_buf(",
            "Stage.debug.mcp_speculative_diff(",
            "Stage.sim_read.coop_net_telemetry_fast(",
            "Coop.read_peers_batch(",
            "Coop.request_calendar_vote(",
            "Save.snapshot_meta_fast(",
            "Save.dirty_stripes_fast(",
            "LiveOps.content_revision_fast(",
            "LiveOps.event_schedule_active(",
            # SapphireHostApi v5.7 Procedural Graphics & Luau PCG coverage:
            "Define.terrain_graph(",
            "Define.erosion_pass(",
            "Define.scatter_rule(",
            "Define.wfc_ruleset(",
            "Define.grammar_rule(",
            "Stage.define.material_graph(",
            "Stage.define.vfx_graph(",
            "Stage.define.custom_shader(",
            "Stage.define.compute_kernel(",
            "KernelMath.noise_hash2_u32(",
            "KernelMath.noise_value2_q16(",
            "KernelMath.noise_grad2_q16(",
            "KernelMath.noise_grad3_q16(",
            "KernelMath.noise_worley2_q16(",
            "KernelMath.noise_fbm2_q16(",
            "KernelMath.noise_curl3_buf(",
            "KernelMath.noise_fill_tile_buf(",
            "World.pcg_seed_fast(",
            "Craft.solve_wfc(",
            "Craft.wfc_status_fast(",
            "Craft.wfc_result_buf(",
            "Politics.stamp_modular_settlement(",
            "Events.Craft.wfc_solve_ready",
            "Events.Politics.settlement_stamped",
            "Stage.events.procgen_ready",
            "Stage.sim_read.wfc_result_buf(",
            "Stage.mesh.create_dynamic_mesh(",
            "Stage.mesh.pack_vertex_ml16(",
            "Stage.mesh.upload_dynamic_mesh(",
            "Stage.mesh.extrude_spline_mesh(",
            "Stage.mesh.submit_dynamic_uploads_batch(",
            "Stage.mesh.release_dynamic_mesh(",
            "Stage.mesh.dynamic_mesh_stats_fast(",
            "Stage.render.create_dynamic_texture(",
            "Stage.render.upload_texture_rect(",
            "Stage.render.submit_texture_uploads_batch(",
            "Stage.render.generate_texture_mips(",
            "Stage.render.release_dynamic_texture(",
            "Stage.render.dispatch_compute(",
            "Stage.render.submit_custom_pass(",
            "Stage.render.procgen_gpu_stats_fast(",
            "Stage.material.set_texture_override(",
            "Stage.material.clear_texture_override(",
            # SapphireHostApi v5.8 Pillar-02 World/Nav/AI/Mounts/Cinema/HeroRig/VFX/Splats coverage + P0 fixes:
            "aerial_perspective_m = 16000.0",
            "Stage.post.strobe_budget_fast(",
            "Stage.light.pack_hero_rig(",
            "Stage.light.submit_hero_rigs_batch(",
            "World.set_weather(",
            "World.trigger_lightning(",
            "World.sample_water_fast(",
            "World.sample_water_batch(",
            "World.sample_wind_fast(",
            "World.sample_wind_batch(",
            "World.sample_biome_shelter_fast(",
            "World.interior_at_fast(",
            "World.set_flight_stream_hint(",
            "World.is_flight_corridor_ready(",
            "Nav.request_nav_cut(",
            "Nav.release_nav_cut(",
            "Nav.pack_path_req(",
            "Nav.find_paths_batch(",
            "Nav.subscribe_flow_field(",
            "Nav.sample_flow_batch(",
            "Nav.release_flow_field(",
            "Nav.set_portal_occlusion(",
            "Nav.set_offmesh_link_enabled(",
            "Nav.travel_waystone_id(",
            "Nav.waystone_state_fast(",
            "Nav.tile_stats_fast(",
            "Nav.reachable_ex(",
            "Nav.distance_ex(",
            "SensoryOcclusionBit.mask(",
            "Ai.eqs_query_batch(",
            "Ai.perception_batch(",
            "Ai.query_smart_objects_buf(",
            "Ai.emit_sound_band(",
            "Ai.request_attack_token(",
            "Ai.release_attack_token(",
            "Ai.set_alert_level(",
            "Ai.statetree_state_fast(",
            "Ai.light_gem_fast(",
            "Mounts.spawn_swarm(",
            "Mounts.despawn_swarm(",
            "Mounts.read_swarms_batch(",
            "Mounts.pack_swarm_cmd(",
            "Mounts.submit_swarm_cmds_batch(",
            "Mounts.set_flight_inputs(",
            "Mounts.flight_state_fast(",
            "Mounts.mount_state_fast(",
            "Mounts.set_pet_stance(",
            "Mounts.bond_action_v2(",
            "Mounts.anatomy_zone_fast(",
            "Mounts.damage_anatomy_zone(",
            "Fields.pack_spell_impulse(",
            "Fields.submit_spell_impulses_batch(",
            "Fields.carve_sdf_batch(",
            "Living.set_crowd_density_bias(",
            "Stage.sim_read.interior_state_fast(",
            "Stage.sim_read.swim_state_fast(",
            "Stage.sim_read.weather_env_fast(",
            "Stage.render.caps_fast(",
            "Stage.render.pack_interact_splat(",
            "Stage.render.submit_interact_splats_batch(",
            "Stage.render.set_foliage_params(",
            "Stage.render.set_snow_params(",
            "Stage.render.set_kuwahara_v2(",
            "RenderCapFlag.KUWAHARA",
            "ClothPinSlot.mask(",
            "Stage.vfx.pack_cmd(",
            "Stage.vfx.try_spawn_ribbon_rail(",
            "Stage.vfx.set_ribbon_points_buf(",
            "Stage.vfx.release_ribbon(",
            "Stage.vfx.vfx_stats_fast(",
            "Stage.anim.pack_cmd(",
            "Stage.anim.set_cadence_rational(",
            "Stage.anim.set_rig_param(",
            "Stage.anim.set_audio_to_facs(",
            "Stage.anim.trigger_getup_match(",
            "Stage.anim.set_creature_ik_target(",
            "Stage.anim.set_wing_state(",
            "Stage.anim.set_slime_impulse(",
            "Stage.anim.try_spawn_fluid_strand(",
            "Stage.anim.release_fluid_strand(",
            "Stage.anim.try_attach_cloth_pin(",
            "Stage.anim.release_cloth_pin(",
            "Stage.anim.get_socket_pose_fast(",
            "Stage.anim.anim_stats_fast(",
            "Stage.cinema.seek_rational_i64(",
            "Stage.cinema.shot_info_fast(",
            "Stage.cinema.set_camera_grammar_shot(",
            "Stage.cinema.set_aspect_preset(",
            "Stage.cinema.trigger_cutin(",
            "Stage.cinema.submit_track_batch(",
            "Stage.light.cluster_stats_fast(",
            "Stage.light.try_spawn_point(",
            "Stage.light.try_spawn_spot(",
            "Stage.light.set_ocean_state(",
            "Stage.light.spawn_wind_volume(",
            "Stage.light.release_wind_volume(",
            "Stage.post.drr_stats_fast(",
            "Stage.material.pack_param_cmd(",
            "Stage.material.try_create_instance(",
            "Stage.material.set_anisotropy(",
            "Stage.material.set_transmission(",
            "Stage.material.set_hair_marschner(",
            "Stage.mesh.pack_crowd_instance(",
            "Stage.mesh.submit_swarm_buf(",
            "Stage.mesh.try_create_instance_batch(",
            "Stage.decal.try_spawn(",
            "Stage.decal.stats_fast(",
            "Events.World.lightning_strike",
            "Events.Mounts.swarm_event",
            "Events.Mounts.anatomy_broken",
            "Events.Nav.nav_cut_result",
            "Events.Nav.goal_reached",
            "Events.Nav.tile_rebuilt",
            "Events.Ai.perception_alert",
            "Stage.events.cinema_cut",
            "Stage.events.waterline_changed",
            "Stage.events.drr_tier_changed",
        )
        for tok in required_tokens:
            self.assertIn(tok, corpus, f"missing v5.8 showcase coverage for {tok}")

    def test_v5_ergonomics_and_boilerplate_reduction(self):
        v4_whistle_files = ("whistle_map.luau", "whistle_input.luau", "whistle.luau")
        v4_whistle_lines = sum(
            len((LUAU_DIR / f).read_text(encoding="utf-8").splitlines()) for f in v4_whistle_files
        )
        cook_src = (V5_DIR / "cook_action_bundle.luau").read_text(encoding="utf-8")
        action_match = re.search(r"Define\.action\(\{.*?\}\)", cook_src, re.DOTALL)
        self.assertIsNotNone(action_match)
        v5_action_lines = len(action_match.group(0).splitlines())
        self.assertLessEqual(v5_action_lines, v4_whistle_lines * 0.60)

        v4_saddle_src = (LUAU_DIR / "saddle.luau").read_text(encoding="utf-8")
        v4_saddle_lines = len([ln for ln in v4_saddle_src.splitlines() if ln.strip() and not ln.strip().startswith("--")])
        dq_src = (V5_DIR / "dialogue_quest.luau").read_text(encoding="utf-8")
        saddle_match = re.search(r"Rule\.on\(Events\.Mounts\.tame_complete,.*?end\)", dq_src, re.DOTALL)
        self.assertIsNotNone(saddle_match)
        v5_saddle_code = saddle_match.group(0)
        self.assertEqual(v5_saddle_code.count("Rule.on("), 1)
        self.assertEqual(v4_saddle_src.count("Rule.when("), 2)
        self.assertNotIn("if mountErr then return end", v5_saddle_code)
        self.assertNotIn("if flagErr then return end", v5_saddle_code)
        self.assertGreater(v4_saddle_lines, 12)

        v4_ceremony_targets = ("knell.luau", "ward.luau", "whistle.luau", "whistle_input.luau",
                               "whistle_map.luau", "saddle.luau", "witness.luau")
        v4_dead_guards = sum(
            len(re.findall(r"if \w*Err\b|if err then return end", (LUAU_DIR / fname).read_text(encoding="utf-8")))
            for fname in v4_ceremony_targets
        )
        v5_dead_guards = sum(
            len(re.findall(r"if \w*Err then return end|if err then return end", (V5_DIR / f"{name}.luau").read_text(encoding="utf-8")))
            for name in EXPECTED_SHOWCASES
        )
        self.assertGreaterEqual(v4_dead_guards, 6)
        self.assertEqual(v5_dead_guards, 0, "v5 showcases must have zero dead `if err then return end` guards")

        v4_bundle_lines = (
            len((LUAU_DIR / "knell.luau").read_text(encoding="utf-8").splitlines())
            + v4_whistle_lines
            + len(v4_saddle_src.splitlines())
        )
        cb_src = (V5_DIR / "combat_boss.luau").read_text(encoding="utf-8")
        knell_v5_match = re.search(r"Rule\.on\(Events\.Combat\.phase,.*?end\)", cb_src, re.DOTALL)
        self.assertIsNotNone(knell_v5_match)
        v5_bundle_lines = (
            len(knell_v5_match.group(0).splitlines())
            + v5_action_lines
            + len(v5_saddle_code.splitlines())
        )
        reduction = 1.0 - (v5_bundle_lines / v4_bundle_lines)
        self.assertGreaterEqual(
            reduction, 0.45,
            f"expected >=45% LOC reduction on v4 bundle ({v4_bundle_lines} -> {v5_bundle_lines}, {reduction:.1%})",
        )

    def test_rt3_lint_sap072_and_nav_actor_grant_regression(self):
        legacy = "--!strict\n--@stage\n--@grants Stage.debug\nStage.debug.draw_nav_path({}, 'lime')\n"
        self.assertTrue(any(f["code"] == "SAP072" for f in m7_api.lint_source(legacy, filename="legacy.luau")))
        nav_text = (V5_DIR / "sim_nav_tactical_ai_batch.luau").read_text(encoding="utf-8")
        _, nav_grants = m7_api.parse_grants_header(nav_text)
        self.assertIn("sapphire.actor", nav_grants)


if __name__ == "__main__":
    unittest.main()
