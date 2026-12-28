"""Verify the canonical SapphireHostApi IDL, zero-dep TOML parser, .d.luau types, SARIF & <=16 KiB AI packs."""
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import m7_api as api, m7_harbor as harbor
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api as api
    import m7_harbor as harbor


class ZeroDepTomlParser(unittest.TestCase):
    def parse(self, text):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "sample.toml"
            path.write_text(text, encoding="utf-8")
            return api.load_toml(path)

    def test_parses_tables_arrays_escapes_hex_floats_and_inline_tables(self):
        doc = self.parse(
            '# leading comment\n'
            '[meta]\n'
            'api_version = "5.1" # inline comment\n'
            'compat_v4 = true\n'
            'flag = false\n'
            'hex_id = 0x1F01\n'
            'neg = -42\n'
            'ratio = 1.5\n'
            'escaped = "a\\nb\\t\\"c\\"\\u00E9"\n'
            "literal = 'core:knell_colossus'\n"
            'multi = [\n'
            '  "alpha", # item comment\n'
            '  "beta",\n'
            ']\n'
            'inline = { a = 1, b = "two", c = [true, false] }\n'
            '\n'
            '[[items]]\n'
            'id = 0x00\n'
            'name = "first"\n'
            '[[items]]\n'
            'id = 0x17\n'
            'name = "last"\n'
        )
        self.assertEqual(doc["meta"]["api_version"], "5.1")
        self.assertTrue(doc["meta"]["compat_v4"])
        self.assertFalse(doc["meta"]["flag"])
        self.assertEqual(doc["meta"]["hex_id"], 0x1F01)
        self.assertEqual(doc["meta"]["neg"], -42)
        self.assertEqual(doc["meta"]["ratio"], 1.5)
        self.assertEqual(doc["meta"]["escaped"], 'a\nb\t"c"é')
        self.assertEqual(doc["meta"]["literal"], "core:knell_colossus")
        self.assertEqual(doc["meta"]["multi"], ["alpha", "beta"])
        self.assertEqual(doc["meta"]["inline"], {"a": 1, "b": "two", "c": [True, False]})
        self.assertEqual(doc["items"], [{"id": 0, "name": "first"}, {"id": 23, "name": "last"}])

    def test_rejects_duplicate_keys_and_malformed_toml(self):
        for bad in (
            "[meta]\na = 1\na = 2\n",
            "[meta]\nbroken_line\n",
            "[meta]\ns = \"unterminated\n",
            "[meta]\nx = [1, 2\n",
            "[meta]\nbad = {a = 1, a = 2}\n",
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                self.parse(bad)


class LuauV51CanonicalIdl(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.idl = api.load_idl()
        cls.domains, cls.members = api.inventory()

    def test_check_idl_cli_and_parity(self):
        report = api.check_idl()
        self.assertTrue(report["ok"])
        self.assertEqual(report["api_version"], api.API_VERSION)
        self.assertEqual((report["sim_domains"], report["stage_domains"]), (32, 24))
        self.assertEqual(report["domains"], 56)
        self.assertEqual(report["pred_vm_ops"], 24)
        self.assertEqual(report["handle_tags"], 11)
        self.assertEqual(report["wire_cmd_id_collisions"], 0)
        self.assertEqual(report["unique_wire_cmd_ids"], 789)
        self.assertGreaterEqual(report["stage_anim_members"], 65)
        self.assertEqual(report["sim_events"], 182)
        self.assertEqual(report["stage_events"], 29)
        self.assertEqual(report["wire_buffers"], 67)
        self.assertEqual(report["enums"], 92)
        self.assertEqual(report["logical_fastcalls"], 294)
        self.assertEqual(report["redirects"], 24)
        self.assertEqual((report["starters_v4"], report["starters_v5"]), (21, 34))
        self.assertEqual(report["ai_packs_count"], 18)
        self.assertEqual(report["sarif_rules"], 72)
        self.assertLessEqual(report["ai_packs_max_bytes"], api.AI_PACK_CAP)
        cli = subprocess.check_output(
            [sys.executable, "-ISB", api.__file__, "--check-idl", "--json"], text=True
        )
        self.assertEqual(json.loads(cli), report)

    def test_zero_wire_cmd_id_collisions_so6_seals_and_d28_d34_fixes(self):
        by_name = {m["name"]: m for m in self.idl["members"]}
        wids = [m["wire_cmd_id"] for m in self.idl["members"] if m.get("wire_cmd_id", 0) > 0]
        self.assertEqual(len(wids), len(set(wids)), "duplicate non-zero wire_cmd_id detected")

        # All 14 D28-D34 signature fixes + D35 Arcane.time_volume arg order verified!
        self.assertEqual(len(by_name["Politics.file_warrant"]["params"]), 4)
        self.assertIn("polity_id: PolityId", by_name["Politics.file_warrant"]["signature"])
        self.assertIn("fact_id: FactId", by_name["Politics.file_warrant"]["signature"])
        self.assertEqual(
            by_name["Arcane.time_volume"]["params"][4:6],
            ["exempt: (ActorMask | BitMask64<Actor>)?", "ticks: Ticks"],
        )
        self.assertIn("warrant_id: WarrantId", by_name["Politics.warrant_status"]["signature"])
        self.assertIn("fact_spec: FactSpec", by_name["Social.record_fact"]["signature"])
        self.assertIn("anchor_id: AnchorId", by_name["Progression.rollback_anchor_info"]["signature"])
        self.assertIn("anchor_key: string", by_name["Progression.create_rollback_anchor"]["signature"])
        self.assertIn("anchor_id: AnchorId", by_name["Progression.rewind_to_anchor"]["signature"])
        self.assertEqual(len(by_name["Politics.filter_top_k"]["params"]), 4)
        self.assertIn("kind: SchemeKind", by_name["Politics.open_covert_scheme"]["signature"])
        self.assertIn("citizen: CitizenId", by_name["Economy.primary_household"]["signature"])
        self.assertIn("home: HouseholdId", by_name["Economy.home_ledger"]["signature"])
        self.assertEqual(len(by_name["Entity.room_state"]["params"]), 2)
        self.assertIn("contract_id: ContractId", by_name["Economy.obligation_due"]["signature"])
        self.assertIn("contract_id: ContractId", by_name["Economy.settle_debt"]["signature"])
        self.assertIn("ticket: ServiceTicketId", by_name["Economy.service_ticket_info"]["signature"])
        self.assertIn("ticket: ServiceTicketId", by_name["Economy.fulfill_service_ticket"]["signature"])
        self.assertIn("portal: PortalHandle", by_name["World.portal_info"]["signature"])

        # All 11 previously missing SO6 seals present; zero read-only Arcane.* queries sealed!
        for op in api._REQUIRED_SO6_OPS:
            self.assertTrue(by_name[op].get("so6_seals"), f"missing SO6 seal on {op}")
        for m in self.idl["members"]:
            if m["domain"] == "sapphire.arcane" and m.get("effect") == "read":
                self.assertEqual(m.get("so6_seals"), [], f"read-only {m['name']} must not carry SO6 seal")

        # Stage.photo pure boolean queries have empty error_codes; Stage.photo.capture keeps error_codes.
        self.assertEqual(by_name["Stage.photo.is_active"].get("error_codes", []), [])
        self.assertEqual(by_name["Stage.photo.is_paused"].get("error_codes", []), [])
        for code in ("coop_live_unpaused", "thermal_paused", "thermal_throttled"):
            self.assertIn(code, by_name["Stage.photo.capture"].get("error_codes", ()))
        self.assertEqual(by_name["Stage.foley.contacts"].get("pod_view_max_bytes"), 64)

        # Complete-input barrier on rollback/authority/quest/save/ugc/coop-vote ops. Coop.is_confirmed_tick
        # is retried once the inputs are complete, so it never commits a speculative false.
        cib = {m["name"] for m in self.idl["members"] if m.get("complete_input_barrier")}
        self.assertGreaterEqual(len(cib), 16)
        self.assertTrue(by_name["Coop.is_confirmed_tick"]["complete_input_barrier"])
        for op in ("Save.request_checkpoint", "Save.kv_delete",
                   "Progression.create_rollback_anchor", "Progression.rewind_to_anchor",
                   "World.trigger_rollback", "World.propose_dial", "Coop.request_time_vote",
                   "Coop.request_calendar_vote", "Coop.cancel_time_vote",
                   "Ugc.dismiss_pawn", "Ugc.hire_pawn", "Ugc.import_blueprint",
                   "Ugc.import_book", "Ugc.register_world_seed"):
            self.assertIn(op, cib)

        # Zero G3-violating { T } table returns on runtime Sim/Stage ops & zero PodMap/PodView/DefinitionSpec.
        for m in self.idl["members"]:
            self.assertNotRegex(m["signature"], r"\b(?:PodMap|PodView|DefinitionSpec|any|unknown)\b", m["name"])
            if m["domain"] not in ("sapphire.test", "sapphire.define", "Stage.define"):
                self.assertNotIn("{", m.get("returns", ""), f"G3 table return on {m['name']}")

    def test_v51_aaa_surface_and_stage_anim_v51_grants(self):
        by_name = {m["name"]: m for m in self.idl["members"]}
        anim_ops = [m for m in self.idl["members"] if m["domain"] == "Stage.anim"]
        self.assertGreaterEqual(len(anim_ops), 51)
        # 100% non-empty required_grants across ALL runtime Sim and Stage domains!
        for m in self.idl["members"]:
            if (m["domain"] not in ("sapphire.define", "Stage.define", "sapphire.test")
                    and not m["name"].startswith("KernelMath.noise_")):
                self.assertTrue(m.get("required_grants"), f"missing grant on {m['name']} ({m['domain']})")
        # P0/P1 v5.3 IDL bug fixes
        self.assertEqual(by_name["Physics.create_joint"].get("deprecated"), "5.3")
        self.assertEqual(by_name["Physics.create_joint"].get("replacement"), "Physics.request_joint")
        self.assertEqual(by_name["Vehicles.platform_pose_f64"].get("deprecated"), "5.3")
        self.assertEqual(by_name["Vehicles.platform_pose_f64"].get("replacement"), "Vehicles.platform_pose_dvec3")
        self.assertIn("speed_mps: MetersPerSec", by_name["Character.set_max_speed"]["signature"])
        self.assertIn("half_height: Meters", by_name["Physics.sweep_capsule"]["signature"])
        self.assertEqual(by_name["Entity.pos"]["required_grants"], ["sapphire.entity"])
        self.assertEqual((by_name["Stage.foley.trigger_foley"]["effect"], by_name["Stage.foley.trigger_foley"]["wire_cmd_id"]), ("stage_write", 0x8D02))
        self.assertEqual((by_name["Stage.anim.play_montage"]["effect"], by_name["Stage.anim.play_montage"]["wire_cmd_id"]), ("stage_write", 0x832B))
        self.assertEqual(by_name["Physics.sweep_batch"]["fastcall_slot"], 102)
        self.assertEqual(by_name["Vehicles.wheel_contacts"]["fastcall_slot"], 103)
        self.assertEqual(len(self.idl.get("wire_buffers", ())), 67)
        wb_names = {wb["name"] for wb in self.idl["wire_buffers"]}
        self.assertTrue({
            "SimCmd32", "StageCmd32", "SkernelHeader64",
            "RenderCmd16", "MatParamCmd16", "LightCmd32", "InstanceXform48", "DecalCmd48", "HeroLightRig16",
            "CitizenState48", "SocialEdge32", "MarketRow32", "TradeOrder32", "PolityState48",
            "ScheduleSlot32", "HabitatRow32", "FieldSample32", "LivingCmd32", "MapPinCmd32",
            "UiPatchCmd32", "UiSpringCmd32", "AudioCmd32", "AudioRtpcCmd16", "LocFormatReq32",
            "A11yNodeCmd32", "SdhCueCmd32", "DebugTraceCmd32", "StudioPatchCmd32", "CoopPeerRow32",
            "DynMeshUploadCmd32", "DynTexUploadCmd32", "CustomDispatchCmd32", "NoiseTileReq32", "WfcCellOut16",
            "AnimCmd32", "VfxSpawnCmd32", "CrowdInstance32", "SwarmInstanceData32",
            "NavPathReq32", "NavPathPt16", "EqsReq32", "EqsScorePt16", "SensoryReport32",
            "SwarmState32", "SwarmCmd32", "WaterWindSample32", "SpellImpulseCmd64",
            "InteractSplat32", "CinemaTrackCmd32",
        } <= wb_names)
        for wb in self.idl["wire_buffers"]:
            self.assertIn(wb["align_bytes"], (4, 8, 16))
            self.assertIn(wb["stride_bytes"], (16, 32, 48, 64))
        by_wb = {wb["name"]: wb for wb in self.idl["wire_buffers"]}
        self.assertEqual(
            by_wb["HeroLightRig16"]["used_by"],
            ["Stage.light.set_hero_rig", "Stage.light.pack_hero_rig", "Stage.light.submit_hero_rigs_batch"],
        )
        # P0 v5.5 fixes: SO6 seals, barriers, hook_register classification, fastcall LBF mapping & deprecations
        self.assertEqual(by_name["Actor.health"]["fastcall_slot"], 132)
        self.assertEqual(by_name["Actor.health"]["luau_lbf_slot"], 200)
        self.assertEqual(by_name["Politics.filter_top_k"]["fastcall_slot"], 133)
        self.assertEqual(by_name["Politics.filter_top_k"]["luau_lbf_slot"], 207)
        self.assertTrue(by_name["Actor.possess"]["complete_input_barrier"])
        self.assertTrue(by_name["Progression.transfer_sovereign_control"]["complete_input_barrier"])
        self.assertTrue(by_name["World.time_skip_checked"]["complete_input_barrier"])
        self.assertEqual(by_name["World.time_skip"]["deprecated"], "5.5")
        self.assertEqual(by_name["World.time_skip"]["replacement"], "World.time_skip_checked")
        self.assertEqual(by_name["Social.record_fact"]["deprecated"], "5.5")
        self.assertEqual(by_name["Social.record_fact"]["replacement"], "Social.request_record_fact")
        self.assertEqual(by_name["Economy.market_price"]["deprecated"], "5.5")
        self.assertEqual(by_name["Economy.market_price"]["replacement"], "Economy.market_quote_fast")
        self.assertEqual((by_name["Stage.input.bind_action"]["effect"], by_name["Stage.input.bind_action"]["wire_cmd_id"]), ("stage_bind", 0x8108))
        self.assertEqual(by_name["Combat.on_parry_clash"]["effect"], "hook_register")
        self.assertEqual(by_name["Save.on_migrate"]["effect"], "hook_register")
        fcs = [m["fastcall_slot"] for m in self.idl["members"] if m.get("fastcall_slot", -1) >= 0]
        self.assertEqual(sorted(fcs), list(range(294)))
        # P0/P1 v5.6 IDL signature, barrier, seal, grant & deprecation verification
        self.assertEqual((by_name["Stage.ui.patch_layout"]["effect"], by_name["Stage.ui.patch_layout"]["wire_cmd_id"]), ("stage_write", 0x8511))
        self.assertEqual((by_name["Stage.ui.pop_screen"]["effect"], by_name["Stage.ui.pop_screen"]["wire_cmd_id"]), ("stage_write", 0x850C))
        self.assertEqual((by_name["Stage.ui.ui_patch4"]["effect"], by_name["Stage.ui.ui_patch4"]["wire_cmd_id"]), ("stage_write", 0x8512))
        self.assertEqual((by_name["Stage.audio.beat_info"]["effect"], by_name["Stage.audio.beat_info"]["wire_cmd_id"]), ("read", 0x0000))
        self.assertEqual(by_name["Stage.audio.beat_info"].get("replacement"), "Stage.audio.beat_info_fast")
        self.assertIn("seal_2_contact", by_name["Stage.photo.set_pose"]["so6_seals"])
        self.assertEqual(by_name["Stage.foley.bind_receipt"]["effect"], "stage_bind")
        self.assertEqual(by_name["Stage.ui.bind_viewmodel"]["effect"], "stage_bind")
        self.assertIn("Stage.sim_read", by_name["Stage.ui.bind_viewmodel"]["required_grants"])
        self.assertIn("Stage.sim_read", by_name["Stage.ui.bind_list"]["required_grants"])
        self.assertEqual(by_name["Stage.audio.batch_post"].get("luau_lbf_slot"), 240)
        self.assertEqual(by_name["Stage.audio.batch_post"].get("replacement"), "Stage.audio.submit_batch")
        self.assertEqual(by_name["Define.event"]["required_grants"], [])
        self.assertEqual(by_name["Define.state_tree"]["required_grants"], [])
        self.assertEqual(by_name["Stage.input.play_haptic_curve"].get("replacement"), "Stage.input.play_local_haptic_curve")
        self.assertEqual(by_name["Stage.input.set_trigger_effect"].get("replacement"), "Stage.input.set_local_trigger_effect")
        self.assertEqual(by_name["Coop.player_at"].get("replacement"), "Coop.player_actor")
        self.assertEqual(by_name["Stage.ui.set_focus"].get("replacement"), "Stage.ui.focus_widget")
        self.assertEqual(by_name["Stage.audio.state"].get("replacement"), "Stage.audio.set_state")
        self.assertEqual(by_name["Stage.audio.switch"].get("replacement"), "Stage.audio.set_switch")
        self.assertEqual(by_name["Stage.audio.stop_event"].get("replacement"), "Stage.audio.stop_voice")
        self.assertIn("t:actor", by_name)
        self.assertIn("t:last_commands", by_name)
        for req in (
            "Stage.anim.set_motion_db", "Stage.anim.set_chooser_tags", "Stage.anim.set_warp_target",
            "Stage.anim.crossfade_inertial", "Stage.anim.play_montage", "Stage.anim.set_ik_target",
            "Stage.anim.set_foot_lock", "Stage.anim.set_facial_weights_buf", "Stage.anim.bind_lipsync_voice",
            "Stage.anim.set_cadence", "Stage.anim.trigger_smear", "Stage.anim.set_physics_profile",
            "Stage.anim.get_socket_transform", "Stage.anim.batch_submit",
            "Stage.anim.set_response_level", "Stage.anim.scale_response_strength",
            "Stage.anim.set_cloth_pin_mask", "Stage.anim.apply_soft_tissue_impulse",
            "Stage.anim.spawn_fluid_strand", "Stage.anim.spawn_fluid_drip",
            "Stage.render.capabilities", "Stage.render.set_workflow_defaults",
            "Stage.render.pack_handle", "Stage.render.submit_batch",
            "Stage.light.set_sky_atmo", "Stage.light.set_hero_rig", "Stage.light.submit_batch",
            "Stage.post.set_tonemap", "Stage.post.set_strobe_guard", "Stage.post.strobe_budget",
            "Stage.post.trigger_impact_frame", "Stage.material.set_batch", "Stage.material.create_instance",
            "Stage.mesh.submit_instances_buf", "Stage.mesh.create_instance_batch",
            "Stage.decal.spawn", "Stage.decal.spawn_batch",
            "Stage.cinema.seek_rational", "Stage.profiler.render_graph_stats",
            "Stage.debug.set_physics_overlay", "Stage.debug.draw_physics_body", "Stage.debug.draw_polyline_buf",
            "Stage.sim_read.physics_stats",
            "Physics.pack_handle", "Physics.pack_ray", "Physics.unpack_ray_hit", "Physics.pack_cmd",
            "Physics.submit_batch", "Physics.read_bodies_batch", "Physics.read_contacts_batch",
            "Physics.raycast_fast", "Physics.raycast_batch_ex", "Physics.overlap_batch",
            "Physics.point_distance", "Physics.collide_shape", "Physics.request_body",
            "Physics.request_sensor", "Physics.set_contact_monitor", "Physics.damage_destructible",
            "Physics.sample_water", "Physics.request_force_field", "Physics.set_ragdoll_mode",
            "Physics.world_stats", "Physics.determinism_hash",
            "Character.move_wish", "Character.jump", "Character.dash", "Character.mantle_probe",
            "Character.ground_state", "Character.set_mode", "Character.ground_state_fast",
            "Character.move_batch", "Character.set_capsule", "Character.set_tuning",
            "Character.wall_state", "Character.swing_attach", "Character.teleport_checked",
            "Vehicles.set_wheeled_controls", "Vehicles.set_motorcycle_controls",
            "Vehicles.set_tracked_controls", "Vehicles.set_watercraft_controls",
            "Vehicles.set_aircraft_controls", "Vehicles.drivetrain_state",
            "Vehicles.platform_pose_dvec3", "Vehicles.set_traffic_tier_pin",
            "Vehicles.board_seat", "Vehicles.exit_seat", "Vehicles.couple_hitch",
            "Query.batch", "Query.batch_view", "Physics.raycast_batch",
            "Timer.define", "Timer.arm", "Timer.cancel_key",
            "Define.event", "Define.state_tree", "Define.physics_material",
            "Define.vehicle", "Define.destructible", "Define.ragdoll_profile", "Nav.find_path_buf",
            "Define.value_struct", "Define.soa_table",
            "Stage.define.value_struct", "Stage.define.soa_table",
            "Struct.table", "Struct.len", "Struct.at", "Struct.find_by_id",
            "Struct.get_f32", "Struct.set_f32", "Struct.get_i32", "Struct.set_i32",
            "Struct.get_vec3", "Struct.set_vec3", "Struct.spawn_row", "Struct.despawn_row",
            "Jobs.define", "Jobs.dispatch", "Jobs.enqueue_s2",
            "Jobs.reduce_sum_f32", "Jobs.reduce_sum_exact_f32", "Jobs.reduce_min_f32", "Jobs.reduce_max_f32",
            "Jobs.fuel_remaining", "Jobs.stats", "Jobs.is_quarantined", "Jobs.pack_sim_cmd",
            "KernelMath.rcp_sqrt", "KernelMath.trunc_sat_i32", "KernelMath.sin", "KernelMath.cos",
            "KernelMath.atan2", "KernelMath.philox_u32", "KernelMath.philox_unit_f32",
            "Stage.jobs.define", "Stage.jobs.dispatch", "Stage.jobs.enqueue",
            "Stage.jobs.table", "Stage.jobs.len", "Stage.jobs.at",
            "Stage.jobs.get_f32", "Stage.jobs.set_f32", "Stage.jobs.pack_stage_cmd",
            "Stage.jobs.submit_cmds", "Stage.jobs.fuel_remaining", "Stage.jobs.stats",
            "Stage.ui.bind_viewmodel", "Stage.loc.format_args", "Stage.vfx.spawn_batch",
            "Stage.audio.batch_post", "Stage.profiler.scope_begin", "Stage.debug.draw_text_id",
            # SapphireHostApi v5.5 Living-World Excellence (+61 members)
            "Define.society", "Define.deontic_rule", "Define.routine", "Define.commodity",
            "Define.market", "Define.treaty_template", "Define.biome", "Define.species",
            "Define.field_channel", "Define.worldforge_preset", "Define.emergent_quest",
            "World.calendar_fast", "World.weather_fast", "World.time_skip_checked",
            "World.worldforge_info", "World.governor_budget",
            "Entity.object_core_fast", "Entity.provenance_full",
            "Fields.sample_batch", "Fields.inject_batch",
            "Economy.market_quote_fast", "Economy.read_markets_batch", "Economy.pack_trade_order",
            "Economy.submit_orders_batch", "Economy.submit_batch",
            "Social.dyadic_axes_fast", "Social.read_citizens_batch", "Social.read_edges_batch",
            "Social.pack_cmd", "Social.submit_batch", "Social.request_record_fact",
            "Social.retract_fact_root", "Social.memory_query_bloom",
            "Politics.jurisdiction_at_fast", "Politics.read_polities_batch", "Politics.eval_deontic_law",
            "Politics.submit_batch", "Politics.submit_gov_hook_result", "Politics.propose_treaty",
            "Politics.break_treaty",
            "Living.citizen_activity_fast", "Living.read_schedules_batch", "Living.read_habitats_batch",
            "Living.submit_batch",
            "Query.batch_citizens_in_district", "Query.batch_polities", "Query.batch_markets",
            "Progression.squad_roster_buf", "Quest.spawn_emergent",
            "Struct.bind_world_table", "Jobs.dispatch_living_batch",
            "Stage.sim_read.calendar_fast", "Stage.sim_read.worldsim_stats_fast",
            "Stage.sim_read.market_ticker_buf", "Stage.sim_read.polity_summary_buf",
            "Stage.sim_read.citizen_card_fast",
            "Stage.debug.set_living_world_overlay", "Stage.debug.draw_living_batch",
            "Stage.map.submit_pins_batch", "Stage.map.set_territory_overlay",
            "Stage.profiler.worldsim_stats_fast",
            # SapphireHostApi v5.6 UX/Audio/A11y/Studio/Co-op/LiveOps (+118 members)
            "Stage.define.ui_theme", "Stage.define.motion_graph", "Stage.define.audio_bus",
            "Stage.define.mix_snapshot", "Stage.define.music_graph", "Stage.define.sound_patch",
            "Stage.define.a11y_preset", "Stage.define.studio_panel",
            "Define.liveops_schedule", "Define.save_schema", "Define.coop_policy",
            "Stage.ui.pack_patch_cmd", "Stage.ui.submit_patch_batch", "Stage.ui.pack_spring_cmd",
            "Stage.ui.submit_spring_batch", "Stage.ui.show_toast_id", "Stage.ui.hud_layout_fast",
            "Stage.input.play_local_haptic_curve", "Stage.input.set_local_trigger_effect",
            "Stage.audio.pack_cmd", "Stage.audio.submit_batch", "Stage.audio.pack_rtpc",
            "Stage.audio.submit_rtpc_batch", "Stage.audio.beat_info_fast", "Stage.audio.mixer_stats_fast",
            "Stage.audio.quantize_cue", "Stage.audio.set_portal_occlusion", "Stage.audio.spawn_sound_patch",
            "Stage.foley.submit_batch", "Stage.foley.contact_count_fast", "Stage.foley.contact_at_fast",
            "Stage.loc.resolve_id", "Stage.loc.format_id_buf", "Stage.loc.format_batch_buf",
            "Stage.a11y.pack_node_cmd", "Stage.a11y.submit_nodes_batch", "Stage.a11y.speak_menu",
            "Stage.a11y.flush_tts", "Stage.a11y.submit_sdh_batch", "Stage.a11y.prefs_fast",
            "Stage.a11y.strobe_budget_fast",
            "Stage.debug.pack_trace_cmd", "Stage.debug.submit_trace_batch", "Stage.debug.causal_trace_buf",
            "Stage.debug.digest_diff_fast", "Stage.debug.mcp_query_ccs_buf", "Stage.debug.mcp_speculative_diff",
            "Stage.profiler.counter_id", "Stage.profiler.vm_stats_fast", "Stage.profiler.render_graph_stats_fast",
            "Stage.studio.begin_tx", "Stage.studio.commit_tx", "Stage.studio.pack_field_patch",
            "Stage.studio.submit_field_patch_batch", "Stage.studio.mcp_invoke_tool",
            "Stage.sim_read.coop_net_telemetry_fast", "Stage.sim_read.physics_stats_fast",
            "Stage.platform.safe_area_insets_fast", "Stage.platform.display_metrics_fast",
            "Coop.profile_fast", "Coop.session_limits_fast", "Coop.read_peers_batch",
            "Coop.request_calendar_vote", "Coop.cancel_time_vote", "Coop.time_vote_state_fast",
            "Save.snapshot_meta_fast", "Save.dirty_stripes_fast", "Save.kv_has", "Save.kv_delete",
            "LiveOps.content_revision_fast", "LiveOps.has_patch", "LiveOps.feature_flag",
            "LiveOps.event_schedule_active", "LiveOps.ugc_quota_fast",
            # SapphireHostApi v5.7 Procedural Graphics & Luau PCG (+40 members)
            "KernelMath.noise_hash2_u32", "KernelMath.noise_value2_q16", "KernelMath.noise_grad2_q16",
            "KernelMath.noise_grad3_q16", "KernelMath.noise_worley2_q16", "KernelMath.noise_fbm2_q16",
            "KernelMath.noise_curl3_buf", "KernelMath.noise_fill_tile_buf",
            "Craft.solve_wfc", "Craft.wfc_result_buf", "Craft.wfc_status_fast",
            "Politics.stamp_modular_settlement", "World.pcg_seed_fast",
            "Define.terrain_graph", "Define.erosion_pass", "Define.scatter_rule",
            "Define.wfc_ruleset", "Define.grammar_rule",
            "Stage.define.material_graph", "Stage.define.vfx_graph",
            "Stage.define.custom_shader", "Stage.define.compute_kernel",
            "Stage.mesh.create_dynamic_mesh", "Stage.mesh.upload_dynamic_mesh",
            "Stage.mesh.pack_vertex_ml16", "Stage.mesh.extrude_spline_mesh",
            "Stage.mesh.release_dynamic_mesh", "Stage.mesh.dynamic_mesh_stats_fast",
            "Stage.mesh.submit_dynamic_uploads_batch",
            "Stage.render.create_dynamic_texture", "Stage.render.upload_texture_rect",
            "Stage.render.submit_texture_uploads_batch", "Stage.render.generate_texture_mips",
            "Stage.render.release_dynamic_texture", "Stage.render.dispatch_compute",
            "Stage.render.submit_custom_pass", "Stage.render.procgen_gpu_stats_fast",
            "Stage.material.set_texture_override", "Stage.material.clear_texture_override",
            "Stage.sim_read.wfc_result_buf",
            # SapphireHostApi v5.8 Pillar-02 Excellence (51 Sim/Cook + 63 Stage/Cook = +114 members)
            "World.set_weather", "World.trigger_lightning", "World.sample_water_fast", "World.sample_water_batch",
            "World.sample_wind_fast", "World.sample_wind_batch", "World.sample_biome_shelter_fast",
            "World.interior_at_fast", "World.set_flight_stream_hint", "World.is_flight_corridor_ready",
            "Nav.request_nav_cut", "Nav.release_nav_cut", "Nav.pack_path_req", "Nav.find_paths_batch",
            "Nav.subscribe_flow_field", "Nav.sample_flow_batch", "Nav.release_flow_field",
            "Nav.set_portal_occlusion", "Nav.set_offmesh_link_enabled", "Nav.travel_waystone_id",
            "Nav.waystone_state_fast", "Nav.tile_stats_fast", "Nav.reachable_ex", "Nav.distance_ex",
            "Ai.eqs_query_batch", "Ai.perception_batch", "Ai.query_smart_objects_buf", "Ai.emit_sound_band",
            "Ai.request_attack_token", "Ai.release_attack_token", "Ai.set_alert_level",
            "Ai.statetree_state_fast", "Ai.light_gem_fast",
            "Mounts.spawn_swarm", "Mounts.despawn_swarm", "Mounts.read_swarms_batch", "Mounts.pack_swarm_cmd",
            "Mounts.submit_swarm_cmds_batch", "Mounts.set_flight_inputs", "Mounts.flight_state_fast",
            "Mounts.mount_state_fast", "Mounts.set_pet_stance", "Mounts.bond_action_v2",
            "Mounts.anatomy_zone_fast", "Mounts.damage_anatomy_zone",
            "Fields.pack_spell_impulse", "Fields.submit_spell_impulses_batch", "Fields.carve_sdf_batch",
            "Living.set_crowd_density_bias", "Define.mount_profile", "Define.swarm_archetype",
            "Stage.sim_read.interior_state_fast", "Stage.sim_read.swim_state_fast", "Stage.sim_read.weather_env_fast",
            "Stage.render.caps_fast", "Stage.render.pack_interact_splat", "Stage.render.submit_interact_splats_batch",
            "Stage.render.set_foliage_params", "Stage.render.set_snow_params", "Stage.render.set_kuwahara_v2",
            "Stage.vfx.pack_cmd", "Stage.vfx.try_spawn", "Stage.vfx.try_spawn_ribbon_rail",
            "Stage.vfx.set_ribbon_points_buf", "Stage.vfx.release_ribbon", "Stage.vfx.vfx_stats_fast",
            "Stage.anim.pack_cmd", "Stage.anim.set_cadence_rational", "Stage.anim.set_rig_param",
            "Stage.anim.set_audio_to_facs", "Stage.anim.trigger_getup_match", "Stage.anim.set_creature_ik_target",
            "Stage.anim.set_wing_state", "Stage.anim.set_slime_impulse", "Stage.anim.try_spawn_fluid_strand",
            "Stage.anim.release_fluid_strand", "Stage.anim.try_attach_cloth_pin", "Stage.anim.release_cloth_pin",
            "Stage.anim.get_socket_pose_fast", "Stage.anim.anim_stats_fast",
            "Stage.cinema.stop", "Stage.cinema.set_paused", "Stage.cinema.set_playback_rate",
            "Stage.cinema.seek_rational_i64", "Stage.cinema.bind_cast_role", "Stage.cinema.set_camera_grammar_shot",
            "Stage.cinema.set_aspect_preset", "Stage.cinema.trigger_cutin", "Stage.cinema.submit_track_batch",
            "Stage.cinema.shot_info_fast",
            "Stage.light.pack_hero_rig", "Stage.light.submit_hero_rigs_batch", "Stage.light.cluster_stats_fast",
            "Stage.light.try_spawn_point", "Stage.light.try_spawn_spot", "Stage.light.set_ocean_state",
            "Stage.light.spawn_wind_volume", "Stage.light.release_wind_volume",
            "Stage.post.strobe_budget_fast", "Stage.post.drr_stats_fast",
            "Stage.material.pack_param_cmd", "Stage.material.try_create_instance", "Stage.material.set_anisotropy",
            "Stage.material.set_transmission", "Stage.material.set_hair_marschner",
            "Stage.mesh.pack_crowd_instance", "Stage.mesh.submit_swarm_buf", "Stage.mesh.try_create_instance_batch",
            "Stage.decal.try_spawn", "Stage.decal.stats_fast",
            "Stage.define.movie_sequence", "Stage.define.cutin_preset", "Stage.define.anim_chooser", "Stage.define.ik_rig",
        ):
            self.assertIn(req, by_name, req)
        self.assertTrue(by_name["Politics.stamp_modular_settlement"]["complete_input_barrier"])
        self.assertEqual(by_name["Stage.mesh.pack_vertex_ml16"]["luau_lbf_slot"], 249)
        self.assertEqual(by_name["Stage.sim_read.wfc_result_buf"]["luau_lbf_slot"], 253)
        # P0/P1 v5.8 Pillar-02 fixes, deprecations, redirects, LBF 224..=228/236/254/255 & seals:
        self.assertEqual((by_name["Stage.vfx.bind_receipt"]["effect"], by_name["Stage.vfx.bind_receipt"]["wire_cmd_id"]), ("stage_bind", 0x8601))
        self.assertEqual(by_name["Ai.smart_object_owner"]["params"], ["obj: Entity", "slot: number?"])
        self.assertIn("pin_mask: BitMask64<ClothPinSlot>", by_name["Stage.anim.set_cloth_pin_mask"]["signature"])
        self.assertTrue(by_name["World.set_weather"]["complete_input_barrier"])
        self.assertTrue(by_name["World.trigger_lightning"]["complete_input_barrier"])
        self.assertTrue(by_name["Fields.carve_sdf_batch"]["complete_input_barrier"])
        self.assertEqual(by_name["World.sample_water_fast"]["luau_lbf_slot"], 224)
        self.assertEqual(by_name["Nav.find_path_buf"]["luau_lbf_slot"], 225)
        self.assertEqual(by_name["Nav.reachable"]["luau_lbf_slot"], 225)
        self.assertEqual(by_name["Ai.eqs_query_buf"]["luau_lbf_slot"], 226)
        self.assertEqual(by_name["Mounts.read_swarms_batch"]["luau_lbf_slot"], 227)
        self.assertEqual(by_name["Fields.submit_spell_impulses_batch"]["luau_lbf_slot"], 228)
        self.assertEqual(by_name["Stage.sim_read.swim_state_fast"]["luau_lbf_slot"], 236)
        self.assertEqual(by_name["Stage.anim.batch_submit"]["luau_lbf_slot"], 254)
        self.assertEqual(by_name["Stage.vfx.spawn_batch"]["luau_lbf_slot"], 254)
        self.assertEqual(by_name["Stage.light.submit_hero_rigs_batch"]["luau_lbf_slot"], 255)
        self.assertEqual(by_name["Stage.mesh.set_impostor_crowd_buf"]["luau_lbf_slot"], 255)
        self.assertEqual(by_name["Stage.jobs.dispatch"]["luau_lbf_slot"], 255)
        p2_dep_pairs = {
            "Stage.render.set_hero_light": "Stage.light.set_hero_rig",
            "Stage.render.set_lut_blend": "Stage.post.set_lut",
            "Stage.vfx.spawn_decal": "Stage.decal.try_spawn",
            "Ai.eqs_query": "Ai.eqs_query_buf",
            "Stage.anim.set_cloth_pin": "Stage.anim.set_cloth_pin_mask",
            "Stage.camera.set_dof": "Stage.post.set_bokeh_dof",
            "Stage.debug.draw_nav_path": "Stage.debug.draw_polyline_buf",
            "Nav.push_nav_cut": "Nav.request_nav_cut",
        }
        redirs = {r["alias"]: r for r in self.idl.get("redirects", ())}
        for old_sp, new_sp in p2_dep_pairs.items():
            self.assertEqual(by_name[old_sp].get("deprecated"), "5.8", old_sp)
            self.assertEqual(by_name[old_sp].get("replacement"), new_sp, old_sp)
            self.assertIn(old_sp, redirs)
            self.assertEqual(redirs[old_sp]["target"], new_sp)
            self.assertEqual(redirs[old_sp].get("rule"), "SAP072")

    def test_frozen_24_op_pred_vm_isa_and_canonical_lutag_0_to_8(self):
        ops = self.idl["pred_vm_ops"]
        self.assertEqual(len(ops), 24)
        self.assertEqual([op["opcode"] for op in ops], list(range(24)))
        mnemonics = [op["mnemonic"] for op in ops]
        self.assertEqual(mnemonics[0x00], "LOAD_HOT_FACT_MASK")
        self.assertEqual(mnemonics[0x11], "FUSED_FLAG_CMP_JMP")
        self.assertEqual(mnemonics[0x17], "HALT_RET")
        tags = self.idl["handle_tags"]
        self.assertEqual([t["tag"] for t in tags], list(range(11)))
        by_tag = {t["tag"]: t for t in tags}
        self.assertEqual(by_tag[0]["const_name"], "TAG_ENTITY")
        self.assertEqual(by_tag[2]["const_name"], "TAG_FACT")
        self.assertEqual(by_tag[5]["const_name"], "TAG_QUERY_BUF")
        self.assertTrue(by_tag[5]["reject_in_handle64_inspect"])
        self.assertEqual(by_tag[6]["const_name"], "TAG_ANIM")
        self.assertEqual(by_tag[8]["const_name"], "TAG_BITMASK64")
        self.assertTrue(by_tag[8]["reject_in_handle64_inspect"])
        self.assertIn("Swarm(59)", by_tag[0]["layout"])
        self.assertIn("Waystone(56)/NavCut(57)/FlowField(58)", by_tag[3]["layout"])
        for kind_tok in ("FluidStrand(141)", "ClothPin(142)", "Ribbon(155)", "CinemaTrack(156)", "WindVolume(157)"):
            self.assertIn(kind_tok, by_tag[4]["layout"])
        self.assertIn("Zone(33)", by_tag[3]["layout"])
        self.assertIn("ForceField(34)", by_tag[3]["layout"])
        self.assertEqual(by_tag[9]["const_name"], "TAG_STRUCT_REF64")
        self.assertTrue(by_tag[9]["reject_in_handle64_inspect"])
        self.assertEqual(by_tag[10]["const_name"], "TAG_KERNEL_HANDLE64")
        self.assertTrue(by_tag[10]["reject_in_handle64_inspect"])
        self.assertIn("reserved:7 | schema_hash:24", by_tag[10]["layout"])

    def test_sim_events_have_unique_bits_and_domain_aliases(self):
        sim_events = [e for e in self.idl["events"] if e["mode"] == "sim"]
        stage_events = [e for e in self.idl["events"] if e["mode"] == "stage"]
        self.assertEqual(len(sim_events), 182)
        self.assertEqual(len(stage_events), 29)
        bits = [e["subscription_bit"] for e in sim_events]
        self.assertEqual(len(bits), len(set(bits)))
        self.assertTrue(all(0 <= b < 224 for b in bits))
        sbits = [e["subscription_bit"] for e in stage_events]
        self.assertEqual(len(sbits), len(set(sbits)))
        self.assertTrue(all(0 <= b < 32 for b in sbits))
        by_name = {e["name"]: e["subscription_bit"] for e in sim_events}
        self.assertEqual(by_name["Events.pre_step"], 14)
        self.assertEqual(by_name["Events.post_step"], 15)
        self.assertEqual(by_name["Events.contact_enter"], 28)
        self.assertEqual(by_name["Events.time_skip_complete"], 47)
        self.assertEqual(by_name["Events.price_shock"], 49)
        self.assertEqual(by_name["Events.governor_lod_changed"], 56)
        self.assertEqual(by_name["Events.fact_result"], 72)
        self.assertEqual(by_name["Events.fact_retracted"], 77)
        self.assertEqual(by_name["Events.treaty_changed"], 108)
        self.assertEqual(by_name["Events.rebellion_started"], 111)
        self.assertEqual(by_name["Events.emergent_spawned"], 148)
        self.assertEqual(by_name["Events.emergent_result"], 149)
        self.assertEqual(by_name["Events.anim_window"], 220)
        self.assertEqual(by_name["Events.joint_result"], 221)
        self.assertEqual(by_name["Events.body_result"], 222)
        self.assertEqual(by_name["Events.sensor_result"], 223)
        sby_name = {e["name"]: e["subscription_bit"] for e in stage_events}
        self.assertEqual(sby_name["Stage.events.physics_contact_fx"], 11)
        self.assertEqual(sby_name["Stage.events.cloth_response"], 12)
        self.assertEqual(sby_name["Stage.events.living_world_receipts"], 13)
        self.assertEqual(sby_name["Stage.events.market_ticker"], 14)
        self.assertEqual(sby_name["Stage.events.polity_border_changed"], 15)
        self.assertEqual(sby_name["Stage.events.time_skip_progress"], 16)
        self.assertEqual(by_name["Events.calendar_vote_started"], 207)
        self.assertEqual(by_name["Events.schedule_transition"], 212)
        self.assertEqual(sby_name["Stage.events.ui_focus_changed"], 17)
        self.assertEqual(sby_name["Stage.events.pack_delivery_progress"], 24)
        self.assertEqual(by_name["Events.wfc_solve_ready"], 139)
        self.assertEqual(by_name["Events.settlement_stamped"], 112)
        self.assertEqual(sby_name["Stage.events.procgen_ready"], 25)
        self.assertEqual(by_name["Events.lightning_strike"], 57)
        self.assertEqual(by_name["Events.swarm_event"], 58)
        self.assertEqual(by_name["Events.anatomy_broken"], 59)
        self.assertEqual(by_name["Events.nav_cut_result"], 170)
        self.assertEqual(by_name["Events.goal_reached"], 171)
        self.assertEqual(by_name["Events.tile_rebuilt"], 172)
        self.assertEqual(by_name["Events.perception_alert"], 173)
        self.assertEqual(sby_name["Stage.events.cinema_cut"], 26)
        self.assertEqual(sby_name["Stage.events.waterline_changed"], 27)
        self.assertEqual(sby_name["Stage.events.drr_tier_changed"], 28)
        ev_by_name = {e["name"]: e for e in self.idl["events"]}
        self.assertIn("operation: string", ev_by_name["Events.mount_result"]["payload_fields"])
        self.assertEqual(ev_by_name["Events.nav_cut_result"]["keyed_result_for"], "Nav.request_nav_cut")
        for flat, alias in (("Events.phase", "Events.Combat.phase"),
                            ("Events.item_added", "Events.Inventory.item_added"),
                            ("Events.action_pressed", "Events.Coop.action_pressed")):
            self.assertEqual(list(api.search(alias, "sim")), list(api.search(flat, "sim")))
            self.assertIsNone(api.when_key_error(alias, self.members, "sim"))

    def test_generated_v51_types_strict_zero_any_units_enums_and_6_state_rule_fsm(self):
        rendered = api.generate_types(self.idl, write=False)
        self.assertEqual(set(rendered), {"v5_sim.d.luau", "v5_stage.d.luau", "v5_cook.d.luau", "v5_test.d.luau"})
        for filename, content in rendered.items():
            path = api.LUAU_TYPES_DIR / filename
            self.assertEqual(path.read_text(encoding="utf-8"), content, filename)
            self.assertTrue(content.startswith("--!strict\n"), filename)
            # Decision B4 allows one `any`: the element of a scheme payload depends on the scheme kind.
            payload = "read payload: BitMask64<any>?"
            self.assertEqual(content.count(payload), filename in ("v5_sim.d.luau", "v5_test.d.luau"), filename)
            self.assertNotRegex(content.replace(payload, ""), r"\b(?:any|unknown|PodMap|PodView|DefinitionSpec)\b", filename)
            self.assertNotIn("(...)", content, filename)
            self.assertNotIn("??", content, filename)
        sim_d = rendered["v5_sim.d.luau"]
        for token in (
            "export type Meters = number", "export type Seconds = number", "export type Norm01 = number",
            "export type Ticks = number", "export type Q8 = number",
            "export type Kilograms = number", "export type MetersPerSec = number", "export type RadPerSec = number",
            "export type Newtons = number", "export type NewtonSeconds = number", "export type NewtonMeters = number",
            "export type Joules = number",
            "export type DamageChannel =", "export type MoveMode =", "export type JointKind =",
            "export type MotionType =", "export type CcdMode =", "export type ShapeKind =",
            "export type ForceFieldKind =", "export type VehicleArchetype =", "export type RagdollBodyMode =",
            "export type CollisionLayer = number", "export type CollisionMask = BitMask64<CollisionLayer>",
            "declare CollisionLayer:", "read WORLD_STATIC: CollisionLayer",
            "export type BitMask64<T> = setmetatable<", "declare BitMask:",
            "MontageHandle | AudioHandle | WorldHandle",
            "RigidBody | JointHandle | SensorVolume | Vehicle | MovingPlatform | WeldGraph | ForceFieldHandle | DestructibleHandle | Contraption",
            "export type QueryHit<T> =", "read each: (self: QueryBuilder<T>, fn: (QueryHit<T>) -> ()) -> ()",
            "read operation: string,",
            "export type BatchView =", "read hp_buf: buffer", "read poise_buf: buffer", "read entity_buf: buffer",
            "export type PhysicsBatchView =",
            "export type RuleAtomic<T>", "export type RuleConfirmed<T>", "export type RulePrioritized<T>",
            "export type RuleCooled<T>", "export type RuleFiltered<T>", "export type RuleBuilder<T>",
            "declare Character:", "declare Timer:", "read define:", "read arm:",
            "read CMD_IMPULSE: number", "read RAY_REQ_STRIDE: number", "read submit_batch:",
            "declare extern type StructRef64 with end", "declare extern type KernelHandle64 with end",
            "export type RollbackTier =", "export type JobPhase =", "export type JobOrder =",
            "export type JobOverflowPolicy =", "export type StructFieldType =",
            "declare Struct:", "declare Jobs:", "declare KernelMath:",
            "export type SoaTableView<T = StructRef64> =",
            "export type SimKernelFn<T = StructRef64, U = JobUniforms> =",
            "read table: <T>(name: string) -> SoaTableView<T>,",
            "read bind_world_table: <T>(table_key: string) -> SoaTableView<T>,",
            "read define: <T, U>(name: string, opts: SimJobOpts, kernel: SimKernelFn<T, U>) -> KernelHandle64,",
            "read SIM_CMD_STRIDE: number", "read enqueue_s2:", "read philox_unit_f32:",
            # v5.5 units, enums, handles & constants
            "export type Bps = number", "export type CurrencyQ16 = number", "export type SimDays = number",
            "export type SimMinutes = number", "export type SimYears = number", "export type AxisQ15 = number",
            "export type PolityForm =", "export type LawModality =", "export type SanctionKind =",
            "export type TreatyKind =", "export type NeedKind =", "export type SocialAxis =",
            "export type SocialStatus =", "export type RoutineActivity =", "export type CommodityClass =",
            "export type MarketOrderSide =", "export type FieldChannel =", "export type SeasonKind =",
            "export type TimeSkipMode =", "export type WorldForgePreset =",
            "declare extern type PolityId with end", "declare extern type DistrictId with end",
            "declare extern type VenueId with end", "declare extern type HouseholdId with end",
            "declare extern type EnterpriseId with end", "declare extern type WarrantId with end",
            "declare extern type ContractId with end", "declare extern type PortalHandle with end",
            "declare extern type SquadId with end", "export type MetricId = number | string",
            "export type StatuteKey = string | number", "read CITIZEN_STATE_STRIDE: number",
            "read MARKET_ROW_STRIDE: number", "read POLITY_STATE_STRIDE: number",
            # v5.8 Pillar-02 units/errors/enums/handles/strides
            '"nav_pending"', '"nav_blocked_temp"',
            "declare extern type NavCutHandle with end", "declare extern type FlowFieldHandle with end",
            "declare extern type SwarmHandle with end", "declare extern type FluidStrandHandle with end",
            "declare extern type ClothPinHandle with end",
            "export type WaterSurfaceState =", "export type ShelterClass =", "export type WeatherPreset =",
            "export type NavCutShape =", "export type NavTileStatus =", "export type SenseKind =",
            "export type VocalBand =", "export type PetStance =", "export type FlightMode =",
            "export type SwarmCmdKind =", "export type MountBondKind =", "declare SensoryOcclusionBit:",
            "read WATER_WIND_SAMPLE_STRIDE: number", "read NAV_PATH_REQ_STRIDE: number",
            "read EQS_REQ_STRIDE: number", "read SENSORY_REPORT_STRIDE: number",
            "read SWARM_STATE_STRIDE: number", "read SPELL_IMPULSE_CMD_STRIDE: number",
        ):
            self.assertIn(token, sim_d)
        for keyed_ev in ("mount_result", "affordance_result", "joint_result", "body_result", "sensor_result", "fact_result", "emergent_result", "nav_cut_result"):
            self.assertRegex(sim_d, rf'read {keyed_ev}: Signal<[^>]+, "{keyed_ev}", \{{ key: string \}}>')
        stage_d = rendered["v5_stage.d.luau"]
        for token in (
            'read tick_receipts: DirectStageSignal<StageTickReceipts, "tick_receipts">',
            "read chooser_mask: BitMask64<ChooserTag>", "read external_party: CitizenId",
            "read is_shatter: boolean?", "read player_slot: PlayerSlotId?",
            "export type PoseCadence =", "read batch_submit:", "read set_motion_db:",
            "read set_facial_weights_buf:", "read bind_viewmodel:", "read format_args:",
            "read anim_notify:", "read frame_render:", "read display_changed:",
            "read physics_contact_fx:", "read cloth_response:",
            "export type Nits = number", "export type Kelvin = number", "export type Ev100 = number",
            "export type Millimeters = number", "export type FStop = number", "export type ColorRgba32 = number",
            "export type RenderWorkflow =", "export type Tonemapper =", "export type SkyModel =",
            "export type UpscalerMode =", "export type GiQuality =", "export type DecalBlend =",
            "export type ImpactFrameKind =", "export type DebugViewMode =",
            "export type ResponseLevel =", "export type PhysicsDebugFlag = number", "declare PhysicsDebugFlag:",
            "read contacts_buf: buffer", "read set_physics_overlay:", "read draw_polyline_buf:",
            "export type StageCmdOp =", "read jobs: {", "read STAGE_CMD_STRIDE: number",
            "export type StageSoaTableView<T = StructRef64> =",
            "export type StageKernelFn<T = StructRef64, U = StageJobUniforms> =",
            "read table: <T>(name: string) -> StageSoaTableView<T>,",
            "read define: <T, U>(name: string, opts: StageJobOpts, kernel: StageKernelFn<T, U>) -> KernelHandle64,",
            "read STG_LIGHT_UPDATE: number", "read submit_cmds:",
            "declare extern type LightHandle with end", "declare extern type DecalHandle with end",
            "declare extern type MaterialInstHandle with end", "declare extern type MeshBatchHandle with end",
            "declare MaterialParam:", "read ROUGHNESS: number",
            "export type LivingDebugFlag = number", "declare LivingDebugFlag:",
            "read living_world_receipts:", "read market_ticker:", "read polity_border_changed:", "read time_skip_progress:",
            "read set_living_world_overlay:", "read draw_living_batch:", "read submit_pins_batch:",
            "read MAP_PIN_STRIDE: number", "read worldsim_stats_fast:",
            # v5.8 Pillar-02 Stage enums/handles/AtmoSkySpec fix/events/strides
            '"dynamic_action" | "rational"', "read aerial_perspective_m: Meters?",
            "declare extern type RibbonHandle with end", "declare extern type CinemaTrackHandle with end",
            "declare extern type WindVolumeHandle with end", "declare extern type FluidStrandHandle with end",
            "declare extern type ClothPinHandle with end",
            "export type CinemaGrammarShot =", "export type CinemaAspect =", "export type WaterlineState =",
            "declare RenderCapFlag:", "declare ClothPinSlot:",
            "read cinema_cut:", "read waterline_changed:", "read drr_tier_changed:",
            "read HERO_LIGHT_RIG_STRIDE: number", "read INTERACT_SPLAT_STRIDE: number",
            "read SWARM_INSTANCE_STRIDE: number", "read CROWD_INSTANCE_STRIDE: number",
            "read VFX_SPAWN_CMD_STRIDE: number", "read ANIM_CMD_STRIDE: number",
            "read CINEMA_TRACK_CMD_STRIDE: number",
        ):
            self.assertIn(token, stage_d)
        cook_d = rendered["v5_cook.d.luau"]
        self.assertIn("export type PhysicsMaterialSpec =", cook_d)
        self.assertIn("export type VehicleDefSpec =", cook_d)
        self.assertIn("export type DestructibleDefSpec =", cook_d)
        self.assertIn("export type RagdollProfileSpec =", cook_d)
        self.assertIn("export type ValueStructSpec =", cook_d)
        self.assertIn("export type SoaTableSpec =", cook_d)
        self.assertIn("export type StageSoaTableSpec =", cook_d)
        for lw_spec in (
            "SocietyDefSpec", "DeonticRuleSpec", "RoutineDefSpec", "CommodityDefSpec",
            "MarketDefSpec", "TreatyTemplateSpec", "BiomeDefSpec", "SpeciesDefSpec",
            "FieldChannelDefSpec", "WorldForgePresetSpec", "EmergentQuestSpec",
        ):
            self.assertIn(f"export type {lw_spec} =", cook_d)
        self.assertIn("read intimacy_presentation: IntimacyPresentation", cook_d)
        self.assertIn('"strict_witness_law"', cook_d)
        self.assertIn('"adaptive_contextual"', cook_d)
        self.assertIn('"ModifyWeightMul"', cook_d)
        self.assertIn("read mobile_compatible: boolean?", cook_d)
        self.assertIn("read social_norm_enforcement: SocialNormMode?", cook_d)
        self.assertIn("read tutorial_hint_mode: TutorialHintMode?", cook_d)
        self.assertIn("((key: string, spec: ActionDefSpec) -> ()) & ((spec: ActionBundleSpec) -> ())", cook_d)
        self.assertIn("((target: string, ops: { PatchOpSpec }) -> ()) & ((spec: PatchTableSpec) -> ())", cook_d)
        test_d = rendered["v5_test.d.luau"]
        self.assertIn("read max_vm_kib: number?", test_d)
        self.assertIn("read max_bb_slots: number?", test_d)
        for p2_spec in (
            "MountProfileSpec", "SwarmArchetypeSpec", "MovieSequenceSpec",
            "CutinPresetSpec", "AnimChooserSpec", "IkRigSpec",
        ):
            self.assertIn(f"export type {p2_spec} =", cook_d)

    def test_ai_packs_strictly_under_16kib_sarif_diagnostics_and_short_grants(self):
        packs = api.ai_packs(self.idl)
        self.assertEqual(set(packs), {
            "v5-core", "v5-sim", "v5-stage", "v5-anim", "v5-ecs", "v5-cook-test",
            "v5-diagnostics", "v5-diagnostics-ext", "v5-render", "v5-physics", "v5-jobs-structs",
            "v5-living-world", "v5-polity-economy",
            "v5-ui-audio-a11y", "v5-studio-debug-coop", "v5-procgen-graphics",
            "v5-world-nav-creatures", "v5-cinema-vfx-env",
        })
        for name, data in packs.items():
            self.assertLessEqual(len(data), 16_384, f"AI pack {name} exceeds 16 KiB ({len(data)} B)")
        self.assertIn("Save.state_v2", packs["v5-polity-economy"].decode("utf-8"))
        self.assertIn("Stage.mesh.pack_vertex_ml16", packs["v5-procgen-graphics"].decode("utf-8"))
        self.assertIn("Nav.request_nav_cut", packs["v5-world-nav-creatures"].decode("utf-8"))
        self.assertIn("Stage.cinema.seek_rational_i64", packs["v5-cinema-vfx-env"].decode("utf-8"))
        for name in ("v5-jobs-structs", "v5-living-world"):
            self.assertIn(b"need both `sapphire.flow` and `sapphire.social`", packs[name])
            self.assertIn(b"Only `Social.submit_batch` applies them", packs[name])
        # Verify 100% (55/55) non-legacy domain coverage + 0 dropped Pillar-02 members across the 18 AI packs!
        pack_corpus = "\n".join(d.decode("utf-8") for d in packs.values())
        non_legacy_doms = [d["namespace"] for d in self.idl["sim_domains"] if d["mode"] != "legacy"] + [d["namespace"] for d in self.idl["stage_domains"]]
        self.assertEqual(len(non_legacy_doms), 55)
        for dom in non_legacy_doms:
            self.assertIn(dom, pack_corpus, f"AI packs missing domain {dom}")
        p2_doms = {
            "sapphire.world", "sapphire.nav", "sapphire.ai", "sapphire.mounts", "sapphire.fields", "sapphire.living",
            "Stage.render", "Stage.light", "Stage.post", "Stage.material", "Stage.mesh", "Stage.decal", "Stage.vfx",
            "Stage.anim", "Stage.cinema", "Stage.sim_read", "Stage.map", "Stage.camera", "Stage.photo",
        }
        for m in self.idl["members"]:
            if m["domain"] in p2_doms or m.get("since_version") == "5.8":
                self.assertIn(m["signature"], pack_corpus, f"AI packs truncated member {m['name']}")
        self.assertEqual(len(api.SAP_DIAGNOSTICS), 72)
        for i in range(1, 73):
            self.assertIn(f"SAP{i:03d}", api.SAP_DIAGNOSTICS)

        # Unified short --@grants parsing (incl. v5.2 Stage.{render,light,post,mesh,decal}).
        mode, grants = api.parse_grants_header("--!strict\n--@sim\n--@grants world, combat, character, ai\n")
        self.assertEqual(mode, "sim")
        self.assertEqual(grants, ["sapphire.world", "sapphire.combat", "sapphire.physics", "sapphire.ai"])
        mode_s, grants_s = api.parse_grants_header("--!strict\n--@stage\n--@grants anim, ui, Stage.vfx, light, post, mesh, decal\n")
        self.assertEqual((mode_s, grants_s), ("stage", [
            "Stage.anim", "Stage.ui", "Stage.vfx", "Stage.light", "Stage.post", "Stage.mesh", "Stage.decal",
        ]))

        # SARIF linter catches SAP002, SAP019, SAP020, SAP021, SAP022, SAP023, SAP024 with engine hints.
        bad_src = (
            "--!strict\n--@sim\n--@grants world\n"
            'Rule.on(Events.World.beat, function()\n'
            '  for k, v in pairs({}) do end\n'
            '  Timer.after(10, function() end)\n'
            '  World.add_counter("votes", 1)\n'
            '  if World.counter("votes") > 1 then end\n'
            '  Stage.light.set_sun({})\n'
            'end)\n'
        )
        findings = api.lint_source(bad_src, filename="bad.luau")
        codes = {f["code"] for f in findings}
        self.assertTrue({"SAP002", "SAP019", "SAP020", "SAP021"} <= codes, codes)
        bad_stage = (
            "--!strict\n--@stage\n--@grants render, light, post, material\n"
            "for i = 1, 10 do\n"
            "  Stage.light.update_light(h, 1.0, 2.0)\n"
            "end\n"
            "Stage.post.set_bokeh_dof({ enabled = true })\n"
            'local bad_mat = { wgsl_source = "@fragment fn main() {}" }\n'
        )
        stage_codes = {f["code"] for f in api.lint_source(bad_stage, filename="bad_stage.luau")}
        self.assertTrue({"SAP022", "SAP023", "SAP024"} <= stage_codes, stage_codes)
        # SAP025-SAP028 negative lint checks
        bad_phys_sim = (
            "--!strict\n--@sim\n--@grants physics, vehicles, events\n"
            "local cache = {}\n"
            "local pending = 0\n"
            "Rule.on(Events.Physics.post_step, function()\n"
            "  for i = 1, 16 do\n"
            "    Physics.impulse(body, vector.zero)\n"
            "  end\n"
            '  Physics.create_joint("distance", a, b, {})\n'
            "  Vehicles.platform_pose_f64(plat)\n"
            '  Physics.raycast(vector.zero, vector.create(0, -1, 0), 10.0, "grapple_anchor")\n'
            "  cache[1] = body\n"
            "  pending = 1\n"
            "end)\n"
        )
        phys_codes = {f["code"] for f in api.lint_source(bad_phys_sim, filename="bad_phys.luau")}
        self.assertTrue({"SAP025", "SAP026", "SAP027", "SAP028"} <= phys_codes, phys_codes)
        bad_phys_stage = (
            "--!strict\n--@stage\n--@grants debug\n"
            "Stage.debug.set_physics_overlay(PhysicsDebugFlag.mask(PhysicsDebugFlag.COLLIDERS))\n"
        )
        phys_stage_codes = {f["code"] for f in api.lint_source(bad_phys_stage, filename="bad_phys_stage.luau")}
        self.assertIn("SAP028", phys_stage_codes)
        # A handle in Save.state_v2 is rollback state only, so its field must be optional.
        state = '--!strict\n--@sim\n--@grants save\nlocal s = Save.state_v2("s", 1, {\n    n = 0,\n    joint = %s,\n})\n%s'
        for value, rest, expected in (("nil :: JointHandle?", "", []), ("nil :: JointHandle", "", [6]),
                                      ("(nil :: any) :: ZoneHandle", "", [6]), ("0 :: number", "", []),
                                      ("nil", "local row = { joint = nil :: JointHandle }\n", [])):
            with self.subTest(value=value):
                rows = api.lint_source(state % (value, rest))
                self.assertEqual([f["line"] for f in rows if f["code"] == "SAP028"], expected)
        # SAP029-SAP042 v5.4 compute-jobs & value-struct negative lint checks
        bad_jobs_sim = (
            "--!strict\n--@sim\n--@grants flow, physics, combat, events\n"
            "--@job(phase=\"post_physics\")\n"
            'local k = Jobs.define("self_job", { after = { "self_job" }, max_rays_per_chunk = 96, ugc_chunk_fuel_cap = 20000, overflow = "fail_deterministic", access = "read_write", max_cmds_per_chunk_mc = 128 }, function(lane, uniforms, cmds)\n'
            "  local t = table.create(4)\n"
            "  for i = 1, 128 do end\n"
            "  local a = math.sin(1.0)\n"
            '  World.set_flag("bad", true)\n'
            '  Social.record_fact({})\n'
            "  local _ = Stage.jobs.fuel_remaining()\n"
            "end)\n"
            "local _ = Handle64.index(struct_ref)\n"
        )
        jobs_sim_codes = {f["code"] for f in api.lint_source(bad_jobs_sim, filename="bad_jobs_sim.luau")}
        self.assertTrue(
            {"SAP029", "SAP030", "SAP031", "SAP032", "SAP033", "SAP034", "SAP036", "SAP037", "SAP038", "SAP039", "SAP040", "SAP042"} <= jobs_sim_codes,
            jobs_sim_codes,
        )
        bad_jobs_cook = (
            "--!strict\n--@cook\n--@grants define\n"
            'Define.value_struct("Bad", { fields = { { name = "s", kind = "string" } } })\n'
        )
        self.assertIn("SAP035", {f["code"] for f in api.lint_source(bad_jobs_cook, filename="bad_cook.luau")})
        bad_jobs_stage = (
            "--!strict\n--@stage\n--@grants render, light\n"
            'local sk = Stage.jobs.define("bad_l5", { max_cmds_per_chunk_mc = 32, max_cmds_per_chunk_da = 64 }, function(lane, u, cmds)\n'
            '  local _ = Struct.table("seekers")\n'
            "  cmds:emit(Stage.jobs.STG_LIGHT_UPDATE, 1, vector.zero)\n"
            "end)\n"
        )
        jobs_stage_codes = {f["code"] for f in api.lint_source(bad_jobs_stage, filename="bad_jobs_stage.luau")}
        self.assertTrue({"SAP041", "SAP042"} <= jobs_stage_codes, jobs_stage_codes)

        # Wave 3B-1 targeted probes for all 7 SAP029-SAP042 linter edge cases (#195 P1 #1):
        # 1. SAP042 comment bypass (-- ST8 in comment MUST STILL fail SAP042!)
        st8_comment_bypass = (
            "--!strict\n--@stage\n--@grants render, light\n"
            "-- ST8 comment alone is not a strobe guard\n"
            'local k = Stage.jobs.define("l5", { max_cmds_per_chunk_mc = 16, max_cmds_per_chunk_da = 64 }, function(b, u, cmds)\n'
            "  cmds:emit(Stage.jobs.STG_LIGHT_UPDATE, 1, vector.zero)\n"
            "end)\n"
        )
        self.assertIn("SAP042", {f["code"] for f in api.lint_source(st8_comment_bypass, filename="st8_bypass.luau")})
        # 2. SAP042 real Stage.post.strobe_budget() WITHOUT ST8 comment MUST PASS (0 findings)!
        st8_real_guard = (
            "--!strict\n--@stage\n--@grants render, light, post, events\n"
            'local k = Stage.jobs.define("l5", { max_cmds_per_chunk_mc = 16, max_cmds_per_chunk_da = 64 }, function(b, u, cmds)\n'
            "  if u.ok then cmds:emit(Stage.jobs.STG_LIGHT_UPDATE, 1, vector.zero) end\n"
            "end)\n"
            "Stage.events.frame_render(function()\n"
            "  local ok = Stage.post.strobe_budget().reduced_flashes_active == false\n"
            "end)\n"
        )
        self.assertEqual(api.lint_source(st8_real_guard, filename="st8_real.luau"), [])
        # 3. SAP040 spaced -- @job(...) and -- @stage @job(...) annotations + multi-line define missing caps
        for ann_src in (
            '--!strict\n--@sim\n--@grants flow\n-- @job(phase="post_physics")\nlocal k = Jobs.define("j", { max_cmds_per_chunk_mc = 32, max_cmds_per_chunk_da = 64 }, function(s, u, cmds) end)\n',
            '--!strict\n--@stage\n--@grants render\n-- @stage @job(phase="pre_extract")\nlocal k = Stage.jobs.define("j", { max_cmds_per_chunk_mc = 32, max_cmds_per_chunk_da = 64 }, function(b, u, cmds) end)\n',
            '--!strict\n--@sim\n--@grants flow\nlocal k = Jobs.define("j", {\n  phase = "post_physics",\n}, function(s, u, cmds) end)\n',
        ):
            self.assertIn("SAP040", {f["code"] for f in api.lint_source(ann_src, filename="sap040.luau")})
        # 4. Multi-line SAP037 cyclic `after` + multi-line SAP039 fail_deterministic on read_write
        multiline_dag_rb = (
            "--!strict\n--@sim\n--@grants flow\n"
            'local k = Jobs.define("ml_job", {\n'
            '  max_cmds_per_chunk_mc = 32,\n'
            '  max_cmds_per_chunk_da = 64,\n'
            '  after = { "ml_job" },\n'
            '  overflow = "fail_deterministic",\n'
            '  access = "read_write",\n'
            "}, function(s, u, cmds)\n"
            "  local alloc = { x = 1 }\n"
            "end)\n"
            "local _ = Handle64.kind(struct_ref)\n"
        )
        ml_codes = {f["code"] for f in api.lint_source(multiline_dag_rb, filename="ml.luau")}
        self.assertTrue({"SAP029", "SAP036", "SAP037", "SAP039"} <= ml_codes, ml_codes)
        # 5. SAP039: neither option has an executor yet, so each is refused alone, on its own line, whatever else is set.
        job = ('--!strict\n--@sim\n--@grants flow\nlocal k = Jobs.define("j", {\n'
               "  max_cmds_per_chunk_mc = 32,\n  max_cmds_per_chunk_da = 64,\n%s}, function(s, u, cmds) end)\n")
        table = ('--!strict\n--@cook\n--@grants define\nDefine.soa_table("t", {\n'
                 '  struct_name = "S", capacity_mc = 64, capacity_da = 64,\n  rollback = "confirmed_only",\n%s})\n')
        fail, double = '  overflow = "fail_deterministic",\n', "  double_buffered = true,\n"
        for name, source, lines, option in (
                ("fail_deterministic alone", job % fail, [7], "fail_deterministic"),
                ("fail_deterministic on a read job", job % (fail + '  access = "read",\n'), [7], "fail_deterministic"),
                ("double_buffered alone", table % double, [7], "double_buffered"),
                ("both in one file", job % fail + double.strip(" ,\n") + "\n", [7, 9], "not available yet"),
                ("bracket key", job % '  ["overflow"] = "fail_deterministic",\n', [7], "fail_deterministic"),
                ("parenthesised string", job % '  overflow = ("fail_deterministic"),\n', [7], "fail_deterministic"),
                ("long string", job % "  overflow = [[fail_deterministic]],\n", [7], "fail_deterministic"),
                ("bracket key, double_buffered", table % '  ["double_buffered"] = true,\n', [7], "double_buffered"),
                ("local passed on", "local double_buffered = true\n" + table % "  double_buffered = double_buffered,\n",
                 [1], "double_buffered"),
                ("typed local", "local double_buffered: boolean = true\n" + table % "", [1], "double_buffered"),
                ("inside a string", job % "" + """print('overflow = "fail_deterministic", double_buffered = true')\n""", [], ""),
                ("comparison", job % "" + 'print(x.overflow == "fail_deterministic", y.double_buffered == true)\n', [], ""),
                ("clamp_canonical", job % '  overflow = "clamp_canonical",\n', [], ""),
                ("not double_buffered", table % "  double_buffered = false,\n", [], ""),
                ("only in a comment", job % ("  --" + fail + "  --" + double), [], "")):
            with self.subTest(name):
                rows = [f for f in api.lint_source(source, filename="sap039.luau") if f["code"] == "SAP039"]
                self.assertEqual([f["line"] for f in rows], lines)
                for f in rows:
                    self.assertIn(option, f["message"])
                    self.assertIn('not available yet; use "clamp_canonical"', f["message"])

        # v5.5 Linter fixes (SAP001 full Sim list, nested if..end loop_depth, SAP035 Stage.define.value_struct, SAP038 RO LW job)
        # and SAP043-SAP050 negative probes!
        stage_lw_leak = "--!strict\n--@stage\n--@grants sim_read\nSocial.submit_batch(buf, 1)\nPolitics.declare_war(p, {})\n"
        self.assertIn("SAP001", {f["code"] for f in api.lint_source(stage_lw_leak, filename="stage_leak.luau")})
        nested_if_loop = (
            "--!strict\n--@sim\n--@grants physics, social\n"
            "for i = 1, 16 do\n"
            "  if i > 2 then\n"
            "    local x = i\n"
            "  end\n"
            "  Physics.impulse(body, vector.zero)\n"
            "  Social.sfdb_axis(a, b, 0)\n"
            "end\n"
        )
        nested_codes = {f["code"] for f in api.lint_source(nested_if_loop, filename="nested_loop.luau")}
        self.assertTrue({"SAP025", "SAP043"} <= nested_codes, nested_codes)
        bad_stage_struct = (
            "--!strict\n--@cook\n--@grants Stage.define\n"
            'Stage.define.value_struct("Bad", { fields = { { name = "s", kind = "string" } } })\n'
        )
        self.assertIn("SAP035", {f["code"] for f in api.lint_source(bad_stage_struct, filename="bad_stage_struct.luau")})
        ro_lw_job = (
            "--!strict\n--@sim\n--@grants flow, social, fields\n"
            'local k = Jobs.define("ro_lw", { max_cmds_per_chunk_mc = 32, max_cmds_per_chunk_da = 64 }, function(lane, u, cmds)\n'
            '  local n = Social.read_citizens_batch(idsBuf, outBuf, 4)\n'
            '  local f = Fields.sample_batch(fldBuf, 4)\n'
            "end)\n"
        )
        self.assertEqual(api.lint_source(ro_lw_job, filename="ro_lw_job.luau"), [])
        bad_v55_sim = (
            "--!strict\n--@sim\n--@grants world, social, economy, politics, events\n"
            "Rule.on(Events.World.beat, function(ev)\n"
            '  local _ = Economy.market_price("grain", 1)\n'
            '  World.time_skip_checked(7, "analytical_exact")\n'
            '  local f = Social.record_fact(speaker, { kind = "oath", key = "k" })\n'
            "  Politics.jurisdiction_at_fast(42)\n"
            "  Events.after(10, function() end)\n"
            '  Politics.file_warrant(p, c, Handle64.fact(99), "s1")\n'
            "end)\n"
            "Rule.on(Events.Social.fact_learned, { confirmed_only = true }, function(ev)\n"
            "end)\n"
        )
        v55_sim_codes = {f["code"] for f in api.lint_source(bad_v55_sim, filename="bad_v55_sim.luau")}
        self.assertTrue({"SAP044", "SAP045", "SAP046", "SAP047", "SAP049", "SAP050"} <= v55_sim_codes, v55_sim_codes)
        bad_v55_stage = (
            "--!strict\n--@stage\n--@grants debug, profiler\n"
            "Stage.debug.set_living_world_overlay(LivingDebugFlag.mask(LivingDebugFlag.MARKETS))\n"
            "Stage.profiler.worldsim_stats_fast()\n"
        )
        self.assertIn("SAP048", {f["code"] for f in api.lint_source(bad_v55_stage, filename="bad_v55_stage.luau")})
        bad_wf_cook = (
            "--!strict\n--@cook\n--@grants define\n"
            'Define.worldforge_preset({ key = "p", preset = "high_fantasy", history_years = 10, seed = math.random(1, 99), realms = {}, polities = {} })\n'
        )
        self.assertIn("SAP050", {f["code"] for f in api.lint_source(bad_wf_cook, filename="bad_wf_cook.luau")})

        # v5.6 wired SAP007, SAP014 & new SAP051-SAP058 negative probes!
        bad_v56_stage = (
            "--!strict\n--@stage\n--@grants ui, audio, a11y, input, debug, studio, profiler, events\n"
            "Stage.profiler.begin_zone(\"leak\")\n"
            "Stage.studio.begin_tx(\"unclosed\")\n"
            "Stage.events.frame_ui(function(ev)\n"
            "  Stage.ui.bind_target(\"t\", { hp = \"hp\" })\n"
            "  Stage.ui.request_consent_dialog({ kind = \"x\" })\n"
            "  local _ = Stage.audio.beat_info()\n"
            "  local _ = Stage.profiler.render_graph_stats()\n"
            "  for i = 1, 8 do\n"
            "    Stage.audio.post_event(\"sfx:hit\", ev.focus_pos)\n"
            "  end\n"
            "  Stage.ui.show_toast(\"k\", \"Hardcoded English\", 1.0)\n"
            "  Stage.ui.pack_spring_cmd(buf, 0, 1, 0, 1, 0, 100, 10, 0x8000)\n"
            "  Stage.a11y.pack_node_cmd(buf, 0, 1, 0, 0, 2, 1, 0, 0, 10, 10)\n"
            "  Stage.ui.set_focus(\"btn\")\n"
            "  Stage.input.play_haptic_curve(2, buf)\n"
            "end)\n"
        )
        v56_stage_codes = {f["code"] for f in api.lint_source(bad_v56_stage, filename="bad_v56_stage.luau")}
        self.assertTrue(
            {"SAP007", "SAP014", "SAP051", "SAP052", "SAP053", "SAP054", "SAP055", "SAP058"} <= v56_stage_codes,
            v56_stage_codes,
        )
        bad_v56_sim = (
            "--!strict\n--@sim\n--@grants coop, save, ugc, events\n"
            "Rule.on(Events.World.beat, function()\n"
            "  Save.request_checkpoint(\"unconfirmed\")\n"
            "  Coop.request_calendar_vote(3, \"analytical_exact\")\n"
            "  Ugc.import_blueprint(\"bp\")\n"
            "  local _ = Coop.player_at(0)\n"
            "  local _ = Stage.sim_read.coop_net_telemetry_fast()\n"
            "end)\n"
        )
        v56_sim_codes = {f["code"] for f in api.lint_source(bad_v56_sim, filename="bad_v56_sim.luau")}
        self.assertTrue({"SAP056", "SAP057", "SAP058"} <= v56_sim_codes, v56_sim_codes)
        bad_v56_cook = (
            "--!strict\n--@cook\n--@grants define\n"
            'Define.liveops_schedule({ key = "s", content_revision = os.time(), windows = {} })\n'
        )
        self.assertIn("SAP057", {f["code"] for f in api.lint_source(bad_v56_cook, filename="bad_v56_cook.luau")})

        # v5.7 SAP024 upgrade & SAP059-SAP064 negative probes!
        bad_v57_stage = (
            "--!strict\n--@stage\n--@grants mesh, render, events\n"
            "local m = Stage.mesh.create_dynamic_mesh(80000, 120000)\n"
            'local t = Stage.render.create_dynamic_texture(2048, 2048, "rgba8_unorm")\n'
            'Stage.render.dispatch_compute("@compute @workgroup_size(8) fn main() {}", 1, 1, 1, bindBuf, paramBuf)\n'
            "buffer.writeu16(bindBuf, 26, 0x4000)\n"
        )
        v57_stage_codes = {f["code"] for f in api.lint_source(bad_v57_stage, filename="bad_v57_stage.luau")}
        self.assertTrue({"SAP024", "SAP059", "SAP060", "SAP061"} <= v57_stage_codes, v57_stage_codes)

        bad_v57_sim = (
            "--!strict\n--@sim\n--@grants flow, craft, politics, events\n"
            "local leak: DynamicMeshHandle? = nil\n"
            "Rule.on(Events.World.beat, function()\n"
            "  local _ = math.noise(1.0, 2.0)\n"
            "  for y = 1, 8 do\n"
            "    for x = 1, 8 do\n"
            "      local _ = KernelMath.noise_grad2_q16(1, x, y)\n"
            "    end\n"
            "  end\n"
            '  local s = Craft.solve_wfc("r", math.random(1, 99), vector.create(4, 1, 4))\n'
            "  local _ = Craft.wfc_result_buf(s, outBuf, 16)\n"
            '  Politics.stamp_modular_settlement(polity, "bp", vector.zero, 1)\n'
            "end)\n"
        )
        v57_sim_codes = {f["code"] for f in api.lint_source(bad_v57_sim, filename="bad_v57_sim.luau")}
        self.assertTrue({"SAP060", "SAP062", "SAP063"} <= v57_sim_codes, v57_sim_codes)

        bad_v57_cook = (
            "--!strict\n--@cook\n--@grants define, Stage.define\n"
            'local trust_tier = "ugc"\n'
            'Define.terrain_graph("tg", { seed = math.random(1, 10), max_octaves = 12, nodes = { { id = "n1", op = "fbm2", inputs = { "n1" } } } })\n'
            'Stage.define.compute_kernel("ck", { wgsl_asset = "pack:a.wgsl", entry_point = "cs", workgroup_sram_bytes = 8192, ssbo_bindings = 8, tiers = { "ML", "DH" }, readback = true })\n'
        )
        v57_cook_codes = {f["code"] for f in api.lint_source(bad_v57_cook, filename="bad_v57_cook.luau")}
        self.assertTrue({"SAP024", "SAP060", "SAP061", "SAP064"} <= v57_cook_codes, v57_cook_codes)

        # Single-quote & arbitrary-buffer-name bypass regressions for SAP024/SAP060/SAP061/SAP064!
        bypass_cases = (
            ("SAP024", "--!strict\n--@cook\n--@grants Stage.define\nStage.define.compute_kernel('p:k', { wgsl_asset='pack:k.wgsl', entry_point='cs', tiers={'ML','DH'}, mobile_fallback='stage_job_simd', readback=false })\n"),
            ("SAP024", "--!strict\n--@cook\n--@grants Stage.define\nStage.define.custom_shader('p:s', { stage='fragment_surface', wgsl_asset='pack:s.wgsl', entry_point='fs', tiers={'MH','DL'}, mobile_fallback='stylized_pbr' })\n"),
            ("SAP024", "--!strict\n--@cook\n--@grants Stage.define\nlocal meta = { trust_tier = 'ugc' }\nStage.define.compute_kernel('p:k', { wgsl_asset='pack:k.wgsl', entry_point='cs', tiers={'DH'}, mobile_fallback='stage_job_simd', readback=false })\n"),
            ("SAP060", "--!strict\n--@cook\n--@grants Stage.define\nStage.define.compute_kernel('p:k', { wgsl_asset='pack:k.wgsl', entry_point='cs', tiers={'DH'}, mobile_fallback='stage_job_simd', readback=true })\n"),
            ("SAP061", "--!strict\n--@cook\n--@grants Stage.define\nStage.define.compute_kernel('p:k', { wgsl_asset='pack:k.wgsl', entry_point='cs', tiers={'DH'}, readback=false })\n"),
            ("SAP064", "--!strict\n--@cook\n--@grants define\nDefine.terrain_graph('g:loop', { seed=1, tile_size_m=64, base_freq_q16=4096, max_octaves=4, nodes={ { id='n1', meta={ k=1 }, inputs={'n1'} } } })\n"),
            ("SAP064", "--!strict\n--@cook\n--@grants define\nDefine.terrain_graph('p:t', { seed=math.random(1, 99), tile_size_m=64, base_freq_q16=4096, max_octaves=4, nodes={} })\n"),
            ("SAP060", "--!strict\n--@stage\n--@grants render\nlocal b = buffer.create(32)\nlocal p = buffer.create(16)\nlocal _t = Stage.render.active_tier()\nbuffer.writeu16(b, 26, 0x4000)\nStage.render.dispatch_compute('p:k', 1, 1, 1, b, p)\n"),
        )
        for expected_code, probe_src in bypass_cases:
            with self.subTest(expected_code=expected_code, probe=probe_src[:64]):
                got_codes = {f["code"] for f in api.lint_source(probe_src, filename="probe.luau")}
                self.assertIn(expected_code, got_codes, f"bypass missed {expected_code}: got {got_codes}")

        # v5.8 SAP065-SAP072 negative & positive Pillar-02 probes!
        bad_v58_sim = (
            "--!strict\n--@sim\n--@grants world, nav, ai, mounts, fields, events\n"
            "Rule.on(Events.World.beat, function()\n"
            "  for i = 1, 8 do\n"
            "    Nav.find_path_buf(p0, p1, buf, 16)\n"
            "    Ai.eqs_query_buf(obs, 'k', p0, buf, 4)\n"
            "    Mounts.command_swarm(obs, 12, 'scatter')\n"
            "  end\n"
            "  local h = World.water_height(10, 20)\n"
            "  local _ = Nav.subscribe_flow_field(p0, 32, 1)\n"
            "  World.set_weather('storm', 0.9, 2.0)\n"
            "  Fields.carve_sdf_batch(cBuf, 512)\n"
            "  Mounts.spawn_swarm('drakes', p0, 500, nil)\n"
            "  Mounts.pack_swarm_cmd(sBuf, 0, sw, 'orbit', p0, nil, 10.0)\n"
            "  buffer.writeu16(sBuf, 30, 0x8000)\n"
            "  Mounts.submit_swarm_cmds_batch(sBuf, 1)\n"
            "  Nav.push_nav_cut('door', {})\n"
            "  local _w = Stage.post.drr_stats_fast()\n"
            "end)\n"
        )
        v58_sim_codes = {f["code"] for f in api.lint_source(bad_v58_sim, filename="bad_v58_sim.luau")}
        self.assertTrue({"SAP065", "SAP067", "SAP068", "SAP070", "SAP071", "SAP072"} <= v58_sim_codes, v58_sim_codes)

        bad_v58_stage = (
            "--!strict\n--@stage\n--@grants render, light, post, cinema, decal, vfx, anim, events\n"
            "Stage.light.set_sky_atmo({ sky_model = 'neutral_physical', aerial_perspective_km = 16000.0 })\n"
            "Stage.events.tick_receipts(function(ev)\n"
            "  for i = 1, 8 do\n"
            "    Stage.vfx.spawn('vfx:spark', ev.pos)\n"
            "    Stage.anim.set_rig_param(ev.target, 1, 0.5)\n"
            "  end\n"
            "  local _ = Stage.light.cluster_stats()\n"
            "  local _b = Stage.post.strobe_budget()\n"
            "  Stage.light.set_hero_rig(ev.target, { key_dir = ev.pos, key_color = ev.pos, key_intensity = 1.0 })\n"
            "  buffer.writeu16(tBuf, 26, 0x8000)\n"
            "  Stage.cinema.submit_track_batch(tBuf, 1)\n"
            "  Stage.decal.spawn_batch(dBuf, 128)\n"
            "  Stage.debug.draw_nav_path({}, 'lime')\n"
            "  local rib = Stage.vfx.try_spawn_ribbon_rail('r', 8, 0.2, true)\n"
            "end)\n"
        )
        v58_stage_codes = {f["code"] for f in api.lint_source(bad_v58_stage, filename="bad_v58_stage.luau")}
        self.assertTrue({"SAP065", "SAP066", "SAP067", "SAP068", "SAP069", "SAP070", "SAP072"} <= v58_stage_codes, v58_stage_codes)
        unguarded_cutin = "--!strict\n--@stage\n--@grants cinema\nStage.cinema.trigger_cutin('cut:finisher', ev.target)\n"
        self.assertIn("SAP069", {f["code"] for f in api.lint_source(unguarded_cutin, filename="cutin_nost8.luau")})

        bad_v58_cook = (
            "--!strict\n--@cook\n--@grants define, Stage.define\n"
            "Define.swarm_archetype('s:over', { max_boids_ml = 500, max_boids_dh = 1000, sep_weight = 1.0, align_weight = 1.0, cohesion_weight = 1.0 })\n"
            "Stage.define.cutin_preset('c:flash', { duration_sec = 0.5, max_flashes = 4, spatial_halo_px = 32, strobe_safe = false })\n"
        )
        v58_cook_codes = {f["code"] for f in api.lint_source(bad_v58_cook, filename="bad_v58_cook.luau")}
        self.assertTrue({"SAP069", "SAP071"} <= v58_cook_codes, v58_cook_codes)

        sarif = api.format_sarif(findings)
        self.assertEqual(sarif["version"], "2.1.0")
        self.assertEqual(sarif["runs"][0]["tool"]["driver"]["version"], api.API_VERSION)
        self.assertEqual(len(sarif["runs"][0]["tool"]["driver"]["rules"]), 72)

    def test_harbor_luau_literal_emits_valid_luau_for_lists_dicts_nil_and_keywords(self):
        self.assertEqual(harbor.luau_literal(None), "nil")
        self.assertEqual(harbor.luau_literal(True), "true")
        self.assertEqual(harbor.luau_literal(["a", "b"]), '{"a", "b"}')
        self.assertEqual(harbor.luau_literal({"end": 1, "ok": [2, False]}), '{["end"] = 1, ok = {2, false}}')
        self.assertEqual(harbor.luau_literal("a\nb\x01"), '"a\\nb\\u{1}"')


class LintAndCommandRegressions(unittest.TestCase):
    """One probe for each linter or command defect that a clean report used to hide."""

    @staticmethod
    def codes(body, header="--!strict\n--@sim\n"):
        return [f["code"] for f in api.lint_source(header + body)]

    def test_missing_grants_are_reported_only_when_the_script_has_a_grant_header(self):
        for member in ("Jobs.dispatch_living_batch", "Struct.bind_world_table"):
            self.assertIn("SAP005", self.codes(member + "()\n", "--!strict\n--@sim\n--@grants flow\n"))
            self.assertNotIn("SAP005", self.codes(member + "()\n", "--!strict\n--@sim\n--@grants flow, social\n"))
        granted = "--!strict\n--@sim\n--@grants world\n"
        self.assertIn("SAP005", self.codes("Politics.declare_war(1, {})\n", granted))
        self.assertIn("SAP005", self.codes("local s = Events.Combat.phase\n", granted))
        self.assertNotIn("SAP005", self.codes('-- Politics.declare_war(1)\nlocal s = "Politics.declare_war(1)"\n', granted))
        self.assertNotIn("SAP005", self.codes("Politics.declare_war(1, {})\n"))
        self.assertNotIn("SAP005", self.codes("Politics.declare_war(1, {})\n", "--!strict\n--@sim\n--@grants politics\n"))
        stage = "--!strict\n--@stage\n--@grants events\n"
        self.assertIn("SAP005", self.codes("Stage.events.sequence_ready(fn)\n", stage))

    def test_unknown_grant_is_a_finding_and_later_files_are_still_checked(self):
        self.assertEqual(self.codes("", "--!strict\n--@sim\n--@grants worlld\n"), ["SAP005"])
        with tempfile.TemporaryDirectory() as work:
            first, second = Path(work) / "a.luau", Path(work) / "b.luau"
            first.write_text("--!strict\n--@sim\n--@grants worlld\n", encoding="utf-8")
            second.write_text("--!strict\n--@sim\nfor k in pairs(t) do end\n", encoding="utf-8")
            run = subprocess.run([sys.executable, api.__file__, "--sarif", str(first), str(second)],
                                 capture_output=True, text=True)
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertEqual([r["ruleId"] for r in json.loads(run.stdout)["runs"][0]["results"]], ["SAP005", "SAP002"])

    def test_comments_and_strings_neither_hide_nor_cause_findings(self):
        self.assertIn("SAP002", self.codes('local s = "a--b"; for k in pairs(t) do end\n'))
        self.assertEqual(self.codes("--[[\nfor k in pairs(t) do end\n]]\n"), [])
        self.assertEqual(self.codes('local s = "any"\n'), [])

    def test_do_blocks_and_if_expressions_keep_the_rule_scope(self):
        rule = "Rule.on(Events.Combat.phase, {}, function(ev)\n%s    World.set_weather(1)\nend)\n"
        self.assertIn("SAP070", self.codes(rule % ""))
        self.assertIn("SAP070", self.codes(rule % "    do local a = 1 end\n"))
        self.assertIn("SAP070", self.codes(rule % "    while x do\n        x = false\n    end\n"))
        after = rule % "    local a = if x then 1 else if y then 2 else 3\n"
        after = after.replace("    World.set_weather(1)\n", "") + "World.set_weather(1)\n"
        self.assertNotIn("SAP070", self.codes(after))
        # Each body is complete, so the call after it is still in the hook and a call after end) is not.
        value = "local v = if p then 1 else 2"
        for body in (
            f"    if a then\n        {value}\n    else\n        if q then foo() end\n    end\n",
            f"    if a then\n        {value}\n    elseif b then\n        if q then foo() end\n    end\n",
            f"    if a then\n        {value}\n    end\n    if b then\n        if q then foo() end\n    end\n",
            "    local v = if p then if q then 1 else 2 else if r then 3 else 4\n    if a then foo() end\n",
            "    local f = if p then function() if q then foo() else if r then foo() end end end else nil\n",
            "    if if p then q else r then\n        foo()\n    end\n",
            "    local m = ev.mask :: BitMask64<Actor>\n    if m then foo() end\n",
            "    local m: Lib.Pair<BitMask64<Actor>, { Actor }>\n    if m then foo() end\n",
            "    local m = ev.on :: () -> BitMask64<Actor>\n    if m then foo() end\n",
            "    local ok = n > if p then 1 else 2\n",
            "    local x, ok = a < b, n + 1 > if p then 1 else 2\n",
            "    local first = ...\n    if first then foo() end\n",
            "    local s = a .. if p then b else c\n",
        ):
            with self.subTest(body=body):
                self.assertIn("SAP070", self.codes(rule % body))
                self.assertIn("SAP018", self.codes((rule % body).replace("World.set_weather(1)", "Quest.start(q)")))
                outside = (rule % body).replace("    World.set_weather(1)\n", "") + "World.set_weather(1)\nQuest.start(q)\n"
                self.assertFalse({"SAP018", "SAP070"} & set(self.codes(outside)))

    def test_every_spelling_of_a_bypass_bit_is_reported(self):
        stage = "--!strict\n--@stage\n"
        for flags in ("0x8000", "0x8001", "32768", "0b1000_0000_0000_0000"):
            with self.subTest(flags=flags):
                self.assertIn("SAP054", self.codes(f"Stage.ui.pack_spring_cmd(b, 0, n, 1, 0, 1, 1, 1, {flags})\n", stage))
        self.assertNotIn("SAP054", self.codes("Stage.ui.pack_spring_cmd(b, 0, n, 1, 0, 1, 1, 1, 0x7FFF)\n", stage))
        # A dispatch command is known by its use, not by its name.
        for call in ("Stage.render.dispatch_compute('p:k', 1, 1, 1, rows, params)",
                     "Stage.render.submit_custom_pass(pass, mesh, rows)"):
            for name, offset in (("rows", "26"), ("rows", "at + 26"), ("other", "26")):
                for flags in ("0x4000", "0x8000", "0xC000", "0x4001", "0x8001", "0xC001", "49153", "0b0100_0000_0000_0001"):
                    with self.subTest(call=call, name=name, offset=offset, flags=flags):
                        self.assertIn("SAP060", self.codes(f"buffer.writeu16({name}, {offset}, {flags})\n{call}\n", stage))
                self.assertNotIn("SAP060", self.codes(f"buffer.writeu16({name}, {offset}, 0x3FFF)\n{call}\n", stage))
            self.assertNotIn("SAP060", self.codes(f"buffer.writeu16(other, 24, 0x8001)\n{call}\n", stage))
        self.assertNotIn("SAP060", self.codes("buffer.writeu16(rows, 26, 0x8001)\n", stage))

    def test_all_barrier_members_need_a_confirmed_rule(self):
        members = [m for m in api.load_idl()["members"]
                   if m.get("complete_input_barrier") and m["domain"].startswith("sapphire.") and m["name"][0].isupper()]
        self.assertGreaterEqual(len(members), 35)
        for m in members:
            if m["name"] == "Coop.is_confirmed_tick":  # The call itself waits for complete inputs.
                continue
            for opts, expected in (("{}", True), ("{confirmed_only = true}", False)):
                got = self.codes(f"Rule.on(Events.Combat.phase, {opts}, function(ev)\n    {m['name']}(1)\nend)\n")
                with self.subTest(member=m["name"], opts=opts):
                    self.assertEqual(bool(api.CONFIRMED_CODES & set(got)), expected, got)

    def test_job_caps_names_and_cycles(self):
        job = "Jobs.define('%s', {max_cmds_per_chunk_mc = 64, max_cmds_per_chunk_da = %d, after = {'%s'}}, k)\n"
        self.assertIn("SAP040", self.codes(job % ("a", 4096, "z")))
        self.assertNotIn("SAP040", self.codes(job % ("a", 128, "z")))
        self.assertIn("SAP037", self.codes(job % ("a", 128, "a")))
        self.assertEqual(self.codes(job % ("a", 128, "b") + job % ("b", 128, "a")).count("SAP037"), 1)
        self.assertNotIn("SAP037", self.codes(job % ("a", 128, "b") + job % ("b", 128, "c")))

    def test_job_after_holds_at_most_four_l4_kernels_of_the_package(self):
        def job(name, *after, stage=""):
            names = ", ".join(f'"{n}"' for n in after)
            return (f'{stage}Jobs.define("{name}", {{\n    max_cmds_per_chunk_mc = 64,\n    max_cmds_per_chunk_da = 128,\n'
                    f'    after = {{{names}}},\n}}, k)\n').replace("Stage.Jobs", "Stage.jobs")

        def sap037(body, **options):
            found = api.lint_source("--!strict\n--@sim\n" + body, **options)
            return [f["message"] for f in found if f["code"] == "SAP037"]

        names = ["a", "b", "c", "d", "e"]
        package = set(names) | {"z"}
        self.assertEqual(sap037(job("z", *names[:4]), package_jobs=package), [])
        self.assertEqual(sap037(job("z", *names), package_jobs=package), ["'z' has 5 names in `after`; the limit is 4"])
        self.assertEqual(sap037(job("z", *names)), ["'z' has 5 names in `after`; the limit is 4"])
        # Another file may define the name, so only a known package makes it a finding.
        self.assertEqual(sap037(job("z", "far")), [])
        unknown = ["'far' in `after` of 'z' is not an L4 kernel of the package"]
        self.assertEqual(sap037(job("z", "far", "a", "far"), package_jobs=package), unknown)
        # A Stage kernel is no L4 kernel and has no `after`.
        stage = job("far", stage="Stage.").replace("    after = {},\n", "")
        self.assertEqual(sap037(stage + job("z", "far")), unknown)
        self.assertEqual(sap037(job("far", "z", stage="Stage.")), ["Stage kernel 'far' cannot have `after`"])
        self.assertEqual(api.l4_job_names(stage + job("z") + "-- " + job("y").replace("\n", " ")), {"z"})

    def test_package_option_joins_the_kernels_of_all_files(self):
        head = "--!strict\n--@sim\n"
        job = 'Jobs.define("%s", {max_cmds_per_chunk_mc = 64, max_cmds_per_chunk_da = 128, after = {%s}}, k)\n'
        with tempfile.TemporaryDirectory() as work:
            first, second = Path(work) / "a.luau", Path(work) / "b.luau"
            first.write_text(head + job % ("a", '"b"'), encoding="utf-8")
            second.write_text(head + job % ("b", ""), encoding="utf-8")
            for args, status in ((["--sarif", first], 0), (["--sarif", first, "--package"], 1),
                                 (["--sarif", first, second, "--package"], 0), (["--ai-packs", "--package"], 2)):
                with self.subTest(args=args):
                    run = subprocess.run([sys.executable, api.__file__, *map(str, args)], capture_output=True, text=True)
                    self.assertEqual(run.returncode, status, run.stderr)

    def test_staged_counter_reads_accept_both_quotes(self):
        for q in "'\"":
            self.assertIn("SAP020", self.codes(f"World.set_counter({q}k{q}, 1)\nlocal n = World.counter({q}k{q})\n"))

    def test_all_starters_print(self):
        for name in api.V5_STARTERS:
            self.assertTrue(api.starter(name).startswith("--!strict\n"), name)
        run = subprocess.run([sys.executable, api.__file__, "--starter", "v5_combat_boss"], capture_output=True, text=True)
        self.assertEqual((run.returncode, run.stdout), (0, api.starter("v5_combat_boss")), run.stderr)

    def test_a_quest_objective_has_at_most_one_trigger(self):
        cook = "--!strict\n--@cook\n"
        choice = 'on_choice = {dialogue = "ward_guide", panel = "ask", choice = "light"}'
        quest = 'Define.quest({key = "q", objectives = {\n    {key = "a", %s},\n    {key = "b", on_action = "whistle"},\n}})\n'
        self.assertEqual(self.codes(quest % choice, cook), [])
        self.assertEqual(self.codes(quest % 'on_boss_defeat = {boss = "knell", role = "phase_two"}', cook), [])
        self.assertEqual(self.codes(quest % (choice + ', on_action = "whistle"'), cook), ["SAP015"])

    def test_generic_parameter_split_keeps_function_arrows(self):
        self.assertEqual(api._split_top_level("fn: (T) -> (), n: Map<A, B>"), ["fn: (T) -> ()", "n: Map<A, B>"])

    def test_reports_name_the_rules_that_the_linter_does_not_check(self):
        source = Path(api.__file__).read_text(encoding="utf-8")
        body = source[source.index("def lint_source("):source.index("def format_sarif(")]
        emitted = set(re.findall(r'\(\s*"(SAP\d{3})", ', body))
        self.assertEqual(set(api.SAP_DIAGNOSTICS) - emitted, set(api.LINT_UNCHECKED))
        notes = api.format_sarif([])["runs"][0]["invocations"][0]["toolConfigurationNotifications"]
        self.assertEqual([n["associatedRule"]["id"] for n in notes], [*sorted(api.LINT_UNCHECKED), *api.LINT_PARTIAL])
        shown = subprocess.run([sys.executable, api.__file__, "--help"], capture_output=True, text=True).stdout
        self.assertIn(f"{len(emitted)} of the 72 SAP rules", " ".join(shown.split()))

    def test_job_limits_and_kernel_math_match_the_kernel(self):
        job = ("--@job(max_cmds_per_chunk_mc = 64, max_cmds_per_chunk_da = 128)\n"
               "local function k(row)\n    row.x = KernelMath.%s(row.x)\nend\n")
        unavailable = [m["name"] for m in api.load_idl()["members"] if m.get("available_in_jobs") is False]
        self.assertEqual(sorted(unavailable), ["KernelMath.exp2", "KernelMath.log2", "KernelMath.trunc_sat_i32"])
        for name in unavailable:
            self.assertIn("SAP031", self.codes(job % name.partition(".")[2]))
        self.assertNotIn("SAP031", self.codes(job % "sin"))
        for name in ("max_probe_ops_per_chunk", "max_rays_per_chunk"):
            self.assertIn("SAP033", self.codes(f"local o = {{{name} = 65}}\n"))
            self.assertNotIn("SAP033", self.codes(f"local o = {{{name} = 64}}\n"))

    def test_every_member_name_is_in_an_ai_pack(self):
        idl = api.load_idl()
        packs = api.ai_packs(idl)
        self.assertEqual(len(packs), 18)
        text = "\n".join(body.decode("utf-8") for body in packs.values())
        words = set(re.findall(r"(?<![\w.])(?::\w+|[A-Za-z]\w*(?:[.:]\w+)+)", text))
        self.assertEqual([m["name"] for m in idl["members"] if m["name"] not in words], [])
        for mask in ("0xC008_0500_0007_0000", "0xE008_0500_0007_0000"):
            self.assertIn(mask, packs["v5-jobs-structs"].decode("utf-8"))

    def test_idl_check_rejects_broken_wire_rows_and_starter_lists(self):
        good = dict(name="Row16", stride_bytes=16, align_bytes=16, used_by=["A.b"],
                    fields=["0..8:id:u64", "8..12:n:u32", "12..16:s:u16x2"])
        api._check_wire_buffers([good], {"A.b"})
        for change in (dict(fields=["0..4:n:u32", "4..12:id:u64", "12..16:s:u16x2"]),
                       dict(fields=["0..8:id:u64", "12..16:n:u32"]), dict(fields=["0..8:id:u64"]),
                       dict(fields=["0..8:id:u64", "8..16:n:u32"]), dict(fields=["0..16:id:Missing"]),
                       dict(used_by=["A.gone"]), dict(used_by=[])):
            with self.subTest(change=change), self.assertRaises(ValueError):
                api._check_wire_buffers([dict(good, **change)], {"A.b"})
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            api._check_wire_buffers([good, good], {"A.b"})
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "idl.toml"
            text = api.IDL.read_text(encoding="utf-8")
            path.write_text(text.replace('name = "witness"\nmode = "sim"', 'name = "witnesses"\nmode = "sim"'), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "starters differ"):
                api.check_idl(path)


class IdlDecisions(unittest.TestCase):
    """Pin the signatures and field meanings that D35 and its owner pages settle."""

    @classmethod
    def setUpClass(cls):
        cls.idl = api.load_idl()
        cls.members = {m["name"]: m for m in cls.idl["members"]}
        cls.types = api.generate_types(cls.idl)
        cls.source = api.IDL.read_text(encoding="utf-8")

    def test_version_line_is_the_single_source(self):
        self.assertEqual(re.findall(r'^api_version = "([\d.]+)"', self.source, re.M)[0], api.API_VERSION)
        for text in self.types.values():
            self.assertIn(f"SapphireHostApi v{api.API_VERSION} / WorldHostAbi v{api.API_VERSION},", text)
        self.assertIn(f"WorldHostAbi v{api.API_VERSION} ", api.SAP_DIAGNOSTICS["SAP015"][1])
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "idl.toml"
            path.write_text(self.source.replace("compat_v5_7 = true", "compat_v5_7 = false"), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "compat_v5_7"):
                api.check_idl(path)

    def test_signatures(self):
        for name, args in {
            "Define.action": "key: string, spec: ActionDefSpec",
            "Define.patch_table": "target: string, ops: { PatchOpSpec }",
            "Entity.clean_room": "actor: Actor, unit: PropertyUnitId, room_idx: number",
            "World.slow_motion": "per_mille: number, steps: Ticks",
            "Ai.give_brain": "actor: Actor", "Combat.give_soft_lock": "actor: Actor",
            "Quest.start": "quest: QuestId", "Quest.complete": "quest: QuestId, objective: string",
            "Quest.fail": "quest: QuestId, objective: string",
            "Combat.set_iframes": "actor: Actor, mask: BitMask64<HurtboxMask>, ticks: Ticks",
            "Mounts.command_swarm": "owner: Actor, swarm: SwarmHandle | number, cmd: string",
            "Mounts.swarm_state": "swarm: SwarmHandle | number",
            "Narrative.choose_branch": "session_id: DialogueSession | number, choice_id: number",
            "Fields.apply_gauge": "actor: Actor, gauge_key: string, delta_q8: SignedQ8",
            "Stage.loc.format_number": "value: number, style: NumberFormatStyle?",
            "Stage.debug.draw_physics_body": "entity: Entity | Actor, color: ColorRgba32?",
        }.items():
            with self.subTest(name=name):
                member = self.members[name]
                self.assertEqual(member["signature"].partition(" -> ")[0], f"{name}({args})")
                self.assertEqual(", ".join(member["params"]), args)
        for name, kind in {"World.season": "SeasonKind", "Coop.time_control_policy": "TimeControlPolicy",
                           "Stage.input.active_device": "InputDeviceFamily", "Actor.locomotion_mode": "MoveMode",
                           "Stage.platform.action_device_family": "InputDeviceFamily",
                           "Social.social_status": "SocialStatus", ":to_actor_mask": "ActorMask"}.items():
            self.assertEqual(self.members[name]["returns"], kind)
            self.assertTrue(self.members[name]["signature"].endswith("-> " + kind))
        for m in self.idl["members"]:
            for form in m.get("overloads", ()):
                self.assertTrue(form.startswith(m["name"] + "("), form)
        self.assertIn("read clean_room: ((actor: Actor, unit: PropertyUnitId, room_idx: number) -> SapphireError?)"
                      " & ((actor: Actor, room_id: number) -> SapphireError?),", self.types["v5_sim.d.luau"])
        self.assertIn("read action: ((key: string, spec: ActionDefSpec) -> ()) & ((spec: ActionBundleSpec) -> ()),",
                      self.types["v5_cook.d.luau"])
        for name, member in self.members.items():
            if name.startswith("Physics.") and "body: Entity" in member["signature"]:
                self.assertIn("body: Entity | RigidBody", member["signature"], name)

    def test_seals_barriers_and_codes(self):
        self.assertEqual(self.members["Mounts.bond_action"]["so6_seals"], ["seal_1_consent", "seal_2_contact"])
        self.assertIn("so6_denied", self.members["Mounts.bond_action"]["error_codes"])
        for name in ("Quest.start", "Quest.advance", "Quest.complete", "Quest.fail", "Coop.request_time_vote"):
            self.assertIn("invalid_arg", self.members[name]["error_codes"], name)
        payload = "-- payload: palace_coup takes SchemeNode bits 0 to 4. Any other kind takes nil or 0, else invalid_arg.\n"
        self.assertIn(payload + "export type CovertSchemeOpts = { read target_polity: PolityId?, read payload: BitMask64<any>?,",
                      self.types["v5_sim.d.luau"])
        for name, seal in {"Politics.respond_mandate": "seal_1_consent", "Economy.create_obligation": "seal_1_consent",
                           "Arcane.stasis_container": "seal_1_consent",
                           "Actor.capture": "seal_3_authority", "Actor.deploy": "seal_3_authority",
                           "Actor.breakthrough": "seal_3_authority",
                           "Stage.narrative.set_camera_override": "seal_2_contact"}.items():
            self.assertEqual(self.members[name]["so6_seals"], [seal])
            self.assertIn("so6_denied", self.members[name]["error_codes"])
        labels = {seal for m in self.idl["members"] for seal in m.get("so6_seals", ())}
        self.assertEqual(labels, {"seal_1_consent", "seal_2_contact", "seal_3_authority", "seal_4_presentation", "seal_5_coop_vote"})
        self.assertEqual(sum(bool(m.get("so6_seals")) for m in self.idl["members"]), 64)
        for name in ("Actor.evolve", "Living.trigger_ceremony", "Politics.respond_mandate"):
            self.assertTrue(self.members[name]["complete_input_barrier"])
            self.assertIn("unconfirmed_tick", self.members[name]["error_codes"])
        for name in ("Craft.generate_dungeon_floor", "Craft.solve_wfc"):
            self.assertIn("floor_pending", self.members[name]["error_codes"])
        self.assertIn("disclosure_denied", self.members["Stage.photo.capture"]["error_codes"])
        for bad, message in ((('"so6_denied", "stale_handle", "cmd_ring_full"', '"stale_handle", "cmd_ring_full"'), "so6_denied"),
                             (('receiver_grants = { Actor = ["sapphire.entity", "sapphire.actor"] }',
                               'receiver_grants = { Actor = ["sapphire.entity"] }'), "disagree on the grants")):
            with tempfile.TemporaryDirectory() as work:
                path = Path(work) / "idl.toml"
                self.assertIn(bad[0], self.source)
                path.write_text(self.source.replace(*bad), encoding="utf-8")
                with self.assertRaisesRegex(ValueError, message):
                    api.check_idl(path)

    def test_fastcall_slots_follow_the_v59_map(self):
        slots = {m["name"]: m["luau_lbf_slot"] for m in self.idl["members"] if "luau_lbf_slot" in m}
        self.assertEqual(len(slots), 207)
        # Every slot has a public owner except 229 (internal), 230 and 231 (free).
        self.assertEqual(set(slots.values()), set(range(200, 256)) - {229, 230, 231})
        added = {220: ["Physics.pack_cmd"], 221: ["Vehicles.wheel_contacts"],
                 222: [f"Jobs.{op}" for op in ("dispatch", "enqueue_s2", "pack_sim_cmd", "reduce_max_f32", "reduce_min_f32",
                                               "reduce_sum_exact_f32", "reduce_sum_f32")],
                 223: [f"Struct.{op}" for op in ("at", "find_by_id", "get_f32", "get_i32", "get_vec3", "len", "set_f32",
                                                 "set_i32", "set_vec3", "table")],
                 232: ["Physics.pack_ray"], 233: ["Physics.unpack_ray_hit"], 234: ["Physics.raycast_batch"],
                 235: ["Physics.submit_batch"]}
        for slot, names in added.items():
            self.assertEqual(sorted(name for name, at in slots.items() if at == slot), names)

    def test_events_enums_and_layout_text(self):
        events = {e["name"]: e["payload_fields"] for e in self.idl["events"]}
        self.assertTrue({"operation: string", "object: Entity?"} <= set(events["Events.affordance_result"]))
        self.assertIn("control_count: number", events["Stage.events.tick_receipts"])
        self.assertEqual(events["Events.season_change"][1:], ["prev_season: SeasonKind", "season: SeasonKind"])
        self.assertEqual(events["Events.heist_alert_changed"][1:], ["prev_level: AlertLevel", "level: AlertLevel"])
        enums = {e["name"]: e["values"] for e in self.idl["enums"]}
        self.assertEqual(enums["ResponseLevel"], ["off", "springs", "bodies"])
        self.assertEqual(enums["SchemeKind"][:6], ["interpersonal_sabotage", "blackmail_ring", "syndicate_heist",
                                                 "palace_coup", "armed_revolution", "foreign_subversion"])
        # The preamble repeats some enums by hand. They must not drift from the IDL.
        text = "\n".join(self.types.values())
        for name, values in enums.items():
            for found in re.findall(rf"^export type {name} = (.*)$", text, re.M):
                if '"' in found:
                    self.assertEqual(re.findall(r'"([^"]+)"', found), values, name)
        tags = {t["tag"]: t for t in self.idl["handle_tags"]}
        # Decision B5: one list of kinds for each tag. A cooked SceneBinding has no kind.
        kinds = {tag: sorted({int(k) for k in re.findall(r"[A-Za-z]\((\d+)", row["layout"])}) for tag, row in tags.items()}
        self.assertEqual({tag: row for tag, row in kinds.items() if row}, {
            0: [1, 2, 4, 7, 8, 11, 35, 36, 37, 38, 59, 192], 1: [3, 5, 9, 24, 32, *range(44, 50), 193], 2: [203],
            3: [6, 13, 30, 33, 34, *range(50, 59), 137], 4: [41, 42, 43, 132, 133, *range(139, 158), 201],
            6: [60, 61, 62], 7: list(range(70, 80))})
        for name in ("Decal(132)", "Light(133)", "MaterialInst(139)", "MeshBatch(140)"):
            self.assertIn(name, tags[4]["layout"])
        self.assertNotIn("SceneBinding", tags[3]["aliases"])
        handle64 = re.search(r"export type Handle64 = (.*)", self.types["v5_stage.d.luau"])[1].split(" | ")
        self.assertNotIn("SceneBinding", handle64)
        self.assertLessEqual({"VfxHandle", "StageSequence", "RigHandle"}, set(handle64))
        self.assertIn("declare extern type SceneBinding with end", self.types["v5_stage.d.luau"])
        self.assertEqual(tags[5]["aliases"], [])
        self.assertIn("[kind:8 | zero:8 | id:48]", tags[1]["layout"])
        self.assertIn("DialogueSession(13)", tags[3]["layout"])
        self.assertIn("except WfcSession(154)", tags[4]["layout"])
        ops = {o["opcode"]: o["semantics"] for o in self.idl["pred_vm_ops"]}
        self.assertIn("0x7FFF_FFFF", ops[0x05])
        self.assertIn("DisclosureMap v2", ops[0x16])
        self.assertIn("(r[d] & 1) != 0", ops[0x17])

    def test_event_layouts_have_one_wire_form(self):
        """--check-idl computes the size of each Sim event and refuses one that fits neither six words nor a row."""
        api._check_event_layouts(self.idl)
        rows = {e["name"]: e["payload_row_bytes"] for e in self.idl["events"] if "payload_row_bytes" in e}
        self.assertEqual((len(rows), rows["Events.contact_enter"], rows["Events.trap_triggered"]), (26, 52, 28))
        self.assertEqual({e["name"] for e in self.idl["events"] if "wire_words" in e},
                         {"Events.affordance_result", "Events.mount_result"})

        def event(fields, mode="sim", **keys):
            return dict(self.idl, events=[dict(name="Events.x", mode=mode, payload_fields=fields, **keys)])
        actor, pos = "a: Actor", "pos: vector"
        claims = {e["name"]: e for e in self.idl["events"] if "wire_words" in e}

        def claim(name="Events.mount_result", **keys):
            return dict(self.idl, events=[dict(claims[name], **keys)])
        mount = claims["Events.mount_result"]
        six = [actor] + [f"v{i}: vector" for i in range(6)]
        for good in (event([actor, pos, "n: number"]), event([actor, pos, "n: number", "s: string?"], payload_row_bytes=28),
                     event([actor] + [f"v{i}: vector" for i in range(4)] + ["m: CurrencyQ16"], payload_row_bytes=64),
                     event([actor, pos, "b: Entity | Actor"], payload_row_bytes=28),
                     claim(), claim("Events.affordance_result"), event(["t: { number }"], "stage")):
            api._check_event_layouts(good)
        for name, bad, message in (
                ("no key", event([actor, pos, "n: number", "s: string"]), "payload_row_bytes = 28"),
                ("wrong size", event([actor, pos, "n: number", "s: string"], payload_row_bytes=32), "payload_row_bytes = 28"),
                ("not needed", event([actor], payload_row_bytes=8), "needs no"),
                ("above 64 B", event([actor] + [f"v{i}: vector" for i in range(5)], payload_row_bytes=68), "fits neither"),
                ("no handle", event([f"v{i}: vector" for i in range(3)], payload_row_bytes=36), "fits neither"),
                ("table", event([actor, "t: { number }"]), "no wire form"),
                ("cursor", event(["q: QueryBuffer64"]), "no wire form"),
                ("words hide a vector", event(six, wire_words=["a:h64"]), "only the two claim results"),
                ("empty words", event(six[1:], wire_words=[]), "only the two claim results"),
                ("words not needed", event([actor], wire_words=["a:h64"]), "only the two claim results"),
                ("claim without key and flags", claim(wire_words=["rider:h64", "mount:h64"]), "must have the fields"),
                ("claim with other subjects", claim(wire_words=claims["Events.affordance_result"]["wire_words"]), "must have the fields"),
                ("claim with one more field", claim(payload_fields=[*mount["payload_fields"], "hp: number"]), "must have the fields"),
                ("claim without words", dict(self.idl, events=[{k: v for k, v in mount.items() if k != "wire_words"}]), "must have the fields"),
                ("claim with both keys", claim(payload_row_bytes=36), "must have the fields"),
                ("Stage key", event(["n: number"], "stage", payload_row_bytes=4), "Stage event")):
            with self.subTest(name), self.assertRaisesRegex(ValueError, message):
                api._check_event_layouts(bad)
        # The command itself fails, not only the function.
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "idl.toml"
            field = 'payload_fields = ["trap: Entity", "victim: Actor", "pos: vector"'
            self.assertEqual(self.source.count(field), 1)
            wide = self.source.replace(field, field + ', "a: vector", "b: vector", "c: vector", "d: vector"')
            row = "payload_row_bytes = 28"
            at = wide.index(row, wide.index(field))
            hidden = wide[:at] + 'wire_words = ["trap:h64", "victim:h64"]' + wide[at + len(row):]
            for text, message in ((wide, "Events.trap_triggered fits neither"), (hidden, "Events.trap_triggered may not have wire_words")):
                path.write_text(text, encoding="utf-8")
                with self.assertRaisesRegex(ValueError, message):
                    api.check_idl(path)

    def test_payload_row_text(self):
        """An absent value has one form for each event, and a guest has one way to read a row."""
        text = (api.IDL.parents[1] / "subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md").read_text(encoding="utf-8")
        self.assertEqual(text.count("any other absent optional field is `0xFFFF_FFFF`"), 1)
        for old in ("In both forms an absent optional handle", "that form holds instead", "is the present flag"):
            self.assertNotIn(old, text)
        self.assertIn("offsets `4,096 + 64 × i` to `4,096 + 64 × i + 63` are the [payload row](#event-payload-rows) `i`", text)

    def test_printed_event_layouts_follow_the_idl(self):
        """--check-idl compares the names, the order and the types of each printed layout, not only the size."""
        designs = api.IDL.parents[1]
        pages = {path.name: path.read_text(encoding="utf-8") for path in sorted(designs.rglob("*.md"))}
        self.assertEqual(api._check_printed_events(self.idl, pages), set("""action_pressed affordance_claimed boss_phase
            coop_action_rpc dialogue_choice dialogue_end dialogue_start field_reaction hit mount_change objective_changed phase
            portal_crossed quest_completed quest_failed quest_started skill_check_rolled""".split()))
        # Another notation would escape the comparison.
        for name, text in pages.items():
            self.assertNotRegex(text, r"\w+_h64\[2\]|6-word (?:event|layout)|two words of `\w+:Handle64`", name)

        def check(body):
            return api._check_printed_events(self.idl, {"page": f"`Events.{body}`"})
        good = "dialogue_choice(node:sym32, speaker:h64, choice:u32, quest:h64)"
        self.assertEqual(check(good), {"dialogue_choice"})
        for name, bad, message in (
                ("same size, other fields", "dialogue_choice(session_id:u32, node_idx:u32, choice_id:u32, actor:h64, turn_seq:u32)", "the IDL has the fields"),
                ("no speaker", "dialogue_choice(node:sym32, choice:u32, quest:h64)", "the IDL has the fields"),
                ("other order", "action_pressed(slot:u32, key:sym32, charge:u32)", "the IDL has the fields"),
                ("other type", good.replace("quest:h64", "quest:u32"), "prints quest:u32"),
                ("no type", good.replace("quest:h64", "quest"), "prints quest: in"),
                ("joined fields", "portal_crossed(actor:h64, portal:h64, src_realm:u16, dest_realm:u16)", "prints src_realm:u16"),
                ("domain alias, other fields", "Narrative.dialogue_choice(node:u32, choice:u32)", "the IDL has the fields"),
                ("other domain", good.replace("dialogue", "Quest.dialogue", 1), "no layout of its own"),
                ("claim result", "mount_result(key:sym32)", "no layout of its own"),
                ("unknown event", "dialogue_ended(session_id:u32)", "no layout of its own")):
            with self.subTest(name), self.assertRaisesRegex(ValueError, message):
                check(bad)
        self.assertEqual(check("Narrative." + good), {"dialogue_choice"})
        # The printed type decides a number, so two pages may not decide differently.
        for first, second in (("phase(actor:h64, phase:u32, health:u32)", "phase(actor:h64, phase:u32, health:f32)"),
                              ("action_pressed(key:sym32, slot:u32, charge:u32)",
                               "Coop.action_pressed(key:sym32, slot:u32, charge:f32)")):
            pages = {"a.md": f"`Events.{first}`", "b.md": f"`Events.{first}`"}
            self.assertEqual(len(api._check_printed_events(self.idl, pages)), 1)
            with self.subTest(second), self.assertRaisesRegex(ValueError, r"b\.md prints .* but a\.md prints the types"):
                api._check_printed_events(self.idl, pages | {"b.md": f"`Events.{second}`"})
        # The command itself compares the pages: an IDL with two fields exchanged has the same size.
        fields = 'payload_fields = ["actor: Actor", "phase: number", "health: number"]'
        self.assertEqual(self.source.count(fields), 1)
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "idl.toml"
            path.write_text(self.source.replace(fields, 'payload_fields = ["actor: Actor", "health: number", "phase: number"]'), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "prints Events.phase"):
                api.check_idl(path)

    def test_claim_commands_take_one_record(self):
        for name, fields in {"Mounts.mount": ["rider:h64", "mount:h64", "seat:u16", "key:sym16"],
                             "Mounts.dismount": ["rider:h64", "mount:h64", "seat:u16", "key:sym16"],
                             "Ai.reserve_affordance": ["actor:h64", "target:h64", "slot:u16", "key:sym16"]}.items():
            member = self.members[name]
            self.assertEqual((member["wire_records"], member["wire_payload"]), (1, fields), name)
            self.assertLessEqual({"cooldown", "stale_handle", "invalid_arg", "cmd_ring_full"}, set(member["error_codes"]), name)

    def test_required_refusals_have_a_listed_code(self):
        """A host returns only listed codes, so each refusal that a design demands needs one."""
        for code, names in {
                "invalid_arg": """Stage.anim.play_combat_contact Stage.photo.set_pose Stage.photo.micro_step_cloth
                    Stage.photo.set_hero_light Stage.photo.set_manga_layout Stage.photo.speech_bubble
                    Stage.ui.request_consent_dialog Stage.mesh.clear_material_override Actor.evolve Actor.possess Arcane.curse
                    Arcane.probe_mind_read Arcane.summon_pact Combat.request_clash Politics.arrest_or_bail Politics.declare_war
                    Politics.file_warrant Politics.issue_mandate Progression.transfer_sovereign_control Quest.advance
                    Save.request_checkpoint Social.propose_offer_sheet Social.propose_social_act Social.propose_social_status
                    Social.propose_triadic_act Social.respond_offer_sheet Stealth.incapacitate World.propose_dial
                    World.trigger_rollback""",
                "stale_handle": """Stage.photo.set_pose Social.request_record_fact Ai.emit_sound_band Mounts.spawn_swarm
                    Stage.cinema.trigger_cutin""",
                "move_denied": "Combat.force_move Combat.start_move", "nested_tx": "Tx.run",
                "insufficient_items": "Inventory.remove Inventory.consume"}.items():
            for name in names.split():
                self.assertIn(code, self.members[name]["error_codes"], name)
        for name, member in self.members.items():
            if member["effect"] == "sim_command" and "SapphireError" in member["returns"]:
                self.assertIn("cmd_ring_full", member["error_codes"], name)
        used = {code for m in self.idl["members"] for code in m.get("error_codes", ())}
        self.assertLessEqual({"insufficient_items", "nested_tx", "move_denied", "cooldown", "floor_pending"}, used)

    def test_the_count_of_sealed_refusals(self):
        """Each document that prints the number of members with so6_denied prints the number of the IDL."""
        # Seal #2 covers every haptic call (D35 "Local haptics").
        text = (api.IDL.parents[1] / "subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md").read_text(encoding="utf-8")
        row = re.search(r"\*\*Seal #2\.\*\* (.*?) are presentation", text)[1]
        haptics = {name.rsplit(".", 1)[1] for name in self.members if re.match(r"Stage\.input\..*(?:haptic|trigger)", name)}
        self.assertEqual((set(re.findall(r"`(\w+)`", row)), len(haptics)), (haptics, 5))
        for name in haptics:
            self.assertIn("so6_denied", self.members[f"Stage.input.{name}"]["error_codes"], name)
        count = sum("so6_denied" in m.get("error_codes", ()) for m in self.idl["members"])
        self.assertEqual(count, 78)
        printed = []
        for path in sorted(api.IDL.parents[1].rglob("*.md")):
            for text in re.findall(r"`(\d+)`(?: members)? can return `so6_denied`", path.read_text(encoding="utf-8")):
                printed.append((path.name, int(text)))
        self.assertGreaterEqual(len(printed), 2)
        self.assertEqual([row for row in printed if row[1] != count], [])

    def test_enum_words_name_what_the_designs_have(self):
        enums = {e["name"]: e["values"] for e in self.idl["enums"]}
        self.assertEqual(enums["TimeControlPolicy"], ["host_only", "unanimous_vote", "local_sleep"])
        self.assertEqual(enums["SimProfileKind"], ["mobile_compact_25k", "desktop_aaa_500k", "mobile_high_100k"])
        self.assertEqual(enums["IncapacitateKind"], ["unconscious", "bound", "slept"])
        world = api.IDL.parents[1] / "subsystems/03-living-world"
        needs = re.search(r"Track 7 needs \(([^)]*?), the order", (world / "m7-d21-lifelike-ai-cognition-models.md").read_text(encoding="utf-8"))[1]
        self.assertEqual([word.lower() for word in re.findall(r"`(\w+)`", needs)], enums["NeedKind"])
        kernel = (api.IDL.parent / "world_sim_v2/cognition_social.rs").read_text(encoding="utf-8")
        lanes = re.search(r"const NEED_LANES: \[&str; 7\] = \[([^\]]*)\]", kernel)[1]
        self.assertEqual(re.findall(r'"(\w+)"', lanes), enums["NeedKind"])
        # The relation kinds of D34, and the one treaty word for each of them.
        text = (world / "m7-d34-composable-politics-geopolitics-mandates.md").read_text(encoding="utf-8")
        row = re.search(r"((?:`\w+`, )+and `OpenBorders`) \(script `TreatyKind`: ([^;]*);", text)
        kinds = re.findall(r"`(\w+)`", row[1])
        self.assertEqual((len(kinds), kinds[0], kinds[16]), (17, "Neutral", "OpenBorders"))
        mapped = dict(re.findall(r"`(\w+)` = `(\w+)`", row[2]))
        for word in enums["TreatyKind"]:
            self.assertIn(mapped.get(word, "".join(part.title() for part in word.split("_"))), kinds, word)

    def test_signature_handles_are_declared(self):
        declared = {name for tag in self.idl["handle_tags"] for name in (tag["luau_type"], *tag["aliases"])}
        self.assertIn("MandateSlot", declared)
        for name in ("Stage.sim_read.mandate_info", "Stage.sim_read.pending_mandate_for_slot"):
            self.assertIn("MandateSlot", self.members[name]["signature"])
        for name, member in self.members.items():
            for word in re.findall(r"\b[A-Z]\w*Handle\b", member["signature"]):
                self.assertIn(word, declared | {"TimerHandle", "TimelineHandle", "StateMachineHandle"}, name) # no wire form
        self.assertNotIn("MandateHandle", self.source + "".join(self.types.values()))

    def test_reads_say_what_their_values_are(self):
        self.assertEqual(self.members["Fields.sample"]["returns"], "number?")
        self.assertIn("read sample: (pos: vector, field_key: string) -> number?,", self.types["v5_sim.d.luau"])
        for name, words in {"World.weather_fast": ("weather kind", "intensity", "temp_c", "wind", "precipitation"),
                            "World.worldforge_info": ("preset revision", "year", "polities", "citizens"),
                            "Living.citizen_activity_fast": ("activity_id", "venue_id", "next_due_sec"),
                            "Stage.sim_read.citizen_card_fast": ("district_id", "polity_id", "schedule_state", "age_days", "wealth_u32")}.items():
            comment = re.search(r'((?:^#.*\n)+)\[\[members\]\]\n.*\nname = "' + re.escape(name) + '"', self.source, re.M)[1]
            at = [comment.find(word) for word in words]
            self.assertTrue(-1 not in at and at == sorted(at), (name, at))

    def test_reference_text_names_every_row_format(self):
        text = (api.IDL.parents[1] / "subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md").read_text(encoding="utf-8")
        self.assertEqual([b["name"] for b in self.idl["wire_buffers"] if not re.search(rf"\b{b['name']}\b", text)], [])
        boss = next(e for e in self.idl["events"] if e["name"] == "Events.boss_phase")
        self.assertEqual([field.partition(":")[0] for field in boss["payload_fields"]], ["boss", "phase", "health_ratio"])
        self.assertIn("In `Events.boss_phase(boss:h64, phase:u32, health_ratio:f32)` the `phase` is the node key", text)
        self.assertNotIn("QueryBuf/BatchView", text)

    def test_types_express_the_published_examples(self):
        sim, stage, cook = (self.types[f"v5_{mode}.d.luau"] for mode in ("sim", "stage", "cook"))
        # Luau rejects a generic type that names itself with another argument.
        body = sim[sim.index("export type QueryBuilder<T>"):]
        self.assertNotIn("QueryBuilder<Actor>", body[:body.index("\n}")])
        self.assertIn("export type ActorQueryBuilder = {", sim)
        self.assertIn("read on: <T, K, F...>(signal: Signal<T, K, F...>, opts: RuleOnOpts<T>?, handler: (T) -> ()) -> (),", sim)
        for text in ("read max_instances: number?", "read next: (string | { string })?", "read terminal: boolean?",
                     "export type QuestEvent = { read quest: QuestId }", "declare extern type ActorMask with end"):
            self.assertIn(text, sim)
        for key, name in (("sequence_ready", "StageSequenceReady"), ("scene_ack", "StageSceneAck"),
                          ("anim_notify", "StageAnimNotify"), ("display_changed", "StageDisplayChangedView")):
            self.assertIn(f"export type {name} = {{", stage)
            self.assertIn(f'read {key}: StageSignal<{name}, "{key}">,', stage)
        self.assertNotIn("contacts_buf", next(line for line in stage.split("\n") if "type FoleyContactView64" in line))
        for text in ("read on_choice: QuestChoiceTrigger?", "read on_boss_defeat: QuestDefeatTrigger?"):
            self.assertIn(text, cook)

        # Decision B6: the check sits on the node and every other field follows the M6 document.
        def fields(name):
            row = re.search(rf"export type {name} = \{{(.*?)\}}(?=\n(?:export|--))", cook, re.S)[1]
            return dict(re.findall(r"read (\w+): (.+?)(?=,\s|\s*$)", row))
        flags, check = "{ DialogueFlagWrite }?", "{ DialogueBonusSpec }?"
        self.assertEqual({name: fields(name) for name in (
            "DialogueDefSpec", "DialogueNodeSpec", "DialogueChoiceSpec", "DialogueBranchSpec", "DialogueCheckSpec",
            "DialogueBonusSpec", "DialogueFlagWrite", "DialogueFaceSpec")}, {
            "DialogueDefSpec": {"key": "string", "entry": "string?", "opens_on": "string?",
                                "nodes": "{ [string]: DialogueNodeSpec }?"},
            "DialogueNodeSpec": {"speaker": "string?", "line_key": "string?", "vo": "string?",
                                 "faces": "{ DialogueFaceSpec }?", "mouth": "string?", "set": flags, "next": "string?",
                                 "choices": "{ DialogueChoiceSpec }?", "branch": "{ DialogueBranchSpec }?",
                                 "otherwise": "string?", "check": "DialogueCheckSpec?"},
            "DialogueChoiceSpec": {"id": "string", "line_key": "string", "to": "string?", "when": "CondExpr?", "set": flags},
            "DialogueBranchSpec": {"when": "CondExpr", "to": "string"},
            "DialogueCheckSpec": {"key": "string", "kind": "number?", "dc": "number", "sides": "number", "bonus": "number?",
                                  "bonuses": check, "pass": "string", "fail": "string"},
            "DialogueBonusSpec": {"when": "CondExpr", "add": "number"},
            "DialogueFlagWrite": {"flag": "string", "value": "number"},
            "DialogueFaceSpec": {"role": "string", "expression": "string", "weight": "number?", "blend": "number?"}})


if __name__ == "__main__":
    unittest.main()
