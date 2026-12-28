"""Executable Rust verification harness for Sapphire M7 AnimCore v2 (8 SOTA kernels K1..K8).

Compiles and runs `designs/tools/anim_core_v2.rs` strictly inside `TemporaryDirectory()` with:
  `rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings`
  (adding `-C target-feature=-fma` on x86_64)
verifying:
  - Offline source & safety invariants (`#![forbid(unsafe_code)]` on line 1, zero `unsafe`,
    zero `.mul_add(`, zero banned H08 tokens, all 8 kernel IDs K1..K8 present, and >= 24
    compile-time `size_of` ABI proofs; the suite itself reports 32 ABI structs).
  - Zero FMA instructions in `--emit=asm` and linked `objdump -d` and zero banned `libm` external relocations
    via `nm -u` (fp_gate/fused.py has both tables).
  - All 8 kernels (K1..K8) are correct: `invariant_ok`, `passed` and exit code 0. Every kernel names
    an M6 or standard baseline and carries a savings label; no saving decides a test.
  - Exact 2-process bit-identical `overall_state_digest` / `state_digest` and per-kernel `digest`.
  - Exhaustive Rust `--test --test-threads=1` unit, ABI, determinism, and negative-control suite
    (every `#[test]` in the source, `>= 114`, `0 failed`).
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
SRC = TOOLS / "anim_core_v2.rs"
SOURCES = [SRC, *sorted((TOOLS / "motion").glob("*.rs"))]
EXPECTED_IDS = [f"K{i}" for i in range(1, 9)]

# One table for every checker of this kit
FMA_ASM_RE, BANNED_LIBM_RE = fused.ANYWHERE, fused.BANNED_LIBM

BANNED_H08_RE = re.compile(r"\b" + "to" + "on" + r"\b", re.IGNORECASE)
HEX_DIGEST_RE = re.compile(r"^0x[0-9a-f]{16}$")


def _find_rustc() -> str | None:
    found = shutil.which("rustc")
    if found:
        return found
    fallback = Path.home() / ".cargo" / "bin" / "rustc"
    if fallback.is_file():
        return str(fallback)
    return None


class AnimCoreV2Tests(unittest.TestCase):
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

        cls._tmpdir = TemporaryDirectory(prefix="sapphire_anim_core_v2_")
        tmp = Path(cls._tmpdir.name)
        cls._bin_exe = tmp / "anim_core_v2"
        cls._test_exe = tmp / "anim_core_v2_test"
        cls._asm_path = tmp / "anim_core_v2.s"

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

    def test_01_offline_source_safety_h08_and_abi_proofs(self):
        self.assertTrue(SRC.is_file(), f"missing {SRC}")
        txt = "\n".join(path.read_text("utf-8") for path in SOURCES)
        first_line = txt.splitlines()[0].strip()
        self.assertEqual(first_line, "#![forbid(unsafe_code)]")
        self.assertNotIn(".mul_add(", txt, f"banned .mul_add( in {SRC.name}")
        self.assertIsNone(
            re.search(r"\bunsafe\s*(\{|fn\b|impl\b|trait\b)", txt),
            f"unsafe construct found in {SRC.name}",
        )
        self.assertIsNone(BANNED_H08_RE.search(txt), f"H08 banned token in {SRC.name}")
        for kid in EXPECTED_IDS:
            self.assertIn(f'"{kid}"', txt, f"missing kernel id {kid}")
        size_of_count = len(re.findall(r"size_of::<[^>]+>\(\)", txt))
        self.assertGreaterEqual(
            size_of_count,
            24,
            f"expected >= 24 size_of ABI proofs, got {size_of_count}",
        )

    def test_02_zero_fma_asm_and_zero_libm_relocations(self):
        assert self._asm_path is not None and self._bin_exe is not None
        asm = self._asm_path.read_text("utf-8", errors="replace")
        asm_hits = FMA_ASM_RE.findall(asm)
        self.assertEqual(asm_hits, [], f"FMA instructions in --emit=asm: {asm_hits[:10]}")

        objdump = shutil.which("objdump")
        if objdump:
            od = subprocess.run(
                [objdump, "-d", str(self._bin_exe)],
                capture_output=True,
                text=True,
                timeout=60,
            )
            self.assertEqual(od.returncode, 0)
            od_hits = FMA_ASM_RE.findall(od.stdout)
            self.assertEqual(od_hits, [], f"FMA instructions in objdump -d: {od_hits[:10]}")

        nm = shutil.which("nm")
        if nm:
            nm_out = subprocess.run(
                [nm, "-u", str(self._bin_exe)],
                capture_output=True,
                text=True,
                timeout=30,
            )
            self.assertEqual(nm_out.returncode, 0)
            libm_hits = sorted(set(BANNED_LIBM_RE.findall(nm_out.stdout)))
            self.assertEqual(libm_hits, [], f"banned external libm relocations: {libm_hits}")

    def test_03_check_abi_text_and_single_kernel_cli(self):
        assert self._bin_exe is not None
        r_abi = subprocess.run(
            [str(self._bin_exe), "--check-abi"],
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(r_abi.returncode, 0, r_abi.stderr)
        self.assertIn("ABI OK", r_abi.stdout)

        for kid in ("K1", "K8"):
            r_one = subprocess.run(
                [str(self._bin_exe), "--json", "--kernel", kid],
                capture_output=True,
                text=True,
                timeout=60,
            )
            self.assertEqual(r_one.returncode, 0, r_one.stderr)
            d_one = json.loads(r_one.stdout)
            self.assertEqual(d_one["kernel_count"], 1)
            self.assertEqual(d_one["kernels"][0]["id"], kid)
            self.assertTrue(d_one["all_passed"])

        r_txt = subprocess.run(
            [str(self._bin_exe), "--text", "--kernel", "K1"],
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertEqual(r_txt.returncode, 0, r_txt.stderr)
        self.assertIn("AnimCore v2", r_txt.stdout)
        self.assertIn("overall_state_digest=", r_txt.stdout)

        r_bad = subprocess.run(
            [str(self._bin_exe), "--json", "--kernel", "K99"],
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertNotEqual(r_bad.returncode, 0)

    def test_fused_and_libm_tables_catch_every_name(self):
        fused.self_test()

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
        self.assertEqual((tests, self._run_json_once()["overall_state_digest"]), CORE["anim_core_v2"])

    def test_missing_rustc_is_an_error(self):
        with mock.patch.dict(os.environ, {"PATH": "", "HOME": ""}):
            with self.assertRaisesRegex(RuntimeError, "^rustc is required for the native kernel gates$"):
                type(self).setUpClass()

    def test_bad_arguments_exit_2(self):
        assert self._bin_exe is not None
        for args in (["--no-such-flag"], ["--kernel"], ["--kernel", "K99"]):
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
                self.assertRegex(k["baseline"], r"^(m6|standard): .+$")
                self.assertIn(k["savings"], ("meets target", "below target"))

    def _run_json_once(self) -> dict:
        assert self._bin_exe is not None
        res = subprocess.run(
            [str(self._bin_exe), "--json"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=120,
        )
        if not res.stdout.strip().startswith("{"):
            raise AssertionError(
                f"anim_core_v2 --json produced invalid output (rc={res.returncode}): {res.stderr}"
            )
        data = json.loads(res.stdout)
        self.assertEqual(res.returncode, 0, res.stderr or data)
        return data

    def test_04_all_8_kernels_correct_and_2proc_bit_exact(self):
        r1 = self._run_json_once()
        r2 = self._run_json_once()

        self.assertEqual(r1["suite"], "anim_core_v2")
        self.assertEqual(r2["suite"], "anim_core_v2")
        self.assertEqual(r1["schema_version"], 2)
        self.assertEqual(r2["schema_version"], 2)
        self.assertEqual(r1["abi_proof_count"], 32)
        self.assertEqual([k["id"] for k in r1["kernels"]], EXPECTED_IDS)
        self.assertEqual([k["id"] for k in r2["kernels"]], EXPECTED_IDS)
        self._check_scorecard(r1)
        self._check_scorecard(r2)
        self.assertRegex(r1["overall_state_digest"], HEX_DIGEST_RE)
        self.assertEqual(r1["overall_state_digest"], r1["state_digest"])
        self.assertEqual(
            r1["overall_state_digest"],
            r2["overall_state_digest"],
            f"non-deterministic master digest: {r1['overall_state_digest']} vs {r2['overall_state_digest']}",
        )

        for k1, k2 in zip(r1["kernels"], r2["kernels"]):
            with self.subTest(kernel=f"{k1['id']}:{k1['name']}"):
                self.assertRegex(k1["digest"], HEX_DIGEST_RE)
                if k1["id"] == "K7":
                    # A clock value says nothing about correctness, so it is printed and never fails.
                    us = k1["v2_us"] / 16.0
                    print(f"K7: {us:.2f} us a speaker, budget 12 us {'met' if us < 12.0 else 'not met'}")
                for field in ("digest", "baseline_work", "v2_work", "baseline_bytes", "v2_bytes"):
                    self.assertEqual(k1[field], k2[field], f"{k1['id']} {field} changed between two runs")

    def test_05_rust_unit_and_negative_control_tests(self):
        assert self._test_exe is not None
        res = subprocess.run(
            [str(self._test_exe), "--test-threads=1"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=120,
        )
        self.assertEqual(res.returncode, 0, res.stdout + "\n" + res.stderr)
        m = re.search(r"test result: ok\. (\d+) passed; 0 failed;", res.stdout)
        self.assertIsNotNone(m, res.stdout)
        assert m is not None
        passed = int(m.group(1))
        written = sum(
            len(re.findall(r"^ +#\[test\]$", path.read_text("utf-8"), re.MULTILINE))
            for path in SOURCES
        )
        self.assertEqual(passed, written, "every #[test] in the source has to run and pass")
        self.assertGreaterEqual(passed, 114)


if __name__ == "__main__":
    unittest.main()
