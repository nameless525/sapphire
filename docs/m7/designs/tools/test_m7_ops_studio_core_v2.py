"""Executable Rust verification harness for Sapphire M7 OpsStudioCore v2 (18 SOTA kernels O1..O18).

Compiles and runs `designs/tools/ops_studio_core_v2.rs` (including its 4 `#[path]` submodules
under `designs/tools/ops_studio_v2/`) strictly inside `TemporaryDirectory()` with:
  `rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings`
  (adding `-C target-feature=-fma` on x86_64)
verifying:
  - Always-running offline source & safety invariants (`#![forbid(unsafe_code)]` on line 1,
    zero `unsafe` blocks/functions, zero `.mul_add(`, zero banned H08 token across root + all
    4 submodules, all 18 kernel IDs O1..O18 present, and >= 18 compile-time `size_of` ABI proofs).
  - Zero FMA instructions in `--emit=asm` and linked `objdump -d` and zero banned `libm` external relocations via `nm -u`.
  - All 18 kernels (O1..O18) are correct: `invariant_ok`, `passed` and exit code 0. Every kernel names
    its baseline and carries a savings label; no saving decides a test.
  - Exact 2-process bit-identical `overall_state_digest` / `state_digest` and per-kernel
    `digest` across independent runs.
  - Exhaustive Rust `--test --test-threads=1` unit, ABI, determinism, and negative-control
    suite (`>= 238` tests, `0 failed`).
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
SRC = TOOLS / "ops_studio_core_v2.rs"
SUBMODULES = (
    TOOLS / "ops_studio_v2" / "ui_loc.rs",
    TOOLS / "ops_studio_v2" / "audio_dsp.rs",
    TOOLS / "ops_studio_v2" / "studio_coop_ops.rs",
    TOOLS / "ops_studio_v2" / "debug_ai_a11y.rs",
)
EXPECTED_IDS = [f"O{i}" for i in range(1, 19)]

# One table for every checker of this kit
FMA_ASM_RE, BANNED_LIBM_RE = fused.ANYWHERE, fused.BANNED_LIBM

# H08 hygiene guard (must use Compact Columnar Snapshot / CCS instead)
BANNED_H08_RE = re.compile(r"\b" + "to" + "on" + r"\b", re.IGNORECASE)


def _find_rustc() -> str | None:
    found = shutil.which("rustc")
    if found:
        return found
    fallback = Path.home() / ".cargo" / "bin" / "rustc"
    if fallback.is_file():
        return str(fallback)
    return None


class OpsStudioCoreV2Tests(unittest.TestCase):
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

        cls._tmpdir = TemporaryDirectory(prefix="sapphire_ops_studio_core_v2_")
        tmp = Path(cls._tmpdir.name)
        cls._bin_exe = tmp / "ops_studio_core_v2"
        cls._test_exe = tmp / "ops_studio_core_v2_test"
        cls._asm_path = tmp / "ops_studio_core_v2.s"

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
        _, err_b = p_bin.communicate(timeout=120)
        _, err_t = p_test.communicate(timeout=120)
        _, err_a = p_asm.communicate(timeout=120)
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

    def test_source_abi_and_safety_invariants(self):
        """Always-run offline check verifying #![forbid(unsafe_code)], zero FMA/H08, and O1..O18."""
        self.assertTrue(SRC.is_file(), f"missing {SRC}")
        root_text = SRC.read_text(encoding="utf-8")
        first_line = root_text.splitlines()[0].strip()
        self.assertEqual(first_line, "#![forbid(unsafe_code)]")

        all_texts: list[tuple[Path, str]] = [(SRC, root_text)]
        for sub in SUBMODULES:
            self.assertTrue(sub.is_file(), f"missing submodule {sub}")
            all_texts.append((sub, sub.read_text(encoding="utf-8")))

        combined_sub = "\n".join(text for _, text in all_texts[1:])
        for path, text in all_texts:
            self.assertNotIn(
                ".mul_add(",
                text,
                f"banned FMA intrinsic .mul_add( found in {path.name}",
            )
            self.assertIsNone(
                re.search(r"\bunsafe\s*(\{|fn\b|impl\b|trait\b)", text),
                f"unsafe construct found in #![forbid(unsafe_code)] file {path.name}",
            )
            self.assertIsNone(
                BANNED_H08_RE.search(text),
                f"banned H08 token found in {path.name}; use Compact Columnar Snapshot (CCS)",
            )

        for kid in EXPECTED_IDS:
            self.assertIn(f'"{kid}"', combined_sub, f"missing kernel ID {kid} in ops_studio_v2 submodules")

        size_of_proofs = re.findall(r"size_of::<[A-Za-z0-9_]+>\(\)", combined_sub)
        self.assertGreaterEqual(
            len(size_of_proofs),
            18,
            f"expected >= 18 size_of ABI proofs across submodules, found {len(size_of_proofs)}",
        )

    def test_zero_fma_and_zero_libm_relocs(self):
        """Verify 0 FMA in --emit=asm and objdump -d plus 0 libm relocations via nm -u."""
        assert self._asm_path is not None and self._bin_exe is not None
        asm_text = self._asm_path.read_text(encoding="utf-8")
        asm_fma = FMA_ASM_RE.findall(asm_text)
        self.assertEqual(len(asm_fma), 0, f"FMA instructions found in --emit=asm: {asm_fma[:10]}")

        objdump = shutil.which("objdump")
        if objdump:
            dis = subprocess.check_output(
                [objdump, "-d", str(self._bin_exe)],
                text=True,
                timeout=60,
            )
            bin_fma = FMA_ASM_RE.findall(dis)
            self.assertEqual(
                len(bin_fma),
                0,
                f"FMA instructions found in objdump -d: {bin_fma[:10]}",
            )

        nm = shutil.which("nm")
        if nm:
            nm_out = subprocess.check_output(
                [nm, "-u", str(self._bin_exe)],
                text=True,
                timeout=30,
            )
            libm_hits = [ln.strip() for ln in nm_out.splitlines() if BANNED_LIBM_RE.search(ln)]
            self.assertEqual(
                len(libm_hits),
                0,
                f"External libm relocations found in nm -u: {libm_hits}",
            )

    def test_banned_libm_pattern_covers_the_math_library(self):
        one_arg = "sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh exp exp2 exp10 expm1 log log2 log10 log1p".split()
        rest = "atan2 sincos pow cbrt hypot erf erfc tgamma lgamma fma fmod remainder".split()
        rounding = "floor ceil trunc round rint sqrt".split()
        for name in [n + f for n in one_arg + rest + rounding for f in ("", "f")]:
            for line in (f"                 U {name}", f"_{name}", f"                 U {name}@GLIBC_2.29"):
                self.assertRegex(line, BANNED_LIBM_RE)
        for name in ("___sincosf_stret", "___sincos_stret"):
            self.assertRegex(name, BANNED_LIBM_RE)
        for name in ("_memcpy", "_expand", "_logger", "_catch_exp_info", "__Unwind_Resume", "_costly", "_logical",
                     "_posix_memalign", "__tlv_bootstrap", "dyld_stub_binder"):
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
        self.assertEqual((tests, self._run_json_once()["overall_state_digest"]), CORE["ops_studio_core_v2"])

    def test_missing_rustc_is_an_error(self):
        with mock.patch.dict(os.environ, {"PATH": "", "HOME": ""}):
            with self.assertRaisesRegex(RuntimeError, "^rustc is required for the native kernel gates$"):
                type(self).setUpClass()

    def test_bad_arguments_exit_2(self):
        assert self._bin_exe is not None
        for args in (["--no-such-flag"], ["--kernel"], ["--kernel", "O99"]):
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
                self.assertRegex(k["baseline"], r"^((m6|standard): .+|uncached|synthetic)$")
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
            timeout=90,
        )
        self.assertTrue(
            res.stdout.strip().startswith("{"),
            f"ops_studio_core_v2 --json produced invalid output (rc={res.returncode}): {res.stderr}",
        )
        self.assertEqual(res.returncode, 0, res.stderr or res.stdout)
        return json.loads(res.stdout)

    def test_all_18_kernels_correct_and_bit_deterministic(self):
        d1 = self._run_json_once()
        d2 = self._run_json_once()

        self.assertEqual(d1["suite"], "ops_studio_core_v2")
        self.assertEqual(d2["suite"], "ops_studio_core_v2")
        self.assertEqual(d1["schema_version"], 1)
        self._check_scorecard(d1)
        self._check_scorecard(d2)
        self.assertEqual(d1["overall_state_digest"], d1["state_digest"])
        self.assertEqual(
            d1["overall_state_digest"],
            d2["overall_state_digest"],
            f"non-deterministic master digest: {d1['overall_state_digest']} vs {d2['overall_state_digest']}",
        )

        self.assertEqual(len(d1["kernels"]), 18)
        self.assertEqual(len(d2["kernels"]), 18)
        self.assertEqual([k["id"] for k in d1["kernels"]], EXPECTED_IDS)
        self.assertEqual([k["id"] for k in d2["kernels"]], EXPECTED_IDS)

        for k1, k2 in zip(d1["kernels"], d2["kernels"]):
            with self.subTest(kernel=f"{k1['id']}:{k1['name']}"):
                for field in ("digest", "baseline_work", "v2_work", "baseline_bytes", "v2_bytes"):
                    self.assertEqual(k1[field], k2[field], f"{k1['id']} {field} changed between two runs")

    def test_text_and_single_kernel_cli(self):
        assert self._bin_exe is not None
        single = self._run_json_once(["--kernel", "O18"])
        self.assertEqual(len(single["kernels"]), 1)
        self.assertEqual(single["kernels"][0]["id"], "O18")
        self.assertTrue(single["kernels"][0]["invariant_ok"])

        txt = subprocess.run(
            [str(self._bin_exe), "--text", "--kernel", "O1"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertIn("OpsStudioCore v2", txt.stdout)
        self.assertIn("O1", txt.stdout)
        self.assertIn("overall_state_digest=", txt.stdout)

        abi = subprocess.run(
            [str(self._bin_exe), "--check-abi"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(abi.returncode, 0, f"--check-abi failed: {abi.stderr}")
        self.assertIn("ABI", abi.stdout)

    def test_rust_unit_suite_passes(self):
        assert self._test_exe is not None
        res = subprocess.run(
            [str(self._test_exe), "--test-threads=1"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=120,
        )
        self.assertEqual(
            res.returncode,
            0,
            f"ops_studio_core_v2_test failed (rc={res.returncode}):\n{res.stdout}\n{res.stderr}",
        )
        self.assertIn("test result: ok.", res.stdout)
        self.assertIn("0 failed", res.stdout)
        m = re.search(r"(\d+)\s+passed;", res.stdout)
        self.assertIsNotNone(m, f"could not parse passed count from: {res.stdout}")
        assert m is not None
        self.assertGreaterEqual(
            int(m.group(1)),
            238,
            f"expected >= 238 Rust unit tests, got {m.group(1)}",
        )


if __name__ == "__main__":
    unittest.main()
