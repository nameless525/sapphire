"""Executable Rust verification harness for Sapphire M7 WorldRenderCore v2 (18 SOTA kernels G1..G18).

Compiles and runs `designs/tools/world_render_core_v2.rs` (including the four kernel groups
under `designs/tools/world_render_v2/`, G8 water in `water/` and G13 speech in `hearing/`) strictly inside `TemporaryDirectory()` with:
  `rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings`
  (adding `-C target-feature=-fma` on x86_64)
verifying:
  - Offline source & safety invariants (`#![forbid(unsafe_code)]` on line 1, zero `unsafe`,
    zero `.mul_add(`, zero banned H08 tokens across root + submodules, all 18 kernel IDs
    G1..G18 present, and as many compile-time `size_of` ABI proofs in the 4 submodules as `--check-abi`
    and `--json` report).
  - Zero FMA instructions in `--emit=asm` and linked `objdump -d` and zero banned `f32`/`f64` `libm` external relocations via `nm -u`
    (the C math library, and `___?sincosf?_stret`).
  - All 18 kernels (G1..G18) are correct: `invariant_ok`, `passed` and exit code 0. Every kernel names
    its baseline and carries a savings label; no saving decides a test.
  - Exact 2-process bit-identical `overall_state_digest` / `state_digest` and per-kernel `digest`.
  - Exhaustive Rust `--test --test-threads=1` unit, ABI, determinism, and negative-control suite
    (`>= 287` tests, `0 failed`).
  - Exact speech paths and static animation outputs against directed graph and moving vertex controls.
  - Committed G10 CoW output, G15 pair traversal and G18 impulse and ray parity.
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
SRC = TOOLS / "world_render_core_v2.rs"
SUBMODULES = (
    TOOLS / "world_render_v2" / "anime_cinema_vfx.rs",
    TOOLS / "world_render_v2" / "city_crowd_biome.rs",
    TOOLS / "world_render_v2" / "nav_tactical_ai.rs",
    TOOLS / "world_render_v2" / "creatures_openworld.rs",
)
EXPECTED_IDS = [f"G{i}" for i in range(1, 19)]
HEARING = tuple(sorted((TOOLS / "hearing").glob("*.rs")))

# One table for every checker of this kit
FMA_ASM_RE, BANNED_LIBM_RE = fused.ANYWHERE, fused.BANNED_LIBM

ABI_PROOF_RE = re.compile(r"\bassert!\(\s*(?:(?:std|core)::mem::)?size_of::<[^>]+>\(\)\s*==\s*[\d_]+\s*[,)]")

BANNED_H08_RE = re.compile(r"\b" + "to" + "on" + r"\b", re.IGNORECASE)


def _find_rustc() -> str | None:
    found = shutil.which("rustc")
    if found:
        return found
    fallback = Path.home() / ".cargo" / "bin" / "rustc"
    if fallback.is_file():
        return str(fallback)
    return None


class WorldRenderCoreV2Tests(unittest.TestCase):
    _tmpdir: TemporaryDirectory | None = None
    _bin_exe: Path | None = None
    _test_exe: Path | None = None
    _asm_path: Path | None = None

    @classmethod
    def setUpClass(cls):
        rustc = _find_rustc()
        if rustc is None:
            raise RuntimeError("rustc is required for the native kernel gates")
        if not SRC.is_file():
            raise AssertionError(f"missing {SRC}")
        for sub in SUBMODULES:
            if not sub.is_file():
                raise AssertionError(f"missing submodule {sub}")

        cls._tmpdir = TemporaryDirectory(prefix="sapphire_world_render_core_v2_")
        tmp = Path(cls._tmpdir.name)
        cls._bin_exe = tmp / "world_render_core_v2"
        cls._test_exe = tmp / "world_render_core_v2_test"
        cls._asm_path = tmp / "world_render_core_v2.s"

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
        _, err_b = p_bin.communicate(timeout=180)
        _, err_t = p_test.communicate(timeout=180)
        _, err_a = p_asm.communicate(timeout=180)
        if p_bin.returncode != 0:
            raise AssertionError(f"rustc bin failed ({p_bin.returncode}): {err_b.decode('utf-8', 'replace')}")
        if p_test.returncode != 0:
            raise AssertionError(f"rustc --test failed ({p_test.returncode}): {err_t.decode('utf-8', 'replace')}")
        if p_asm.returncode != 0:
            raise AssertionError(f"rustc --emit=asm failed ({p_asm.returncode}): {err_a.decode('utf-8', 'replace')}")

    @classmethod
    def tearDownClass(cls):
        if cls._tmpdir is not None:
            cls._tmpdir.cleanup()
            cls._tmpdir = None

    def test_01_offline_source_safety_h08_and_abi_proofs(self):
        all_files = (SRC, *SUBMODULES, *HEARING, TOOLS / "water" / "phase.rs")
        first_line = SRC.read_text("utf-8").splitlines()[0].strip()
        self.assertEqual(first_line, "#![forbid(unsafe_code)]")
        combined = ""
        for p in all_files:
            txt = p.read_text("utf-8")
            combined += txt + "\n"
            self.assertNotIn(".mul_add(", txt, f"banned .mul_add( in {p.name}")
            self.assertIsNone(
                re.search(r"\bunsafe\s*(\{|fn\b|impl\b|trait\b)", txt),
                f"unsafe construct found in {p.name}",
            )
            self.assertIsNone(BANNED_H08_RE.search(txt), f"H08 banned token in {p.name}")
        for kid in EXPECTED_IDS:
            self.assertIn(f'"{kid}"', combined, f"missing kernel id {kid}")

    def _count_abi_proofs(self) -> int:
        """`assert!(size_of::<T>() == N)` in the submodules. The root repeats some for the types that it holds."""
        return sum(len(ABI_PROOF_RE.findall(p.read_text("utf-8"))) for p in SUBMODULES)

    def test_02_zero_fma_asm_and_zero_libm_relocations(self):
        assert self._asm_path is not None and self._bin_exe is not None
        asm = self._asm_path.read_text("utf-8", errors="replace")
        asm_hits = FMA_ASM_RE.findall(asm)
        self.assertEqual(asm_hits, [], f"FMA instructions in --emit=asm: {asm_hits[:10]}")

        objdump = shutil.which("objdump")
        if objdump:
            od = subprocess.run([objdump, "-d", str(self._bin_exe)], capture_output=True, text=True, timeout=60)
            self.assertEqual(od.returncode, 0)
            od_hits = FMA_ASM_RE.findall(od.stdout)
            self.assertEqual(od_hits, [], f"FMA instructions in objdump -d: {od_hits[:10]}")

        nm = shutil.which("nm")
        if nm:
            nm_out = subprocess.run([nm, "-u", str(self._bin_exe)], capture_output=True, text=True, timeout=30)
            self.assertEqual(nm_out.returncode, 0)
            libm_hits = sorted(set(BANNED_LIBM_RE.findall(nm_out.stdout)))
            self.assertEqual(libm_hits, [], f"banned external libm relocations: {libm_hits}")

    def test_03_check_abi_and_single_kernel_cli(self):
        assert self._bin_exe is not None
        r_abi = subprocess.run([str(self._bin_exe), "--check-abi"], capture_output=True, text=True, timeout=30)
        self.assertEqual(r_abi.returncode, 0, r_abi.stderr)
        proofs = self._count_abi_proofs()
        self.assertEqual(r_abi.stdout.strip(), f"ABI OK ({proofs} compile-time proofs verified)")

        r_one = subprocess.run([str(self._bin_exe), "--json", "--kernel", "G1"], capture_output=True, text=True, timeout=60)
        self.assertEqual(r_one.returncode, 0, r_one.stderr)
        d_one = json.loads(r_one.stdout)
        self.assertEqual(d_one["kernel_count"], 1)
        self.assertEqual(d_one["abi_proof_count"], proofs)
        self.assertEqual(d_one["kernels"][0]["id"], "G1")

    def test_banned_libm_pattern_covers_the_math_library(self):
        one_arg = "sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh exp exp2 expm1 log log2 log10 log1p".split()
        rest = "atan2 sincos pow cbrt hypot erf erfc tgamma lgamma fma fmod remainder".split()
        rounding = "floor ceil trunc round rint sqrt".split()
        for name in [n + f for n in one_arg + rest + rounding for f in ("", "f")]:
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
        self.assertEqual((tests, self._run_json_once()["overall_state_digest"]), CORE["world_render_core_v2"])

    def test_missing_rustc_is_an_error(self):
        with mock.patch.dict(os.environ, {"PATH": "", "HOME": ""}):
            with self.assertRaisesRegex(RuntimeError, "^rustc is required for the native kernel gates$"):
                type(self).setUpClass()

    def test_bad_arguments_exit_2(self):
        assert self._bin_exe is not None
        for args in (["--no-such-flag"], ["--kernel"], ["--kernel", "G99"]):
            with self.subTest(args=args):
                res = subprocess.run([str(self._bin_exe), "--json", *args], capture_output=True, text=True, timeout=60)
                self.assertEqual((res.returncode, res.stdout), (2, ""), res.stderr)

    def _check_scorecard(self, d: dict):
        """Correctness decides. The label is a report: no saving fails this test."""
        self.assertTrue(d["all_passed"], d)
        self.assertIsInstance(d["savings_target_pct"], float)
        for k in d["kernels"]:
            with self.subTest(kernel=k["id"]):
                self.assertTrue(k["invariant_ok"] and k["passed"], k)
                part = r"(m6|standard|uncached|synthetic): [^;]+"
                self.assertRegex(k["baseline"], rf"^({part}(; {part})*|uncached|synthetic)$")
                fair = all(p.startswith(("m6: ", "standard: ")) for p in k["baseline"].split("; "))
                labels = ("meets target", "below target") if fair else ("no fair baseline",)
                self.assertIn(k["savings"], labels)

    def _run_json_once(self) -> dict:
        assert self._bin_exe is not None
        res = subprocess.run(
            [str(self._bin_exe), "--json"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=180,
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        return json.loads(res.stdout)

    def test_04_all_18_kernels_correct_and_2proc_bit_exact(self):
        r1 = self._run_json_once()
        r2 = self._run_json_once()
        for r in (r1, r2):
            self.assertEqual(r["suite"], "world_render_core_v2")
            self.assertEqual([k["id"] for k in r["kernels"]], EXPECTED_IDS)
            self._check_scorecard(r)
        # Retain output-only witnesses even when a benchmark adds new work or storage charges.
        rows = {k["id"]: k for k in r1["kernels"]}
        self.assertEqual(rows["G10"]["digest"], "0x5569963649432867")
        self.assertIn("same_rings=true", rows["G10"]["notes"])
        self.assertIn("pairs=6708->5874, units_over_cap=0, arms_agree=true", rows["G15"]["notes"])
        self.assertIn("imp64_0ulp=true, impulse_tests=1920, soa8=0", rows["G18"]["notes"])
        self.assertIn("payload=0xa60daf98afc520d4, empty_packets=5221, full_parity=true/true", rows["G18"]["notes"])
        self.assertEqual(r1["schema_version"], "world_render_core_v2.0")
        self.assertEqual(r1["overall_state_digest"], r2["overall_state_digest"])
        self.assertEqual(r1["state_digest"], r2["state_digest"])
        for k1, k2 in zip(r1["kernels"], r2["kernels"]):
            with self.subTest(kernel=f"{k1['id']}:{k1['name']}"):
                for field in ("digest", "baseline_work", "v2_work", "baseline_bytes", "v2_bytes"):
                    self.assertEqual(k1[field], k2[field], f"{k1['id']} {field} changed between two runs")

    def test_05_rust_unit_and_negative_control_tests(self):
        assert self._test_exe is not None
        res = subprocess.run(
            [str(self._test_exe), "--test-threads=1"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=180,
        )
        self.assertEqual(res.returncode, 0, res.stdout + "\n" + res.stderr)
        m = re.search(r"test result: ok\. (\d+) passed; 0 failed;", res.stdout)
        self.assertIsNotNone(m, res.stdout)
        assert m is not None
        passed = int(m.group(1))
        self.assertGreaterEqual(passed, 287, f"expected >= 287 Rust tests, got {passed}")

    def test_06_exact_hearing_against_grouped_control(self):
        """Work and complete output bytes are deterministic. The local time is informational."""
        assert self._bin_exe is not None
        run = subprocess.run([str(self._bin_exe), "--hearing"], capture_output=True, text=True, timeout=60)
        self.assertEqual(run.returncode, 0, run.stderr)
        report = json.loads(run.stdout)
        self.assertEqual(report["suite"], "G13-hearing")
        self.assertEqual((report["snapshot_bytes"], report["field_bytes"]), (1084, 2212))
        expected = {
            "market": (136, 73, "0x4a9642d3d20d8428"),
            "dense": (4368, 1376, "0x698f6c593270217c"),
            "parallel": (4368, 32, "0x73b7d23c6ab88129"),
            "tradeoffs": (4368, 288, "0x3bdb3ba1f7e9520a"),
            "long_leg": (4128, 3920, "0x3bdb3ba1f7e9520a"),
        }
        self.assertEqual([row["name"] for row in report["cases"]], list(expected))
        for row in report["cases"]:
            self.assertEqual(row["listeners"], 64)
            self.assertEqual((row["full_edges"], row["pruned_edges"], row["digest"]), expected[row["name"]])

        evidence = subprocess.run([str(self._bin_exe), "--hearing-witness"], capture_output=True, text=True, timeout=30)
        self.assertEqual(evidence.returncode, 0, evidence.stderr)
        self.assertEqual(json.loads(evidence.stdout), {
            "open": {"band": "clear", "distance_q2": 24, "loss_q1": 10, "route": 4097},
            "closed": {"band": "inaudible", "distance_q2": None, "loss_q1": None, "route": None},
            "muffled": {"band": "muffled", "distance_q2": 16, "loss_q1": 16, "route": 4098},
        })

    def test_07_exact_static_vat_and_moving_control(self):
        assert self._bin_exe is not None
        run = subprocess.run([str(self._bin_exe), "--vat-hold"], capture_output=True, text=True, timeout=60)
        self.assertEqual(run.returncode, 0, run.stderr)
        report = json.loads(run.stdout)
        self.assertEqual(report["suite"], "G15-vat-hold")
        self.assertEqual((report["bank_bytes"], report["vertices"], report["phases"]), (49152, 224, 48))
        self.assertEqual([
            (row["name"], row["selected_mode"], row["old_digest"], row["hold_digest"])
            for row in report["cases"]
        ], [
            ("grid", 3, "0x3c6173fe327e0255", "0x9b10db9211de1825"),
            ("float", 3, "0x32d109bdee2a80c5", "0xbbed7c64167117a5"),
            ("mixed", 3, "0xafb814a62dd7f915", "0x3058846c9650041d"),
            ("sparse", 1, "0x99ce6d18a4a1d259", "0x5aba60a53211773d"),
            ("moving", 1, "0x057a898816260581", "0x057a898816260581"),
        ])


if __name__ == "__main__":
    unittest.main()
