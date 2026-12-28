"""Executable Rust verification harness for Sapphire M7 ProcGenCore v2 (12 kernels P1..P12).

Compiles and runs `designs/tools/procgen_core_v2.rs` (including its `#[path]` submodules
under `designs/tools/procgen_v2/` and `wgsl_rules.rs`, which `P6` shares with `R12`) strictly inside `TemporaryDirectory()` with:
  `rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings`
  (adding `-C target-feature=-fma` on x86_64)
verifying:
  - Always-running offline source & safety invariants (`#![forbid(unsafe_code)]` on line 1,
    zero `unsafe` blocks/functions, zero `.mul_add(`, zero banned H08 token across root + all
    submodules, all 12 kernel IDs P1..P12 present, and >= 24 compile-time `size_of` ABI proofs).
  - Zero FMA instructions in `--emit=asm` and linked `objdump -d` and zero banned `f32`/`f64` `libm` external relocations via `nm -u`.
  - All 12 kernels (P1..P12) are correct: `invariant_ok`, `passed` and exit code 0. Every kernel names
    its baseline and carries a savings label; no saving decides a test.
  - Exact 2-process bit-identical `overall_state_digest` / `state_digest` and per-kernel
    `digest` across independent runs.
  - Exhaustive Rust `--test --test-threads=1` unit, ABI, determinism, and negative-control
    suite (`>= 140` tests, `0 failed`).
  - Separate P8 edit traces and published ford cuts, P9 cold pages, conflict closure and flood
    bank edits, and P10 socket classes. Only deterministic fields are pinned.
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
SRC = TOOLS / "procgen_core_v2.rs"
SUBMODULES = (
    TOOLS / "procgen_v2" / "proc_gfx.rs",
    TOOLS / "procgen_v2" / "proc_pcg.rs",
    TOOLS / "procgen_v2" / "hydrology.rs",
    TOOLS / "procgen_v2" / "scatter.rs",
    TOOLS / "procgen_v2" / "scatter_cold.rs",
    TOOLS / "procgen_v2" / "wfc.rs",
    TOOLS / "wgsl_rules.rs",
)
EXPECTED_IDS = [f"P{i}" for i in range(1, 13)]

# One table for every checker of this kit
FMA_ASM_RE, BANNED_LIBM_RE = fused.ANYWHERE, fused.BANNED_LIBM

# H08 hygiene guard
BANNED_H08_RE = re.compile(r"\b" + "to" + "on" + r"\b", re.IGNORECASE)


def _find_rustc() -> str | None:
    found = shutil.which("rustc")
    if found:
        return found
    fallback = Path.home() / ".cargo" / "bin" / "rustc"
    if fallback.is_file():
        return str(fallback)
    return None


class ProcGenCoreV2Tests(unittest.TestCase):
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

        cls._tmpdir = TemporaryDirectory(prefix="sapphire_procgen_core_v2_")
        tmp = Path(cls._tmpdir.name)
        cls._bin_exe = tmp / "procgen_core_v2"
        cls._test_exe = tmp / "procgen_core_v2_test"
        cls._asm_path = tmp / "procgen_core_v2.s"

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
        """Always-run offline check verifying #![forbid(unsafe_code)], zero FMA/H08, and P1..P12."""
        self.assertTrue(SRC.is_file(), f"missing {SRC}")
        root_text = SRC.read_text(encoding="utf-8")
        first_line = root_text.splitlines()[0].strip()
        self.assertEqual(first_line, "#![forbid(unsafe_code)]")

        all_texts: list[tuple[Path, str]] = [(SRC, root_text)]
        for sub in SUBMODULES:
            self.assertTrue(sub.is_file(), f"missing submodule {sub}")
            all_texts.append((sub, sub.read_text(encoding="utf-8")))

        combined_all = "\n".join(text for _, text in all_texts)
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
                f"banned H08 token found in {path.name}",
            )

        for kid in EXPECTED_IDS:
            self.assertIn(
                f'"{kid}"',
                combined_sub,
                f"missing kernel ID {kid} in procgen_v2 submodules",
            )

        size_of_proofs = re.findall(r"size_of::<[A-Za-z0-9_]+>\(\)", combined_all)
        self.assertGreaterEqual(
            len(size_of_proofs),
            24,
            f"expected >= 24 size_of ABI proofs across crate, found {len(size_of_proofs)}",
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
        self.assertEqual((tests, self._run_json_once()["overall_state_digest"]), CORE["procgen_core_v2"])

    def test_missing_rustc_is_an_error(self):
        with mock.patch.dict(os.environ, {"PATH": "", "HOME": ""}):
            with self.assertRaisesRegex(RuntimeError, "^rustc is required for the native kernel gates$"):
                type(self).setUpClass()

    def test_bad_arguments_exit_2(self):
        assert self._bin_exe is not None
        for args in (["--no-such-flag"], ["--kernel"], ["--kernel", "P99"]):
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
            f"procgen_core_v2 --json produced invalid output (rc={res.returncode}): {res.stderr}",
        )
        self.assertEqual(res.returncode, 0, res.stderr or res.stdout)
        return json.loads(res.stdout)

    def _report(self, mode: str) -> dict:
        assert self._bin_exe is not None
        raw = subprocess.check_output([str(self._bin_exe), mode], cwd=REPO_ROOT, timeout=90)
        report = json.loads(raw)
        self.assertEqual(report["schema_version"], 1)
        return report

    def test_ford_history_matches_the_shared_static_route_fixture(self):
        report = self._report("--ford-history")
        path = TOOLS / "procgen_v2" / "ford-history.json"
        self.assertEqual(report, json.loads(path.read_text(encoding="utf-8")))
        self.assertEqual((report["from"], report["to"], report["cost"]), (2, 0, 1))
        self.assertEqual(report["history"], [[1, 1, 1], [2, 1, 0], [3, 1, 1]])
        rows = []
        for p in report["probes"]:
            depth = p["level_q16"] - p["bed_q16"]
            self.assertGreaterEqual(depth, 0)
            rows.append([p["generation"], report["edge"], int(depth <= report["max_depth_q16"])])
            self.assertEqual(p["bridge_clear"], p["level_q16"] < report["deck_q16"])
        self.assertEqual(rows, report["history"])

    def test_hydrology_traces_include_dense_fallback_and_full_distance_parity(self):
        report = self._report("--hydrology-edits")
        self.assertTrue(report["includes_initial"])
        fields = ("case", "edits", "rebuilds", "local_labels", "local_directions", "local_sums", "digest")
        self.assertEqual([tuple(t[k] for k in fields) for t in report["traces"]], [
            ("ford", 32, 0, 256, 960, 1024, "0xbf01e97a61498b5b"),
            ("strokes", 32, 0, 660, 1392, 3901, "0x164ceaecd3773780"),
            ("basin", 2, 2, 0, 0, 0, "0x700ea4ea82483d0c"),
        ])
        for t in report["traces"]:
            self.assertEqual((t["cells_per_page"], t["worker_bytes"]), (16_384, 149_776))

    def test_scatter_closure_includes_competitors_beyond_the_flooded_bank(self):
        report = self._report("--scatter-closure")
        self.assertEqual((report["full_bytes"], report["graph_bytes"]), (182_576, 74_288))
        self.assertEqual((report["pairs"], report["rounds"], report["accepted"]), (62_951, 7, 797))
        self.assertEqual(report["digest"], "0x61fbc8041c485344")
        bank = report["bank"]
        self.assertTrue(bank["includes_initial"])
        self.assertEqual((bank["edits"], bank["session_bytes"]), (32, 77_376))
        self.assertEqual((bank["changed_mask_cells"], bank["dirty_cells"]), (109, 146))
        self.assertEqual((bank["changed_accepts"], bank["outside_mask"]), (39, 11))
        self.assertEqual(bank["digest"], "0x87bbf1196b81bcd7")

    def test_scatter_cold_rebuilds_each_page_and_charges_full_window_retries(self):
        report = self._report("--scatter-cold")
        self.assertFalse(report["reuse_page_data"])
        self.assertEqual((report["grid_bytes"], report["worker_bytes"]), (182_576, 48_436))
        self.assertEqual((report["first_border"], report["halo"]), (5, 16))
        fields = ("cells", "eligible", "mask_samples", "draws", "popped", "grid_slots", "pairs",
                  "ties", "deferred", "writes", "retry_roots", "charged_visits")
        self.assertEqual(tuple(report[k] for k in fields),
                         (5476, 4477, 21_904, 5440, 4506, 17_431, 8112, 83, 29, 3715, 0, 65_987))
        self.assertEqual((report["accepted"], report["trees"], report["clusters"]), (797, 504, 210))
        self.assertEqual(report["digest"], "0x61fbc8041c485344")
        batch = report["batch"]
        self.assertEqual((batch["pages"], batch["retry_pages"], batch["retry_roots"]), (27, 4, 5))
        self.assertEqual((batch["retry_visits"], batch["max_visits_per_page"]), (76, 23))
        self.assertEqual((batch["charged_visits"], batch["digest"]), (1_896_632, "0xf8ec2aaad3ec60f4"))
        adverse = report["adverse"]
        self.assertEqual((adverse["undecided"], adverse["deferred"], adverse["retry_roots"]), (4096, 684, 4096))
        self.assertTrue(adverse["no_winner"])
        self.assertEqual((adverse["proof_cells"], adverse["retry_visits"], adverse["retry_reads"], adverse["cold_visits"]),
                         (8464, 0, 9216, 46_625))
        late = report["late_winner"]
        self.assertFalse(late["no_winner"])
        self.assertEqual((late["undecided"], late["proof_cells"], late["retry_visits"], late["retry_reads"],
                          late["cold_visits"]), (4096, 8464, 14_961, 196_717, 553_565))
        self.assertFalse(late["cut_closed"])
        cut = report["late_winner_cut"]
        self.assertTrue(cut["cut_closed"])
        self.assertFalse(cut["no_winner"])
        keys = ("undecided", "deferred", "retry_roots", "proof_cells", "cut_cells", "cut_slots",
                "retry_visits", "retry_reads", "pairs", "cold_visits")
        self.assertEqual(tuple(cut[k] for k in keys),
                         (4096, 684, 4096, 8464, 368, 736, 0, 9216, 13_936, 47_752))
        darts = report["darts"]
        self.assertFalse(darts["equivalent_output"])
        self.assertEqual((darts["accepted"], darts["work"], darts["worker_bytes"]), (1274, 28_555, 56_416))

    def test_socket_classes_match_per_tile_supports_over_one_thousand_seeds(self):
        report = self._report("--wfc-supports")
        self.assertEqual((report["scratch_bytes"], report["compat_bytes"]), (16_304, 2_048))
        self.assertEqual((report["rom_bytes"], report["wire_bytes"]), (2_632, 4_096))
        self.assertEqual((report["timed_floors"], report["verified_floors"]), (8, 1_000))
        self.assertEqual((report["base_work"], report["grouped_work"]), (738_134, 247_554))
        self.assertEqual((report["backtracks"], report["restarts"], report["fallbacks"]), (431, 543, 0))
        self.assertEqual(report["digest"], "0xdc37273e11783ba7")

    def test_all_12_kernels_correct_and_bit_deterministic(self):
        d1 = self._run_json_once()
        d2 = self._run_json_once()

        self.assertEqual(d1["suite"], "procgen_core_v2")
        self.assertEqual(d2["suite"], "procgen_core_v2")
        self.assertEqual(d1["schema_version"], 1)
        self._check_scorecard(d1)
        self._check_scorecard(d2)
        self.assertEqual(d1["overall_state_digest"], d1["state_digest"])
        self.assertEqual(
            d1["overall_state_digest"],
            d2["overall_state_digest"],
            f"non-deterministic master digest: {d1['overall_state_digest']} vs {d2['overall_state_digest']}",
        )

        self.assertEqual(len(d1["kernels"]), 12)
        self.assertEqual(len(d2["kernels"]), 12)
        self.assertEqual([k["id"] for k in d1["kernels"]], EXPECTED_IDS)
        self.assertEqual([k["id"] for k in d2["kernels"]], EXPECTED_IDS)

        for k1, k2 in zip(d1["kernels"], d2["kernels"]):
            with self.subTest(kernel=f"{k1['id']}:{k1['name']}"):
                for field in ("digest", "baseline_work", "v2_work", "baseline_bytes", "v2_bytes"):
                    self.assertEqual(k1[field], k2[field], f"{k1['id']} {field} changed between two runs")

    def test_text_and_single_kernel_cli(self):
        assert self._bin_exe is not None
        single = self._run_json_once(["--kernel", "P12"])
        self.assertEqual(len(single["kernels"]), 1)
        self.assertEqual(single["kernels"][0]["id"], "P12")
        self.assertTrue(single["kernels"][0]["invariant_ok"])

        txt = subprocess.run(
            [str(self._bin_exe), "--text", "--kernel", "P1"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertIn("ProcGenCore v2", txt.stdout)
        self.assertIn("P1", txt.stdout)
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
            f"procgen_core_v2_test failed (rc={res.returncode}):\n{res.stdout}\n{res.stderr}",
        )
        self.assertIn("test result: ok.", res.stdout)
        self.assertIn("0 failed", res.stdout)
        m = re.search(r"(\d+)\s+passed;", res.stdout)
        self.assertIsNotNone(m, f"could not parse passed count from: {res.stdout}")
        assert m is not None
        self.assertGreaterEqual(
            int(m.group(1)),
            140,
            f"expected >= 140 Rust unit tests, got {m.group(1)}",
        )


if __name__ == "__main__":
    unittest.main()
