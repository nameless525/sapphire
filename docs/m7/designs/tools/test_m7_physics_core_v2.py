"""Executable Rust verification harness for Sapphire M7 PhysicsCore v2 (16 SOTA kernels).

Compiles and runs `designs/tools/physics_core_v2.rs` inside `TemporaryDirectory()` with
`rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings`
(both binary and `--test`), verifying:
  - Always-running offline source & ABI proof checks (zero `unsafe`, zero `.mul_add(`,
    all 16 kernel IDs P1..P16, and all 15 canonical `#[repr(C)]` `size_of` proofs).
  - No fused instruction in `--emit=asm` and `objdump -d`, and no libm name in `nm -u` (fp_gate/fused.py has both tables).
  - All 16 kernels (P1..P16) are correct: `invariant_ok`, `passed` and exit code 0. Every kernel names
    its baseline and carries a savings label; no saving decides a test.
  - Exact 2-process bit-identical `overall_state_digest` / `state_digest` and per-kernel
    `digest` across repeated runs.
  - Exhaustive Rust `--test` unit, ABI, determinism, and negative-control suite, with its exact number of tests.
"""
from __future__ import annotations

import json
from fractions import Fraction
import os
from pathlib import Path
import platform
import random
import re
import shutil
import struct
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
SRC = TOOLS / "physics_core_v2.rs"
MODULES = TOOLS / "physics_v2"

EXPECTED_KERNELS = [
    ("P1", "spatial_atlas_wake_v2"),
    ("P2", "qbvh_window_obb_v2"),
    ("P3", "move_batch_tier2_v2"),
    ("P4", "persistent_island_tgs_v2"),
    ("P5", "flat_road_vehicle_clock_v2"),
    ("P6", "destruct_steiner_swar_v2"),
    ("P7", "bs2_voxel_carve_narrow_v2"),
    ("P8", "waterline_gerstner_buoyancy_v2"),
    ("P9", "r1_morton_bvh_distgrid_v2"),
    ("P10", "cloth_chebyshev_xpbd_v2"),
    ("P11", "group_ragdoll_soft_tap_v2"),
    ("P12", "tet_avbd_soft_tissue_v2"),
    ("P13", "springs_fluid_strand_v2"),
    ("P14", "contact_pose_cam_lod_v2"),
    ("P15", "combat_contraption_field_v2"),
    ("P16", "det_rollback_digest_v2"),
]

# digest, baseline work, new work, baseline bytes, new bytes. Seen on ARM64 only until an x86-64 run matches
EXPECTED_OVERALL = "0xa1b5b0aedaeff61a"
EXPECTED_RESULTS = {
    "P1": ("0x0d04c2d8ccc4a609", 9219, 2192, 290560, 289216),
    "P2": ("0x1d3a749c40706e57", 24930, 9442, 827336, 905160),
    "P3": ("0x24381c979ed78c3b", 712, 192, 27992, 20568),
    "P4": ("0xe6550fc49c69b17b", 9584, 7904, 52128, 72640),
    "P5": ("0xbd1d9a8b7a444138", 12932, 2470, 325832, 327624),
    "P6": ("0xc110a232586fe1b6", 496, 224, 11032, 10768),
    "P7": ("0x38dd63a605aa78ac", 3449, 1824, 14528, 14528),
    "P8": ("0xab914db74c241554", 15872, 8192, 40528, 40528),
    "P9": ("0x6b2ba522eb49e3e5", 613400, 149347, 48712, 42664),
    "P10": ("0xd1ebb0a3d47334de", 51738, 31176, 36088, 30209),
    "P11": ("0x2f9417037df980d9", 6204, 1921, 14336, 24576),
    "P12": ("0xa225158a55241f1c", 10737, 10737, 365712, 322552),
    "P13": ("0x83ac2a9755625978", 10240, 5008, 291584, 289608),
    "P14": ("0x80963610a193b80e", 7988, 1120, 8336, 8368),
    "P15": ("0x609e6d191ace4e2e", 6901, 2259, 26056, 35328),
    "P16": ("0x6962225a7275d260", 545048, 255608, 1026452, 1002117),
}

# A removed Rust test must fail this suite.
EXPECTED_RUST_TESTS = 123

CANONICAL_ABI_STRUCTS = (
    ("FlatRoadTile16V2", 16),
    ("QbvhWindow128", 128),
    ("QbvhWindowTag24", 24),
    ("PortalCont96", 96),
    ("SteinerChunkRom64", 64),
    ("TetRestStatic16", 16),
    ("Affine48", 48),
    ("WeldJoint12", 12),
    ("DebugPrimInstance32", 32),
    ("TickEntry40", 40),
    ("CharVirtualState120", 120),
    ("CharVirtualContact88", 88),
    ("MoverSupportSoa8V2", 544),
    ("ImpulseDedupEntry16", 16),
    ("DyadicClockQ40_24", 8),
)


def _find_rustc() -> str | None:
    found = shutil.which("rustc")
    if found:
        return found
    fallback = Path.home() / ".cargo" / "bin" / "rustc"
    if fallback.is_file():
        return str(fallback)
    return None


class PhysicsCoreV2Tests(unittest.TestCase):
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
        cls._tmpdir = TemporaryDirectory(prefix="sapphire_physics_core_v2_")
        tmp = Path(cls._tmpdir.name)
        cls._bin_exe = tmp / "physics_core_v2"
        cls._test_exe = tmp / "physics_core_v2_test"
        cls._projectile_exe = tmp / "projectile_probe"
        cls._asm_path = tmp / "physics_core_v2.s"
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
        builds = {
            "projectile_probe": [str(MODULES / "projectile_probe.rs"), "-o", str(cls._projectile_exe)],
            "bin": [str(SRC), "-o", str(cls._bin_exe)],
            "--test": ["--test", str(SRC), "-o", str(cls._test_exe)],
            "--emit=asm": ["--emit=asm", str(SRC), "-o", str(cls._asm_path)],
        }
        running = {
            what: subprocess.Popen([*base_flags, *args], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            for what, args in builds.items()
        }
        errors = {what: p.communicate(timeout=120)[1] for what, p in running.items()}
        for what, p in running.items():
            if p.returncode != 0:
                raise AssertionError(f"rustc {what} failed ({p.returncode}): {errors[what].decode('utf-8', 'replace')}")

    @classmethod
    def tearDownClass(cls):
        if cls._tmpdir is not None:
            cls._tmpdir.cleanup()
            cls._tmpdir = None

    def test_source_abi_and_contract_invariants(self):
        """Always-run offline check verifying safety, zero-FMA discipline, and all 16 kernels and 15 ABI proofs."""
        self.assertTrue(SRC.is_file(), f"missing {SRC}")
        text = "\n".join(p.read_text(encoding="utf-8") for p in [SRC, TOOLS / "water/phase.rs", *sorted(MODULES.glob("*.rs"))])
        first_line = text.splitlines()[0].strip()
        self.assertEqual(first_line, "#![forbid(unsafe_code)]")
        self.assertNotIn(".mul_add(", text, "banned FMA intrinsic .mul_add( found in physics_core_v2.rs")
        self.assertIsNone(
            re.search(r"\bunsafe\s*\{", text),
            "unsafe block found in #![forbid(unsafe_code)] suite",
        )
        for kid, kname in EXPECTED_KERNELS:
            self.assertIn(f'"{kid}"', text, f"missing kernel ID {kid}")
            self.assertIn(f'"{kname}"', text, f"missing kernel name {kname}")
        for struct_name, expected_sz in CANONICAL_ABI_STRUCTS:
            proof = f"assert!(size_of::<{struct_name}>() == {expected_sz});"
            self.assertIn(proof, text, f"missing compile-time ABI proof: {proof}")

    def test_projectiles_against_exact_rational_minima(self):
        """All finite binary32 magnitudes, with no quadratic formula in the oracle."""
        def scalar(bits):
            return Fraction(struct.unpack("<f", struct.pack("<I", bits))[0])

        rng = random.Random(71420)

        def finite():
            return rng.randrange(0x7F800000)

        cases = []
        for _ in range(512):
            # Nearly tangent, one exact tangent, and a general cast. Vary
            # magnitudes independently, including subnormal perturbations.
            x, y = finite(), finite()
            delta = rng.choice([1, finite(), 0x007FFFFF, 0x00800000])
            for perturb in (0, delta, delta | 0x80000000):
                cases.append([x, y, 0, x | 0x80000000, 0, 0, 0, perturb, 0, 0, 0, 0, y, 0x40000000])
            cases.append([finite() | rng.getrandbits(1) << 31 for _ in range(12)] + [finite(), finite()])
        rows = "".join(" ".join(map(str, case)) + "\n" for case in cases)
        run = subprocess.run([str(self._projectile_exe)], input=rows, text=True,
                             capture_output=True, check=True, timeout=30)
        answers = run.stdout.splitlines()
        self.assertEqual(len(answers), len(cases))
        for case, answer in zip(cases, answers):
            values = list(map(scalar, case))
            p = [values[i] - values[i+6] for i in range(3)]
            v = [values[i] - values[i+6] for i in range(3, 6)]
            radius, dt = values[-2:]
            speed2 = sum(x*x for x in v)
            closest = -sum(x*y for x, y in zip(p, v)) / speed2 if speed2 else 0

            def hit_by(t):
                t = min(max(closest, 0), t)
                return sum((x+t*y)**2 for x, y in zip(p, v)) <= radius**2

            self.assertEqual(hit_by(dt), answer != "-", case)
            if answer != "-":
                bits = int(answer)
                self.assertLessEqual(bits, case[-1], case)
                # Bracket first contact by the two adjacent binary32 values.
                self.assertTrue(hit_by(scalar(min(bits + 1, case[-1]))), case)
                if bits:
                    self.assertFalse(hit_by(scalar(bits - 1)), case)

    def test_zero_fma_and_zero_libm_relocations(self):
        assert self._asm_path is not None and self._bin_exe is not None
        self.assertEqual(fused.ANYWHERE.findall(self._asm_path.read_text(encoding="utf-8")), [], "fused instructions in --emit=asm")
        for tool, args, table in (("objdump", "-d", fused.ANYWHERE), ("nm", "-u", fused.BANNED_LIBM)):
            with self.subTest(tool=tool):
                if shutil.which(tool) is None:
                    self.skipTest(f"{tool} is not installed")
                text = subprocess.check_output([tool, args, str(self._bin_exe)], text=True, timeout=60)
                self.assertEqual([m.group() for m in table.finditer(text)], [])

    def test_fused_and_libm_tables_catch_every_name(self):
        fused.self_test()

    def test_x86_64_listing_has_no_fused_opcode_and_no_libm_call(self):
        """ARM64 rounds in one instruction where plain x86-64 calls floorf, so the ARM64 listing cannot show that call."""
        faults = fused.x86_64_faults(SRC)
        if faults is None:
            self.skipTest(f"the Rust target {fused.X86_TARGET} is not installed, so x86-64 code is not searched")
        self.assertEqual(faults, [])

    def test_x86_64_search_finds_its_controls(self):
        with TemporaryDirectory() as tmp:
            source = Path(tmp) / "control.rs"
            source.write_text(
                "use std::hint::black_box as b;\nfn main() {\n    let x = b(1.5f32);\n"
                "    b((x.floor(), x.round(), x.sin(), x.mul_add(x, x), b(1.5f64).ceil()));\n    b(x.sqrt());\n}\n"
            )
            calls = {"floorf", "roundf", "sinf", "fmaf", "ceil"}
            faults = fused.x86_64_faults(source)
            if faults is None:
                self.skipTest(f"the Rust target {fused.X86_TARGET} is not installed, so x86-64 code is not searched")
            self.assertEqual({name for line in faults for name in re.findall(r"\w+", line) if name in calls}, calls)
            source.write_text("fn main() {\n    println!(\"floor of the round, {}\", std::hint::black_box(2f32).sqrt());\n}\n")
            self.assertEqual(fused.x86_64_faults(source), [])

    def test_published_count_and_digest(self):
        """The Rust test count and the overall digest equal the published pair in m7_core_truth.py."""
        if EMPTY:
            self.skipTest("m7_core_truth.CORE has no count and digest yet")
        assert self._test_exe is not None
        listed = subprocess.run([str(self._test_exe), "--list"], capture_output=True, text=True, timeout=30)
        self.assertEqual(listed.returncode, 0, listed.stderr)
        tests = len(re.findall(r": test$", listed.stdout, re.MULTILINE))
        self.assertEqual((tests, self._run_json_once()["overall_state_digest"]), CORE["physics_core_v2"])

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
            timeout=60,
        )
        self.assertTrue(
            res.stdout.strip().startswith("{"),
            f"physics_core_v2 --json produced invalid output (rc={res.returncode}): {res.stderr}",
        )
        self.assertEqual(res.returncode, 0, res.stderr or res.stdout)
        return json.loads(res.stdout)

    def test_all_16_kernels_are_correct_and_pinned(self):
        for _ in range(2):
            d = self._run_json_once()
            self.assertEqual((d["suite"], d["schema_version"]), ("physics_core_v2", 2))
            self._check_scorecard(d)
            self.assertEqual(d["state_digest"], EXPECTED_OVERALL)
            self.assertEqual(d["overall_state_digest"], EXPECTED_OVERALL)
            self.assertEqual([(k["id"], k["name"]) for k in d["kernels"]], EXPECTED_KERNELS)
            for k in d["kernels"]:
                with self.subTest(kernel=k["id"]):
                    self.assertTrue(k["neg_control_passed"], k)
                    self.assertEqual(
                        (k["digest"], k["baseline_work"], k["optimized_work"], k["mem_baseline_bytes"], k["mem_optimized_bytes"]),
                        EXPECTED_RESULTS[k["id"]],
                    )

    def test_check_abi_and_single_kernel_cli(self):
        assert self._bin_exe is not None
        res = subprocess.run(
            [str(self._bin_exe), "--check-abi"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(res.returncode, 0, f"{res.stdout}\n{res.stderr}")
        self.assertIn("PASS", res.stdout)
        for struct_name, _ in CANONICAL_ABI_STRUCTS:
            self.assertIn(struct_name, res.stdout)

        single = self._run_json_once(["--kernel", "P16"])
        self.assertEqual(len(single["kernels"]), 1)
        self.assertEqual(single["kernels"][0]["id"], "P16")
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
        self.assertEqual(res.returncode, 0, f"{res.stdout}\n{res.stderr}")
        self.assertIn("test result: ok.", res.stdout)
        self.assertIn("0 failed", res.stdout)
        m = re.search(r"(\d+)\s+passed;", res.stdout)
        self.assertIsNotNone(m, f"could not parse passed count from: {res.stdout}")
        assert m is not None
        self.assertEqual(int(m.group(1)), EXPECTED_RUST_TESTS)


if __name__ == "__main__":
    unittest.main()
