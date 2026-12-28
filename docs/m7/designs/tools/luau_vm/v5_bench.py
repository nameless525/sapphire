"""Build and run the Sapphire Luau v5.9 native VM & ABI benchmark suite (15 gates).

Two arms per gate on patched Luau 0.740, timed as CLOCK_THREAD_CPUTIME_ID paired AB/BA medians.
What fails a run: a wrong FFI, fastcall-hit, probe or byte count, a heap allocation inside a hook,
a state digest that differs between the arms, or a negative control that passes. What does not:
the savings. They are printed with the baseline's name and a label against SAVINGS_TARGET_PCT.
  1. slab_vs_malloc, boot_snapshot_restore: SapphireVmSlab vs malloc; snapshot restore vs boot. Full stock library in every arm
  2. dirty_thread_reset: clear up to the high-water mark (336 B) vs the full 261-slot (4,176 B) wipe
  3. aoe_querybuffer64: BatchView + one fused apply call vs the QueryView loop (174 -> 2 FFI)
  4. pred_vm_v2: PredOp8 v2.2 SIMD behind a C function vs a Luau closure
  5. raycast_batch_256: 1 buffer call vs 256 per-ray calls
  6. event_router_steady: EventRouter64V2 bit-sliced tag matrix vs a scan of 62 rules (2,430 B vs 10,560 B)
  7. disclosure_lookup_q4096: constant-time 12-probe lookup vs std::unordered_map, all memory counted
  8. fastcall_abi_crossing: LBF_SAPPHIRE_ACTOR_HP (slot 200) vs a C function with the same grant check
  9. stage_render_batch_push: LBF_SAPPHIRE_STAGE_RENDER_BATCH (slot 255), 256 -> 1 FFI
 10. physics_batch_push_and_query: LBF 220..221, 232..235 + canonicalized LBF 74..77 (256 rays + 128 body cmds + 16 wheels: 400 -> 3 FFI)
 11. sim_jobs_value_structs_and_kernel_dispatch: LBF 222..223 + multiplexed 255 (512 L4 seekers + 512 L5 boids: 1,026 -> 8 FFI)
 12. living_world_batch_sim_and_query: synthetic all-table load (896 -> 7 FFI), identical district proposals (1 -> 1 FFI)
 13. ui_audio_debug_coop_batch: LBF 214..216 Sim + 238..247 Stage (400 -> 6 FFI)
 14. procgen_mesh_tex_noise_wfc_batch: LBF 217..219 Sim + 248..253 Stage (512 -> 6 FFI)
 15. pillar02_nav_ai_swarm_env_stage_batch: LBF 224..228 Sim + 254..255 Stage (576 -> 9 FFI)
"""
from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
TOOLS = HERE.parent
if str(TOOLS) not in sys.path:
    sys.path.insert(0, str(TOOLS))
from luau_check import PARTS, SOURCE_HASH, luau_source


def _patch_luau_v54_builtins(work: Path) -> None:
    """Register canonicalized float buffer fastcalls (LBF 74..77) + Sapphire v5.8 Sim/Physics/Jobs/Pillar02/Stage fastcalls.

    Slot layout in luauF_table[256] (ZERO upstream runway 133..199 touched!):
      74..77   : luauF_sapphire_{read,write}fp_canon<float/double> (SAP002 P0-1 fix!)
      133..199 : 67 x luauF_missing (upstream Luau runway 100% preserved)
      200      : LBF_SAPPHIRE_ACTOR_HP (Actor.hp, canonical kGrantSimActor = 1ULL << 2)
      220..223 : Phys pack_cmd, wheel_contacts, Jobs, Struct
      224..228 : v5.8 Pillar 02 Sim slots (World env/water/wind, Nav, Ai, Mounts swarm/flight, Fields impulses/SDF)
      229..231 : 3 x luauF_missing (preserved free!)
      232..235 : LBF_SAPPHIRE_PHYS_{PACK_RAY, UNPACK_RAY_HIT, RAYCAST_BATCH, SUBMIT_BATCH}
      236..253 : Stage LivingWorld, Pillar 05, ProcGen
      254      : LBF_SAPPHIRE_V58_STAGE_P2_BATCH (Stage.{anim,vfx,cinema,render} Pillar-02 fastcalls)
      255      : LBF_SAPPHIRE_STAGE_RENDER_BATCH (multiplexed: Stage.render/jobs + Stage.{light,post,mesh,material,decal,debug})
    """
    # 1. Common/include/Luau/Bytecode.h
    bc_h = work / "Common/include/Luau/Bytecode.h"
    code = bc_h.read_text(encoding="utf-8")
    anchor = "    LBF_BUFFER_WRITEINTEGER,\n};"
    if anchor not in code:
        raise RuntimeError("unexpected Bytecode.h enum tail")
    code = code.replace(
        anchor,
        "    LBF_BUFFER_WRITEINTEGER,\n"
        "    LBF_SAPPHIRE_ACTOR_HP = 200,\n"
        "    LBF_SAPPHIRE_WORLD_CAL_FAST = 201,\n"
        "    LBF_SAPPHIRE_SOCIAL_READ_CITIZENS = 202,\n"
        "    LBF_SAPPHIRE_SOCIAL_READ_EDGES = 203,\n"
        "    LBF_SAPPHIRE_SOCIAL_SUBMIT_BATCH = 204,\n"
        "    LBF_SAPPHIRE_ECON_READ_MARKETS = 205,\n"
        "    LBF_SAPPHIRE_ECON_SUBMIT_ORDERS = 206,\n"
        "    LBF_SAPPHIRE_POLITY_READ_BATCH = 207,\n"
        "    LBF_SAPPHIRE_POLITY_SUBMIT_BATCH = 208,\n"
        "    LBF_SAPPHIRE_LIVING_READ_BATCH = 209,\n"
        "    LBF_SAPPHIRE_LIVING_SUBMIT_BATCH = 210,\n"
        "    LBF_SAPPHIRE_FIELDS_SAMPLE_BATCH = 211,\n"
        "    LBF_SAPPHIRE_QUERY_WORLD_BATCH = 212,\n"
        "    LBF_SAPPHIRE_LW_KERNEL_DISPATCH = 213,\n"
        "    LBF_SAPPHIRE_COOP_FAST = 214,\n"
        "    LBF_SAPPHIRE_SAVE_FAST = 215,\n"
        "    LBF_SAPPHIRE_LIVEOPS_FAST = 216,\n"
        "    LBF_SAPPHIRE_NOISE_SCALAR = 217,\n"
        "    LBF_SAPPHIRE_NOISE_BATCH = 218,\n"
        "    LBF_SAPPHIRE_PCG_WFC_FAST = 219,\n"
        "    LBF_SAPPHIRE_PHYS_PACK_CMD = 220,\n"
        "    LBF_SAPPHIRE_VEH_WHEEL_CONTACTS = 221,\n"
        "    LBF_SAPPHIRE_JOBS_DISPATCH = 222,\n"
        "    LBF_SAPPHIRE_STRUCT_SIM_OP = 223,\n"
        "    LBF_SAPPHIRE_V58_WORLD_ENV = 224,\n"
        "    LBF_SAPPHIRE_V58_NAV_BATCH = 225,\n"
        "    LBF_SAPPHIRE_V58_AI_TACTICAL = 226,\n"
        "    LBF_SAPPHIRE_V58_MOUNTS_SWARM = 227,\n"
        "    LBF_SAPPHIRE_V58_FIELDS_IMPULSE = 228,\n"
        "    LBF_SAPPHIRE_PHYS_PACK_RAY = 232,\n"
        "    LBF_SAPPHIRE_PHYS_UNPACK_RAY_HIT = 233,\n"
        "    LBF_SAPPHIRE_PHYS_RAYCAST_BATCH = 234,\n"
        "    LBF_SAPPHIRE_PHYS_SUBMIT_BATCH = 235,\n"
        "    LBF_SAPPHIRE_STAGE_SIM_READ_LW = 236,\n"
        "    LBF_SAPPHIRE_STAGE_MAP_BATCH = 237,\n"
        "    LBF_SAPPHIRE_STAGE_UI_BATCH = 238,\n"
        "    LBF_SAPPHIRE_STAGE_UI_READ = 239,\n"
        "    LBF_SAPPHIRE_STAGE_AUDIO_BATCH = 240,\n"
        "    LBF_SAPPHIRE_STAGE_AUDIO_READ = 241,\n"
        "    LBF_SAPPHIRE_STAGE_LOC_BATCH = 242,\n"
        "    LBF_SAPPHIRE_STAGE_A11Y_BATCH = 243,\n"
        "    LBF_SAPPHIRE_STAGE_DEBUG_BATCH = 244,\n"
        "    LBF_SAPPHIRE_STAGE_PROFILER_FAST = 245,\n"
        "    LBF_SAPPHIRE_STAGE_STUDIO_BATCH = 246,\n"
        "    LBF_SAPPHIRE_STAGE_TELEMETRY_FAST = 247,\n"
        "    LBF_SAPPHIRE_STAGE_DYN_MESH = 248,\n"
        "    LBF_SAPPHIRE_STAGE_PACK_VTX16 = 249,\n"
        "    LBF_SAPPHIRE_STAGE_DYN_TEX = 250,\n"
        "    LBF_SAPPHIRE_STAGE_COMPUTE_PASS = 251,\n"
        "    LBF_SAPPHIRE_STAGE_MAT_TEX_OVR = 252,\n"
        "    LBF_SAPPHIRE_STAGE_SIM_WFC_READ = 253,\n"
        "    LBF_SAPPHIRE_V58_STAGE_P2_BATCH = 254,\n"
        "    LBF_SAPPHIRE_STAGE_RENDER_BATCH = 255,\n};",
        1,
    )
    bc_h.write_text(code, encoding="utf-8")

    # 2. Compiler/src/Builtins.cpp (2-level Actor/Physics/Vehicles/Jobs/Struct + 3-level Stage.render / Stage.jobs)
    b_cpp = work / "Compiler/src/Builtins.cpp"
    code = b_cpp.read_text(encoding="utf-8")
    anchor_get = (
        "        if (AstExprGlobal* object = expr->expr->as<AstExprGlobal>())\n"
        "        {\n"
        "            return getGlobalState(globals, object->name) == Global::Default ? Builtin{object->name, expr->index} : Builtin();\n"
        "        }"
    )
    if anchor_get not in code:
        raise RuntimeError("unexpected Builtins.cpp getBuiltin layout")
    code = code.replace(
        anchor_get,
        anchor_get
        + "\n        else if (AstExprIndexName* parent = expr->expr->as<AstExprIndexName>())\n"
          "        {\n"
          "            if (AstExprGlobal* root = parent->expr->as<AstExprGlobal>();\n"
          '                root && root->name == "Stage" && getGlobalState(globals, root->name) == Global::Default)\n'
          "            {\n"
          '                if (parent->index == "render" &&\n'
          '                    (expr->index == "submit_batch" || expr->index == "create_dynamic_texture" ||\n'
          '                     expr->index == "upload_texture_rect" || expr->index == "submit_texture_uploads_batch" ||\n'
          '                     expr->index == "generate_texture_mips" || expr->index == "dispatch_compute" ||\n'
          '                     expr->index == "submit_custom_pass" || expr->index == "procgen_gpu_stats_fast" ||\n'
          '                     expr->index == "caps_fast" || expr->index == "pack_interact_splat" ||\n'
          '                     expr->index == "submit_interact_splats_batch"))\n'
          '                    return Builtin{AstName("Stage.render"), expr->index};\n'
          '                if (parent->index == "mesh" &&\n'
          '                    (expr->index == "create_dynamic_mesh" || expr->index == "upload_dynamic_mesh" ||\n'
          '                     expr->index == "pack_vertex_ml16" || expr->index == "extrude_spline_mesh" ||\n'
          '                     expr->index == "dynamic_mesh_stats_fast" || expr->index == "submit_dynamic_uploads_batch" ||\n'
          '                     expr->index == "submit_batch" || expr->index == "submit_instances_buf" ||\n'
          '                     expr->index == "pack_crowd_instance" || expr->index == "set_impostor_crowd_buf" ||\n'
          '                     expr->index == "submit_swarm_buf"))\n'
          '                    return Builtin{AstName("Stage.mesh"), expr->index};\n'
          '                if (parent->index == "material" &&\n'
          '                    (expr->index == "set_texture_override" || expr->index == "clear_texture_override" ||\n'
          '                     expr->index == "set_batch" || expr->index == "pack_param_cmd"))\n'
          '                    return Builtin{AstName("Stage.material"), expr->index};\n'
          '                if (parent->index == "jobs" &&\n'
          '                    (expr->index == "enqueue" || expr->index == "dispatch" ||\n'
          '                     expr->index == "get_f32" || expr->index == "set_f32" ||\n'
          '                     expr->index == "struct_read_f32" || expr->index == "struct_write_f32"))\n'
          '                    return Builtin{AstName("Stage.jobs"), expr->index};\n'
          '                if (parent->index == "sim_read" &&\n'
          '                    (expr->index == "calendar_fast" || expr->index == "worldsim_stats_fast" ||\n'
          '                     expr->index == "market_ticker_buf" || expr->index == "polity_summary_buf" ||\n'
          '                     expr->index == "coop_net_telemetry_fast" || expr->index == "wfc_result_buf" ||\n'
          '                     expr->index == "interior_state_fast" || expr->index == "swim_state_fast" ||\n'
          '                     expr->index == "weather_env_fast"))\n'
          '                    return Builtin{AstName("Stage.sim_read"), expr->index};\n'
          '                if ((parent->index == "map" && expr->index == "submit_pins_batch") ||\n'
          '                    (parent->index == "debug" && expr->index == "draw_living_batch"))\n'
          '                    return Builtin{AstName("Stage.map"), expr->index};\n'
          '                if (parent->index == "ui" && (expr->index == "submit_spring_batch" || expr->index == "hud_layout_fast"))\n'
          '                    return Builtin{AstName("Stage.ui"), expr->index};\n'
          '                if (parent->index == "audio" && (expr->index == "submit_batch" || expr->index == "beat_info_fast"))\n'
          '                    return Builtin{AstName("Stage.audio"), expr->index};\n'
          '                if (parent->index == "loc" && expr->index == "format_batch_buf")\n'
          '                    return Builtin{AstName("Stage.loc"), expr->index};\n'
          '                if (parent->index == "a11y" && expr->index == "submit_nodes_batch")\n'
          '                    return Builtin{AstName("Stage.a11y"), expr->index};\n'
          '                if (parent->index == "debug" && (expr->index == "submit_trace_batch" || expr->index == "draw_batch"))\n'
          '                    return Builtin{AstName("Stage.debug"), expr->index};\n'
          '                if (parent->index == "profiler" && expr->index == "counter_id")\n'
          '                    return Builtin{AstName("Stage.profiler"), expr->index};\n'
          '                if (parent->index == "studio" && expr->index == "submit_field_patch_batch")\n'
          '                    return Builtin{AstName("Stage.studio"), expr->index};\n'
          '                if (parent->index == "light" &&\n'
          '                    (expr->index == "cluster_stats_fast" || expr->index == "pack_hero_rig" ||\n'
          '                     expr->index == "submit_batch" || expr->index == "submit_hero_rigs_batch"))\n'
          '                    return Builtin{AstName("Stage.light"), expr->index};\n'
          '                if (parent->index == "post" &&\n'
          '                    (expr->index == "drr_stats_fast" || expr->index == "strobe_budget_fast" ||\n'
          '                     expr->index == "submit_batch"))\n'
          '                    return Builtin{AstName("Stage.post"), expr->index};\n'
          '                if (parent->index == "decal" && (expr->index == "spawn_batch" || expr->index == "stats_fast"))\n'
          '                    return Builtin{AstName("Stage.decal"), expr->index};\n'
          '                if (parent->index == "anim" &&\n'
          '                    (expr->index == "anim_stats_fast" || expr->index == "batch_submit" ||\n'
          '                     expr->index == "get_socket_pose_fast" || expr->index == "pack_cmd" ||\n'
          '                     expr->index == "set_facial_weights_buf"))\n'
          '                    return Builtin{AstName("Stage.anim"), expr->index};\n'
          '                if (parent->index == "vfx" &&\n'
          '                    (expr->index == "pack_cmd" || expr->index == "set_ribbon_points_buf" ||\n'
          '                     expr->index == "spawn_batch" || expr->index == "vfx_stats_fast"))\n'
          '                    return Builtin{AstName("Stage.vfx"), expr->index};\n'
          '                if (parent->index == "cinema" &&\n'
          '                    (expr->index == "seek_rational_i64" || expr->index == "shot_info_fast" ||\n'
          '                     expr->index == "submit_track_batch"))\n'
          '                    return Builtin{AstName("Stage.cinema"), expr->index};\n'
          "            }\n"
          "            return Builtin();\n"
          "        }",
        1,
    )

    anchor_id = '    if (builtin.object == "math")'
    if anchor_id not in code:
        raise RuntimeError("unexpected Builtins.cpp getBuiltinFunctionId layout")
    code = code.replace(
        anchor_id,
        '    if (builtin.object == "Actor" && (builtin.method == "hp" || builtin.method == "health"))\n'
        "        return LBF_SAPPHIRE_ACTOR_HP;\n"
        '    if (builtin.object == "World" && builtin.method == "calendar_fast")\n'
        "        return LBF_SAPPHIRE_WORLD_CAL_FAST;\n"
        '    if (builtin.object == "KernelMath")\n'
        "    {\n"
        '        if (builtin.method == "noise_grad2_q16")\n'
        "            return LBF_SAPPHIRE_NOISE_SCALAR;\n"
        '        if (builtin.method == "noise_curl3_buf" || builtin.method == "noise_fill_tile_buf")\n'
        "            return LBF_SAPPHIRE_NOISE_BATCH;\n"
        "    }\n"
        '    if (builtin.object == "Craft" && builtin.method == "wfc_result_buf")\n'
        "        return LBF_SAPPHIRE_PCG_WFC_FAST;\n"
        '    if (builtin.object == "Social")\n'
        "    {\n"
        '        if (builtin.method == "read_citizens_batch")\n'
        "            return LBF_SAPPHIRE_SOCIAL_READ_CITIZENS;\n"
        '        if (builtin.method == "read_edges_batch")\n'
        "            return LBF_SAPPHIRE_SOCIAL_READ_EDGES;\n"
        '        if (builtin.method == "submit_batch")\n'
        "            return LBF_SAPPHIRE_SOCIAL_SUBMIT_BATCH;\n"
        "    }\n"
        '    if (builtin.object == "Economy")\n'
        "    {\n"
        '        if (builtin.method == "read_markets_batch")\n'
        "            return LBF_SAPPHIRE_ECON_READ_MARKETS;\n"
        '        if (builtin.method == "submit_orders_batch")\n'
        "            return LBF_SAPPHIRE_ECON_SUBMIT_ORDERS;\n"
        "    }\n"
        '    if (builtin.object == "Politics")\n'
        "    {\n"
        '        if (builtin.method == "read_polities_batch")\n'
        "            return LBF_SAPPHIRE_POLITY_READ_BATCH;\n"
        '        if (builtin.method == "submit_batch")\n'
        "            return LBF_SAPPHIRE_POLITY_SUBMIT_BATCH;\n"
        "    }\n"
        '    if (builtin.object == "Living")\n'
        "    {\n"
        '        if (builtin.method == "read_habitats_batch")\n'
        "            return LBF_SAPPHIRE_LIVING_READ_BATCH;\n"
        '        if (builtin.method == "submit_batch")\n'
        "            return LBF_SAPPHIRE_LIVING_SUBMIT_BATCH;\n"
        "    }\n"
        '    if (builtin.object == "Fields" && builtin.method == "sample_batch")\n'
        "        return LBF_SAPPHIRE_FIELDS_SAMPLE_BATCH;\n"
        '    if (builtin.object == "Query" && builtin.method == "batch_citizens_in_district")\n'
        "        return LBF_SAPPHIRE_QUERY_WORLD_BATCH;\n"
        '    if (builtin.object == "Jobs" && builtin.method == "dispatch_living_batch")\n'
        "        return LBF_SAPPHIRE_LW_KERNEL_DISPATCH;\n"
        '    if (builtin.object == "Gate12" && builtin.method == "step_all_tables")\n'
        "        return LBF_SAPPHIRE_LW_KERNEL_DISPATCH;\n"
        '    if (builtin.object == "Stage.sim_read" &&\n'
        '        (builtin.method == "calendar_fast" || builtin.method == "interior_state_fast" ||\n'
        '         builtin.method == "swim_state_fast" || builtin.method == "weather_env_fast"))\n'
        "        return LBF_SAPPHIRE_STAGE_SIM_READ_LW;\n"
        '    if (builtin.object == "Stage.sim_read" && builtin.method == "coop_net_telemetry_fast")\n'
        "        return LBF_SAPPHIRE_STAGE_TELEMETRY_FAST;\n"
        '    if (builtin.object == "Stage.sim_read" && builtin.method == "wfc_result_buf")\n'
        "        return LBF_SAPPHIRE_STAGE_SIM_WFC_READ;\n"
        '    if (builtin.object == "Stage.mesh")\n'
        "    {\n"
        '        if (builtin.method == "pack_vertex_ml16")\n'
        "            return LBF_SAPPHIRE_STAGE_PACK_VTX16;\n"
        '        if (builtin.method == "upload_dynamic_mesh")\n'
        "            return LBF_SAPPHIRE_STAGE_DYN_MESH;\n"
        '        if (builtin.method == "submit_batch" || builtin.method == "submit_instances_buf" ||\n'
        '            builtin.method == "pack_crowd_instance" || builtin.method == "set_impostor_crowd_buf" ||\n'
        '            builtin.method == "submit_swarm_buf")\n'
        "            return LBF_SAPPHIRE_STAGE_RENDER_BATCH;\n"
        "    }\n"
        '    if (builtin.object == "Stage.render")\n'
        "    {\n"
        '        if (builtin.method == "upload_texture_rect")\n'
        "            return LBF_SAPPHIRE_STAGE_DYN_TEX;\n"
        '        if (builtin.method == "dispatch_compute")\n'
        "            return LBF_SAPPHIRE_STAGE_COMPUTE_PASS;\n"
        '        if (builtin.method == "caps_fast" || builtin.method == "pack_interact_splat" ||\n'
        '            builtin.method == "submit_interact_splats_batch")\n'
        "            return LBF_SAPPHIRE_V58_STAGE_P2_BATCH;\n"
        "    }\n"
        '    if (builtin.object == "Stage.material")\n'
        "    {\n"
        '        if (builtin.method == "set_texture_override")\n'
        "            return LBF_SAPPHIRE_STAGE_MAT_TEX_OVR;\n"
        '        if (builtin.method == "set_batch" || builtin.method == "pack_param_cmd")\n'
        "            return LBF_SAPPHIRE_STAGE_RENDER_BATCH;\n"
        "    }\n"
        '    if (builtin.object == "Stage.map" && (builtin.method == "submit_pins_batch" || builtin.method == "draw_living_batch"))\n'
        "        return LBF_SAPPHIRE_STAGE_MAP_BATCH;\n"
        '    if (builtin.object == "Coop" && builtin.method == "read_peers_batch")\n'
        "        return LBF_SAPPHIRE_COOP_FAST;\n"
        '    if (builtin.object == "Save" && builtin.method == "snapshot_meta_fast")\n'
        "        return LBF_SAPPHIRE_SAVE_FAST;\n"
        '    if (builtin.object == "LiveOps" && builtin.method == "content_revision_fast")\n'
        "        return LBF_SAPPHIRE_LIVEOPS_FAST;\n"
        '    if (builtin.object == "Stage.ui" && builtin.method == "submit_spring_batch")\n'
        "        return LBF_SAPPHIRE_STAGE_UI_BATCH;\n"
        '    if (builtin.object == "Stage.ui" && builtin.method == "hud_layout_fast")\n'
        "        return LBF_SAPPHIRE_STAGE_UI_READ;\n"
        '    if (builtin.object == "Stage.audio" && builtin.method == "submit_batch")\n'
        "        return LBF_SAPPHIRE_STAGE_AUDIO_BATCH;\n"
        '    if (builtin.object == "Stage.audio" && builtin.method == "beat_info_fast")\n'
        "        return LBF_SAPPHIRE_STAGE_AUDIO_READ;\n"
        '    if (builtin.object == "Stage.loc" && builtin.method == "format_batch_buf")\n'
        "        return LBF_SAPPHIRE_STAGE_LOC_BATCH;\n"
        '    if (builtin.object == "Stage.a11y" && builtin.method == "submit_nodes_batch")\n'
        "        return LBF_SAPPHIRE_STAGE_A11Y_BATCH;\n"
        '    if (builtin.object == "Stage.debug" && builtin.method == "submit_trace_batch")\n'
        "        return LBF_SAPPHIRE_STAGE_DEBUG_BATCH;\n"
        '    if (builtin.object == "Stage.debug" && builtin.method == "draw_batch")\n'
        "        return LBF_SAPPHIRE_STAGE_RENDER_BATCH;\n"
        '    if (builtin.object == "Stage.profiler" && builtin.method == "counter_id")\n'
        "        return LBF_SAPPHIRE_STAGE_PROFILER_FAST;\n"
        '    if (builtin.object == "Stage.studio" && builtin.method == "submit_field_patch_batch")\n'
        "        return LBF_SAPPHIRE_STAGE_STUDIO_BATCH;\n"
        '    if (builtin.object == "World" &&\n'
        '        (builtin.method == "sample_water_fast" || builtin.method == "sample_water_batch" ||\n'
        '         builtin.method == "sample_wind_fast" || builtin.method == "sample_wind_batch" ||\n'
        '         builtin.method == "interior_at_fast" || builtin.method == "sample_biome_shelter_fast"))\n'
        "        return LBF_SAPPHIRE_V58_WORLD_ENV;\n"
        '    if (builtin.object == "Nav" &&\n'
        '        (builtin.method == "find_paths_batch" || builtin.method == "find_path_buf" ||\n'
        '         builtin.method == "reachable" || builtin.method == "reachable_ex" ||\n'
        '         builtin.method == "distance_ex" || builtin.method == "tile_stats_fast" ||\n'
        '         builtin.method == "pack_path_req" || builtin.method == "sample_flow_batch"))\n'
        "        return LBF_SAPPHIRE_V58_NAV_BATCH;\n"
        '    if (builtin.object == "Ai" &&\n'
        '        (builtin.method == "eqs_query_batch" || builtin.method == "eqs_query_buf" ||\n'
        '         builtin.method == "perception_batch" || builtin.method == "query_smart_objects_buf" ||\n'
        '         builtin.method == "light_gem_fast" || builtin.method == "statetree_state_fast"))\n'
        "        return LBF_SAPPHIRE_V58_AI_TACTICAL;\n"
        '    if (builtin.object == "Mounts" &&\n'
        '        (builtin.method == "mount_state_fast" || builtin.method == "flight_state_fast" ||\n'
        '         builtin.method == "anatomy_zone_fast" || builtin.method == "pack_swarm_cmd" ||\n'
        '         builtin.method == "submit_swarm_cmds_batch" || builtin.method == "read_swarms_batch"))\n'
        "        return LBF_SAPPHIRE_V58_MOUNTS_SWARM;\n"
        '    if (builtin.object == "Fields" &&\n'
        '        (builtin.method == "pack_spell_impulse" || builtin.method == "submit_spell_impulses_batch" ||\n'
        '         builtin.method == "carve_sdf_batch"))\n'
        "        return LBF_SAPPHIRE_V58_FIELDS_IMPULSE;\n"
        '    if (builtin.object == "Stage.anim" || builtin.object == "Stage.vfx" || builtin.object == "Stage.cinema")\n'
        "        return LBF_SAPPHIRE_V58_STAGE_P2_BATCH;\n"
        '    if (builtin.object == "Stage.light" || builtin.object == "Stage.post" || builtin.object == "Stage.decal")\n'
        "        return LBF_SAPPHIRE_STAGE_RENDER_BATCH;\n"
        '    if (builtin.object == "Physics")\n'
        "    {\n"
        '        if (builtin.method == "pack_cmd")\n'
        "            return LBF_SAPPHIRE_PHYS_PACK_CMD;\n"
        '        if (builtin.method == "pack_ray")\n'
        "            return LBF_SAPPHIRE_PHYS_PACK_RAY;\n"
        '        if (builtin.method == "unpack_ray_hit")\n'
        "            return LBF_SAPPHIRE_PHYS_UNPACK_RAY_HIT;\n"
        '        if (builtin.method == "raycast_batch")\n'
        "            return LBF_SAPPHIRE_PHYS_RAYCAST_BATCH;\n"
        '        if (builtin.method == "submit_batch")\n'
        "            return LBF_SAPPHIRE_PHYS_SUBMIT_BATCH;\n"
        "    }\n"
        '    if (builtin.object == "Vehicles" && builtin.method == "wheel_contacts")\n'
        "        return LBF_SAPPHIRE_VEH_WHEEL_CONTACTS;\n"
        '    if (builtin.object == "Jobs" && (builtin.method == "enqueue_s2" || builtin.method == "dispatch"))\n'
        "        return LBF_SAPPHIRE_JOBS_DISPATCH;\n"
        '    if (builtin.object == "Struct" &&\n'
        '        (builtin.method == "get_f32" || builtin.method == "set_f32" ||\n'
        '         builtin.method == "read_f32" || builtin.method == "write_f32"))\n'
        "        return LBF_SAPPHIRE_STRUCT_SIM_OP;\n"
        '    if (builtin.object == "Stage.render" && builtin.method == "submit_batch")\n'
        "        return LBF_SAPPHIRE_STAGE_RENDER_BATCH;\n"
        '    if (builtin.object == "Stage.jobs" &&\n'
        '        (builtin.method == "enqueue" || builtin.method == "dispatch" ||\n'
        '         builtin.method == "get_f32" || builtin.method == "set_f32" ||\n'
        '         builtin.method == "struct_read_f32" || builtin.method == "struct_write_f32"))\n'
        "        return LBF_SAPPHIRE_STAGE_RENDER_BATCH;\n\n"
        + anchor_id,
        1,
    )

    anchor_info = "    case LBF_BUFFER_READINTEGER:\n        return {2, 1, BuiltinInfo::Flag_NoneSafe};"
    if anchor_info not in code:
        raise RuntimeError("unexpected Builtins.cpp getBuiltinInfo layout")
    anchor_visit = (
        "        // getBuiltinFunctionId optimistically assumes all select() calls are builtin but actually the second argument must be a vararg\n"
        "        if (bfid == LBF_SELECT_VARARG && !(node->args.size == 2 && node->args.data[1]->is<AstExprVarargs>()))\n"
        "            bfid = -1;"
    )
    if anchor_visit not in code:
        raise RuntimeError("unexpected Builtins.cpp BuiltinVisitor::visit layout")
    code = code.replace(
        anchor_visit,
        anchor_visit
        + "\n\n        // Strictly enforce exact non-multret arity on multiplexed Sapphire v5.4..v5.8 fastcalls\n"
          "        // so get_f32(ref, fid, extra) NEVER matches the 3-arg write fastpath (falls back to C!)\n"
          "        if (bfid == LBF_SAPPHIRE_STRUCT_SIM_OP || bfid == LBF_SAPPHIRE_STAGE_RENDER_BATCH)\n"
          "        {\n"
          "            const bool last_multret = node->args.size > 0 &&\n"
          "                (node->args.data[node->args.size - 1]->is<AstExprCall>() ||\n"
          "                 node->args.data[node->args.size - 1]->is<AstExprVarargs>());\n"
          '            const bool is_get = (builtin.method == "get_f32" || builtin.method == "read_f32" || builtin.method == "struct_read_f32");\n'
          '            const bool is_set = (builtin.method == "set_f32" || builtin.method == "write_f32" || builtin.method == "struct_write_f32");\n'
          '            const bool is_render = (builtin.object == "Stage.render" && builtin.method == "submit_batch");\n'
          '            const bool is_stage_enq = (builtin.object == "Stage.jobs" && (builtin.method == "enqueue" || builtin.method == "dispatch"));\n'
          "            if ((is_get && (node->args.size != 2 || last_multret)) ||\n"
          "                (is_set && (node->args.size != 3 || last_multret)) ||\n"
          "                (is_render && (node->args.size != 2 || last_multret)) ||\n"
          "                (is_stage_enq && (node->args.size != 5 || last_multret)))\n"
          "                bfid = -1;\n"
          "            else if (!is_get && !is_set && !is_render && !is_stage_enq)\n"
          "            {\n"
          "                bool ok = !last_multret;\n"
          '                if (builtin.method == "cluster_stats_fast" || builtin.method == "drr_stats_fast" ||\n'
          '                    builtin.method == "strobe_budget_fast" || builtin.method == "stats_fast")\n'
          "                    ok = ok && (node->args.size == 0);\n"
          '                else if (builtin.method == "submit_batch" || builtin.method == "set_batch" ||\n'
          '                         builtin.method == "spawn_batch" || builtin.method == "draw_batch")\n'
          "                    ok = ok && (node->args.size == 2);\n"
          '                else if (builtin.method == "submit_hero_rigs_batch" || builtin.method == "set_impostor_crowd_buf" ||\n'
          '                         builtin.method == "submit_swarm_buf")\n'
          "                    ok = ok && (node->args.size == 3);\n"
          '                else if (builtin.method == "submit_instances_buf")\n'
          "                    ok = ok && (node->args.size == 3 || node->args.size == 4);\n"
          '                else if (builtin.method == "pack_param_cmd")\n'
          "                    ok = ok && (node->args.size == 6 || node->args.size == 7);\n"
          '                else if (builtin.method == "pack_hero_rig" || builtin.method == "pack_crowd_instance")\n'
          "                    ok = ok && (node->args.size == 8 || node->args.size == 9);\n"
          "                if (!ok)\n"
          "                    bfid = -1;\n"
          "            }\n"
          "        }\n"
          "        if (bfid == LBF_SAPPHIRE_V58_WORLD_ENV || bfid == LBF_SAPPHIRE_V58_NAV_BATCH ||\n"
          "            bfid == LBF_SAPPHIRE_V58_AI_TACTICAL || bfid == LBF_SAPPHIRE_V58_MOUNTS_SWARM ||\n"
          "            bfid == LBF_SAPPHIRE_V58_FIELDS_IMPULSE || bfid == LBF_SAPPHIRE_V58_STAGE_P2_BATCH ||\n"
          "            bfid == LBF_SAPPHIRE_STAGE_SIM_READ_LW)\n"
          "        {\n"
          "            const bool last_multret = node->args.size > 0 &&\n"
          "                (node->args.data[node->args.size - 1]->is<AstExprCall>() ||\n"
          "                 node->args.data[node->args.size - 1]->is<AstExprVarargs>());\n"
          "            bool ok = !last_multret;\n"
          "            if (bfid == LBF_SAPPHIRE_STAGE_SIM_READ_LW)\n"
          "            {\n"
          '                if (builtin.method == "swim_state_fast") ok = ok && (node->args.size == 1);\n'
          "                else ok = ok && (node->args.size == 0);\n"
          "            }\n"
          '            else if (builtin.method == "anim_stats_fast" || builtin.method == "vfx_stats_fast" || builtin.method == "caps_fast")\n'
          "                ok = ok && (node->args.size == 0);\n"
          '            else if (builtin.method == "sample_wind_fast" || builtin.method == "interior_at_fast" ||\n'
          '                     builtin.method == "sample_biome_shelter_fast" || builtin.method == "tile_stats_fast" ||\n'
          '                     builtin.method == "light_gem_fast" || builtin.method == "statetree_state_fast" ||\n'
          '                     builtin.method == "mount_state_fast" || builtin.method == "flight_state_fast" ||\n'
          '                     builtin.method == "shot_info_fast")\n'
          "                ok = ok && (node->args.size == 1);\n"
          '            else if (builtin.method == "sample_water_fast" || builtin.method == "sample_water_batch" ||\n'
          '                     builtin.method == "sample_wind_batch" || builtin.method == "reachable" ||\n'
          '                     builtin.method == "anatomy_zone_fast" || builtin.method == "submit_swarm_cmds_batch" ||\n'
          '                     builtin.method == "submit_spell_impulses_batch" || builtin.method == "carve_sdf_batch" ||\n'
          '                     builtin.method == "batch_submit" || builtin.method == "spawn_batch" ||\n'
          '                     builtin.method == "submit_track_batch" || builtin.method == "submit_interact_splats_batch" ||\n'
          '                     builtin.method == "get_socket_pose_fast")\n'
          "                ok = ok && (node->args.size == 2);\n"
          '            else if (builtin.method == "reachable_ex" || builtin.method == "distance_ex")\n'
          "                ok = ok && (node->args.size == 2 || node->args.size == 3);\n"
          '            else if (builtin.method == "eqs_query_batch" || builtin.method == "perception_batch" ||\n'
          '                     builtin.method == "read_swarms_batch" || builtin.method == "set_facial_weights_buf" ||\n'
          '                     builtin.method == "set_ribbon_points_buf")\n'
          "                ok = ok && (node->args.size == 3);\n"
          '            else if (builtin.method == "find_paths_batch" || builtin.method == "find_path_buf" ||\n'
          '                     builtin.method == "sample_flow_batch" || builtin.method == "eqs_query_buf")\n'
          "                ok = ok && (node->args.size == 4);\n"
          '            else if (builtin.method == "query_smart_objects_buf" || builtin.method == "seek_rational_i64")\n'
          "                ok = ok && (node->args.size == 5);\n"
          '            else if (builtin.method == "pack_path_req")\n'
          "                ok = ok && (node->args.size == 7);\n"
          '            else if (builtin.method == "pack_swarm_cmd")\n'
          "                ok = ok && (node->args.size >= 5 && node->args.size <= 7);\n"
          '            else if (builtin.method == "pack_spell_impulse")\n'
          "                ok = ok && (node->args.size == 9 || node->args.size == 10);\n"
          '            else if (builtin.object == "Stage.anim" && builtin.method == "pack_cmd")\n'
          "                ok = ok && (node->args.size >= 6 && node->args.size <= 8);\n"
          '            else if (builtin.object == "Stage.vfx" && builtin.method == "pack_cmd")\n'
          "                ok = ok && (node->args.size == 8 || node->args.size == 9);\n"
          '            else if (builtin.object == "Stage.render" && builtin.method == "pack_interact_splat")\n'
          "                ok = ok && (node->args.size == 8);\n"
          "            if (!ok)\n"
          "                bfid = -1;\n"
          "        }\n"
          "        if (bfid == LBF_SAPPHIRE_NOISE_SCALAR || bfid == LBF_SAPPHIRE_NOISE_BATCH ||\n"
          "            bfid == LBF_SAPPHIRE_PCG_WFC_FAST || bfid == LBF_SAPPHIRE_STAGE_DYN_MESH ||\n"
          "            bfid == LBF_SAPPHIRE_STAGE_PACK_VTX16 || bfid == LBF_SAPPHIRE_STAGE_DYN_TEX ||\n"
          "            bfid == LBF_SAPPHIRE_STAGE_COMPUTE_PASS || bfid == LBF_SAPPHIRE_STAGE_MAT_TEX_OVR ||\n"
          "            bfid == LBF_SAPPHIRE_STAGE_SIM_WFC_READ)\n"
          "        {\n"
          "            const bool last_multret = node->args.size > 0 &&\n"
          "                (node->args.data[node->args.size - 1]->is<AstExprCall>() ||\n"
          "                 node->args.data[node->args.size - 1]->is<AstExprVarargs>());\n"
          "            bool ok = !last_multret;\n"
          '            if (builtin.method == "noise_fill_tile_buf") ok = ok && (node->args.size == 3);\n'
          '            else if (builtin.method == "noise_curl3_buf") ok = ok && (node->args.size == 5);\n'
          '            else if (builtin.method == "wfc_result_buf") ok = ok && (node->args.size == 3);\n'
          '            else if (builtin.method == "wfc_status_fast") ok = ok && (node->args.size == 1);\n'
          '            else if (builtin.method == "pcg_seed_fast") ok = ok && (node->args.size == 0);\n'
          '            else if (builtin.method == "solve_wfc") ok = ok && (node->args.size == 3 || node->args.size == 4);\n'
          '            else if (builtin.method == "pack_vertex_ml16") ok = ok && (node->args.size == 6);\n'
          '            else if (builtin.method == "upload_dynamic_mesh") ok = ok && (node->args.size == 7);\n'
          '            else if (builtin.method == "submit_dynamic_uploads_batch") ok = ok && (node->args.size == 4);\n'
          '            else if (builtin.method == "extrude_spline_mesh") ok = ok && (node->args.size == 5);\n'
          '            else if (builtin.method == "create_dynamic_mesh") ok = ok && (node->args.size == 2 || node->args.size == 3);\n'
          '            else if (builtin.method == "dynamic_mesh_stats_fast") ok = ok && (node->args.size == 0);\n'
          '            else if (builtin.method == "upload_texture_rect") ok = ok && (node->args.size == 6);\n'
          '            else if (builtin.method == "create_dynamic_texture" || builtin.method == "submit_texture_uploads_batch") ok = ok && (node->args.size == 3);\n'
          '            else if (builtin.method == "generate_texture_mips") ok = ok && (node->args.size == 1);\n'
          '            else if (builtin.method == "dispatch_compute") ok = ok && (node->args.size == 6);\n'
          '            else if (builtin.method == "submit_custom_pass") ok = ok && (node->args.size == 4);\n'
          '            else if (builtin.method == "procgen_gpu_stats_fast") ok = ok && (node->args.size == 0);\n'
          '            else if (builtin.method == "set_texture_override") ok = ok && (node->args.size == 3);\n'
          '            else if (builtin.method == "clear_texture_override") ok = ok && (node->args.size == 2);\n'
          "            if (!ok)\n"
          "                bfid = -1;\n"
          "        }",
        1,
    )
    code = code.replace(
        anchor_info,
        anchor_info
        + "\n\n    case LBF_SAPPHIRE_ACTOR_HP:\n"
          "        return {1, 1, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_WORLD_CAL_FAST:\n"
          "        return {0, 6, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_SOCIAL_READ_CITIZENS:\n"
          "    case LBF_SAPPHIRE_SOCIAL_READ_EDGES:\n"
          "    case LBF_SAPPHIRE_ECON_READ_MARKETS:\n"
          "    case LBF_SAPPHIRE_POLITY_READ_BATCH:\n"
          "    case LBF_SAPPHIRE_LIVING_READ_BATCH:\n"
          "    case LBF_SAPPHIRE_QUERY_WORLD_BATCH:\n"
          "        return {3, 1, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_SOCIAL_SUBMIT_BATCH:\n"
          "    case LBF_SAPPHIRE_ECON_SUBMIT_ORDERS:\n"
          "    case LBF_SAPPHIRE_POLITY_SUBMIT_BATCH:\n"
          "    case LBF_SAPPHIRE_LIVING_SUBMIT_BATCH:\n"
          "    case LBF_SAPPHIRE_FIELDS_SAMPLE_BATCH:\n"
          "    case LBF_SAPPHIRE_STAGE_MAP_BATCH:\n"
          "        return {2, 1, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_LW_KERNEL_DISPATCH:\n"
          "        return {4, 2, BuiltinInfo::Flag_NoneSafe}; // (rows, code): a 1 here would cut f() in a list to one value\n\n"
          "    case LBF_SAPPHIRE_STAGE_SIM_READ_LW:\n"
          "        return {-1, -1};\n\n"
          "    case LBF_SAPPHIRE_COOP_FAST:\n"
          "    case LBF_SAPPHIRE_STAGE_UI_BATCH:\n"
          "    case LBF_SAPPHIRE_STAGE_AUDIO_BATCH:\n"
          "    case LBF_SAPPHIRE_STAGE_A11Y_BATCH:\n"
          "    case LBF_SAPPHIRE_STAGE_DEBUG_BATCH:\n"
          "        return {2, 1, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_STAGE_LOC_BATCH:\n"
          "    case LBF_SAPPHIRE_STAGE_STUDIO_BATCH:\n"
          "        return {3, 1, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_STAGE_PROFILER_FAST:\n"
          "        return {2, 0, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_SAVE_FAST:\n"
          "        return {0, 4, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_LIVEOPS_FAST:\n"
          "        return {0, 3, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_STAGE_UI_READ:\n"
          "        return {1, 6, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_STAGE_AUDIO_READ:\n"
          "    case LBF_SAPPHIRE_STAGE_TELEMETRY_FAST:\n"
          "        return {0, 6, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_PHYS_PACK_CMD:\n"
          "        return {-1, 0};\n\n"
          "    case LBF_SAPPHIRE_VEH_WHEEL_CONTACTS:\n"
          "        return {3, 1, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_JOBS_DISPATCH:\n"
          "        return {-1, 1};\n\n"
          "    case LBF_SAPPHIRE_STRUCT_SIM_OP:\n"
          "        return {-1, 1};\n\n"
          "    case LBF_SAPPHIRE_PHYS_PACK_RAY:\n"
          "        return {-1, 0};\n\n"
          "    case LBF_SAPPHIRE_PHYS_UNPACK_RAY_HIT:\n"
          "        return {2, 6, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_PHYS_RAYCAST_BATCH:\n"
          "        return {3, 1, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_PHYS_SUBMIT_BATCH:\n"
          "        return {2, 1, BuiltinInfo::Flag_NoneSafe};\n\n"
          "    case LBF_SAPPHIRE_STAGE_RENDER_BATCH:\n"
          "        return {-1, -1};\n\n"
          "    case LBF_SAPPHIRE_V58_WORLD_ENV:\n"
          "    case LBF_SAPPHIRE_V58_NAV_BATCH:\n"
          "    case LBF_SAPPHIRE_V58_AI_TACTICAL:\n"
          "    case LBF_SAPPHIRE_V58_MOUNTS_SWARM:\n"
          "    case LBF_SAPPHIRE_V58_FIELDS_IMPULSE:\n"
          "    case LBF_SAPPHIRE_V58_STAGE_P2_BATCH:\n"
          "        return {-1, -1};\n\n"
          "    case LBF_SAPPHIRE_NOISE_SCALAR:\n"
          "    case LBF_SAPPHIRE_PCG_WFC_FAST:\n"
          "    case LBF_SAPPHIRE_STAGE_DYN_MESH:\n"
          "    case LBF_SAPPHIRE_STAGE_DYN_TEX:\n"
          "    case LBF_SAPPHIRE_STAGE_COMPUTE_PASS:\n"
          "        return {-1, -1};\n\n"
          "    case LBF_SAPPHIRE_NOISE_BATCH:\n"
          "    case LBF_SAPPHIRE_STAGE_MAT_TEX_OVR:\n"
          "        return {-1, 1};\n\n"
          "    case LBF_SAPPHIRE_STAGE_PACK_VTX16:\n"
          "        return {-1, 0};\n\n"
          "    case LBF_SAPPHIRE_STAGE_SIM_WFC_READ:\n"
          "        return {3, 1, BuiltinInfo::Flag_NoneSafe};",
        1,
    )
    b_cpp.write_text(code, encoding="utf-8")

    # 3. Compiler/src/Types.cpp (zero -Wswitch warnings)
    t_cpp = work / "Compiler/src/Types.cpp"
    tcode = t_cpp.read_text(encoding="utf-8")
    anchor_t = "            case LBF_INTEGER_TONUMBER:"
    if anchor_t in tcode:
        tcode = tcode.replace(
            anchor_t,
            "            case LBF_SAPPHIRE_ACTOR_HP:\n"
            "            case LBF_SAPPHIRE_SOCIAL_READ_CITIZENS:\n"
            "            case LBF_SAPPHIRE_SOCIAL_READ_EDGES:\n"
            "            case LBF_SAPPHIRE_ECON_READ_MARKETS:\n"
            "            case LBF_SAPPHIRE_POLITY_READ_BATCH:\n"
            "            case LBF_SAPPHIRE_LIVING_READ_BATCH:\n"
            "            case LBF_SAPPHIRE_FIELDS_SAMPLE_BATCH:\n"
            "            case LBF_SAPPHIRE_QUERY_WORLD_BATCH:\n"
            "            case LBF_SAPPHIRE_LW_KERNEL_DISPATCH:\n"
            "            case LBF_SAPPHIRE_COOP_FAST:\n"
            "            case LBF_SAPPHIRE_STAGE_LOC_BATCH:\n"
            "            case LBF_SAPPHIRE_PHYS_RAYCAST_BATCH:\n"
            "            case LBF_SAPPHIRE_VEH_WHEEL_CONTACTS:\n"
            "            case LBF_SAPPHIRE_JOBS_DISPATCH:\n"
            "            case LBF_SAPPHIRE_NOISE_BATCH:\n"
            "            case LBF_SAPPHIRE_STAGE_SIM_WFC_READ:\n"
            "                recordResolvedType(node, &builtinTypes.numberType);\n"
            "                break;\n\n"
            "            case LBF_SAPPHIRE_WORLD_CAL_FAST:\n"
            "            case LBF_SAPPHIRE_SOCIAL_SUBMIT_BATCH:\n"
            "            case LBF_SAPPHIRE_ECON_SUBMIT_ORDERS:\n"
            "            case LBF_SAPPHIRE_POLITY_SUBMIT_BATCH:\n"
            "            case LBF_SAPPHIRE_LIVING_SUBMIT_BATCH:\n"
            "            case LBF_SAPPHIRE_STAGE_SIM_READ_LW:\n"
            "            case LBF_SAPPHIRE_STAGE_MAP_BATCH:\n"
            "            case LBF_SAPPHIRE_SAVE_FAST:\n"
            "            case LBF_SAPPHIRE_LIVEOPS_FAST:\n"
            "            case LBF_SAPPHIRE_STAGE_UI_BATCH:\n"
            "            case LBF_SAPPHIRE_STAGE_UI_READ:\n"
            "            case LBF_SAPPHIRE_STAGE_AUDIO_BATCH:\n"
            "            case LBF_SAPPHIRE_STAGE_AUDIO_READ:\n"
            "            case LBF_SAPPHIRE_STAGE_A11Y_BATCH:\n"
            "            case LBF_SAPPHIRE_STAGE_DEBUG_BATCH:\n"
            "            case LBF_SAPPHIRE_STAGE_PROFILER_FAST:\n"
            "            case LBF_SAPPHIRE_STAGE_STUDIO_BATCH:\n"
            "            case LBF_SAPPHIRE_STAGE_TELEMETRY_FAST:\n"
            "            case LBF_SAPPHIRE_PHYS_PACK_CMD:\n"
            "            case LBF_SAPPHIRE_STRUCT_SIM_OP:\n"
            "            case LBF_SAPPHIRE_PHYS_PACK_RAY:\n"
            "            case LBF_SAPPHIRE_PHYS_UNPACK_RAY_HIT:\n"
            "            case LBF_SAPPHIRE_PHYS_SUBMIT_BATCH:\n"
            "            case LBF_SAPPHIRE_STAGE_RENDER_BATCH:\n"
            "            case LBF_SAPPHIRE_NOISE_SCALAR:\n"
            "            case LBF_SAPPHIRE_PCG_WFC_FAST:\n"
            "            case LBF_SAPPHIRE_STAGE_DYN_MESH:\n"
            "            case LBF_SAPPHIRE_STAGE_PACK_VTX16:\n"
            "            case LBF_SAPPHIRE_STAGE_DYN_TEX:\n"
            "            case LBF_SAPPHIRE_STAGE_COMPUTE_PASS:\n"
            "            case LBF_SAPPHIRE_STAGE_MAT_TEX_OVR:\n"
            "            case LBF_SAPPHIRE_V58_WORLD_ENV:\n"
            "            case LBF_SAPPHIRE_V58_NAV_BATCH:\n"
            "            case LBF_SAPPHIRE_V58_AI_TACTICAL:\n"
            "            case LBF_SAPPHIRE_V58_MOUNTS_SWARM:\n"
            "            case LBF_SAPPHIRE_V58_FIELDS_IMPULSE:\n"
            "            case LBF_SAPPHIRE_V58_STAGE_P2_BATCH:\n"
            "                break;\n\n"
            + anchor_t,
            1,
        )
        t_cpp.write_text(tcode, encoding="utf-8")

    # 4. VM/src/lbuiltins.cpp:
    #    - Replace stock luauF_readfp/writefp (slots 74..77) with canonicalizing SAP002-safe fastcalls
    #    - Add Sapphire v5.3 Sim/Physics/Stage fastcalls (exact 256-entry luauF_table!)
    lb_cpp = work / "VM/src/lbuiltins.cpp"
    code = lb_cpp.read_text(encoding="utf-8")
    anchor_fp = (
        "    luauF_readfp<float>,\n"
        "    luauF_writefp<float>,\n"
        "    luauF_readfp<double>,\n"
        "    luauF_writefp<double>,"
    )
    if anchor_fp not in code:
        raise RuntimeError("unexpected lbuiltins.cpp readfp/writefp layout")
    helper = (
        '#include "lbytecode.h"\n'
        '#include "slab_alloc.hpp"\n'
        "template<typename T>\n"
        "static int luauF_sapphire_readfp_canon(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "#if !defined(LUAU_BIG_ENDIAN)\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        int offset;\n"
        "        luai_num2int(offset, nvalue(args));\n"
        "        if (checkoutofbounds(offset, bufvalue(arg0)->len, sizeof(T)))\n"
        "            return -1;\n"
        "        T val;\n"
        "        memcpy(&val, (char*)bufvalue(arg0)->data + unsigned(offset), sizeof(T));\n"
        "        if constexpr (sizeof(T) == 4)\n"
        "            val = sapphire_v5::canon_f32(val);\n"
        "        else\n"
        "            val = sapphire_v5::canon_f64(val);\n"
        "        setnvalue(res, double(val));\n"
        "        return 1;\n"
        "    }\n"
        "#endif\n"
        "    return -1;\n"
        "}\n"
        "template<typename T>\n"
        "static int luauF_sapphire_writefp_canon(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "#if !defined(LUAU_BIG_ENDIAN)\n"
        "    if (nparams >= 3 && nresults <= 0 && ttisbuffer(arg0) && ttisnumber(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        int offset;\n"
        "        luai_num2int(offset, nvalue(args));\n"
        "        if (checkoutofbounds(offset, bufvalue(arg0)->len, sizeof(T)))\n"
        "            return -1;\n"
        "        T val = T(nvalue(args + 1));\n"
        "        if constexpr (sizeof(T) == 4)\n"
        "            val = sapphire_v5::canon_f32(val);\n"
        "        else\n"
        "            val = sapphire_v5::canon_f64(val);\n"
        "        memcpy((char*)bufvalue(arg0)->data + unsigned(offset), &val, sizeof(T));\n"
        "        return 0;\n"
        "    }\n"
        "#endif\n"
        "    return -1;\n"
        "}\n"
        "static inline uint32_t sapphire_read_host_magic(const void* ud) noexcept\n"
        "{\n"
        "    uint32_t magic = 0;\n"
        "    if (ud)\n"
        "        memcpy(&magic, ud, sizeof(magic));\n"
        "    return magic;\n"
        "}\n"
        "static inline sapphire_v5::PhysicsBatchHost* sapphire_physics_host(lua_State* L) noexcept\n"
        "{\n"
        "    void* ud = L->global->cb.userdata;\n"
        "    return sapphire_read_host_magic(ud) == sapphire_v5::PhysicsBatchHost::kHostMagic\n"
        "        ? static_cast<sapphire_v5::PhysicsBatchHost*>(ud) : nullptr;\n"
        "}\n"
        "static int luauF_sapphire_actor_hp(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 1 && nresults <= 1 && ttisnumber(arg0))\n"
        "    {\n"
        "        auto* fh = sapphire_read_host_magic(L->global->cb.userdata) == sapphire_v5::FastcallHost::kHostMagic\n"
        "            ? static_cast<sapphire_v5::FastcallHost*>(L->global->cb.userdata) : nullptr;\n"
        "        if (fh && sapphire_v5::check_grant_branchless(fh->grant_mask, sapphire_v5::kGrantSimActor))\n"
        "        {\n"
        "            ++fh->fastcall_hits;\n"
        "            int idx = int(nvalue(arg0));\n"
        "            setnvalue(res, double(fh->hp_table[idx & 1023]));\n"
        "            return 1;\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_phys_pack_cmd(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 5 && nresults <= 0 && ttisbuffer(arg0) && ttisnumber(args) && ttisnumber(args + 1) &&\n"
        "        ttislightuserdata(args + 2) && ttisvector(args + 3))\n"
        "    {\n"
        "        auto* ph = sapphire_physics_host(L);\n"
        "        if (ph && sapphire_v5::check_grant_branchless(ph->grant_mask, sapphire_v5::kGrantSimPhysics))\n"
        "        {\n"
        "            int idx = 0;\n"
        "            luai_num2int(idx, nvalue(args));\n"
        "            Buffer* b = bufvalue(arg0);\n"
        "            const int tag = lightuserdatatag(args + 2);\n"
        '            if (idx >= 0 && (size_t(idx) + 1u) * sizeof(sapphire_v5::PhysCmd32) <= b->len && sapphire_v5::is_valid_handle64_tag(tag))\n'
        "            {\n"
        "                sapphire_v5::PhysCmd32 cmd{};\n"
        "                int op = 0;\n"
        "                luai_num2int(op, nvalue(args + 1));\n"
        "                cmd.op = uint16_t(op & 0xFFFF);\n"
        "                cmd.flags = (nparams >= 7 && ttisnumber(args + 5)) ? uint16_t(int(nvalue(args + 5)) & 0xFFFF) : 1u;\n"
        "                cmd.aux_u32 = 0;\n"
        "                cmd.target = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(args + 2)));\n"
        "                const float* v0 = vvalue(args + 3);\n"
        "                cmd.vx = sapphire_v5::canon_f32(v0[0]);\n"
        "                cmd.vy = sapphire_v5::canon_f32(v0[1]);\n"
        "                cmd.vz = sapphire_v5::canon_f32(v0[2]);\n"
        "                cmd.s0 = (nparams >= 6 && ttisnumber(args + 4)) ? sapphire_v5::canon_f32(float(nvalue(args + 4))) : 0.0f;\n"
        "                memcpy((char*)b->data + size_t(idx) * sizeof(sapphire_v5::PhysCmd32), &cmd, sizeof(cmd));\n"
        "                ++ph->fastcall_hits;\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_veh_wheel_contacts(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttislightuserdata(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        auto* ph = sapphire_physics_host(L);\n"
        "        if (ph && sapphire_v5::check_grant_branchless(ph->grant_mask, sapphire_v5::kGrantSimVehicles))\n"
        "        {\n"
        "            const int tag = lightuserdatatag(arg0);\n"
        "            int max_w = 0;\n"
        "            luai_num2int(max_w, nvalue(args + 1));\n"
        "            Buffer* b = bufvalue(args);\n"
        "            if (sapphire_v5::is_valid_handle64_tag(tag) && max_w >= 0 && max_w <= 16 &&\n"
        "                size_t(max_w) * sizeof(sapphire_v5::WheelContact32) <= b->len)\n"
        "            {\n"
        "                const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "                if (ph->body_index(h) == UINT32_MAX || sapphire_v5::handle64_kind(h) != sapphire_v5::KIND_VEHICLE)\n"
        "                    return -1;\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t written = ph->read_wheel_contacts(h, reinterpret_cast<uint8_t*>(b->data), uint32_t(max_w));\n"
        "                if (nresults >= 1)\n"
        "                {\n"
        "                    setnvalue(res, double(written));\n"
        "                    return 1;\n"
        "                }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_phys_pack_ray(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 6 && nresults <= 0 && ttisbuffer(arg0) && ttisnumber(args) && ttisvector(args + 1) &&\n"
        "        ttisvector(args + 2) && ttisnumber(args + 3) && ttislightuserdata(args + 4))\n"
        "    {\n"
        "        auto* ph = sapphire_physics_host(L);\n"
        "        if (ph && sapphire_v5::check_grant_branchless(ph->grant_mask, sapphire_v5::kGrantSimPhysics))\n"
        "        {\n"
        "            int idx = 0;\n"
        "            luai_num2int(idx, nvalue(args));\n"
        "            Buffer* b = bufvalue(arg0);\n"
        '            if (idx >= 0 && (size_t(idx) + 1u) * sizeof(sapphire_v5::RayReq32) <= b->len &&\n'
        "                lightuserdatatag(args + 4) == sapphire_v5::TAG_BITMASK64)\n"
        "            {\n"
        "                const float* o = vvalue(args + 1);\n"
        "                const float* d = vvalue(args + 2);\n"
        "                const float md = float(nvalue(args + 3));\n"
        "                sapphire_v5::RayReq32 req{};\n"
        "                req.ox = sapphire_v5::canon_f32(o[0]);\n"
        "                req.oy = sapphire_v5::canon_f32(o[1]);\n"
        "                req.oz = sapphire_v5::canon_f32(o[2]);\n"
        "                req.dx = sapphire_v5::canon_f32(d[0] * md);\n"
        "                req.dy = sapphire_v5::canon_f32(d[1] * md);\n"
        "                req.dz = sapphire_v5::canon_f32(d[2] * md);\n"
        "                req.layer_mask_u64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(args + 4)));\n"
        "                memcpy((char*)b->data + size_t(idx) * sizeof(sapphire_v5::RayReq32), &req, sizeof(req));\n"
        "                ++ph->fastcall_hits;\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_phys_unpack_ray_hit(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && (nresults == LUA_MULTRET || nresults <= 6) && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        auto* ph = sapphire_physics_host(L);\n"
        "        if (ph && sapphire_v5::check_grant_branchless(ph->grant_mask, sapphire_v5::kGrantSimPhysics))\n"
        "        {\n"
        "            int idx = 0;\n"
        "            luai_num2int(idx, nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        '            if (idx >= 0 && (size_t(idx) + 1u) * sizeof(sapphire_v5::RayHit32) <= b->len)\n'
        "            {\n"
        "                sapphire_v5::RayHit32 hit{};\n"
        "                memcpy(&hit, (const char*)b->data + size_t(idx) * sizeof(sapphire_v5::RayHit32), sizeof(hit));\n"
        "                ++ph->fastcall_hits;\n"
        "                const bool ok = (hit.hit_flags & 1u) != 0 && hit.entity != 0;\n"
        "                const int out_n = (nresults == LUA_MULTRET) ? 6 : nresults;\n"
        "                if (out_n >= 1) { setbvalue(res + 0, ok ? 1 : 0); }\n"
        "                if (out_n >= 2)\n"
        "                {\n"
        "                    if (ok) { setpvalue(res + 1, reinterpret_cast<void*>(static_cast<uintptr_t>(hit.entity)), sapphire_v5::TAG_ENTITY); }\n"
        "                    else { setnilvalue(res + 1); }\n"
        "                }\n"
        "                if (out_n >= 3) { setnvalue(res + 2, sapphire_v5::canon_f64(double(hit.distance_m))); }\n"
        "                if (out_n >= 4) { setvvalue(L, res + 3, sapphire_v5::canon_f32(hit.nx), sapphire_v5::canon_f32(hit.ny), sapphire_v5::canon_f32(hit.nz), 0.0f); }\n"
        "                if (out_n >= 5) { setnvalue(res + 4, double(hit.material_id)); }\n"
        "                if (out_n >= 6) { setnvalue(res + 5, double(hit.hit_flags)); }\n"
        "                return out_n;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_phys_raycast_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        auto* ph = sapphire_physics_host(L);\n"
        "        if (ph && sapphire_v5::check_grant_branchless(ph->grant_mask, sapphire_v5::kGrantSimPhysics))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const Buffer* req_b = bufvalue(arg0);\n"
        "            Buffer* out_b = bufvalue(args);\n"
        "            if (count >= 0 && count <= 1024 &&\n"
        "                size_t(count) * sizeof(sapphire_v5::RayReq32) <= req_b->len &&\n"
        "                size_t(count) * sizeof(sapphire_v5::RayHit32) <= out_b->len)\n"
        "            {\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t traced = ph->raycast_batch_bytes(reinterpret_cast<const uint8_t*>(req_b->data), reinterpret_cast<uint8_t*>(out_b->data), uint32_t(count));\n"
        "                if (nresults >= 1)\n"
        "                {\n"
        "                    setnvalue(res, double(traced));\n"
        "                    return 1;\n"
        "                }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_phys_submit_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        auto* ph = sapphire_physics_host(L);\n"
        "        if (ph && sapphire_v5::check_grant_branchless(ph->grant_mask, sapphire_v5::kGrantSimPhysics))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && count <= 512 && size_t(count) * sizeof(sapphire_v5::PhysCmd32) <= b->len)\n"
        "            {\n"
        "                const uint8_t* raw = reinterpret_cast<const uint8_t*>(b->data);\n"
        "                if (!ph->validate_phys_batch(raw, uint32_t(count)))\n"
        "                    return -1;\n"
        "                ++ph->fastcall_hits;\n"
        "                ph->apply_validated_phys_batch(raw, uint32_t(count));\n"
        "                if (nresults >= 1)\n"
        "                {\n"
        "                    setnilvalue(res);\n"
        "                    return 1;\n"
        "                }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_jobs_dispatch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 6 && nresults <= 1 && ttislightuserdata(arg0) &&\n"
        "        lightuserdatatag(arg0) == sapphire_v5::TAG_KERNEL_HANDLE64 &&\n"
        "        ttisnumber(args) && ttisnumber(args + 1) && ttisnumber(args + 2) &&\n"
        "        ttisnumber(args + 3) && ttisnumber(args + 4) &&\n"
        "        sapphire_read_host_magic(L->global->cb.userdata) == sapphire_v5::SimJobsHost::kHostMagic)\n"
        "    {\n"
        "        auto* jh = static_cast<sapphire_v5::SimJobsHost*>(L->global->cb.userdata);\n"
        "        const uint64_t kh = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "        if (jh && !sapphire_v5::kernel_handle64_is_stage(kh) &&\n"
        "            sapphire_v5::check_grant_branchless(jh->grant_mask, sapphire_v5::kGrantSimFlow))\n"
        "        {\n"
        "            ++jh->fastcall_hits;\n"
        "            const float e = jh->exec_l4_seeker_job(\n"
        "                float(nvalue(args)), float(nvalue(args + 1)), float(nvalue(args + 2)),\n"
        "                float(nvalue(args + 3)), float(nvalue(args + 4)));\n"
        "            if (nresults >= 1)\n"
        "            {\n"
        "                setnvalue(res, sapphire_v5::canon_f64(double(e)));\n"
        "                return 1;\n"
        "            }\n"
        "            return 0;\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_struct_sim_op(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nresults <= 1 && ttislightuserdata(arg0) && lightuserdatatag(arg0) == sapphire_v5::TAG_STRUCT_REF64 &&\n"
        "        sapphire_read_host_magic(L->global->cb.userdata) == sapphire_v5::SimJobsHost::kHostMagic)\n"
        "    {\n"
        "        auto* jh = static_cast<sapphire_v5::SimJobsHost*>(L->global->cb.userdata);\n"
        "        if (jh && sapphire_v5::check_grant_branchless(jh->grant_mask, sapphire_v5::kGrantSimFlow))\n"
        "        {\n"
        "            const uint64_t ref = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "            if (nparams == 2 && ttisnumber(args))\n"
        "            {\n"
        "                int fid = 0;\n"
        "                luai_num2int(fid, nvalue(args));\n"
        "                float out = 0.0f;\n"
        "                if (fid >= 0 && jh->read_field_f32(0u, ref, uint32_t(fid), out))\n"
        "                {\n"
        "                    ++jh->fastcall_hits;\n"
        "                    if (nresults >= 1)\n"
        "                    {\n"
        "                        setnvalue(res, sapphire_v5::canon_f64(double(out)));\n"
        "                        return 1;\n"
        "                    }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "            else if (nparams == 3 && ttisnumber(args) && ttisnumber(args + 1))\n"
        "            {\n"
        "                int fid = 0;\n"
        "                luai_num2int(fid, nvalue(args));\n"
        "                if (fid >= 0 && jh->write_field_f32(0u, ref, uint32_t(fid), float(nvalue(args + 1))))\n"
        "                {\n"
        "                    ++jh->fastcall_hits;\n"
        "                    if (nresults >= 1)\n"
        "                    {\n"
        "                        setnilvalue(res);\n"
        "                        return 1;\n"
        "                    }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "struct SapphireCallTarget\n"
        "{\n"
        "    const TString* ns = nullptr;\n"
        "    const TString* method = nullptr;\n"
        "};\n"
        "static inline bool sapphire_streq(const TString* ts, const char* s, size_t n) noexcept\n"
        "{\n"
        "    return ts && ts->len == n && memcmp(getstr(ts), s, n) == 0;\n"
        "}\n"
        "#define SAP_STREQ(ts, lit) sapphire_streq((ts), (lit), sizeof(lit) - 1)\n"
        "static inline const Instruction* sapphire_find_call_pc(lua_State* L, int expected_bfid, int nparams) noexcept\n"
        "{\n"
        "    if (!L->ci || !L->ci->func || !isLfunction(L->ci->func))\n"
        "        return nullptr;\n"
        "    const Proto* p = clvalue(L->ci->func)->l.p;\n"
        "    const Instruction* pc = L->ci->savedpc;\n"
        "    if (!p || !pc || pc < p->code || pc >= p->code + p->sizecode)\n"
        "        return nullptr;\n"
        "    if ((nparams == 2 || nparams == 3) && pc - 2 >= p->code)\n"
        "    {\n"
        "        const uint32_t insn2 = pc[-2];\n"
        "        const uint32_t op2 = LUAU_INSN_OP(insn2);\n"
        "        if ((op2 == LOP_FASTCALL2 || op2 == LOP_FASTCALL2K || op2 == LOP_FASTCALL3) &&\n"
        "            int(LUAU_INSN_A(insn2)) == expected_bfid)\n"
        "        {\n"
        "            const int skip = int(LUAU_INSN_C(insn2)) - 1;\n"
        "            if (skip >= 2 && pc + skip < p->code + p->sizecode)\n"
        "            {\n"
        "                const uint32_t call_insn = pc[skip];\n"
        "                if (LUAU_INSN_OP(call_insn) == LOP_CALL && int(LUAU_INSN_B(call_insn)) == nparams + 1)\n"
        "                    return pc + skip;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    if (pc - 1 >= p->code)\n"
        "    {\n"
        "        const uint32_t insn1 = pc[-1];\n"
        "        const uint32_t op1 = LUAU_INSN_OP(insn1);\n"
        "        if ((op1 == LOP_FASTCALL || op1 == LOP_FASTCALL1) &&\n"
        "            int(LUAU_INSN_A(insn1)) == expected_bfid)\n"
        "        {\n"
        "            const int skip = int(LUAU_INSN_C(insn1));\n"
        "            if (skip >= 2 && pc + skip < p->code + p->sizecode)\n"
        "            {\n"
        "                const uint32_t call_insn = pc[skip];\n"
        "                if (LUAU_INSN_OP(call_insn) == LOP_CALL)\n"
        "                    return pc + skip;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return nullptr;\n"
        "}\n"
        "static inline bool sapphire_decode_call_target(lua_State* L, int expected_bfid, int nparams, SapphireCallTarget& out, bool allow_2level_local) noexcept\n"
        "{\n"
        "    const Instruction* call_pc = sapphire_find_call_pc(L, expected_bfid, nparams);\n"
        "    if (!call_pc)\n"
        "        return false;\n"
        "    const Proto* p = clvalue(L->ci->func)->l.p;\n"
        "    const Instruction* func_pc = call_pc - 2;\n"
        "    const uint32_t insn = func_pc[0];\n"
        "    const uint32_t op = LUAU_INSN_OP(insn);\n"
        "    if (op == LOP_GETIMPORT)\n"
        "    {\n"
        "        const uint32_t id = func_pc[1];\n"
        "        const uint32_t count = id >> 30;\n"
        "        const int id0 = int(id >> 20) & 1023;\n"
        "        const int id1 = int(id >> 10) & 1023;\n"
        "        const int id2 = int(id) & 1023;\n"
        "        if (count == 2 && id0 < p->sizek && id1 < p->sizek && ttisstring(&p->k[id0]) && ttisstring(&p->k[id1]))\n"
        "        {\n"
        "            out.ns = tsvalue(&p->k[id0]);\n"
        "            out.method = tsvalue(&p->k[id1]);\n"
        "            return true;\n"
        "        }\n"
        "        if (count == 3 && id0 < p->sizek && id1 < p->sizek && id2 < p->sizek &&\n"
        "            ttisstring(&p->k[id0]) && ttisstring(&p->k[id1]) && ttisstring(&p->k[id2]) &&\n"
        '            SAP_STREQ(tsvalue(&p->k[id0]), "Stage"))\n'
        "        {\n"
        "            out.ns = tsvalue(&p->k[id1]);\n"
        "            out.method = tsvalue(&p->k[id2]);\n"
        "            return true;\n"
        "        }\n"
        "    }\n"
        "    else if (allow_2level_local && op == LOP_GETTABLEKS)\n"
        "    {\n"
        "        const int aux = int(func_pc[1]);\n"
        "        if (aux >= 0 && aux < p->sizek && ttisstring(&p->k[aux]))\n"
        "        {\n"
        "            out.ns = nullptr;\n"
        "            out.method = tsvalue(&p->k[aux]);\n"
        "            return true;\n"
        "        }\n"
        "    }\n"
        "    return false;\n"
        "}\n"
        "static inline sapphire_v5::Pillar02BatchHost* sapphire_p2_host(lua_State* L, uint64_t grant) noexcept\n"
        "{\n"
        "    if (sapphire_read_host_magic(L->global->cb.userdata) != sapphire_v5::Pillar02BatchHost::kHostMagic)\n"
        "        return nullptr;\n"
        "    auto* ph = static_cast<sapphire_v5::Pillar02BatchHost*>(L->global->cb.userdata);\n"
        "    return (ph && sapphire_v5::check_grant_branchless(ph->grant_mask, grant)) ? ph : nullptr;\n"
        "}\n"
        "static int luauF_sapphire_p2_slot255(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    SapphireCallTarget tgt{};\n"
        "    if (!sapphire_decode_call_target(L, LBF_SAPPHIRE_STAGE_RENDER_BATCH, nparams, tgt, false) || !tgt.ns || !tgt.method)\n"
        "        return -1;\n"
        '    if (SAP_STREQ(tgt.ns, "light"))\n'
        "    {\n"
        "        auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantStageLight);\n"
        "        if (!ph) return -1;\n"
        '        if (SAP_STREQ(tgt.method, "submit_hero_rigs_batch"))\n'
        "        {\n"
        "            if (nparams == 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "            {\n"
        "                int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "                const Buffer* ab = bufvalue(arg0);\n"
        "                const Buffer* rb = bufvalue(args);\n"
        "                if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                    size_t(count) * sizeof(uint64_t) <= ab->len &&\n"
        "                    size_t(count) * sizeof(sapphire_v5::HeroLightRig16) <= rb->len)\n"
        "                {\n"
        "                    if (!ph->hero_rigs_over_cap(reinterpret_cast<const uint8_t*>(rb->data), uint32_t(count)))\n"
        "                    {\n"
        "                        const char* err = ph->submit_hero_rigs_batch_bytes(\n"
        "                            reinterpret_cast<const uint8_t*>(ab->data), ab->len,\n"
        "                            reinterpret_cast<const uint8_t*>(rb->data), rb->len, uint32_t(count));\n"
        "                        if (!err)\n"
        "                        {\n"
        "                            ++ph->fastcall_hits;\n"
        "                            if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                            return 0;\n"
        "                        }\n"
        "                    }\n"
        "                }\n"
        "            }\n"
        "            return -1;\n"
        "        }\n"
        '        if (SAP_STREQ(tgt.method, "cluster_stats_fast") && nparams == 0 && nresults <= 5)\n'
        "        {\n"
        "            ++ph->fastcall_hits;\n"
        "            const int out_n = (nresults == LUA_MULTRET) ? 5 : nresults;\n"
        "            uint32_t cs[5]{};\n"
        "            ph->lights.cluster_stats(cs);\n"
        "            for (int i = 0; i < out_n; ++i) { setnvalue(res + i, double(cs[i])); }\n"
        "            return out_n;\n"
        "        }\n"
        "    }\n"
        '    else if (SAP_STREQ(tgt.ns, "post"))\n'
        "    {\n"
        "        auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantStagePost);\n"
        "        if (!ph) return -1;\n"
        '        if (SAP_STREQ(tgt.method, "strobe_budget_fast") && nparams == 0 && nresults <= 4)\n'
        "        {\n"
        "            ++ph->fastcall_hits;\n"
        "            const int out_n = (nresults == LUA_MULTRET) ? 4 : nresults;\n"
        "            if (out_n >= 1) setnvalue(res + 0, double(ph->st8.flashes_in_window));\n"
        "            if (out_n >= 2) setnvalue(res + 1, double(ph->st8.max_flashes_per_sec));\n"
        "            if (out_n >= 3) setbvalue(res + 2, ph->st8.strict_latched ? 1 : 0);\n"
        "            if (out_n >= 4) setnvalue(res + 3, 0.0);\n"
        "            return out_n;\n"
        "        }\n"
        '        if (SAP_STREQ(tgt.method, "drr_stats_fast") && nparams == 0 && nresults <= 5)\n'
        "        {\n"
        "            const int out_n = (nresults == LUA_MULTRET) ? 5 : nresults;\n"
        "            if (out_n >= 2 && luaC_needsGC(L))\n"
        "                return -1;\n"
        "            const uint32_t t = ph->active_tier & 3u;\n"
        "            ++ph->fastcall_hits;\n"
        "            if (out_n >= 1) setnvalue(res + 0, t == 0u ? 0.75 : 1.0);\n"
        '            if (out_n >= 2) setsvalue(L, res + 1, luaS_newliteral(L, "auto"));\n'
        "            if (out_n >= 3) setnvalue(res + 2, 0.0);\n"
        "            if (out_n >= 4) setnvalue(res + 3, t == 0u ? 3200.0 : 1800.0);\n"
        "            if (out_n >= 5) setbvalue(res + 4, 0);\n"
        "            return out_n;\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_render_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    const uint32_t magic = sapphire_read_host_magic(L->global->cb.userdata);\n"
        "    if (magic == sapphire_v5::StageRenderCmdRing::kHostMagic)\n"
        "    {\n"
        "        SapphireCallTarget tgt{};\n"
        "        if (sapphire_decode_call_target(L, LBF_SAPPHIRE_STAGE_RENDER_BATCH, nparams, tgt, false) &&\n"
        '            tgt.ns && SAP_STREQ(tgt.ns, "render") && tgt.method && SAP_STREQ(tgt.method, "submit_batch") &&\n'
        "            nparams == 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "        {\n"
        "            auto* ring = static_cast<sapphire_v5::StageRenderCmdRing*>(L->global->cb.userdata);\n"
        "            if (ring && sapphire_v5::check_grant_branchless(ring->grant_mask, sapphire_v5::StageRenderCmdRing::kGrantStageRender))\n"
        "            {\n"
        "                int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "                const Buffer* b = bufvalue(arg0);\n"
        "                if (count >= 0 && count <= 1024 && size_t(count) * sizeof(sapphire_v5::RenderCmd16) <= b->len)\n"
        "                {\n"
        "                    if (ring->validate_render_batch(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count), ring->grant_mask) != nullptr)\n"
        "                        return -1;\n"
        "                    ++ring->fastcall_hits;\n"
        "                    ring->drain_render_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count));\n"
        "                    if (nresults >= 1)\n"
        "                    {\n"
        "                        setnilvalue(res);\n"
        "                        return 1;\n"
        "                    }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    else if (magic == sapphire_v5::SimJobsHost::kHostMagic)\n"
        "    {\n"
        "        SapphireCallTarget tgt{};\n"
        "        if (sapphire_decode_call_target(L, LBF_SAPPHIRE_STAGE_RENDER_BATCH, nparams, tgt, false) &&\n"
        '            tgt.ns && SAP_STREQ(tgt.ns, "jobs") && tgt.method && nresults <= 1 && ttislightuserdata(arg0))\n'
        "        {\n"
        "            const int tag = lightuserdatatag(arg0);\n"
        "            auto* jh = static_cast<sapphire_v5::SimJobsHost*>(L->global->cb.userdata);\n"
        "            if (jh && sapphire_v5::check_grant_branchless(jh->grant_mask, sapphire_v5::StageRenderCmdRing::kGrantStageRender))\n"
        "            {\n"
        '                if ((SAP_STREQ(tgt.method, "enqueue") || SAP_STREQ(tgt.method, "dispatch")) &&\n'
        "                    tag == sapphire_v5::TAG_KERNEL_HANDLE64 && nparams == 5 &&\n"
        "                    ttisnumber(args) && ttisnumber(args + 1) && ttisnumber(args + 2) && ttisnumber(args + 3))\n"
        "                {\n"
        "                    const uint64_t kh = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "                    if (sapphire_v5::kernel_handle64_is_stage(kh))\n"
        "                    {\n"
        "                        ++jh->fastcall_hits;\n"
        "                        const uint32_t emitted = jh->exec_l5_flock_job(\n"
        "                            float(nvalue(args)), float(nvalue(args + 1)), float(nvalue(args + 2)), float(nvalue(args + 3)));\n"
        "                        if (nresults >= 1)\n"
        "                        {\n"
        "                            setnvalue(res, double(emitted));\n"
        "                            return 1;\n"
        "                        }\n"
        "                        return 0;\n"
        "                    }\n"
        "                }\n"
        "                else if (tag == sapphire_v5::TAG_STRUCT_REF64)\n"
        "                {\n"
        "                    const uint64_t ref = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        '                    if ((SAP_STREQ(tgt.method, "get_f32") || SAP_STREQ(tgt.method, "struct_read_f32")) &&\n'
        "                        nparams == 2 && ttisnumber(args))\n"
        "                    {\n"
        "                        int fid = 0;\n"
        "                        luai_num2int(fid, nvalue(args));\n"
        "                        float out = 0.0f;\n"
        "                        if (fid >= 0 && jh->read_field_f32(1u, ref, uint32_t(fid), out))\n"
        "                        {\n"
        "                            ++jh->fastcall_hits;\n"
        "                            if (nresults >= 1)\n"
        "                            {\n"
        "                                setnvalue(res, sapphire_v5::canon_f64(double(out)));\n"
        "                                return 1;\n"
        "                            }\n"
        "                            return 0;\n"
        "                        }\n"
        "                    }\n"
        '                    else if ((SAP_STREQ(tgt.method, "set_f32") || SAP_STREQ(tgt.method, "struct_write_f32")) &&\n'
        "                             nparams == 3 && ttisnumber(args) && ttisnumber(args + 1))\n"
        "                    {\n"
        "                        int fid = 0;\n"
        "                        luai_num2int(fid, nvalue(args));\n"
        "                        if (fid >= 0 && jh->write_field_f32(1u, ref, uint32_t(fid), float(nvalue(args + 1))))\n"
        "                        {\n"
        "                            ++jh->fastcall_hits;\n"
        "                            if (nresults >= 1)\n"
        "                            {\n"
        "                                setnilvalue(res);\n"
        "                                return 1;\n"
        "                            }\n"
        "                            return 0;\n"
        "                        }\n"
        "                    }\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    else if (magic == sapphire_v5::Pillar02BatchHost::kHostMagic)\n"
        "        return luauF_sapphire_p2_slot255(L, res, arg0, nresults, args, nparams);\n"
        "    return -1;\n"
        "}\n"
        "static inline sapphire_v5::LivingWorldBatchHost* sapphire_lw_host(lua_State* L, uint64_t grant) noexcept\n"
        "{\n"
        "    if (sapphire_read_host_magic(L->global->cb.userdata) != sapphire_v5::LivingWorldBatchHost::kHostMagic)\n"
        "        return nullptr;\n"
        "    auto* lh = static_cast<sapphire_v5::LivingWorldBatchHost*>(L->global->cb.userdata);\n"
        "    return (lh && sapphire_v5::check_grant_branchless(lh->grant_mask, grant)) ? lh : nullptr;\n"
        "}\n"
        "static int luauF_sapphire_world_cal_fast(lua_State* L, StkId res, TValue*, int nresults, StkId, int)\n"
        "{\n"
        "    if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantSimWorld))\n"
        "    {\n"
        "        ++lh->fastcall_hits;\n"
        "        const int out_n = (nresults == LUA_MULTRET) ? 6 : (nresults < 6 ? nresults : 6);\n"
        "        if (out_n >= 1) { setnvalue(res + 0, double(lh->cal_year)); }\n"
        "        if (out_n >= 2) { setnvalue(res + 1, double(lh->cal_day)); }\n"
        "        if (out_n >= 3) { setnvalue(res + 2, double(lh->cal_hour)); }\n"
        "        if (out_n >= 4) { setnvalue(res + 3, double(lh->cal_min)); }\n"
        "        if (out_n >= 5) { setnvalue(res + 4, double(lh->cal_season)); }\n"
        "        if (out_n >= 6) { setnvalue(res + 5, double(lh->cal_tick)); }\n"
        "        return out_n;\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_social_read_citizens(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantSimSocial))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const Buffer* ids_b = bufvalue(arg0);\n"
        "            Buffer* out_b = bufvalue(args);\n"
        "            if (count >= 0 && count <= 1024 && ids_b != out_b && size_t(count) * 8 <= ids_b->len && size_t(count) * sizeof(sapphire_v5::CitizenState48) <= out_b->len)\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                const uint32_t n = lh->read_citizens_batch_bytes(reinterpret_cast<const uint8_t*>(ids_b->data), reinterpret_cast<uint8_t*>(out_b->data), uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_social_read_edges(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttislightuserdata(arg0) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(arg0)) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantSimSocial))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            Buffer* out_b = bufvalue(args);\n"
        "            if (count >= 0 && size_t(count) * sizeof(sapphire_v5::SocialEdge32) <= out_b->len)\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "                const uint32_t n = lh->read_edges_batch_bytes(h, reinterpret_cast<uint8_t*>(out_b->data), uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_lw_submit_cmds_for(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams, uint64_t grant)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, grant))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            const uint32_t ops = sapphire_v5::LivingWorldBatchHost::ops_for_grant(grant);\n"
        "            if (count >= 0 && count <= 512 && size_t(count) * sizeof(sapphire_v5::LivingCmd32) <= b->len &&\n"
        "                lh->validate_living_cmds_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count), ops))\n"
        "            {\n"
        "                const uint32_t ok = lh->drain_living_cmds_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count), ops);\n"
        "                if (ok == uint32_t(count))\n"
        "                {\n"
        "                    ++lh->fastcall_hits;\n"
        "                    if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_social_submit_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{ return luauF_sapphire_lw_submit_cmds_for(L, res, arg0, nresults, args, nparams, sapphire_v5::kGrantSimSocial); }\n"
        "static int luauF_sapphire_econ_read_markets(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantSimEconomy))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const Buffer* ids_b = bufvalue(arg0);\n"
        "            Buffer* out_b = bufvalue(args);\n"
        "            if (count >= 0 && count <= 1024 && ids_b != out_b && size_t(count) * 4 <= ids_b->len && size_t(count) * sizeof(sapphire_v5::MarketRow32) <= out_b->len)\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                const uint32_t n = lh->read_markets_batch_bytes(reinterpret_cast<const uint8_t*>(ids_b->data), reinterpret_cast<uint8_t*>(out_b->data), uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_econ_submit_orders(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantSimEconomy))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && count <= 512 && size_t(count) * sizeof(sapphire_v5::TradeOrder32) <= b->len &&\n"
        "                lh->trade_orders_error(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count)) == nullptr)\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                (void)lh->drain_trade_orders_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count));\n"
        "                if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_polity_read_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantSimPolitics))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const Buffer* ids_b = bufvalue(arg0);\n"
        "            Buffer* out_b = bufvalue(args);\n"
        "            if (count >= 0 && count <= 1024 && ids_b != out_b && size_t(count) * 8 <= ids_b->len && size_t(count) * sizeof(sapphire_v5::PolityState48) <= out_b->len)\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                const uint32_t n = lh->read_polities_batch_bytes(reinterpret_cast<const uint8_t*>(ids_b->data), reinterpret_cast<uint8_t*>(out_b->data), uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_polity_submit_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{ return luauF_sapphire_lw_submit_cmds_for(L, res, arg0, nresults, args, nparams, sapphire_v5::kGrantSimPolitics); }\n"
        "static int luauF_sapphire_living_read_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantSimLiving))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const Buffer* ids_b = bufvalue(arg0);\n"
        "            Buffer* out_b = bufvalue(args);\n"
        "            if (count >= 0 && count <= 1024 && ids_b != out_b && size_t(count) * 8 <= ids_b->len && size_t(count) * sizeof(sapphire_v5::HabitatRow32) <= out_b->len)\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                const uint32_t n = lh->read_habitats_batch_bytes(reinterpret_cast<const uint8_t*>(ids_b->data), reinterpret_cast<uint8_t*>(out_b->data), uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_living_submit_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{ return luauF_sapphire_lw_submit_cmds_for(L, res, arg0, nresults, args, nparams, sapphire_v5::kGrantSimLiving); }\n"
        "static int luauF_sapphire_fields_sample_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantSimFields))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            Buffer* out_b = bufvalue(arg0);\n"
        "            if (count >= 0 && count <= 1024 && size_t(count) * sizeof(sapphire_v5::FieldSample32) <= out_b->len &&\n"
        "                sapphire_v5::LivingWorldBatchHost::field_samples_ok(reinterpret_cast<const uint8_t*>(out_b->data), uint32_t(count)))\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                const uint32_t n = lh->sample_fields_batch_bytes(reinterpret_cast<uint8_t*>(out_b->data), uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_query_world_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttislightuserdata(arg0) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(arg0)) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantSimQuery))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            Buffer* out_b = bufvalue(args);\n"
        "            if (count >= 0 && size_t(count) * sizeof(sapphire_v5::CitizenState48) <= out_b->len)\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                const uint64_t h = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "                const uint32_t n = lh->read_citizens_in_district_bytes(h, reinterpret_cast<uint8_t*>(out_b->data), uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_lw_kernel_dispatch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    // Only the private Gate12 import receives the six-table benchmark operation.\n"
        "    if (nparams == 1 && nresults == 1 && ttisnumber(arg0))\n"
        "    {\n"
        "        SapphireCallTarget tgt{};\n"
        "        const double phase = nvalue(arg0);\n"
        "        if (!sapphire_decode_call_target(L, LBF_SAPPHIRE_LW_KERNEL_DISPATCH, nparams, tgt, false) ||\n"
        '            !SAP_STREQ(tgt.ns, "Gate12") || !SAP_STREQ(tgt.method, "step_all_tables") ||\n'
        "            !(phase >= 0 && phase <= 255 && phase == int(phase))) return -1;\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantAll))\n"
        "        {\n"
        "            ++lh->fastcall_hits;\n"
        "            setnvalue(res, double(lh->benchmark_step_all_tables(int32_t(phase))));\n"
        "            return 1;\n"
        "        }\n"
        "        return -1;\n"
        "    }\n"
        "    if (nparams >= 4 && nresults <= 2 && ttislightuserdata(arg0) &&\n"
        "        lightuserdatatag(arg0) == sapphire_v5::TAG_KERNEL_HANDLE64 &&\n"
        "        ttisbuffer(args) && ttisbuffer(args + 1) && ttisnumber(args + 2))\n"
        "    {\n"
        "        SapphireCallTarget tgt{};\n"
        "        if (!sapphire_decode_call_target(L, LBF_SAPPHIRE_LW_KERNEL_DISPATCH, nparams, tgt, false) ||\n"
        '            !SAP_STREQ(tgt.ns, "Jobs") || !SAP_STREQ(tgt.method, "dispatch_living_batch")) return -1;\n'
        "        // A refused call declines before any write; the C function then returns (0, code).\n"
        "        const double max_cmds = nvalue(args + 2);\n"
        "        if (!sapphire_v5::LivingWorldBatchHost::living_dispatch_ok(bufvalue(args)->len, bufvalue(args + 1)->len, max_cmds))\n"
        "            return -1;\n"
        "        const uint64_t kh = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "        if (!sapphire_v5::kernel_handle64_is_stage(kh))\n"
        "        {\n"
        "            if (auto* lh = sapphire_lw_host(L, sapphire_v5::LivingWorldBatchHost::kDistrictGrants))\n"
        "            {\n"
        "                const Buffer* ubuf = bufvalue(args);\n"
        "                Buffer* obuf = bufvalue(args + 1);\n"
        "                const auto rows = lh->district_commands(kh, reinterpret_cast<const uint8_t*>(ubuf->data), ubuf->len,\n"
        "                    reinterpret_cast<uint8_t*>(obuf->data), obuf->len, max_cmds);\n"
        "                if (rows.error) return -1;\n"
        "                ++lh->fastcall_hits;\n"
        "                const int out_n = (nresults == LUA_MULTRET) ? 2 : nresults;\n"
        "                if (out_n >= 1) { setnvalue(res + 0, double(rows.rows)); }\n"
        "                if (out_n >= 2) { setnilvalue(res + 1); }\n"
        "                return out_n;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_sim_read_lw(lua_State* L, StkId res, TValue* arg0, int nresults, StkId, int nparams)\n"
        "{\n"
        "    SapphireCallTarget tgt{};\n"
        "    if (!sapphire_decode_call_target(L, LBF_SAPPHIRE_STAGE_SIM_READ_LW, nparams, tgt, true) || !tgt.method)\n"
        "        return -1;\n"
        '    if (tgt.ns && !SAP_STREQ(tgt.ns, "sim_read"))\n'
        "        return -1;\n"
        '    if (SAP_STREQ(tgt.method, "calendar_fast"))\n'
        "    {\n"
        "        if (nparams == 0 && nresults <= 6)\n"
        "        {\n"
        "            if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantStageSimRead))\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                const int out_n = (nresults == LUA_MULTRET) ? 6 : nresults;\n"
        "                if (out_n >= 1) { setnvalue(res + 0, double(lh->cal_year)); }\n"
        "                if (out_n >= 2) { setnvalue(res + 1, double(lh->cal_day)); }\n"
        "                if (out_n >= 3) { setnvalue(res + 2, double(lh->cal_hour)); }\n"
        "                if (out_n >= 4) { setnvalue(res + 3, double(lh->cal_min)); }\n"
        "                if (out_n >= 5) { setnvalue(res + 4, double(lh->cal_season)); }\n"
        "                if (out_n >= 6) { setnvalue(res + 5, double(lh->cal_tick)); }\n"
        "                return out_n;\n"
        "            }\n"
        "        }\n"
        "        return -1;\n"
        "    }\n"
        "    auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantStageSimRead);\n"
        "    if (!ph)\n"
        "        return -1;\n"
        '    if (SAP_STREQ(tgt.method, "interior_state_fast"))\n'
        "    {\n"
        "        if (nparams == 0 && nresults <= 3)\n"
        "        {\n"
        "            const int out_n = (nresults == LUA_MULTRET) ? 3 : nresults;\n"
        "            if (out_n >= 3 && luaC_needsGC(L))\n"
        "                return -1;\n"
        "            ++ph->fastcall_hits;\n"
        "            if (out_n >= 1) { setbvalue(res + 0, 0); }\n"
        "            if (out_n >= 2) { setnvalue(res + 1, 0.0); }\n"
        '            if (out_n >= 3) { setsvalue(L, res + 2, luaS_newliteral(L, "open_sky")); }\n'
        "            return out_n;\n"
        "        }\n"
        "        return -1;\n"
        "    }\n"
        '    if (SAP_STREQ(tgt.method, "swim_state_fast"))\n'
        "    {\n"
        "        if (nparams == 1 && nresults <= 4 && ttislightuserdata(arg0) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(arg0)))\n"
        "        {\n"
        "            ++ph->fastcall_hits;\n"
        "            const int out_n = (nresults == LUA_MULTRET) ? 4 : nresults;\n"
        "            if (out_n >= 1) { setnvalue(res + 0, 0.0); }\n"
        "            if (out_n >= 2) { setnvalue(res + 1, 0.0); }\n"
        "            if (out_n >= 3) { setnvalue(res + 2, 0.0); }\n"
        "            if (out_n >= 4) { setvvalue(L, res + 3, 0.0f, 0.0f, 0.0f, 0.0f); }\n"
        "            return out_n;\n"
        "        }\n"
        "        return -1;\n"
        "    }\n"
        '    if (SAP_STREQ(tgt.method, "weather_env_fast"))\n'
        "    {\n"
        "        if (nparams == 0 && nresults <= 4)\n"
        "        {\n"
        "            const int out_n = (nresults == LUA_MULTRET) ? 4 : nresults;\n"
        "            if ((out_n >= 1 || out_n >= 4) && luaC_needsGC(L))\n"
        "                return -1;\n"
        '            static const char* const kWp[] = {"clear","overcast","rain","storm","blizzard","fog_bank","sandstorm","aurora","mana_storm"};\n'
        "            const char* wp = kWp[ph->weather_preset % 9u];\n"
        "            ++ph->fastcall_hits;\n"
        "            if (out_n >= 1) { setsvalue(L, res + 0, luaS_newlstr(L, wp, strlen(wp))); }\n"
        "            if (out_n >= 2) { setnvalue(res + 1, sapphire_v5::canon_f64(double(ph->weather_intensity))); }\n"
        "            if (out_n >= 3) { setvvalue(L, res + 2, 4.0f, 0.0f, 2.0f, 0.0f); }\n"
        '            if (out_n >= 4) { setsvalue(L, res + 3, luaS_newliteral(L, "open_sky")); }\n'
        "            return out_n;\n"
        "        }\n"
        "        return -1;\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_map_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* lh = sapphire_lw_host(L, sapphire_v5::kGrantStageMap))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && count <= 1024 && size_t(count) * sizeof(sapphire_v5::MapPinCmd32) <= b->len &&\n"
        "                sapphire_v5::LivingWorldBatchHost::map_pins_error(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count)) == nullptr)\n"
        "            {\n"
        "                ++lh->fastcall_hits;\n"
        "                lh->map_pins_count += uint32_t(count);\n"
        "                if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static inline sapphire_v5::Pillar5BatchHost* sapphire_p5_host(lua_State* L, uint64_t grant) noexcept\n"
        "{\n"
        "    if (sapphire_read_host_magic(L->global->cb.userdata) != sapphire_v5::Pillar5BatchHost::kHostMagic)\n"
        "        return nullptr;\n"
        "    auto* ph = static_cast<sapphire_v5::Pillar5BatchHost*>(L->global->cb.userdata);\n"
        "    return (ph && sapphire_v5::check_grant_branchless(ph->grant_mask, grant)) ? ph : nullptr;\n"
        "}\n"
        "static int luauF_sapphire_coop_fast(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantSimCoop))\n"
        "        {\n"
        "            int max_p = 0; luai_num2int(max_p, nvalue(args));\n"
        "            Buffer* b = bufvalue(arg0);\n"
        "            if (max_p >= 0 && size_t(max_p) * sizeof(sapphire_v5::CoopPeerRow32) <= b->len)\n"
        "            {\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t n = ph->read_peers_batch_bytes(reinterpret_cast<uint8_t*>(b->data), uint32_t(max_p));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_save_fast(lua_State* L, StkId res, TValue*, int nresults, StkId, int)\n"
        "{\n"
        "    if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantSimSave))\n"
        "    {\n"
        "        ++ph->fastcall_hits;\n"
        "        const int out_n = (nresults == LUA_MULTRET) ? 4 : (nresults < 4 ? nresults : 4);\n"
        "        if (out_n >= 1) { setnvalue(res + 0, double(ph->checkpoint_gen)); }\n"
        "        if (out_n >= 2) { setnvalue(res + 1, 6.0); }\n"
        "        if (out_n >= 3) { setnvalue(res + 2, 100.0); }\n"
        "        if (out_n >= 4) { setnvalue(res + 3, 4096.0); }\n"
        "        return out_n;\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_liveops_fast(lua_State* L, StkId res, TValue*, int nresults, StkId, int)\n"
        "{\n"
        "    if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantSimSave))\n"
        "    {\n"
        "        ++ph->fastcall_hits;\n"
        "        const int out_n = (nresults == LUA_MULTRET) ? 3 : (nresults < 3 ? nresults : 3);\n"
        "        if (out_n >= 1) { setnvalue(res + 0, 506.0); }\n"
        "        if (out_n >= 2) { setnvalue(res + 1, 1.0); }\n"
        "        if (out_n >= 3) { setnvalue(res + 2, 0.0); }\n"
        "        return out_n;\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_ui_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStageUi))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            const char* err = nullptr;\n"
        "            if (count >= 0 && count <= 1024 && size_t(count) * sizeof(sapphire_v5::UiSpringCmd32) <= b->len &&\n"
        "                ph->validate_ui_springs_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count), err))\n"
        "            {\n"
        "                (void)ph->drain_ui_spring_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count));\n"
        "                ++ph->fastcall_hits;\n"
        "                if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_ui_read(lua_State* L, StkId res, TValue* arg0, int nresults, StkId, int nparams)\n"
        "{\n"
        "    if (nparams >= 1 && ttisnumber(arg0))\n"
        "    {\n"
        "        if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStageUi))\n"
        "        {\n"
        "            int wid = 0; luai_num2int(wid, nvalue(arg0));\n"
        "            const auto& w = ph->ui[uint32_t(wid) & (sapphire_v5::Pillar5BatchHost::kNumUi - 1u)];\n"
        "            ++ph->fastcall_hits;\n"
        "            const int out_n = (nresults == LUA_MULTRET) ? 6 : (nresults < 6 ? nresults : 6);\n"
        "            if (out_n >= 1) { setnvalue(res + 0, double(w.x_q13_2) * 0.25); }\n"
        "            if (out_n >= 2) { setnvalue(res + 1, double(w.y_q13_2) * 0.25); }\n"
        "            if (out_n >= 3) { setnvalue(res + 2, double(w.w_q13_2) * 0.25); }\n"
        "            if (out_n >= 4) { setnvalue(res + 3, double(w.h_q13_2) * 0.25); }\n"
        "            if (out_n >= 5) { setnvalue(res + 4, 1.0); }\n"
        "            if (out_n >= 6) { setnvalue(res + 5, sapphire_v5::canon_f64(double(w.pos))); }\n"
        "            return out_n;\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_audio_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStageAudio))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && count <= 1024 && size_t(count) * sizeof(sapphire_v5::AudioCmd32) <= b->len &&\n"
        "                ph->validate_audio_cmds_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count)))\n"
        "            {\n"
        "                (void)ph->drain_audio_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count));\n"
        "                ++ph->fastcall_hits;\n"
        "                if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_audio_read(lua_State* L, StkId res, TValue*, int nresults, StkId, int)\n"
        "{\n"
        "    if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStageAudio))\n"
        "    {\n"
        "        ++ph->fastcall_hits;\n"
        "        const int out_n = (nresults == LUA_MULTRET) ? 6 : (nresults < 6 ? nresults : 6);\n"
        "        if (out_n >= 1) { setnvalue(res + 0, 120.0); }\n"
        "        if (out_n >= 2) { setnvalue(res + 1, 1.0); }\n"
        "        if (out_n >= 3) { setnvalue(res + 2, 1.0); }\n"
        "        if (out_n >= 4) { setnvalue(res + 3, 0.25); }\n"
        "        if (out_n >= 5) { setnvalue(res + 4, 42.0); }\n"
        "        if (out_n >= 6) { setnvalue(res + 5, 4800.0); }\n"
        "        return out_n;\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_loc_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args) && ttisbuffer(args + 1))\n"
        "    {\n"
        "        if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStageLoc))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            Buffer* req_b = bufvalue(arg0);\n"
        "            Buffer* out_b = bufvalue(args + 1);\n"
        "            if (count >= 0 && count <= 1024 && req_b != out_b && size_t(count) * sizeof(sapphire_v5::LocFormatReq32) <= req_b->len &&\n"
        "                ph->loc_ranges_ok(reinterpret_cast<const uint8_t*>(req_b->data), uint32_t(count), out_b->len))\n"
        "            {\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t w = ph->format_loc_batch_bytes(\n"
        "                    reinterpret_cast<uint8_t*>(req_b->data), uint32_t(count),\n"
        "                    reinterpret_cast<uint8_t*>(out_b->data), out_b->len);\n"
        "                if (nresults >= 1) { setnvalue(res, double(w)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_a11y_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStagePlatform))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            const char* err = nullptr;\n"
        "            if (count >= 0 && count <= 1024 && size_t(count) * sizeof(sapphire_v5::A11yNodeCmd32) <= b->len &&\n"
        "                ph->validate_a11y_nodes_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count), err))\n"
        "            {\n"
        "                (void)ph->drain_a11y_nodes_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count));\n"
        "                ++ph->fastcall_hits;\n"
        "                if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_debug_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStageDebug))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            const char* err = nullptr;\n"
        "            if (ph->is_dev && count >= 0 && count <= 1024 && size_t(count) * sizeof(sapphire_v5::DebugTraceCmd32) <= b->len &&\n"
        "                ph->validate_debug_traces_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count), err))\n"
        "            {\n"
        "                (void)ph->drain_debug_trace_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count));\n"
        "                ++ph->fastcall_hits;\n"
        "                if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_profiler_fast(lua_State* L, StkId, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 2 && nresults <= 0 && ttisnumber(arg0) && ttisnumber(args))\n"
        "    {\n"
        "        if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStageProfiler))\n"
        "        {\n"
        "            if (ph->is_dev)\n"
        "            {\n"
        "                int cid = 0; luai_num2int(cid, nvalue(arg0));\n"
        "                ph->counters[uint32_t(cid) & 15u] = sapphire_v5::canon_f32(float(nvalue(args)));\n"
        "                ++ph->fastcall_hits;\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_studio_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams >= 3 && nresults <= 1 && ttislightuserdata(arg0) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(arg0)) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStageDebug))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const Buffer* b = bufvalue(args);\n"
        "            if (ph->is_dev && count >= 0 && count <= 1024 && size_t(count) * sizeof(sapphire_v5::StudioPatchCmd32) <= b->len)\n"
        "            {\n"
        "                if (ph->drain_studio_patch_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count)) == nullptr)\n"
        "                {\n"
        "                    ++ph->fastcall_hits;\n"
        "                    if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_telemetry_fast(lua_State* L, StkId res, TValue*, int nresults, StkId, int)\n"
        "{\n"
        "    if (auto* ph = sapphire_p5_host(L, sapphire_v5::kGrantStageSimRead))\n"
        "    {\n"
        "        ++ph->fastcall_hits;\n"
        "        const int out_n = (nresults == LUA_MULTRET) ? 6 : (nresults < 6 ? nresults : 6);\n"
        "        if (out_n >= 1) { setnvalue(res + 0, double(ph->local_rtt_ms)); }\n"
        "        if (out_n >= 2) { setnvalue(res + 1, 4.0); }\n"
        "        if (out_n >= 3) { setnvalue(res + 2, double(ph->local_loss_bps)); }\n"
        "        if (out_n >= 4) { setnvalue(res + 3, 0.0); }\n"
        "        if (out_n >= 5) { setnvalue(res + 4, 100.0); }\n"
        "        if (out_n >= 6) { setnvalue(res + 5, double(sapphire_v5::Pillar5BatchHost::kNumPeers)); }\n"
        "        return out_n;\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static inline sapphire_v5::ProcGenBatchHost* sapphire_pg_host(lua_State* L, uint64_t grant) noexcept\n"
        "{\n"
        "    if (sapphire_read_host_magic(L->global->cb.userdata) != sapphire_v5::ProcGenBatchHost::kHostMagic)\n"
        "        return nullptr;\n"
        "    auto* ph = static_cast<sapphire_v5::ProcGenBatchHost*>(L->global->cb.userdata);\n"
        "    return (ph && sapphire_v5::check_grant_branchless(ph->grant_mask, grant)) ? ph : nullptr;\n"
        "}\n"
        "static int luauF_sapphire_noise_scalar(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams == 3 && nresults <= 1 && ttisnumber(arg0) && ttisnumber(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantSimFlow))\n"
        "        {\n"
        "            const uint32_t seed = uint32_t(int64_t(nvalue(arg0)));\n"
        "            int x = 0, y = 0; luai_num2int(x, nvalue(args)); luai_num2int(y, nvalue(args + 1));\n"
        "            ++ph->fastcall_hits;\n"
        "            if (nresults >= 1) { setnvalue(res, double(sapphire_v5::noise_grad2_q16(seed, x, y))); return 1; }\n"
        "            return 0;\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_noise_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams == 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantSimFlow))\n"
        "        {\n"
        "            const Buffer* rb = bufvalue(arg0);\n"
        "            Buffer* ob = bufvalue(args);\n"
        "            int tc = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            if (tc >= 0 && tc <= 64 && size_t(tc) * sizeof(sapphire_v5::NoiseTileReq32) <= rb->len)\n"
        "            {\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t w = sapphire_v5::noise_fill_tile_buf_bytes(\n"
        "                    reinterpret_cast<const uint8_t*>(rb->data), rb->len,\n"
        "                    reinterpret_cast<uint8_t*>(ob->data), ob->len, uint32_t(tc));\n"
        "                if (nresults >= 1) { setnvalue(res, double(w)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    if (nparams == 5 && nresults <= 1 && ttisnumber(arg0) && ttisbuffer(args) && ttisbuffer(args + 1) &&\n"
        "        ttisnumber(args + 2) && ttisnumber(args + 3))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantSimFlow))\n"
        "        {\n"
        "            const uint32_t seed = uint32_t(int64_t(nvalue(arg0)));\n"
        "            const Buffer* ib = bufvalue(args);\n"
        "            Buffer* ob = bufvalue(args + 1);\n"
        "            int cnt = sapphire_v5::whole_i32(nvalue(args + 2)); int fq = 0; luai_num2int(fq, nvalue(args + 3));\n"
        "            if (cnt >= 0 && cnt <= 1024 && size_t(cnt) * 12u <= ib->len && size_t(cnt) * 12u <= ob->len)\n"
        "            {\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t w = sapphire_v5::noise_curl3_buf_bytes(\n"
        "                    seed, reinterpret_cast<const uint8_t*>(ib->data), ib->len,\n"
        "                    reinterpret_cast<uint8_t*>(ob->data), ob->len, uint32_t(cnt), fq);\n"
        "                if (nresults >= 1) { setnvalue(res, double(w)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_pcg_wfc_fast(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams == 3 && nresults <= 1 && ttislightuserdata(arg0) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(arg0)) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantSimCraft))\n"
        "        {\n"
        "            const uint64_t h64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "            Buffer* ob = bufvalue(args);\n"
        "            int max_c = 0; luai_num2int(max_c, nvalue(args + 1));\n"
        "            if (max_c >= 0 && sapphire_v5::handle64_kind(h64) == sapphire_v5::KIND_WFC_SESSION &&\n"
        "                size_t(max_c) * sizeof(sapphire_v5::WfcCellOut16) <= ob->len)\n"
        "            {\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t n = ph->read_wfc_result_buf_bytes(h64, reinterpret_cast<uint8_t*>(ob->data), ob->len, uint32_t(max_c));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_dyn_mesh(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams == 7 && nresults <= 1 && ttislightuserdata(arg0) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(arg0)) && ttisbuffer(args) && ttisnumber(args + 1) &&\n"
        "        ttisbuffer(args + 2) && ttisnumber(args + 3) && ttisvector(args + 4) && ttisvector(args + 5))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantStageMesh))\n"
        "        {\n"
        "            const uint64_t h64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "            const Buffer* vb = bufvalue(args);\n"
        "            const Buffer* ib = bufvalue(args + 2);\n"
        "            int vc = sapphire_v5::whole_i32(nvalue(args + 1)); int ic = sapphire_v5::whole_i32(nvalue(args + 3));\n"
        "            const float* bmin = vvalue(args + 4);\n"
        "            const float* bmax = vvalue(args + 5);\n"
        "            if (vc > 0 && ic >= 0 &&\n"
        "                ph->mesh_upload_error(h64, vb->len, uint32_t(vc), reinterpret_cast<const uint8_t*>(ib->data), ib->len, uint32_t(ic), bmin, bmax) == nullptr)\n"
        "            {\n"
        "                (void)ph->upload_dynamic_mesh_bytes(h64, reinterpret_cast<const uint8_t*>(vb->data), vb->len, uint32_t(vc),\n"
        "                                                    reinterpret_cast<const uint8_t*>(ib->data), ib->len, uint32_t(ic), bmin, bmax);\n"
        "                ++ph->fastcall_hits;\n"
        "                if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_pack_vtx16(lua_State* L, StkId, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams == 6 && nresults <= 0 && ttisbuffer(arg0) && ttisnumber(args) && ttisvector(args + 1) &&\n"
        "        ttisnumber(args + 2) && ttisnumber(args + 3) && ttisnumber(args + 4))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantStageMesh))\n"
        "        {\n"
        "            Buffer* b = bufvalue(arg0);\n"
        "            int idx = 0; luai_num2int(idx, nvalue(args));\n"
        "            if (idx >= 0 && (size_t(idx) + 1u) * sizeof(sapphire_v5::CoreVertexMl16) <= b->len)\n"
        "            {\n"
        "                const float* p = vvalue(args + 1);\n"
        "                const uint16_t oct = static_cast<uint16_t>(uint32_t(int64_t(nvalue(args + 2))) & 0xFFFFu);\n"
        "                const uint32_t uv = uint32_t(int64_t(nvalue(args + 3)));\n"
        "                const uint32_t rgba = uint32_t(int64_t(nvalue(args + 4)));\n"
        "                sapphire_v5::CoreVertexMl16 v{};\n"
        "                sapphire_v5::ProcGenBatchHost::pack_vertex_lane(v, p[0], p[1], p[2], oct, uv, rgba);\n"
        "                memcpy((char*)b->data + size_t(idx) * sizeof(v), &v, sizeof(v));\n"
        "                ++ph->fastcall_hits;\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_dyn_tex(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams == 6 && nresults <= 1 && ttislightuserdata(arg0) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(arg0)) && ttisnumber(args) && ttisnumber(args + 1) &&\n"
        "        ttisnumber(args + 2) && ttisnumber(args + 3) && ttisbuffer(args + 4))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantStageRender))\n"
        "        {\n"
        "            const uint64_t h64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "            const int x = sapphire_v5::whole_i32(nvalue(args)); const int y = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const int w = sapphire_v5::whole_i32(nvalue(args + 2)); const int h = sapphire_v5::whole_i32(nvalue(args + 3));\n"
        "            const Buffer* pb = bufvalue(args + 4);\n"
        "            if (x >= 0 && y >= 0 && w > 0 && h > 0)\n"
        "            {\n"
        "                const uint32_t slot = sapphire_v5::handle64_index(h64);\n"
        "                if (ph->tex_live(h64))\n"
        "                {\n"
        "                    const uint32_t tw = ph->tex_dim_w[slot], th = ph->tex_dim_h[slot];\n"
        "                    const uint32_t bpp = (ph->tex_fmt[slot] == 0u) ? 1u : (ph->tex_fmt[slot] == 1u ? 4u : 8u);\n"
        "                    if (uint32_t(x) <= tw && uint32_t(y) <= th && uint32_t(w) <= tw - uint32_t(x) &&\n"
        "                        uint32_t(h) <= th - uint32_t(y) && uint64_t(w) * uint64_t(h) * uint64_t(bpp) <= pb->len &&\n"
        "                        ph->upload_texture_rect_bytes(h64, uint32_t(x), uint32_t(y), uint32_t(w), uint32_t(h),\n"
        "                                                      reinterpret_cast<const uint8_t*>(pb->data), pb->len) == nullptr)\n"
        "                    {\n"
        "                        ++ph->fastcall_hits;\n"
        "                        if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                        return 0;\n"
        "                    }\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_compute_pass(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams == 6 && nresults <= 1 && ttisstring(arg0) && ttisnumber(args) && ttisnumber(args + 1) &&\n"
        "        ttisnumber(args + 2) && ttisbuffer(args + 3) && ttisbuffer(args + 4))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantStageRender))\n"
        "        {\n"
        "            const TString* ks = tsvalue(arg0);\n"
        "            const int gx = sapphire_v5::whole_i32(nvalue(args)); const int gy = sapphire_v5::whole_i32(nvalue(args + 1)); const int gz = sapphire_v5::whole_i32(nvalue(args + 2));\n"
        "            const Buffer* bb = bufvalue(args + 3);\n"
        "            const Buffer* pb = bufvalue(args + 4);\n"
        "            bool pre_ok = (gx > 0 && gy > 0 && gz > 0 &&\n"
        "                sapphire_v5::ProcGenBatchHost::kCustomSlots[ph->active_tier & 3u] != 0u &&\n"
        "                !sapphire_v5::ProcGenBatchHost::contains_raw_wgsl_token(getstr(ks), ks->len));\n"
        "            pre_ok = pre_ok && sapphire_v5::ProcGenBatchHost::custom_record_error(\n"
        "                reinterpret_cast<const uint8_t*>(bb->data), bb->len, pb->len, true,\n"
        "                uint32_t(gx), uint32_t(gy), uint32_t(gz)) == nullptr;\n"
        "            if (pre_ok &&\n"
        "                ph->dispatch_compute_bytes(getstr(ks), ks->len, uint32_t(gx), uint32_t(gy), uint32_t(gz),\n"
        "                                           reinterpret_cast<const uint8_t*>(bb->data), bb->len,\n"
        "                                           reinterpret_cast<const uint8_t*>(pb->data), pb->len) == nullptr)\n"
        "            {\n"
        "                ++ph->fastcall_hits;\n"
        "                if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_mat_tex_ovr(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams == 3 && nresults <= 1 && ttislightuserdata(arg0) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(arg0)) && ttisnumber(args) && ttislightuserdata(args + 1) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(args + 1)))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantStageMaterial))\n"
        "        {\n"
        "            const uint64_t inst = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "            int slot = 0; luai_num2int(slot, nvalue(args));\n"
        "            const uint64_t tex = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(args + 1)));\n"
        "            if (ph->set_texture_override(inst, slot, tex) == nullptr)\n"
        "            {\n"
        "                ++ph->fastcall_hits;\n"
        "                if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_stage_sim_wfc_read(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    if (nparams == 3 && nresults <= 1 && ttislightuserdata(arg0) && sapphire_v5::is_valid_handle64_tag(lightuserdatatag(arg0)) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "    {\n"
        "        if (auto* ph = sapphire_pg_host(L, sapphire_v5::kGrantStageSimRead))\n"
        "        {\n"
        "            const uint64_t h64 = static_cast<uint64_t>(reinterpret_cast<uintptr_t>(pvalue(arg0)));\n"
        "            Buffer* ob = bufvalue(args);\n"
        "            int max_c = 0; luai_num2int(max_c, nvalue(args + 1));\n"
        "            if (max_c >= 0 && sapphire_v5::handle64_kind(h64) == sapphire_v5::KIND_WFC_SESSION &&\n"
        "                size_t(max_c) * sizeof(sapphire_v5::WfcCellOut16) <= ob->len)\n"
        "            {\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t n = ph->read_wfc_result_buf_bytes(h64, reinterpret_cast<uint8_t*>(ob->data), ob->len, uint32_t(max_c));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_v58_world_env(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    SapphireCallTarget tgt{};\n"
        "    auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantSimWorld);\n"
        "    if (!ph || !sapphire_decode_call_target(L, LBF_SAPPHIRE_V58_WORLD_ENV, nparams, tgt, true) || !tgt.method)\n"
        "        return -1;\n"
        '    const bool is_wind = SAP_STREQ(tgt.method, "sample_wind_batch");\n'
        '    if (is_wind || SAP_STREQ(tgt.method, "sample_water_batch"))\n'
        "    {\n"
        "        if (nparams == 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                size_t(count) * sizeof(sapphire_v5::WaterWindSample32) <= b->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    sapphire_v5::WaterWindSample32 q{};\n"
        "                    memcpy(&q, (const char*)b->data + size_t(i) * sizeof(q), sizeof(q));\n"
        "                    if (!std::isfinite(q.pos_xyz[0]) || !std::isfinite(q.pos_xyz[1]) || !std::isfinite(q.pos_xyz[2]))\n"
        "                        return -1;\n"
        "                }\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t n = ph->sample_water_wind_batch_bytes(reinterpret_cast<uint8_t*>(b->data), b->len, uint32_t(count), is_wind);\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_v58_nav_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    SapphireCallTarget tgt{};\n"
        "    auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantSimNav);\n"
        "    if (!ph || !sapphire_decode_call_target(L, LBF_SAPPHIRE_V58_NAV_BATCH, nparams, tgt, true) || !tgt.method)\n"
        "        return -1;\n"
        '    if (SAP_STREQ(tgt.method, "find_paths_batch"))\n'
        "    {\n"
        "        if (nparams == 4 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisbuffer(args + 1) && ttisnumber(args + 2))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 2));\n"
        "            const Buffer* rb = bufvalue(arg0);\n"
        "            Buffer* pb = bufvalue(args);\n"
        "            Buffer* cb = bufvalue(args + 1);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                rb != pb && rb != cb && pb != cb &&\n"
        "                size_t(count) * sizeof(sapphire_v5::NavPathReq32) <= rb->len &&\n"
        "                size_t(count) * sizeof(sapphire_v5::NavPathPt16) <= pb->len &&\n"
        "                size_t(count) * sizeof(uint16_t) <= cb->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    sapphire_v5::NavPathReq32 rq{};\n"
        "                    memcpy(&rq, (const char*)rb->data + size_t(i) * sizeof(rq), sizeof(rq));\n"
        "                    if (!std::isfinite(rq.from_xyz[0]) || !std::isfinite(rq.from_xyz[1]) || !std::isfinite(rq.from_xyz[2]) ||\n"
        "                        !std::isfinite(rq.to_xyz[0])   || !std::isfinite(rq.to_xyz[1])   || !std::isfinite(rq.to_xyz[2]) ||\n"
        "                        ((rq.radius_f16_flags_u16 >> 16) & 0xC000u) != 0u)\n"
        "                        return -1;\n"
        "                }\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t n = ph->find_paths_batch_bytes(\n"
        "                    reinterpret_cast<const uint8_t*>(rb->data), rb->len,\n"
        "                    reinterpret_cast<uint8_t*>(pb->data), pb->len,\n"
        "                    reinterpret_cast<uint8_t*>(cb->data), cb->len, uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_v58_ai_tactical(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    SapphireCallTarget tgt{};\n"
        "    auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantSimAi);\n"
        "    if (!ph || !sapphire_decode_call_target(L, LBF_SAPPHIRE_V58_AI_TACTICAL, nparams, tgt, true) || !tgt.method)\n"
        "        return -1;\n"
        '    if (SAP_STREQ(tgt.method, "eqs_query_batch"))\n'
        "    {\n"
        "        if (nparams == 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const Buffer* rb = bufvalue(arg0);\n"
        "            Buffer* ob = bufvalue(args);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                size_t(count) * sizeof(sapphire_v5::EqsReq32) <= rb->len &&\n"
        "                size_t(count) * sizeof(sapphire_v5::EqsScorePt16) <= ob->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    sapphire_v5::EqsReq32 rq{};\n"
        "                    memcpy(&rq, (const char*)rb->data + size_t(i) * sizeof(rq), sizeof(rq));\n"
        "                    if (sapphire_v5::is_stage_only_handle64(rq.observer_h64) ||\n"
        "                        !std::isfinite(rq.target_xyz[0]) || !std::isfinite(rq.target_xyz[1]) ||\n"
        "                        !std::isfinite(rq.target_xyz[2]) || !std::isfinite(rq.radius_m) ||\n"
        "                        ((rq.max_hits_u16_flags_u16 >> 16) & 0xC000u) != 0u)\n"
        "                        return -1;\n"
        "                }\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t n = ph->eqs_query_batch_bytes(\n"
        "                    reinterpret_cast<const uint8_t*>(rb->data), rb->len,\n"
        "                    reinterpret_cast<uint8_t*>(ob->data), ob->len, uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        '    else if (SAP_STREQ(tgt.method, "perception_batch"))\n'
        "    {\n"
        "        if (nparams == 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const Buffer* hb = bufvalue(arg0);\n"
        "            Buffer* ob = bufvalue(args);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes && hb != ob &&\n"
        "                size_t(count) * sizeof(uint64_t) <= hb->len &&\n"
        "                size_t(count) * sizeof(sapphire_v5::SensoryReport32) <= ob->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    uint64_t oh = 0;\n"
        "                    memcpy(&oh, (const char*)hb->data + size_t(i) * sizeof(uint64_t), sizeof(oh));\n"
        "                    if (sapphire_v5::is_stage_only_handle64(oh))\n"
        "                        return -1;\n"
        "                }\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t n = ph->perception_batch_bytes(\n"
        "                    reinterpret_cast<const uint8_t*>(hb->data), hb->len,\n"
        "                    reinterpret_cast<uint8_t*>(ob->data), ob->len, uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_v58_mounts_swarm(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    SapphireCallTarget tgt{};\n"
        "    auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantSimMounts);\n"
        "    if (!ph || !sapphire_decode_call_target(L, LBF_SAPPHIRE_V58_MOUNTS_SWARM, nparams, tgt, true) || !tgt.method)\n"
        "        return -1;\n"
        '    if (SAP_STREQ(tgt.method, "submit_swarm_cmds_batch"))\n'
        "    {\n"
        "        if (nparams == 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                size_t(count) * sizeof(sapphire_v5::SwarmCmd32) <= b->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    sapphire_v5::SwarmCmd32 c{};\n"
        "                    memcpy(&c, (const char*)b->data + size_t(i) * sizeof(c), sizeof(c));\n"
        "                    if ((c.speed_flags & 0x8000u) != 0u ||\n"
        "                        sapphire_v5::is_stage_only_handle64(c.swarm_h64) ||\n"
        "                        (c.target_h64 != 0ULL && sapphire_v5::is_stage_only_handle64(c.target_h64)) ||\n"
        "                        sapphire_v5::handle64_kind(c.swarm_h64) != sapphire_v5::KIND_SWARM ||\n"
        "                        c.cmd_kind > sapphire_v5::Pillar02BatchHost::kMaxSwarmCmdKind ||\n"
        "                        !std::isfinite(c.dest_xyz[0]) || !std::isfinite(c.dest_xyz[1]) || !std::isfinite(c.dest_xyz[2]))\n"
        "                        return -1;\n"
        "                }\n"
        "                const char* err = ph->submit_swarm_cmds_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), b->len, uint32_t(count));\n"
        "                if (!err)\n"
        "                {\n"
        "                    ++ph->fastcall_hits;\n"
        "                    if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        '    else if (SAP_STREQ(tgt.method, "read_swarms_batch"))\n'
        "    {\n"
        "        if (nparams == 3 && nresults <= 1 && ttisbuffer(arg0) && ttisbuffer(args) && ttisnumber(args + 1))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args + 1));\n"
        "            const Buffer* hb = bufvalue(arg0);\n"
        "            Buffer* ob = bufvalue(args);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes && hb != ob &&\n"
        "                size_t(count) * sizeof(uint64_t) <= hb->len &&\n"
        "                size_t(count) * sizeof(sapphire_v5::SwarmState32) <= ob->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    uint64_t h = 0;\n"
        "                    memcpy(&h, (const char*)hb->data + size_t(i) * sizeof(h), sizeof(h));\n"
        "                    if (sapphire_v5::is_stage_only_handle64(h))\n"
        "                        return -1;\n"
        "                }\n"
        "                ++ph->fastcall_hits;\n"
        "                const uint32_t n = ph->read_swarms_batch_bytes(\n"
        "                    reinterpret_cast<const uint8_t*>(hb->data), hb->len,\n"
        "                    reinterpret_cast<uint8_t*>(ob->data), ob->len, uint32_t(count));\n"
        "                if (nresults >= 1) { setnvalue(res, double(n)); return 1; }\n"
        "                return 0;\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_v58_fields_impulse(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    SapphireCallTarget tgt{};\n"
        "    auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantSimFields);\n"
        "    if (!ph || !sapphire_decode_call_target(L, LBF_SAPPHIRE_V58_FIELDS_IMPULSE, nparams, tgt, true) || !tgt.method)\n"
        "        return -1;\n"
        '    if (SAP_STREQ(tgt.method, "submit_spell_impulses_batch"))\n'
        "    {\n"
        "        if (nparams == 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            const uint32_t cap = (ph->active_tier <= 1u) ? sapphire_v5::Pillar02BatchHost::kMlImpulseCap : sapphire_v5::Pillar02BatchHost::kDaImpulseCap;\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                ph->impulses_active <= cap && uint32_t(count) <= cap - ph->impulses_active &&\n"
        "                size_t(count) * sizeof(sapphire_v5::SpellImpulseCmd64) <= b->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    sapphire_v5::SpellImpulseCmd64 c{};\n"
        "                    memcpy(&c, (const char*)b->data + size_t(i) * sizeof(c), sizeof(c));\n"
        "                    if (!std::isfinite(c.origin[0]) || !std::isfinite(c.origin[1]) || !std::isfinite(c.origin[2]) ||\n"
        "                        !std::isfinite(c.radius_m) || c.radius_m <= 0.0f ||\n"
        "                        !std::isfinite(c.dir_axis[0]) || !std::isfinite(c.dir_axis[1]) || !std::isfinite(c.dir_axis[2]) ||\n"
        "                        !std::isfinite(c.radial_ns) || !std::isfinite(c.swirl_ns))\n"
        "                        return -1;\n"
        "                }\n"
        "                const char* err = ph->submit_spell_impulses_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), b->len, uint32_t(count));\n"
        "                if (!err)\n"
        "                {\n"
        "                    ++ph->fastcall_hits;\n"
        "                    if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        '    else if (SAP_STREQ(tgt.method, "carve_sdf_batch"))\n'
        "    {\n"
        "        if (nparams == 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args) && ph->confirmed_tick)\n"
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && uint32_t(count) <= 512u &&\n"
        "                !(ph->active_tier == 0u && (ph->sdf_carves_total >= sapphire_v5::Pillar02BatchHost::kMlCarveCap ||\n"
        "                  uint32_t(count) > sapphire_v5::Pillar02BatchHost::kMlCarveCap - ph->sdf_carves_total)) &&\n"
        "                size_t(count) * 16u <= b->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    float v[4]{};\n"
        "                    memcpy(v, (const char*)b->data + size_t(i) * 16u, 16u);\n"
        "                    if (!std::isfinite(v[0]) || !std::isfinite(v[1]) ||\n"
        "                        !std::isfinite(v[2]) || !std::isfinite(v[3]) || v[3] <= 0.0f)\n"
        "                        return -1;\n"
        "                }\n"
        "                const char* err = ph->carve_sdf_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), b->len, uint32_t(count));\n"
        "                if (!err)\n"
        "                {\n"
        "                    ++ph->fastcall_hits;\n"
        "                    if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
        "static int luauF_sapphire_v58_stage_p2_batch(lua_State* L, StkId res, TValue* arg0, int nresults, StkId args, int nparams)\n"
        "{\n"
        "    SapphireCallTarget tgt{};\n"
        "    if (!sapphire_decode_call_target(L, LBF_SAPPHIRE_V58_STAGE_P2_BATCH, nparams, tgt, false) || !tgt.ns || !tgt.method)\n"
        "        return -1;\n"
        '    if (SAP_STREQ(tgt.ns, "anim"))\n'
        "    {\n"
        "        auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantStageAnim);\n"
        "        if (!ph) return -1;\n"
        '        if (SAP_STREQ(tgt.method, "batch_submit") && nparams == 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n'
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                size_t(count) * sizeof(sapphire_v5::AnimCmd32) <= b->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    sapphire_v5::AnimCmd32 c{};\n"
        "                    memcpy(&c, (const char*)b->data + size_t(i) * sizeof(c), sizeof(c));\n"
        "                    if (ph->anim_cmd_error(c) != nullptr)\n"
        "                        return -1;\n"
        "                }\n"
        "                const char* err = ph->submit_anim_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), b->len, uint32_t(count));\n"
        "                if (!err)\n"
        "                {\n"
        "                    ++ph->fastcall_hits;\n"
        "                    if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        '        else if (SAP_STREQ(tgt.method, "anim_stats_fast") && nparams == 0 && nresults <= 4)\n'
        "        {\n"
        "            ++ph->fastcall_hits;\n"
        "            const int out_n = (nresults == LUA_MULTRET) ? 4 : nresults;\n"
        "            if (out_n >= 1) setnvalue(res + 0, double(ph->kLanes));\n"
        "            if (out_n >= 2) setnvalue(res + 1, 128.0);\n"
        "            if (out_n >= 3) setnvalue(res + 2, 256.0);\n"
        "            if (out_n >= 4) setnvalue(res + 3, 42.0);\n"
        "            return out_n;\n"
        "        }\n"
        "    }\n"
        '    else if (SAP_STREQ(tgt.ns, "vfx"))\n'
        "    {\n"
        "        auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantStageVfx);\n"
        "        if (!ph) return -1;\n"
        '        if (SAP_STREQ(tgt.method, "spawn_batch") && nparams == 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n'
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                size_t(count) * sizeof(sapphire_v5::VfxSpawnCmd32) <= b->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    sapphire_v5::VfxSpawnCmd32 c{};\n"
        "                    memcpy(&c, (const char*)b->data + size_t(i) * sizeof(c), sizeof(c));\n"
        "                    const uint8_t f8 = static_cast<uint8_t>((c.rot_oct24_flags8 >> 24) & 0xFFu);\n"
        "                    if (((f8 & 0x80u) != 0u && ph->st8.strict_latched) || (f8 & 0x40u) != 0u ||\n"
        "                        !std::isfinite(c.pos[0]) || !std::isfinite(c.pos[1]) || !std::isfinite(c.pos[2]))\n"
        "                        return -1;\n"
        "                }\n"
        "                const char* err = ph->submit_vfx_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), b->len, uint32_t(count));\n"
        "                if (!err)\n"
        "                {\n"
        "                    ++ph->fastcall_hits;\n"
        "                    if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        '        else if (SAP_STREQ(tgt.method, "vfx_stats_fast") && nparams == 0 && nresults <= 4)\n'
        "        {\n"
        "            ++ph->fastcall_hits;\n"
        "            const int out_n = (nresults == LUA_MULTRET) ? 4 : nresults;\n"
        "            if (out_n >= 1) setnvalue(res + 0, double(ph->vfx_emitters));\n"
        "            if (out_n >= 2) setnvalue(res + 1, double(ph->vfx_particles));\n"
        "            if (out_n >= 3) setnvalue(res + 2, double(ph->vfx_tboc_culled));\n"
        "            if (out_n >= 4) setnvalue(res + 3, double(ph->vfx_sharp_count));\n"
        "            return out_n;\n"
        "        }\n"
        "    }\n"
        '    else if (SAP_STREQ(tgt.ns, "render"))\n'
        "    {\n"
        "        auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantStageRender);\n"
        "        if (!ph) return -1;\n"
        '        if (SAP_STREQ(tgt.method, "submit_interact_splats_batch") && nparams == 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n'
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                size_t(count) * sizeof(sapphire_v5::InteractSplat32) <= b->len)\n"
        "            {\n"
        "                for (int i = 0; i < count; ++i)\n"
        "                {\n"
        "                    sapphire_v5::InteractSplat32 s{};\n"
        "                    memcpy(&s, (const char*)b->data + size_t(i) * sizeof(s), sizeof(s));\n"
        "                    if ((s.channel_flags & 0xC000u) != 0u ||\n"
        "                        !std::isfinite(s.pos_xyz[0]) || !std::isfinite(s.pos_xyz[1]) || !std::isfinite(s.pos_xyz[2]) ||\n"
        "                        !std::isfinite(s.radius_m) || s.radius_m <= 0.0f ||\n"
        "                        !std::isfinite(s.dir_xz[0]) || !std::isfinite(s.dir_xz[1]))\n"
        "                        return -1;\n"
        "                }\n"
        "                const char* err = ph->submit_interact_splats_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), b->len, uint32_t(count));\n"
        "                if (!err)\n"
        "                {\n"
        "                    ++ph->fastcall_hits;\n"
        "                    if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        '    else if (SAP_STREQ(tgt.ns, "cinema"))\n'
        "    {\n"
        "        auto* ph = sapphire_p2_host(L, sapphire_v5::kGrantStageCinema);\n"
        "        if (!ph) return -1;\n"
        '        if (SAP_STREQ(tgt.method, "submit_track_batch") && nparams == 2 && nresults <= 1 && ttisbuffer(arg0) && ttisnumber(args))\n'
        "        {\n"
        "            int count = sapphire_v5::whole_i32(nvalue(args));\n"
        "            const Buffer* b = bufvalue(arg0);\n"
        "            if (count >= 0 && uint32_t(count) <= sapphire_v5::Pillar02BatchHost::kLanes &&\n"
        "                size_t(count) * sizeof(sapphire_v5::CinemaTrackCmd32) <= b->len)\n"
        "            {\n"
        "                if (ph->cinema_cmds_error(reinterpret_cast<const uint8_t*>(b->data), uint32_t(count)) != nullptr)\n"
        "                    return -1;\n"
        "                const char* err = ph->submit_cinema_track_batch_bytes(reinterpret_cast<const uint8_t*>(b->data), b->len, uint32_t(count));\n"
        "                if (!err)\n"
        "                {\n"
        "                    ++ph->fastcall_hits;\n"
        "                    if (nresults >= 1) { setnilvalue(res); return 1; }\n"
        "                    return 0;\n"
        "                }\n"
        "            }\n"
        "        }\n"
        "    }\n"
        "    return -1;\n"
        "}\n"
    )
    anchor_fn = "const luau_FastFunction luauF_table[256] = {"
    if anchor_fn not in code:
        raise RuntimeError("unexpected lbuiltins.cpp luauF_table decl")
    anchor_tail = (
        "    luauF_bufferwritelong,\n\n"
        "// When adding builtins, add them above this line; what follows is 64 \"dummy\" entries with luauF_missing fallback.\n"
        "// This is important so that older versions of the runtime that don't support newer builtins automatically fall back via luauF_missing.\n"
        "// Given the builtin addition velocity this should always provide a larger compatibility window than bytecode versions suggest.\n"
        "#define MISSING8 luauF_missing, luauF_missing, luauF_missing, luauF_missing, luauF_missing, luauF_missing, luauF_missing, luauF_missing\n\n"
        "    MISSING8,\n"
        "    MISSING8,\n"
        "    MISSING8,\n"
        "    MISSING8,\n"
        "    MISSING8,\n"
        "    MISSING8,\n"
        "    MISSING8,\n"
        "    MISSING8,\n\n"
        "#undef MISSING8\n"
        "};"
    )
    if anchor_tail not in code:
        raise RuntimeError("unexpected lbuiltins.cpp luauF_table tail")
    code = code.replace(
        anchor_fp,
        "    luauF_sapphire_readfp_canon<float>,\n"
        "    luauF_sapphire_writefp_canon<float>,\n"
        "    luauF_sapphire_readfp_canon<double>,\n"
        "    luauF_sapphire_writefp_canon<double>,",
        1,
    )
    code = code.replace(anchor_fn, helper + "\n" + anchor_fn, 1)
    # Exact 256-slot table: 133 + 67 (133..199) + 20 (200..219) + 4 (220..223) + 5 (224..228) + 3 (229..231) + 4 (232..235) + 18 (236..253) + 1 (254) + 1 (255) = 256
    pad_133_199 = "    luauF_missing,\n" * 67
    pad_229_231 = "    luauF_missing,\n" * 3
    code = code.replace(
        anchor_tail,
        "    luauF_bufferwritelong,\n"
        + pad_133_199
        + "    luauF_sapphire_actor_hp,\n"
        + "    luauF_sapphire_world_cal_fast,\n"
        + "    luauF_sapphire_social_read_citizens,\n"
        + "    luauF_sapphire_social_read_edges,\n"
        + "    luauF_sapphire_social_submit_batch,\n"
        + "    luauF_sapphire_econ_read_markets,\n"
        + "    luauF_sapphire_econ_submit_orders,\n"
        + "    luauF_sapphire_polity_read_batch,\n"
        + "    luauF_sapphire_polity_submit_batch,\n"
        + "    luauF_sapphire_living_read_batch,\n"
        + "    luauF_sapphire_living_submit_batch,\n"
        + "    luauF_sapphire_fields_sample_batch,\n"
        + "    luauF_sapphire_query_world_batch,\n"
        + "    luauF_sapphire_lw_kernel_dispatch,\n"
        + "    luauF_sapphire_coop_fast,\n"
        + "    luauF_sapphire_save_fast,\n"
        + "    luauF_sapphire_liveops_fast,\n"
        + "    luauF_sapphire_noise_scalar,\n"
        + "    luauF_sapphire_noise_batch,\n"
        + "    luauF_sapphire_pcg_wfc_fast,\n"
        + "    luauF_sapphire_phys_pack_cmd,\n"
        + "    luauF_sapphire_veh_wheel_contacts,\n"
        + "    luauF_sapphire_jobs_dispatch,\n"
        + "    luauF_sapphire_struct_sim_op,\n"
        + "    luauF_sapphire_v58_world_env,\n"
        + "    luauF_sapphire_v58_nav_batch,\n"
        + "    luauF_sapphire_v58_ai_tactical,\n"
        + "    luauF_sapphire_v58_mounts_swarm,\n"
        + "    luauF_sapphire_v58_fields_impulse,\n"
        + pad_229_231
        + "    luauF_sapphire_phys_pack_ray,\n"
        + "    luauF_sapphire_phys_unpack_ray_hit,\n"
        + "    luauF_sapphire_phys_raycast_batch,\n"
        + "    luauF_sapphire_phys_submit_batch,\n"
        + "    luauF_sapphire_stage_sim_read_lw,\n"
        + "    luauF_sapphire_stage_map_batch,\n"
        + "    luauF_sapphire_stage_ui_batch,\n"
        + "    luauF_sapphire_stage_ui_read,\n"
        + "    luauF_sapphire_stage_audio_batch,\n"
        + "    luauF_sapphire_stage_audio_read,\n"
        + "    luauF_sapphire_stage_loc_batch,\n"
        + "    luauF_sapphire_stage_a11y_batch,\n"
        + "    luauF_sapphire_stage_debug_batch,\n"
        + "    luauF_sapphire_stage_profiler_fast,\n"
        + "    luauF_sapphire_stage_studio_batch,\n"
        + "    luauF_sapphire_stage_telemetry_fast,\n"
        + "    luauF_sapphire_stage_dyn_mesh,\n"
        + "    luauF_sapphire_stage_pack_vtx16,\n"
        + "    luauF_sapphire_stage_dyn_tex,\n"
        + "    luauF_sapphire_stage_compute_pass,\n"
        + "    luauF_sapphire_stage_mat_tex_ovr,\n"
        + "    luauF_sapphire_stage_sim_wfc_read,\n"
        + "    luauF_sapphire_v58_stage_p2_batch,\n"
        + "    luauF_sapphire_stage_render_batch,\n"
        + "};",
        1,
    )
    lb_cpp.write_text(code, encoding="utf-8")


def _patch_lstate_fast_simd_reset(lstate_path: Path) -> None:
    """Upgrade floors.patch lua_resetthread in the temp worktree to one return path + SIMD zeroing."""
    code = lstate_path.read_text(encoding="utf-8")
    anchor_inc = '#include "lstate.h"'
    if anchor_inc not in code:
        raise RuntimeError("unexpected Luau lstate.cpp layout")
    code = code.replace(
        anchor_inc,
        f'{anchor_inc}\n#include "slab_alloc.hpp"\n'
        'extern "C" lua_State* g_sapphire_hot_floor_thread;\n'
        'extern "C" int g_sapphire_last_cleared;\n'
        'extern "C" int g_sapphire_force_full_wipe;',
        1,
    )

    old_close = "    // close upvalues before clearing anything\n    luaF_close(L, L->stack);"
    new_close = "    // close upvalues before clearing anything\n    if (L->openupval != nullptr)\n        luaF_close(L, L->stack);"
    if old_close in code:
        code = code.replace(old_close, new_close, 1)

    old_block = """    // Compute sound dirty stack high-water mark including base_ci[0].top before resetting CallInfo/top.
    int clear_end = L->stacksize;
    if (sapphireStackFloor(L, false) > 0)
    {
        int hwm = int(L->top - L->stack);
        if (L->status != LUA_OK && hwm < L->stacksize)
            ++hwm;
        if (L->base_ci->top != nullptr)
        {
            int t0 = int(L->base_ci->top - L->stack);
            if (t0 > hwm)
                hwm = t0;
        }
        for (CallInfo* p = L->base_ci + 1; p < L->base_ci + L->size_ci && p->top != nullptr; ++p)
        {
            int ti = int(p->top - L->stack);
            if (ti > hwm)
                hwm = ti;
            p->top = nullptr;
        }
        if (hwm < 1)
            hwm = 1;
        clear_end = hwm < L->stacksize ? hwm : L->stacksize;
    }"""

    new_block = """    // Dirty reset of a pinned thread. The high-water mark is the highest of L->top, base_ci->top (values
    // pushed and popped in the base frame leave no other trace) and the top of every used CallInfo.
    int clear_end = L->stacksize;
    const bool floor_pinned = (!g_sapphire_force_full_wipe) && ((L == g_sapphire_hot_floor_thread) || (sapphireStackFloor(L, false) > 0));
    if (floor_pinned)
    {
        TValue* const stk = L->stack;
        int hwm = int(L->top - stk);
        if (L->base_ci->top != nullptr)
        {
            const int t0 = int(L->base_ci->top - stk);
            if (t0 > hwm)
                hwm = t0;
        }
        CallInfo* const end = L->base_ci + L->size_ci;
        for (CallInfo* p = L->base_ci + 1; p < end && p->top != nullptr; ++p)
        {
            const int ti = int(p->top - stk);
            if (ti > hwm)
                hwm = ti;
            p->top = nullptr;
        }
        if (__builtin_expect(L->status == LUA_OK && L->ci == L->base_ci && L->finalizers == nullptr, 1))
        {
            if (hwm < 1)
                hwm = 1;
            clear_end = hwm < L->stacksize ? hwm : L->stacksize;
            L->top = L->base;
            sapphire_v5::simd_zero_tvalues(stk, static_cast<size_t>(clear_end));
            g_sapphire_last_cleared = clear_end;
            return;
        }
        if (L->status != LUA_OK && hwm < L->stacksize)
            ++hwm;
        if (hwm < 1)
            hwm = 1;
        clear_end = hwm < L->stacksize ? hwm : L->stacksize;
        CallInfo* ci = L->base_ci;
        ci->p = nullptr;
        ci->func = stk;
        ci->base = stk + 1;
        ci->top = stk + 1 + LUA_MINSTACK;
        L->ci = ci;
        L->status = LUA_OK;
        L->base = stk + 1;
        L->top = stk + 1;
        L->nCcalls = L->baseCcalls = 0;
        L->finalizers = nullptr;
        sapphire_v5::simd_zero_tvalues(stk, static_cast<size_t>(clear_end));
        g_sapphire_last_cleared = clear_end;
        return;
    }"""

    if old_block not in code:
        raise RuntimeError("floors.patch hwm block not found in lstate.cpp")
    code = code.replace(old_block, new_block, 1)

    old_ci_realloc = """    if (L->size_ci != BASIC_CI_SIZE)
        luaD_reallocCI(L, BASIC_CI_SIZE);"""
    new_ci_realloc = """    if (!g_sapphire_force_full_wipe && L->size_ci != BASIC_CI_SIZE)
        luaD_reallocCI(L, BASIC_CI_SIZE);"""
    if old_ci_realloc in code:
        code = code.replace(old_ci_realloc, new_ci_realloc, 1)

    old_clear = """    // clear thread stack
    if (L->stacksize != BASIC_STACK_SIZE + EXTRA_STACK)
        luaD_reallocstack(L, BASIC_STACK_SIZE, 0);
    if (clear_end > L->stacksize)
        clear_end = L->stacksize;
    for (int i = 0; i < clear_end; i++)
        setnilvalue(L->stack + i);
    sapphireOnThreadReset(L, clear_end);"""

    new_clear = """    // stock full-stack reset path (when floor not pinned or full-wipe control active)
    if (!g_sapphire_force_full_wipe && L->stacksize != BASIC_STACK_SIZE + EXTRA_STACK)
        luaD_reallocstack(L, BASIC_STACK_SIZE, 0);
    for (int i = 0; i < L->stacksize; i++)
        setnilvalue(L->stack + i);
    g_sapphire_last_cleared = L->stacksize;"""

    if old_clear not in code:
        raise RuntimeError("floors.patch stack clear block not found in lstate.cpp")
    code = code.replace(old_clear, new_clear, 1)
    lstate_path.write_text(code, encoding="utf-8")


def _build_or_get_cached_binary() -> Path:
    src = luau_source()
    cxx = os.environ.get("CXX", "c++")
    cache = Path(tempfile.gettempdir()) / f"sapphire-luau-{os.getuid()}"
    cache.mkdir(mode=0o700, exist_ok=True)
    info = cache.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or (info.st_mode & 0o077):
        raise RuntimeError(f"expected private build directory at {cache}")

    bench_cpp = HERE / "v5_bench.cpp"
    key = hashlib.sha256(subprocess.check_output([cxx, "--version"]))
    key.update(SOURCE_HASH.encode())
    key.update((HERE / "slab_alloc.hpp").read_bytes())
    key.update((HERE / "floors.patch").read_bytes())
    key.update(bench_cpp.read_bytes())
    key.update(Path(__file__).read_bytes())
    binary = cache / f"v5_bench_v59_{key.hexdigest()[:32]}"

    if binary.exists() and not binary.is_symlink():
        st = binary.lstat()
        if stat.S_ISREG(st.st_mode) and st.st_uid == os.getuid() and not (st.st_mode & 0o022) and (st.st_mode & stat.S_IXUSR):
            return binary

    with tempfile.TemporaryDirectory(dir=cache) as temp:
        work = Path(temp)
        for part in PARTS:
            shutil.copytree(src / part, work / part)
        mem = work / "VM/src/lmem.cpp"
        code = mem.read_text(encoding="utf-8")
        for size in (16, 32):
            old = f"{size} * 1024 - kExternalAllocatorMetaDataReduction"
            if code.count(old) != 1:
                raise ValueError("Luau page constants changed")
            code = code.replace(old, "4096")
        mem.write_text(code, encoding="utf-8")
        subprocess.run(
            ["patch", "-p1", "-i", HERE / "floors.patch"],
            cwd=work,
            check=True,
            stdout=subprocess.DEVNULL,
        )
        _patch_lstate_fast_simd_reset(work / "VM/src/lstate.cpp")
        _patch_luau_v54_builtins(work)

        flags = [
            cxx,
            "-std=c++17",
            "-O3",
            "-DNDEBUG",
            "-ffp-contract=off",
            '-DLUA_API=extern "C"',
            "-DLUAI_MAXCSTACK=1000000",
            "-DLUA_USE_LONGJMP=1",
            "-DLUA_UTAG_LIMIT=16",
            "-DLUA_LUTAG_LIMIT=16",
            "-DLUA_MEMORY_CATEGORIES=16",
            "-DLUA_EXECUTION_CALLBACK_STORAGE=64",
            "-IVM/src",
            f"-I{HERE}",
            *(f"-I{part}/include" for part in PARTS),
        ]

        def compile_unit(source: Path) -> Path:
            obj = work / f"{source.parent.name}-{source.stem}.o"
            subprocess.run([*flags, "-c", str(source), "-o", str(obj)], check=True, cwd=work)
            return obj

        units = sorted(p for part in PARTS for p in (work / part / "src").glob("*.cpp"))
        with ThreadPoolExecutor(max_workers=6) as pool:
            objects = list(pool.map(compile_unit, [*units, bench_cpp]))
        out = work / "v5_bench"
        subprocess.run([cxx, *map(str, objects), "-o", str(out)], check=True, cwd=work)
        out.chmod(0o700)
        out.replace(binary)
    return binary


def run_bench() -> dict:
    binary = _build_or_get_cached_binary()
    out = subprocess.check_output([str(binary)], text=True, timeout=60)
    return label_savings(json.loads(out))


# The savings target of the owner decision O1. It only chooses the printed label.
SAVINGS_TARGET_PCT = 70.0

# The cuts that count for the label: CPU, work (calls into the host) and memory.
CUTS = ("saved_pct", "ffi_saved_pct", "bytes_saved_pct", "ram_saved_pct")

# "m6:" = the call shape that M6 scripts use, "standard:" = the plain library or language way,
# "synthetic:" = a workload or a code path made for this bench.
BASELINES = {
    "slab_vs_malloc": "standard: malloc, same boot and hook",
    "boot_snapshot_restore": "standard: boot in the same slab, same library and hook",
    "dirty_thread_reset": "standard: stock lua_resetthread wipe of all 261 slots",
    "aoe_querybuffer64": "m6: QueryView loop, one call per actor field",
    "pred_vm_v2": "standard: Luau closure over two 64-entry tables",
    "raycast_batch_256": "synthetic: one call per ray against a plane",
    "event_router_steady": "synthetic: scan of all 62 rules; memory: v5.0 fixed table",
    "disclosure_lookup_q4096": "standard: std::unordered_map (not constant time)",
    "fastcall_abi_crossing": "standard: C function call with the same grant check",
    "stage_render_batch_push": "m6: one Stage call per update",
    "physics_batch_push_and_query": "m6: one Physics or Vehicles call per item",
    "sim_jobs_value_structs_and_kernel_dispatch": "m6: one call per seeker or boid field group",
    "living_world_batch_sim_and_query": "synthetic: same updates, different query materialization",
    "ui_audio_debug_coop_batch": "m6: one call per item",
    "procgen_mesh_tex_noise_wfc_batch": "m6: one call per item",
    "pillar02_nav_ai_swarm_env_stage_batch": "m6: one call per lane",
}

EXACT = {
    "slab_vs_malloc": {"v5_os_allocs": 0, "v5_hook_onallocate": 0},
    "boot_snapshot_restore": {"v5_os_allocs": 0, "v5_hook_onallocate": 0},
    "dirty_thread_reset": {"v4_bytes": 4176, "v5_bytes": 336},
    "aoe_querybuffer64": {"v4_ffi": 174, "v5_ffi": 2, "v5_hook_onallocate": 0},
    "pred_vm_v2": {"knell_cmds": 1, "parity_mask": "0x01620070012c01ce"},
    "raycast_batch_256": {"v5_hook_onallocate": 0},
    "event_router_steady": {"rules": 62, "csr_bytes": 2430, "legacy_bytes": 10560},
    "disclosure_lookup_q4096": {"drops": 0, "probes_hit": 12, "probes_miss": 12, "map_bytes": 90120},
    "fastcall_abi_crossing": {"vm_fastcall_hits": 100000},
    "stage_render_batch_push": {
        "v51_ffi": 256, "v52_ffi": 1, "v5_hook_onallocate": 0, "vm_fastcall_hits": 1600,
        "state_digest_equal": True, "strobe_clamped": True, "bad_batch_rejected": True,
    },
    "physics_batch_push_and_query": {
        "v52_ffi": 400, "v53_ffi": 3, "v5_hook_onallocate": 0, "vm_fastcall_hits": 2400,
        "state_digest_equal": True, "canon_fp_ok": True, "grant_denial_ok": True, "bad_input_rejected": True,
    },
    "sim_jobs_value_structs_and_kernel_dispatch": {
        "v53_ffi": 1026, "v54_ffi": 8, "v5_hook_onallocate": 0, "vm_fastcall_hits": 6400,
        "state_digest_equal": True, "dom_isolation_ok": True, "st8_clamped": True, "grant_denial_ok": True,
    },
    "living_world_batch_sim_and_query": {
        "v54_ffi": 896, "v55_ffi": 7, "v5_hook_onallocate": 0, "vm_fastcall_hits": 5600,
        "state_digest": "0x73bfbc82c686eef6", "district_digest": "0x835518c5660dbfa5",
        "state_digest_equal": True, "rows_match_ids": True, "short_buffer_rejected": True, "zero_max_cmds_rejected": True,
        "so6_batch_rejected": True,
        "disclosure_isolated": True, "grant_denial_ok": True, "barrier_enforced": True,
    },
    "ui_audio_debug_coop_batch": {
        "v55_ffi": 400, "v56_ffi": 6, "v5_hook_onallocate": 0, "vm_fastcall_hits": 4800,
        "state_digest_equal": True, "a11y_st8_and_consent_enforced": True, "is_dev_studio_stripped": True,
        "grant_and_g2_isolation_ok": True, "coop_save_barrier_enforced": True,
    },
    "procgen_mesh_tex_noise_wfc_batch": {
        "v56_ffi": 512, "v57_ffi": 6, "v5_hook_onallocate": 0, "vm_fastcall_hits": 4800,
        "state_digest_equal": True, "sap024_runtime_wgsl_rejected": True,
        "mobile_compute_fallback_enforced": True, "dynamic_pool_bounds_enforced": True,
        "l5_to_l4_readback_blocked": True, "texture_override_checked": True,
    },
    "pillar02_nav_ai_swarm_env_stage_batch": {
        "v57_ffi": 576, "v58_ffi": 9, "v5_hook_onallocate": 0, "os_allocs": 0,
        "state_digest_equal": True, "g2_water_wind_canon_fp_enforced": True,
        "g8_stage_to_sim_isolation_enforced": True, "sap005_branchless_grant_denial_enforced": True,
        "st8_strobe_ratchet_and_so6_mount_enforced": True,
    },
}
PER_FRAME_HITS = {"pillar02_nav_ai_swarm_env_stage_batch": 9}


def _require(cond: bool, msg: str) -> None:
    if not cond:
        raise AssertionError(msg)


def label_savings(data: dict) -> dict:
    """Name the baseline of each gate and put one label on its savings. A label never fails a run.

    The label is "no fair baseline" for a synthetic or uncached baseline. Otherwise the smallest cut that the
    gate reports decides it.
    """
    for gate, baseline in BASELINES.items():
        row = data[gate]
        row["baseline"] = baseline
        if gate == "living_world_batch_sim_and_query":
            row["district_baseline"] = "standard: Social.read_citizens_batch plus Luau count and copy"
        if baseline.startswith(("synthetic", "uncached")):
            row["savings"] = "no fair baseline"
        else:
            smallest = min(row[key] for key in CUTS if key in row)
            row["savings"] = "meets target" if smallest >= SAVINGS_TARGET_PCT else "below target"
    data["savings_target_pct"] = SAVINGS_TARGET_PCT
    return data


def verify_gates(data: dict) -> None:
    """Enforce the exact counts, digests and negative controls (never bypassed under python3 -O).

    Percentages are not checked: they are printed with a label (see SAVINGS_TARGET_PCT).
    """
    for gate, wants in EXACT.items():
        row = data[gate]
        for key, want in wants.items():
            _require(type(row[key]) is type(want) and row[key] == want, f"{gate}: {key} is {row[key]!r}, expected {want!r}")
    for gate, hits in PER_FRAME_HITS.items():
        row = data[gate]
        _require(row["iters"] > 0 and row["vm_fastcall_hits"] == hits * row["iters"], f"{gate}: fastcall hits do not match {hits} a frame: {row}")


def main() -> None:
    data = run_bench()
    print(json.dumps(data, indent=2))
    verify_gates(data)


if __name__ == "__main__":
    main()
