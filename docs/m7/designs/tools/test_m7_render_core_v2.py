"""Executable Rust verification harness for Sapphire M7 RenderCore v2 (12 SOTA kernels R1..R12).

Compiles and runs `designs/tools/render_core_v2.rs` (including `wgsl_rules.rs` and `lighting/dfg.rs`) strictly inside `TemporaryDirectory()` with:
  `rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings`
  (adding `-C target-feature=-fma` on x86_64)
verifying:
  - Offline source & ABI safety invariants (`#![forbid(unsafe_code)]` on line 1, zero `unsafe`,
    zero `.mul_add(`, zero banned H08 token, all 12 kernel IDs R1..R12 present) and a compile-time layout proof for every
    `#[repr(C)]` struct.
  - Zero FMA instructions in `--emit=asm` and linked `objdump -d` and zero banned
    `libm` external relocations via `nm -u` (fp_gate/fused.py has both tables).
  - All 12 kernels (R1..R12) are correct: `invariant_ok`, `passed` and exit code 0. Every kernel names
    its baseline and carries a savings label; no saving decides a test.
  - Exact 2-process bit-identical `overall_state_digest` / `state_digest` and per-kernel `digest`.
  - `--dump-wgsl` exports all 9 embedded WGSL shaders and passes real Naga 30.0.2 validation
    (`m7-graphics-probe --validate-wgsl-dir`) with `entry_points >= 1` for every shader.
  - Exhaustive Rust `--test --test-threads=1` unit, ABI & negative-control suite: every `#[test]` runs.
The Naga, objdump and nm checks need a tool besides rustc. Each is a test of its own, so a missing tool shows as a skip.
"""
from __future__ import annotations

import csv
import hashlib
import json
import math
import os
from pathlib import Path
import platform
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
    from .lighting import oracle
    from . import test_m7_pbr_workflows as pbr
    from .m7_core_truth import CORE, EMPTY
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from fp_gate import fused
    from lighting import oracle
    import test_m7_pbr_workflows as pbr
    from m7_core_truth import CORE, EMPTY

TOOLS = Path(__file__).resolve().parent
REPO_ROOT = TOOLS.parent.parent
SRC = TOOLS / "render_core_v2.rs"
WGSL_RULES = TOOLS / "wgsl_rules.rs"  # a module of SRC
DFG = TOOLS / "lighting" / "dfg.rs"
GRAPHICS_MANIFEST = TOOLS / "graphics" / "Cargo.toml"

EXPECTED_KERNELS = [
    ("R1", "frame_graph_v2_pso"),
    ("R2", "cluster_cull_v2"),
    ("R3", "draw_sort_v2"),
    ("R4", "bindless_table_v2_hero_rig"),
    ("R5", "light_cluster_v2"),
    ("R6", "vsm_cache_v2"),
    ("R7", "gi1_v3_radiance_chebyshev"),
    ("R8", "atmo_lut_v2_tsr_17d"),
    ("R9", "meshlet_dag_v2"),
    ("R10", "terrain_clipmap_v2_impostor"),
    ("R11", "mat_stream_vfx_ui_safety_v2"),
    ("R12", "wgsl_contract_gate"),
]

# The same names as `is_banned_wgsl_name` in wgsl_rules.rs. Naga decides on the rest.
BANNED_WGSL_RE = re.compile(
    r"\b(?:subgroup\w*|quad\w*|num_subgroups|immediate|push_constant|binding_array|override|enable|alias"
    r"|f16|vec[234]h|mat[234]x[234]h|[fiu]64|\d\w*l[fiu])\b"
)
WGSL_COMMENT_RE = re.compile(r"//[^\n]*|/\*.*?\*/", re.DOTALL)

# One table for every checker of this kit
FMA_ASM_RE, BANNED_LIBM_RE = fused.ANYWHERE, fused.BANNED_LIBM

# H08 hygiene guard
BANNED_H08_RE = re.compile(r"\b" + "to" + "on" + r"\b", re.IGNORECASE)


def _find_tool(name: str) -> str | None:
    found = shutil.which(name)
    if found:
        return found
    fallback = Path.home() / ".cargo" / "bin" / name
    if fallback.is_file():
        return str(fallback)
    return None


CARGO = _find_tool("cargo")
OBJDUMP = shutil.which("objdump")
NM = shutil.which("nm")


class RenderCoreV2Tests(unittest.TestCase):
    _tmpdir: TemporaryDirectory | None = None
    _bin_exe: Path | None = None
    _test_exe: Path | None = None
    _asm_path: Path | None = None

    @classmethod
    def setUpClass(cls):
        rustc = _find_tool("rustc")
        if rustc is None:
            raise RuntimeError("rustc is required for the native kernel gates")
        if not SRC.is_file():
            raise AssertionError(f"missing {SRC}")
        cls._tmpdir = TemporaryDirectory(prefix="sapphire_render_core_v2_")
        tmp = Path(cls._tmpdir.name)
        cls._bin_exe = tmp / "render_core_v2"
        cls._test_exe = tmp / "render_core_v2_test"
        cls._asm_path = tmp / "render_core_v2.s"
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

    def test_source_abi_and_safety_invariants(self):
        """Always-run offline check verifying #![forbid(unsafe_code)], zero FMA/H08, R1..R12 and one layout proof for each GPU struct."""
        self.assertTrue(SRC.is_file(), f"missing {SRC}")
        text = SRC.read_text(encoding="utf-8")
        first_line = text.splitlines()[0].strip()
        self.assertEqual(first_line, "#![forbid(unsafe_code)]")
        for name, part in ((SRC.name, text), (WGSL_RULES.name, WGSL_RULES.read_text(encoding="utf-8")),
                           (DFG.name, DFG.read_text(encoding="utf-8"))):
            self.assertNotIn(".mul_add(", part, f"banned FMA intrinsic .mul_add( found in {name}")
            self.assertIsNone(
                re.search(r"\bunsafe\s*(\{|fn\b|impl\b|trait\b)", part),
                f"unsafe construct found in #![forbid(unsafe_code)] file {name}",
            )
            self.assertIsNone(BANNED_H08_RE.search(part), f"banned H08 token found in {name}")

        for kid, _ in EXPECTED_KERNELS:
            self.assertIn(f'"{kid}"', text, f"missing kernel ID {kid} in {SRC.name}")

        structs = len(re.findall(r"^#\[repr\(C, align\(\d+\)\)\]", text, re.MULTILINE))
        self.assertGreaterEqual(structs, 26)
        assert self._bin_exe is not None
        abi = subprocess.run([str(self._bin_exe), "--check-abi"], capture_output=True, text=True, timeout=30)
        self.assertEqual(abi.returncode, 0, abi.stderr)
        self.assertRegex(abi.stdout, rf"\b{structs} GPU structs proven at compile time")

    def test_tree_cluster_has_one_layout_in_r10_and_p9(self):
        """P9 cooks the 40 B tree cluster that R10 draws, so struct, packing and decoding must be the same text."""
        bodies = []
        for path in (SRC, TOOLS / "procgen_v2" / "proc_pcg.rs"):
            text = path.read_text(encoding="utf-8")
            found = [re.search(rf"^{head} TreeClusterExact40 \{{\n.*?^\}}", text, re.MULTILINE | re.DOTALL) for head in ("pub struct", "impl")]
            self.assertTrue(all(found), path.name)
            bodies.append([m.group() for m in found if m])
        self.assertEqual(*bodies)

    def test_zero_fma_in_the_compiler_output(self):
        assert self._asm_path is not None
        asm_fma = FMA_ASM_RE.findall(self._asm_path.read_text(encoding="utf-8"))
        self.assertEqual(len(asm_fma), 0, f"FMA instructions found in --emit=asm: {asm_fma[:10]}")

    @unittest.skipUnless(OBJDUMP, "objdump is not installed, so the linked code is not searched for FMA")
    def test_zero_fma_in_the_linked_program(self):
        assert self._bin_exe is not None and OBJDUMP is not None
        dis = subprocess.check_output([OBJDUMP, "-d", str(self._bin_exe)], text=True, timeout=60)
        bin_fma = FMA_ASM_RE.findall(dis)
        self.assertEqual(len(bin_fma), 0, f"FMA instructions found in objdump -d: {bin_fma[:10]}")

    @unittest.skipUnless(NM, "nm is not installed, so external libm symbols are not searched for")
    def test_zero_libm_relocations(self):
        assert self._bin_exe is not None and NM is not None
        nm_out = subprocess.check_output([NM, "-u", str(self._bin_exe)], text=True, timeout=30)
        libm_hits = [ln.strip() for ln in nm_out.splitlines() if BANNED_LIBM_RE.search(ln)]
        self.assertEqual(libm_hits, [], "external libm relocations found in nm -u")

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
        self.assertEqual((tests, self._run_json_once()["overall_state_digest"]), CORE["render_core_v2"])

    def test_missing_rustc_is_an_error(self):
        with mock.patch.dict(os.environ, {"PATH": "", "HOME": ""}):
            with self.assertRaisesRegex(RuntimeError, "^rustc is required for the native kernel gates$"):
                type(self).setUpClass()

    def test_bad_arguments_exit_2(self):
        assert self._bin_exe is not None
        for args in (["--no-such-flag"], ["--kernel"], ["--kernel", "R99"]):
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
            f"render_core_v2 --json produced invalid output (rc={res.returncode}): {res.stderr}",
        )
        self.assertEqual(res.returncode, 0, res.stderr or res.stdout)
        return json.loads(res.stdout)

    def test_all_12_kernels_correct_and_bit_deterministic(self):
        d1 = self._run_json_once()
        d2 = self._run_json_once()

        self.assertEqual(d1["suite"], "render_core_v2")
        self.assertEqual(d2["suite"], "render_core_v2")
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
        self.assertEqual([(k["id"], k["name"]) for k in d1["kernels"]], EXPECTED_KERNELS)

        for k1, k2 in zip(d1["kernels"], d2["kernels"]):
            with self.subTest(kernel=f"{k1['id']}:{k1['name']}"):
                for field in ("digest", "baseline_work", "v2_work", "baseline_bytes", "v2_bytes"):
                    self.assertEqual(k1[field], k2[field], f"{k1['id']} {field} changed between two runs")

        contracts = d1.get("wgsl_contracts", [])
        self.assertGreaterEqual(len(contracts), 20)
        for c in contracts:
            with self.subTest(wgsl=c["name"]):
                self.assertTrue(c["passed"], f"WGSL contract failed: {c}")
                self.assertEqual(c["banned_hits"], 0)
                self.assertEqual(c["uniform_stride_violations"], 0)
                self.assertEqual(c["neg_zero_bitcast_hazards"], 0)
                self.assertEqual(c["nan_leaky_lt_zero_hazards"], 0)
                self.assertLessEqual(c["textures"], 16)
                self.assertLessEqual(c["ssbos"], 4)
                self.assertLessEqual(c["ubos"], 12)

    def test_text_and_single_kernel_cli(self):
        assert self._bin_exe is not None
        single = self._run_json_once(["--kernel", "R12"])
        self.assertEqual(len(single["kernels"]), 1)
        self.assertEqual(single["kernels"][0]["id"], "R12")
        self.assertTrue(single["kernels"][0]["invariant_ok"])

        txt = subprocess.run(
            [str(self._bin_exe), "--text", "--kernel", "R1"],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertEqual(txt.returncode, 0, f"--text failed: {txt.stderr}")
        self.assertIn("RenderCore v2", txt.stdout)
        self.assertIn("R1", txt.stdout)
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

    def _dump_wgsl(self, dump_dir: Path) -> list[Path]:
        assert self._bin_exe is not None
        res = subprocess.run(
            [str(self._bin_exe), "--dump-wgsl", str(dump_dir)],
            check=True,
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertIn("Dumped 9", res.stdout)
        wgsl_files = sorted(dump_dir.glob("*.wgsl"))
        self.assertEqual(len(wgsl_files), 9)
        return wgsl_files

    def test_banned_wgsl_names(self):
        for bad in (
            "subgroupAdd(1u)", "@builtin(subgroup_size)", "quadSwapX(x)", "fn quad()", "var quad_size", "@builtin(num_subgroups)",
            "var<immediate> x", "var<push_constant> x", "binding_array<f32>", "override k", "enable f16", "alias T = u32;", "vec3h", "mat4x3h",
            "array<f64, 2>", "vec4<u64>", "i64(1)", "1.0lf", "1lu", "0x1li",
        ):
            self.assertRegex(bad, BANNED_WGSL_RE)
        for good in ("const QUAD", "fn my_quad()", "overrides", "immediately", "aliased", "vec3f", "mat4x3f", "1.0f", "0x1fu", "half64", "x1lu"):
            self.assertNotRegex(good, BANNED_WGSL_RE)

    def test_dump_wgsl_exports_every_shader(self):
        with TemporaryDirectory(prefix="sapphire_wgsl_dump_") as dump_tmp:
            for wf in self._dump_wgsl(Path(dump_tmp) / "wgsl"):
                text = wf.read_text(encoding="utf-8")
                self.assertGreater(len(text), 200, f"shader too short: {wf.name}")
                self.assertIn("fn ", text, f"missing WGSL fn in {wf.name}")
                self.assertIn("@group(", text, f"missing @group binding in {wf.name}")
                if wf.name == "r4_hero_rig_bindless_v2.wgsl":
                    # Both CPU arms prepare history for the frame, independent of rig index.
                    self.assertIn("const HISTORY_LAYERS: u32 = 4u;", text)
                    self.assertIn("textureSample(t_history_array, s_linear, uv, i32(u_frame.frame_index % HISTORY_LAYERS))", text)
                self.assertTrue(
                    any(stage in text for stage in ("@compute", "@fragment", "@vertex")),
                    f"missing stage entry point in {wf.name}",
                )
                bad = BANNED_WGSL_RE.findall(WGSL_COMMENT_RE.sub(" ", text))
                self.assertEqual(bad, [], f"names outside WebGPU core in {wf.name}")

    def test_r11_shader_equations_match_the_native_program(self):
        with TemporaryDirectory(prefix="sapphire_r11_wgsl_") as tmp:
            self._dump_wgsl(Path(tmp))
            shader = (Path(tmp) / "r11_pbr_vfx_ui_v2.wgsl").read_text(encoding="utf-8")
        native = DFG.read_text(encoding="utf-8")

        def body(source, name):
            function = source.split(f"fn {name}(", 1)[1].split("{", 1)[1].split("\n}", 1)[0]
            return "".join(function.split())

        # Compare instruction order and constants after the small syntax differences.
        for name, result in (("dfg_analytic_ml_v2", "e-b,b"), ("warped_xy", "x,y")):
            expected = body(native, name).replace("det_sqrt_f32(", "sqrt(")
            expected = expected.replace("nov.clamp(", "clamp(nov,").replace("roughness.clamp(", "clamp(roughness,")
            expected = expected.replace("(x2*x2*nc/dc).clamp(", "clamp(x2*x2*nc/dc,")
            expected = expected.replace(f"[{result}]", f"returnvec2<f32>({result});")
            self.assertEqual(body(shader, name), expected)
        self.assertEqual(body(shader, "dfg_analytic_ml_v2").count("/"), 2)
        self.assertIn("@group(3) @binding(4) var dfg_rom: texture_2d<f32>", shader)
        self.assertIn("@group(0) @binding(16) var dfg_linear: sampler", shader)
        self.assertIn("textureSampleLevel(dfg_rom, dfg_linear, uv, 0.0).rg", shader)
        self.assertIn("(31.0 * warped_xy(p.nov, mat.pbr_core.y) + vec2<f32>(0.5)) * (1.0 / 32.0)", shader)
        self.assertIn("vec2<f32>(eb.x - eb.y, eb.y)", shader)
        rust = SRC.read_text(encoding="utf-8").split("// R11: mat_stream_vfx_ui_safety_v2", 1)[1]
        expected = body(rust, "d_ggx_material").replace("d_ggx_aniso_safe_f32", "d_ggx_aniso_safe")
        expected = expected.replace("mat.pbr_core[1].clamp(", "clamp(mat.pbr_core.y,")
        expected = expected.replace("mat.specular_and_coat[3].clamp(", "clamp(mat.specular_and_coat.w,")
        expected = expected.replace("[0]", ".x").replace("[1]", ".y")
        expected = expected.replace("0x00400000)!=0", "0x00400000u)!=0u")
        self.assertEqual(body(shader, "d_ggx_material"), expected)

    def test_r11_baked_dfg_matches_independent_integrals_and_packed_filter(self):
        assert self._bin_exe is not None
        with TemporaryDirectory(prefix="sapphire_r11_dfg_") as tmp:
            subprocess.run([self._bin_exe, "--dump-dfg", tmp], check=True, capture_output=True, timeout=30)
            rom = (Path(tmp) / "dfg.rg16f").read_bytes()
            with (Path(tmp) / "dfg.csv").open(encoding="ascii", newline="") as f:
                rows = list(csv.DictReader(f))
        self.assertEqual(len(rom), 4096)
        self.assertEqual(hashlib.sha256(rom).hexdigest(), "305ce28ced50b8d814cacb40b1fe580f67a736abeb85937729934fcbcab9c8b5")
        texels = list(struct.iter_unpack("<ee", rom))
        self.assertTrue(all(0 <= b <= e <= 1 and e > .25 for e, b in texels))
        self.assertEqual([sum(row["grid"] == g for row in rows) for g in ("edges", "offset", "grazing")],
                         [33 * 33, 32 * 32, 33 * 32])
        self.assertEqual(len({(row["v"], row["r"]) for row in rows}), len(rows))
        samples = pbr._precompute_hammersley(8192)
        sums = dict.fromkeys(("prior", "uniform", "warp", "ml", "lut", "legacy"), 0.)
        common = sums.copy()
        checked = 0
        for row in rows:
            v, r, a, b = (float(row[k]) for k in ("v", "r", "a", "b"))
            if r == 1.:
                exact = 1. - v * math.log1p(1. / v) if v else 1.
                self.assertLess(abs(a + b - exact), 1e-5)
            if v == 0.:
                self.assertLess(abs(a + b - 1.), 1e-7)
            if r == 1. and v == .0625:
                prior = float(row["prior_a"]) + float(row["prior_b"])
                self.assertGreater((a + b) / prior, 1.4)
            for kind in sums:
                if kind == "legacy":
                    aa, bb = pbr.dfg_analytic_ml(v, r)
                else:
                    aa, bb = float(row[kind + "_a"]), float(row[kind + "_b"])
                error = (aa - a)**2 + (bb - b)**2
                sums[kind] += error
                if v >= .05:  # also compare only within the previous native fit's domain
                    common[kind] += error
                if kind in ("ml", "lut"):
                    ra, rb = oracle.analytic(v, r) if kind == "ml" else oracle.lookup(texels, v, r)
                    self.assertLess(max(abs(ra - aa), abs(rb - bb)), 1e-6)
                    for f0, metal in ((1., 1.), (.04, 0.)):
                        furnace = pbr.mc_fdez_aguera_ibl_furnace(a, b, aa, bb, f0, 1., 1., metal)
                        self.assertLess(abs(furnace - 1.), .009 if kind == "ml" else .003)
            # Compare the slope-space quadrature with a different measure at
            # fixed corners and interior cells, including almost tangent views.
            if row["grid"] != "offset" and checked % 67 == 0:
                ma, mb, capped = oracle.visible_dfg(v, r, samples)
                self.assertLess(max(abs(a - ma), abs(b - mb)), .0004)
                for kind in ("ml", "lut"):
                    estimate = float(row[kind + "_a"]) + float(row[kind + "_b"])
                    self.assertLess(abs(capped / estimate - 1.), .017)
            if row["grid"] != "offset":
                checked += 1
        rms = {k: math.sqrt(s / (2 * len(rows))) for k, s in sums.items()}
        self.assertLess(rms["ml"], min(.002, rms["prior"], rms["legacy"]))
        self.assertLess(rms["lut"], min(.0003, rms["warp"], rms["uniform"]))
        self.assertLess(common["ml"], min(common["prior"], common["legacy"]))
        self.assertLess(common["lut"], min(common["warp"], common["uniform"]))

    @unittest.skipUnless(CARGO and GRAPHICS_MANIFEST.is_file(), "cargo or tools/graphics is missing, so Naga does not check the shaders")
    def test_naga_30_validates_every_shader(self):
        assert CARGO is not None
        with TemporaryDirectory(prefix="sapphire_wgsl_naga_") as dump_tmp:
            dump_dir = Path(dump_tmp) / "wgsl"
            wgsl_files = self._dump_wgsl(dump_dir)
            naga = subprocess.run(
                [
                    CARGO,
                    "run",
                    "--offline",
                    "--manifest-path",
                    str(GRAPHICS_MANIFEST),
                    "--target-dir",
                    str(Path(dump_tmp) / "naga_target"),
                    "--",
                    "--validate-wgsl-dir",
                    str(dump_dir),
                ],
                cwd=str(REPO_ROOT),
                capture_output=True,
                text=True,
                timeout=600,
            )
            self.assertEqual(
                naga.returncode,
                0,
                f"Naga 30.0.2 WGSL validation failed:\n{naga.stdout}\n{naga.stderr}",
            )
            entry_points = {
                m.group(1): int(m.group(2))
                for m in re.finditer(r"Naga 30\.0\.2 validated\s+([^\s:]+):\s+entry_points=(\d+)", naga.stdout)
            }
            self.assertEqual(sorted(entry_points), [wf.name for wf in wgsl_files], naga.stdout)
            self.assertGreaterEqual(min(entry_points.values()), 1, naga.stdout)
            self.assertEqual(entry_points["r11_pbr_vfx_ui_v2.wgsl"], 2)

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
            f"render_core_v2_test failed (rc={res.returncode}):\n{res.stdout}\n{res.stderr}",
        )
        self.assertIn("test result: ok.", res.stdout)
        self.assertIn("0 failed", res.stdout)
        m = re.search(r"(\d+)\s+passed;", res.stdout)
        self.assertIsNotNone(m, f"could not parse passed count from: {res.stdout}")
        assert m is not None
        written = len(re.findall(r"^    #\[test\]$", SRC.read_text(encoding="utf-8"), re.MULTILINE))
        self.assertGreaterEqual(written, 92, "Rust tests were removed")
        self.assertEqual(int(m.group(1)), written, "not every #[test] of the source ran and passed")


if __name__ == "__main__":
    unittest.main()
