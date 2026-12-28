"""Executable Rust verification harness for the Sapphire M7 SimKernelVM (Gates K1-K6).

Compiles and runs `designs/tools/sim_kernel_vm_v1.rs` strictly inside `TemporaryDirectory()` with
`rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings`
(binary, `--test`, and `--emit=asm`), verifying:
  - Always-running offline source & ABI proof checks (`#![forbid(unsafe_code)]`, zero `.mul_add(`,
    all 6 gate IDs K1..K6, all 10 canonical `#[repr(C)]` `size_of` proofs, and ML `SimScratch` proofs).
  - Zero FMA instructions in `--emit=asm` and linked disassembly (fp_gate/fused.py has the table)
    and zero `libm` external relocations (f32, f64 and `sincos` forms) via `nm -u`.
  - All 6 qualification gates pass in two processes with the same digests: K1 L4 compute (W=1..8,
    KernelAot and the scalar baseline agree, tail 4,051), K2 co-op rollback (peers of depth 0 and 8
    agree), K3 L5 flock (tail 8,147, batches of 24 slabs, L4 state unchanged), K4 verifier (77 controls)
    + UGC clamp_canonical/60t quarantine, K5 FP edge matrix + Philox vectors, and K6 ABI + ML
    SimScratch memory proofs. Every gate names its baseline and carries a savings label; no saving
    decides a test.
  - No heap request in the steady step, counted by the allocator of `sim_kernel_vm_alloc.rs`.
  - Rust `--test --test-threads=1` unit and negative-control suite, including sparse citizen dispatch.
"""
from __future__ import annotations

import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest import mock

if __package__:
    from .fp_gate import fused
    from .m7_core_truth import CORE, EMPTY
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from fp_gate import fused
    from m7_core_truth import CORE, EMPTY

TOOLS = Path(__file__).resolve().parent
REPO_ROOT = TOOLS.parent.parent
SRC = TOOLS / "sim_kernel_vm_v1.rs"
ALLOC_SRC = TOOLS / "sim_kernel_vm_alloc.rs"
EXPECTED_RUST_TESTS = 53

EXPECTED_GATES = [
    ("K1", "l4_seeker_boid_compute_v1"),
    ("K2", "l4_hot_near_coop_rollback_v1"),
    ("K3", "l5_stage_visual_parallel_v1"),
    ("K4", "verifier_and_ugc_dos_redteam_v1"),
    ("K5", "cross_isa_fp_edge_matrix_v1"),
    ("K6", "abi_and_scratch_memory_proofs_v1"),
]

# Seen on ARM64 only until an x86-64 run matches
EXPECTED_OVERALL = "0x5776907a2bfd2081"
EXPECTED_DIGESTS = {
    "K1": "0x1ca75c2897b98c45",
    "K2": "0x559ec13e70e14258",
    "K3": "0xa47ba3d164dc4577",
    "K4": "0x3332d4534b0fa423",
    "K5": "0xf0bd404f9105e968",
    "K6": "0x412ade810f2adc9b",
}

CANONICAL_ABI_STRUCTS = (
    ("SkernelHeader64", 64),
    ("LoopFrame16", 16),
    ("VmRegisterFile", 8960),
    ("KernelOp8", 8),
    ("SimCmd32", 32),
    ("StageCmd32", 32),
    ("StructRef64", 8),
    ("SortKey64", 8),
    ("SeekerState48", 48),
    ("StageParticle32", 32),
)

# One table for every checker of this kit
FMA_ASM_RE, BANNED_LIBM_RE = fused.ANYWHERE, fused.BANNED_LIBM


def _find_rustc() -> str | None:
    found = shutil.which("rustc")
    if found:
        return found
    fallback = Path.home() / ".cargo" / "bin" / "rustc"
    if fallback.is_file():
        return str(fallback)
    return None


class SimKernelVmV1Tests(unittest.TestCase):
    _tmpdir: TemporaryDirectory | None = None
    _bin_exe: Path | None = None
    _test_exe: Path | None = None
    _asm_path: Path | None = None
    _base_flags: list[str] = []

    @classmethod
    def setUpClass(cls):
        rustc = _find_rustc()
        if rustc is None:
            raise RuntimeError("rustc is required for the native kernel gates")
        if not SRC.is_file():
            raise AssertionError(f"missing {SRC}")
        cls._tmpdir = TemporaryDirectory(prefix="sapphire_sim_kernel_vm_v1_")
        tmp = Path(cls._tmpdir.name)
        cls._bin_exe = tmp / "sim_kernel_vm_v1"
        cls._test_exe = tmp / "sim_kernel_vm_v1_test"
        cls._asm_path = tmp / "sim_kernel_vm_v1.s"

        base_flags = [
            rustc,
            "--edition=2021",
            "-O",
            "-C",
            "overflow-checks=yes",
            "-C",
            "llvm-args=-fp-contract=off",
            "-D",
            "warnings",
        ]
        if platform.machine().lower() in ("x86_64", "amd64"):
            base_flags.extend(["-C", "target-feature=-fma"])
        cls._base_flags = base_flags

        p_bin = subprocess.Popen(
            [*base_flags, str(SRC), "-o", str(cls._bin_exe)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        p_test = subprocess.Popen(
            [*base_flags, "--test", str(SRC), "-o", str(cls._test_exe)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        p_asm = subprocess.Popen(
            [*base_flags, "--emit=asm", str(SRC), "-o", str(cls._asm_path)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        _, err_b = p_bin.communicate(timeout=90)
        _, err_t = p_test.communicate(timeout=90)
        _, err_a = p_asm.communicate(timeout=90)
        if p_bin.returncode != 0:
            raise AssertionError(
                f"rustc bin failed ({p_bin.returncode}): {err_b.decode('utf-8', 'replace')}"
            )
        if p_test.returncode != 0:
            raise AssertionError(
                f"rustc --test failed ({p_test.returncode}): {err_t.decode('utf-8', 'replace')}"
            )
        if p_asm.returncode != 0:
            raise AssertionError(
                f"rustc --emit=asm failed ({p_asm.returncode}): {err_a.decode('utf-8', 'replace')}"
            )

    @classmethod
    def tearDownClass(cls):
        if cls._tmpdir is not None:
            cls._tmpdir.cleanup()
            cls._tmpdir = None

    def test_source_abi_and_contract_invariants(self):
        """Always-run offline check verifying safety, zero-FMA discipline, all 6 gates & 10 ABI proofs."""
        self.assertTrue(SRC.is_file(), f"missing {SRC}")
        text = SRC.read_text(encoding="utf-8")
        first_line = text.splitlines()[0].strip()
        self.assertEqual(first_line, "#![forbid(unsafe_code)]")
        self.assertNotIn(".mul_add(", text, "banned FMA intrinsic .mul_add( found in sim_kernel_vm_v1.rs")
        self.assertIsNone(
            re.search(r"\bunsafe\s*\{", text),
            "unsafe block found in #![forbid(unsafe_code)] suite",
        )
        for gid, gname in EXPECTED_GATES:
            self.assertIn(f'"{gid}"', text, f"missing gate ID {gid}")
            self.assertIn(gname, text, f"missing gate name {gname}")
        for struct_name, expected_sz in CANONICAL_ABI_STRUCTS:
            proof = f"assert!(size_of::<{struct_name}>() == {expected_sz});"
            self.assertIn(proof, text, f"missing compile-time ABI proof: {proof}")
        self.assertIn("assert!(ML_4_LANE_RF_BYTES == 35_840);", text)
        self.assertIn("assert!(ML_RADIX_TOTAL_BYTES == 87_296);", text)

    def test_zero_fma_and_zero_libm_relocs(self):
        """Verify 0 FMA in --emit=asm (and objdump if present) plus 0 libm relocations via nm -u."""
        assert self._asm_path is not None and self._bin_exe is not None
        asm_text = self._asm_path.read_text(encoding="utf-8")
        asm_fma = FMA_ASM_RE.findall(asm_text)
        self.assertEqual(len(asm_fma), 0, f"FMA instructions found in --emit=asm: {asm_fma[:10]}")

        objdump = shutil.which("objdump")
        if objdump:
            dis = subprocess.check_output([objdump, "-d", str(self._bin_exe)], text=True, timeout=60)
            bin_fma = FMA_ASM_RE.findall(dis)
            self.assertEqual(len(bin_fma), 0, f"FMA instructions found in objdump -d: {bin_fma[:10]}")

        nm = shutil.which("nm")
        if nm:
            nm_out = subprocess.check_output([nm, "-u", str(self._bin_exe)], text=True, timeout=30)
            libm_hits = [ln.strip() for ln in nm_out.splitlines() if BANNED_LIBM_RE.search(ln)]
            self.assertEqual(len(libm_hits), 0, f"External libm relocations found in nm -u: {libm_hits}")

    def test_banned_libm_pattern_covers_the_math_library(self):
        one_arg = "sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh exp exp2 expm1 log log2 log10 log1p".split()
        rest = "atan2 sincos pow cbrt hypot erf erfc tgamma lgamma fma fmod remainder".split()
        for name in [n + f for n in one_arg + rest for f in ("", "f")] + ["floorf", "ceilf", "truncf", "roundf", "rintf", "sqrtf"]:
            for line in (f"                 U {name}", f"_{name}", f"                 U {name}@GLIBC_2.29"):
                self.assertRegex(line, BANNED_LIBM_RE)
        for name in ("___sincosf_stret", "___sincos_stret"):
            self.assertRegex(name, BANNED_LIBM_RE)
        for name in ("_memcpy", "_expand", "_logger", "_catch_exp_info", "__Unwind_Resume", "_costly", "dyld_stub_binder"):
            self.assertNotRegex(name, BANNED_LIBM_RE)

    def test_x86_64_listing_has_no_fused_opcode_and_no_libm_call(self):
        """ARM64 rounds in one instruction where plain x86-64 calls floorf, so the ARM64 listing cannot show that call."""
        faults = fused.x86_64_faults(SRC)
        if faults is None:
            self.skipTest(f"the Rust target {fused.X86_TARGET} is not installed, so x86-64 code is not searched")
        self.assertEqual(faults, [])

    def test_published_count_and_digest(self):
        """The Rust test count and the overall digest equal the published pair in m7_core_truth.py."""
        if EMPTY:
            self.skipTest("m7_core_truth.CORE has no count and digest yet")
        assert self._test_exe is not None
        listed = subprocess.run([str(self._test_exe), "--list"], capture_output=True, text=True, timeout=30)
        self.assertEqual(listed.returncode, 0, listed.stderr)
        tests = len(re.findall(r": test$", listed.stdout, re.MULTILINE))
        self.assertEqual((tests, self._run_json_once()["overall_state_digest"]), CORE["sim_kernel_vm_v1"])

    def test_missing_rustc_is_an_error(self):
        with mock.patch.dict(os.environ, {"PATH": "", "HOME": ""}):
            with self.assertRaisesRegex(RuntimeError, "^rustc is required for the native kernel gates$"):
                type(self).setUpClass()

    def test_bad_arguments_exit_2(self):
        assert self._bin_exe is not None
        for args in (["--no-such-flag"], ["--gate"], ["--gate", "K99"]):
            with self.subTest(args=args):
                res = subprocess.run([str(self._bin_exe), "--json", *args], capture_output=True, text=True, timeout=60)
                self.assertEqual((res.returncode, res.stdout), (2, ""), res.stderr)

    def _check_scorecard(self, d: dict):
        """Correctness decides. The label is a report: no saving fails this test."""
        self.assertTrue(d["all_passed"], d)
        self.assertIsInstance(d["savings_target_pct"], float)
        for k in d["gates"]:
            with self.subTest(gate=k["id"]):
                self.assertTrue(k["invariant_ok"] and k["passed"], k)
                self.assertRegex(k["baseline"], r"^((m6|standard): .+|uncached|synthetic|none)$")
                fair = k["baseline"].startswith(("m6: ", "standard: "))
                labels = ("meets target", "below target") if fair else ("no fair baseline",)
                self.assertIn(k["savings"], labels)

    def _run_json_once(self, extra_args: list[str] | None = None) -> dict:
        assert self._bin_exe is not None
        cmd = [str(self._bin_exe), "--json"]
        if extra_args:
            cmd.extend(extra_args)
        res = subprocess.run(
            cmd,
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertTrue(
            res.stdout.strip().startswith("{"),
            f"sim_kernel_vm_v1 --json produced invalid output (rc={res.returncode}): {res.stderr}",
        )
        self.assertEqual(res.returncode, 0, res.stderr or res.stdout)
        return json.loads(res.stdout)

    def test_all_6_gates_pass_and_bit_deterministic(self):
        for _ in range(2):
            d1 = self._run_json_once()
            self.assertEqual((d1["suite"], d1["schema_version"]), ("sim_kernel_vm_v1", 1))
            self._check_scorecard(d1)
            self.assertEqual(d1["state_digest"], EXPECTED_OVERALL)
            self.assertEqual(d1["overall_state_digest"], EXPECTED_OVERALL)
            self.assertEqual([(g["id"], g["name"]) for g in d1["gates"]], EXPECTED_GATES)
            self.assertEqual({g["id"]: g["digest"] for g in d1["gates"]}, EXPECTED_DIGESTS)

        gmap = {g["id"]: g for g in d1["gates"]}
        # Gate K1 thresholds
        k1 = gmap["K1"]
        self.assertTrue(k1["w1_to_w8_and_aot_memcmp_eq"])
        self.assertTrue(k1["tail_4051_memcmp_eq"])
        self.assertTrue(k1["multi10_memcmp_eq"])
        self.assertTrue(k1["scalar_outputs_eq"])
        self.assertTrue(k1["command_buffers_unmoved"])
        # Dispatches counted by one rule in both interpreters: 165 per run of the kernel
        self.assertEqual((k1["baseline_work"], k1["v2_work"]), (165 * 4096, 165 * 64))
        # One worker: rows, commands and registers; the VM adds a lock per chunk slot and two key arrays
        self.assertEqual((k1["baseline_bytes"], k1["v2_bytes"]), (458_888, 885_504))

        # Gate K2 thresholds
        k2 = gmap["K2"]
        self.assertEqual((k2["max_delta_bytes_per_tick"], k2["full_table_bytes"]), (2576, 3072))
        self.assertTrue(k2["rewind_memcmp_eq"])
        self.assertTrue(k2["replay_memcmp_eq"])
        self.assertTrue(k2["confirmed_untouched"])
        self.assertEqual((k2["peer_ticks"], k2["peer_confirmed_reads"]), (1000, 18))
        self.assertGreater(k2["peer_rollbacks"], 0)
        self.assertTrue(k2["depth0_eq_depth8"])
        self.assertTrue(k2["session_cap_decides"])

        # Gate K3 thresholds (L5 Visual Parallel, Decision #6)
        k3 = gmap["K3"]
        self.assertTrue(k3["l4_sim_digest_unchanged"])
        self.assertTrue(k3["w1_to_w8_bit_exact"])
        self.assertTrue(k3["scalar_outputs_eq"] and k3["tail_8147_eq"] and k3["batches_eq"])
        self.assertEqual((k3["baseline_work"], k3["v2_work"]), (38 * 8192, 38 * 128))
        self.assertEqual((k3["baseline_bytes"], k3["v2_bytes"]), (524_424, 844_544))
        self.assertEqual(k3["cmds_dropped"], 0)
        self.assertEqual(k3["mc_budget"], "not measured: needs a MobileCompact device")
        self.assertGreater(k3["st8_flashes_clamped"], 0)

        # Gate K4 thresholds
        k4 = gmap["K4"]
        self.assertEqual(k4["negative_controls_total"], 77)
        self.assertEqual(k4["negative_controls_passed"], k4["negative_controls_total"])
        self.assertTrue(k4["quarantine_w_invariant"])
        self.assertEqual(k4["quarantine_until_tick"], 160)
        # The citizen job reads all six columns of 192 occupied slots in 64 chunks.
        # Logical fuel and the emission prefix are unchanged even on the last partial packet.
        self.assertEqual(k4["citizens"], {
            "equal": True, "full_dispatches": 960, "packed_dispatches": 150,
            "packets": 10, "commands": 1152, "fuel": 4672, "mc_bytes": 108800,
            "digest": "0x5b3a8b0e5a94dcc5",
        })
        # The unchanged 63-addition outer tree combines the original chunk roots.
        self.assertEqual(k4["citizen_tree"], {
            "equal": True, "full_dispatches": 384, "packed_dispatches": 24,
            "packets": 4, "fuel": 2624, "full_lane_adds": 4032, "packed_lane_adds": 1152,
            "bits": "0x43030ec2",
        })

        # Gate K5 thresholds
        k5 = gmap["K5"]
        self.assertEqual(k5["checks_total"], 61)
        self.assertEqual(k5["checks_passed"], k5["checks_total"])
        self.assertLess(k5["max_trig_err"], 1e-5)

        # Gate K6 thresholds
        k6 = gmap["K6"]
        self.assertEqual(k6["ml_4lane_rf_bytes"], 35840)
        self.assertEqual(k6["ml_radix_total_bytes"], 87296)
        self.assertTrue(k6["struct_ref_dom_isolated"])
        self.assertTrue(k6["ugc_desktop_mask_ok"])

    def test_check_abi_and_single_gate_cli(self):
        assert self._bin_exe is not None
        res = subprocess.run(
            [str(self._bin_exe), "--check-abi"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(res.returncode, 0, res.stdout + "\n" + res.stderr)
        self.assertIn("PASS", res.stdout)
        for struct_name, _ in CANONICAL_ABI_STRUCTS:
            self.assertIn(struct_name, res.stdout)

        single = self._run_json_once(["--gate", "K6"])
        self.assertEqual(len(single["gates"]), 1)
        self.assertEqual(single["gates"][0]["id"], "K6")
        self.assertTrue(single["all_passed"])

    def test_rust_unit_and_negative_control_suite_passes(self):
        assert self._test_exe is not None
        res = subprocess.run(
            [str(self._test_exe), "--test-threads=1"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=90,
        )
        self.assertEqual(res.returncode, 0, res.stdout + "\n" + res.stderr)
        self.assertIn("test result: ok.", res.stdout)
        self.assertIn("0 failed", res.stdout)
        m = re.search(r"(\d+)\s+passed;", res.stdout)
        self.assertIsNotNone(m, f"could not parse passed count from: {res.stdout}")
        assert m is not None
        self.assertEqual(int(m.group(1)), EXPECTED_RUST_TESTS)
        self.assertIn(" 0 ignored;", res.stdout)

    def test_steady_step_makes_no_heap_request(self):
        """The counter must also see the one request that the harness makes on purpose."""
        assert self._bin_exe is not None
        exe = self._bin_exe.with_name("sim_kernel_vm_alloc")
        build = subprocess.run([*self._base_flags, str(ALLOC_SRC), "-o", str(exe)], capture_output=True, text=True, timeout=90)
        self.assertEqual(build.returncode, 0, build.stderr)
        res = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
        self.assertEqual((res.returncode, res.stdout), (0, "steps=50 heap_requests=0 control=1\n"), res.stderr)


if __name__ == "__main__":
    unittest.main()
