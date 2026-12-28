"""Behaviour checks of the host kernels in luau_vm/slab_alloc.hpp and of the pass rules of luau_vm/v5_bench.py."""
import copy
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check
    from .luau_vm import v5_bench
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    from luau_vm import v5_bench

LUAU_VM = Path(__file__).resolve().parent / "luau_vm"

# Every check of host_checks.cpp and the findings it holds, so a check cannot drop out unnoticed.
CHECKS = {
    "fp_guard": "D18-026",
    "material_params": "K04-008 K04-029",
    "render_batch_validation": "K04-009 K04-069",
    "light_slots": "K04-042",
    "hero_rig_cap": "K04-012",
    "phys_handles": "K04-071",
    "phys_all_or_nothing": "K04-018",
    "phys_exported_ops": "K04-052 K03-049",
    "phys_kinematic_refit": "K04-035",
    "wheel_contacts": "K04-036",
    "living_ops_by_domain": "K04-015",
    "market_price": "K04-014",
    "living_reads_by_id": "K04-034",
    "ui_ops": "K04-060",
    "audio_ops": "K04-060 K03-050",
    "loc_text_ranges": "K04-041 SPEC-T1-7",
    "noise_buffers_are_whole": "SPEC-T1-8",
    "seeker_lanes": "LATE-T3-10 LATE-T3-12",
    "dynamic_mesh_generations": "K04-013",
    "upload_records": "T14-020 SPEC-T1-9",
    "texture_overrides": "K04-008",
    "vertex_positions_are_unorm16": "K03-010",
    "wfc_sessions": "K04-016",
    "noise_extreme_coordinates": "K04-061",
    "cinema_tracks": "K03-014",
    "spell_impulses_expire": "K04-053",
    "sdf_carve_rows": "K03-007",
    "nav_point_count": "K04-040",
    "digests_cover_state": "K04-049 K04-050",
    "living_subjects": "DEC-010",
    "living_delta_sums": "DEC-010",
    "batch_caps": "DEC-033",
    "trade_orders": "DEC-011",
    "readers_need_two_buffers": "DEC-027",
    "swarm_handles_are_read_once": "DEC-003",
    "field_sample_masks": "DEC-012",
    "light_and_pin_records": "DEC-024 DEC-025 DEC-026 DEC-037 DEC-038",
    "pillar5_record_limits": "DEC-028 DEC-029 DEC-031 DEC-032",
    "audio_targets": "DEC-030",
    "procgen_record_limits": "DEC-013 DEC-014 DEC-033 DEC-034",
    "swarm_and_anim_records": "DEC-035 DEC-036 LATE-L2-5",
}


def _luau_root():
    if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
        raise unittest.SkipTest("no C++17 compiler")
    try:
        return luau_check.luau_source()
    except RuntimeError as error:
        raise unittest.SkipTest(str(error))


class HostKernelTests(unittest.TestCase):
    def test_every_host_check_passes_without_undefined_behaviour(self):
        root = _luau_root()
        with TemporaryDirectory() as directory:
            binary = Path(directory) / "host_checks"
            subprocess.run(
                [os.environ.get("CXX", "c++"), "-std=c++17", "-O1", "-Wall", "-Wextra", "-Werror", "-ffp-contract=off",
                 "-fsanitize=undefined", "-fno-sanitize-recover=all",
                 *(f"-I{root / part / 'include'}" for part in ("VM", "Common")),
                 LUAU_VM / "host_checks.cpp", "-o", binary], check=True)
            run = subprocess.run([binary], capture_output=True, text=True, timeout=60)
        self.assertEqual(run.stdout.splitlines(), [f"ok {name}" for name in CHECKS], run.stderr)
        self.assertEqual(run.returncode, 0, run.stderr)


    def test_fastcalls_run_the_checks_of_the_host(self):
        """A fastcall that skips a check would accept what the C function refuses."""
        source = (LUAU_VM / "v5_bench.py").read_text(encoding="utf-8")
        for function, checks in {
            "econ_submit_orders": ("trade_orders_error",),
            "fields_sample_batch": ("field_samples_ok",),
            "lw_kernel_dispatch": ("living_dispatch_ok", "kDistrictGrants", "district_commands"),
            "stage_map_batch": ("map_pins_error",),
            "stage_dyn_mesh": ("mesh_upload_error",),
            "stage_compute_pass": ("custom_record_error",),
            "social_read_citizens": ("ids_b != out_b",),
            "econ_read_markets": ("ids_b != out_b",),
            "stage_loc_batch": ("req_b != out_b", "loc_ranges_ok"),
            "v58_nav_batch": ("rb != pb && rb != cb && pb != cb",),
            "v58_mounts_swarm": ("kMaxSwarmCmdKind", "hb != ob"),
            "noise_batch": ("size_t(tc) * sizeof(sapphire_v5::NoiseTileReq32) <= rb->len", "size_t(cnt) * 12u <= ob->len"),
            "v58_stage_p2_batch": ("anim_cmd_error",),
        }.items():
            start = source.index(f"static int luauF_sapphire_{function}(")
            body = source[start:].split("static int luauF_", 2)[1]
            for check in checks:
                with self.subTest(function=function, check=check):
                    self.assertIn(check, body)


class BenchPassRuleTests(unittest.TestCase):
    def setUp(self):
        self.data = {gate: {"saved_pct": 90.0, **copy.deepcopy(v5_bench.EXACT.get(gate, {}))} for gate in v5_bench.BASELINES}
        for gate, hits in v5_bench.PER_FRAME_HITS.items():
            self.data[gate].update(iters=2000, vm_fastcall_hits=hits * 2000)

    def test_every_gate_has_a_named_baseline_and_an_exact_check(self):
        self.assertEqual(set(v5_bench.EXACT), set(v5_bench.BASELINES))
        self.assertTrue(all(name.split(":")[0] in {"m6", "standard", "synthetic"} for name in v5_bench.BASELINES.values()))

    def test_a_saving_is_labelled_and_never_fails_the_run(self):
        self.data["disclosure_lookup_q4096"].update(saved_pct=-300.0, ram_saved_pct=45.0)
        data = v5_bench.label_savings(self.data)
        v5_bench.verify_gates(data)
        self.assertEqual(data["disclosure_lookup_q4096"]["savings"], "below target")
        self.assertEqual(data["pred_vm_v2"]["savings"], "meets target")
        self.assertEqual(data["savings_target_pct"], 70.0)

    def test_a_synthetic_baseline_has_no_fair_label_and_the_smallest_cut_decides_the_others(self):
        self.data["raycast_batch_256"]["saved_pct"] = 99.16
        self.data["event_router_steady"].update(saved_pct=96.94, ram_saved_pct=76.99)
        self.data["disclosure_lookup_q4096"].update(saved_pct=99.0, ram_saved_pct=45.0)
        self.data["dirty_thread_reset"].update(saved_pct=69.99, bytes_saved_pct=91.95)
        self.data["aoe_querybuffer64"].update(saved_pct=70.0, ffi_saved_pct=98.85)
        self.data["stage_render_batch_push"].update(saved_pct=99.0, ffi_saved_pct=69.0)
        with patch.dict(v5_bench.BASELINES, pred_vm_v2="uncached"):
            data = v5_bench.label_savings(self.data)
        labels = {gate: row["savings"] for gate, row in data.items() if gate != "savings_target_pct"}
        self.assertEqual({gate for gate, label in labels.items() if label == "no fair baseline"},
                         {"raycast_batch_256", "event_router_steady", "pred_vm_v2", "living_world_batch_sim_and_query"})
        for gate, label in (("disclosure_lookup_q4096", "below target"), ("dirty_thread_reset", "below target"),
                            ("aoe_querybuffer64", "meets target"), ("stage_render_batch_push", "below target")):
            self.assertEqual(labels[gate], label, gate)
        self.assertFalse([key for row in data.values() if isinstance(row, dict) for key in row if key.endswith("_savings")])

    def test_each_exact_value_can_fail_the_run(self):
        v5_bench.verify_gates(self.data)
        for gate, wants in v5_bench.EXACT.items():
            for key, want in wants.items():
                bad = copy.deepcopy(self.data)
                bad[gate][key] = (not want) if isinstance(want, bool) else ("0x0" if isinstance(want, str) else want + 1)
                with self.subTest(gate=gate, key=key), self.assertRaises(AssertionError):
                    v5_bench.verify_gates(bad)
        for gate in v5_bench.PER_FRAME_HITS:
            bad = copy.deepcopy(self.data)
            bad[gate]["vm_fastcall_hits"] -= 1
            with self.subTest(gate=gate), self.assertRaises(AssertionError):
                v5_bench.verify_gates(bad)


if __name__ == "__main__":
    unittest.main()
