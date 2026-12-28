"""Verification suite for Sapphire Engine M7 real upstream Jolt 5.7.0 suite (designs/tools/jolt_v2/).

Modes:
  1. Offline self-check (always runs, zero external Jolt build required):
       python3 -ISB designs/tools/test_m7_jolt_v2.py
     Verifies all jolt_v2 source files, D7 ABI defines (DOUBLE_PRECISION, OBJECT_LAYER_BITS=64,
     JPH_CACHE_LINE_SIZE=128, JPH_DEBUG_RENDERER banned), zero-FMA compiler flags
     ("SHELL:-ffp-model=precise -ffp-contract=off", -fno-lto, -C lto=off), ABI static_asserts,
     non-inlined extern "C" boundary markers, all 6 workloads J1..J6, and FMA regex logic.
     Also builds and runs jolt_v2_pure_check.cpp (the rules that need no Jolt type) and builds
     jolt_v2_ffi.rs with the stand-in bridge jolt_v2_ffi_check.cpp to test labels and exit codes.

  2. Live native Jolt 5.7.0 execution (--native, or both variables set; there is no default path):
       SAPPHIRE_JOLT_SRC=... SAPPHIRE_JOLT_LIB=... python3 -ISB designs/tools/test_m7_jolt_v2.py --native
     Compiles jolt_v2_bench.cpp + jolt_v2_rollback.cpp + jolt_v2_ffi.rs and the four patched Jolt files in a
     TemporaryDirectory, links them before the real libJolt.a, verifies 0 FMA instructions via otool/objdump, verifies
     0 backing heap allocations in the armed blocks, verifies W in {1,2,3,4,8} 1,000-tick memcmp==0 determinism, and
     D-03 rollback equivalence at K, K+1, K+60 for M in {1,4,8} with restore points. Then runs the quick selection of
     run_points.py: the gate, sessions, dense pens, wheel testers, bolts, damaged records, every check before a write alone,
     and every negative control (for query-bounds the one known seed and its neighbours).
     The long version is run_points.py without --quick. Savings are labels (target 70%). They never fail a test.
"""
from __future__ import annotations

import importlib
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

if sys.flags.isolated and not __package__:
    sys.path.append(str(Path(__file__).resolve().parent))

TOOLS = Path(__file__).resolve().parent
JOLT_V2_DIR = TOOLS / "jolt_v2"

NATIVE_REQUESTED = False

REQUIRED_FILES = (
    "CMakeLists.txt",
    "jolt_v2_abi.h",
    "jolt_v2_common.h",
    "jolt_v2_pure.h",
    "jolt_v2_delta.h",
    "jolt_v2_points.h",
    "jolt_v2_records.h",
    "jolt_v2_recorder.h",
    "jolt_v2_scenes.h",
    "jolt_v2_session.h",
    "jolt_v2_points.cpp",
    "jolt_v2_pure_check.cpp",
    "jolt_v2_ffi_check.cpp",
    "jolt_v2_bench.cpp",
    "jolt_v2_rollback.cpp",
    "jolt_v2_ffi.rs",
    "run_jolt_v2.py",
    "run_points.py",
    "run-2026-12-22-arm64.json",
    "run-points-2026-12-23-arm64.json",
    "README.md",
)

EXPECTED_WORKLOADS = [
    ("J1", "rust_cpp_ffi_mirror_bulk"),
    ("J2", "mt_determinism_bodypair_queue"),
    ("J3", "batched_query_window_road"),
    ("J4", "character_virtual_2tier_pooled"),
    ("J5", "m9_destruction_bs2_swap"),
    ("J6", "group_world_and_rollback_equiv"),
]


def _resolve_jolt_paths() -> tuple[Path | None, Path | None]:
    """The two paths, or (None, None) when no native run was asked for."""
    named = {name: os.environ.get(name) for name in ("SAPPHIRE_JOLT_SRC", "SAPPHIRE_JOLT_LIB")}
    if not NATIVE_REQUESTED and not any(named.values()):
        return None, None
    missing = [name for name, value in named.items() if not value]
    if missing:
        raise AssertionError(f"a native run needs SAPPHIRE_JOLT_SRC and SAPPHIRE_JOLT_LIB; not set: {', '.join(missing)}")
    return Path(named["SAPPHIRE_JOLT_SRC"]), Path(named["SAPPHIRE_JOLT_LIB"])


def _load(name: str):
    sys.path.insert(0, str(JOLT_V2_DIR))
    try:
        return importlib.import_module(name)
    finally:
        sys.path.pop(0)


def _load_runner():
    return _load("run_jolt_v2")


class JoltV2OfflineContractTests(unittest.TestCase):
    def test_required_files_exist(self):
        self.assertTrue(JOLT_V2_DIR.is_dir(), f"missing directory {JOLT_V2_DIR}")
        for name in REQUIRED_FILES:
            p = JOLT_V2_DIR / name
            self.assertTrue(p.is_file(), f"missing {p}")
            self.assertGreater(p.stat().st_size, 200, f"file unexpectedly small: {p}")

    def test_cmake_d7_flags_and_zero_fma_grouping(self):
        cmake = (JOLT_V2_DIR / "CMakeLists.txt").read_text(encoding="utf-8")
        for token in (
            "JPH_CACHE_LINE_SIZE=128",
            "JPH_CROSS_PLATFORM_DETERMINISTIC",
            "JPH_DOUBLE_PRECISION",
            "JPH_OBJECT_LAYER_BITS=64",
            '"SHELL:-ffp-model=precise -ffp-contract=off"',
            "-fno-lto",
            "-fno-exceptions",
            "-fno-rtti",
            "-Werror",
        ):
            self.assertIn(token, cmake, f"CMakeLists.txt missing required D7 flag {token!r}")

    def test_header_abi_static_asserts_and_no_debug_renderer(self):
        headers = {
            name: (JOLT_V2_DIR / name).read_text(encoding="utf-8")
            for name in ("jolt_v2_common.h", "jolt_v2_pure.h", "jolt_v2_delta.h", "jolt_v2_points.h", "jolt_v2_abi.h")
        }
        hdr = "\n".join(headers.values())
        for token in (
            "#if defined(JPH_DEBUG_RENDERER)",
            "static_assert(JPH_CACHE_LINE_SIZE == 128",
            "static_assert(sizeof(JPH::ObjectLayer) == 8",
            "static_assert(sizeof(JPH::BodyPair) == 8",
            "static_assert(sizeof(JPH::CharacterContact) == 160",
            "static_assert(sizeof(Sample64) == 64",
            "static_assert(sizeof(FlatRoadTile16V2) == 16",
            "static_assert(sizeof(QbvhWindow128) == 128",
            "static_assert(offsetof(QbvhWindow128, leaf_ids) == 112",
            "static_assert(sizeof(QbvhWindowTag24) == 24",
            "static_assert(offsetof(QbvhWindowTag24, handle_gen) == 0",
            "static_assert(offsetof(QbvhWindowTag24, epoch) == 8",
            "static_assert(offsetof(QbvhWindowTag24, query_mask) == 16",
            "static_assert(offsetof(QbvhWindowTag24, exclusion_hash) == 20",
            "static_assert(sizeof(CharVirtualState120) == 120",
            "static_assert(sizeof(CharVirtualContact88) == 88",
            "static_assert(sizeof(JWorkloadResultC) == 128",
            "static_assert(sizeof(TickEntry) == 40",
            "static_assert(sizeof(ImageHeader) == 64",
            "ScopedDeterministicFpMode",
            "JPH::CountTrailingZeros",
            "AllocGuardState",
            "__attribute__((noinline))",
            "alignas(128) WorkerContactSlab",
        ):
            self.assertIn(token, hdr, f"the jolt_v2 headers miss {token!r}")
        self.assertNotIn("__builtin_ctz", headers["jolt_v2_common.h"], "Jolt builds must use JPH::CountTrailingZeros")
        self.assertIn("#define SAPPHIRE_JOLT_V2_CTZ32 JPH::CountTrailingZeros", headers["jolt_v2_common.h"])
        for name in ("jolt_v2_pure.h", "jolt_v2_delta.h", "jolt_v2_points.h", "jolt_v2_abi.h"):
            self.assertNotIn("#include <Jolt/", headers[name], f"{name} must build without Jolt")

    def test_the_recorder_allocates_nothing(self):
        """The session leases every block. The code that a tick runs may hold no container that grows, and no assert."""
        for name in ("jolt_v2_delta.h", "jolt_v2_points.h", "jolt_v2_recorder.h"):
            code = re.sub(r"//.*", "", (JOLT_V2_DIR / name).read_text(encoding="utf-8"))
            for banned in (r"std::(?:vector|string|map|set|deque|function)\b", r"\bnew (?!\()", r"\bmake_(?:unique|shared)\b", r"\bmalloc\b",
                           r"\bassert\(", r"\bstd::abort\b", r"\bJPH_ASSERT\b"):
                self.assertNotRegex(code, banned, name)

    def test_each_tier_has_the_limits_of_the_documents(self):
        """Bodies, C = P and the bound of the image are printed in D7, pool and image in D40. The kit must test those."""
        code = (JOLT_V2_DIR / "jolt_v2_points.h").read_text(encoding="utf-8")
        tiers = {name: [int(x) for x in row.split(",")] for name, row in re.findall(r"constexpr TierBudget kTier(\w+)\{([\d, ]+)\};", code)}
        bounds = {name: (int(b), int(c), int(ch), int(n)) for b, c, ch, n, name in
                  re.findall(r"static_assert\(RestoreImage::bound\((\d+), RestoreImage::contact_bound\((\d+)\), (\d+), 0\) == (\d+) && \4 <= kTier(\w+)\.image", code)}
        text = TOOLS.parent.joinpath("subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md").read_text(encoding="utf-8")
        d40 = TOOLS.parent.joinpath("subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md").read_text(encoding="utf-8")

        def cells(page, start):
            row = re.search(rf"^ *\| {re.escape(start)}[^|]*\|(.+)\|$", page, re.M).group(1)
            return [int(m.group().replace(",", "")) for c in row.split("|") if (m := re.search(r"\d[\d,]*", c))]
        for column, (name, start) in enumerate({"ML": "Any ML peer", "MH": "MH, no ML peer", "Desktop": "Desktop only"}.items()):
            with self.subTest(tier=name):
                pool, image, _, bodies, contacts = tiers[name]
                printed = cells(text, start)
                self.assertEqual((bodies, contacts), tuple(printed[:2]))
                self.assertEqual(bounds[name], tuple(printed))
                self.assertEqual((pool, image), (cells(d40, "`DeltaRingV4` pool")[column], cells(d40, "Restore image")[column]))

    def test_the_result_patches_are_the_ones_of_the_patch_folder(self):
        runner = _load_runner()
        cmake = (JOLT_V2_DIR / "CMakeLists.txt").read_text(encoding="utf-8")
        for name, file in runner.RESULT_PATCHES.items():
            patch = (runner.PATCH_DIR / f"{name}.patch").read_text(encoding="utf-8")
            self.assertEqual(re.findall(r"^diff --git a/(\S+) b/\S+$", patch, re.M), [file], name)
            self.assertIn(f"{name}:{file}", cmake)
        self.assertEqual(sorted(json.loads((JOLT_V2_DIR / "run-2026-12-22-arm64.json").read_text())["result_patches"]), sorted(runner.RESULT_PATCHES))

    def test_retained_points_run(self):
        """The kept long run holds what the documents quote. D40 prints its sizes."""
        run = json.loads((JOLT_V2_DIR / "run-points-2026-12-23-arm64.json").read_text(encoding="utf-8"))
        points, parts = _load("run_points"), run["parts"]
        self.assertFalse(run["quick"])
        self.assertEqual(set(parts), set(points.PARTS))
        self.assertEqual((parts["gate"]["equal"], parts["gate"]["cases"]), (3780, 3780))
        self.assertEqual((parts["patches"]["sessions"], parts["patches"]["patched"]), (1680, 0))
        self.assertGreater(parts["patches"]["stock"], 0)
        self.assertEqual({build for build, n in parts["shake"]["differ"].items() if n == 0}, {"patched"})
        self.assertEqual(set(parts["shake"]["differ"]), {"patched", "stock", *(f"no {n}" for n in points.RESULT_PATCHES)})
        self.assertEqual(parts["flips"]["checksums_made_again"]["signals"], 0)
        self.assertGreater(parts["refusals"]["refused"], 0)
        # Only bodies that are awake cost contacts: the same 500 bodies fit asleep and pass C = P when they wake.
        self.assertEqual((parts["limit"]["mh pen 200, 500 asleep"]["update_errors"], parts["limit"]["mh pen 200, 500 more wake"]["update_errors"] > 0), (0, True))
        for name, control in parts["controls"].items():
            self.assertTrue(control.get("seen") or control.get("unpredicted_frames"), name)
        text = TOOLS.parent.joinpath("subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md").read_text(encoding="utf-8")
        names = {"Fight, 24": "fight", "Rubble collapse, 32": "collapse 32", "Fight and collapse, 32": "fight+collapse 32", "Vehicle crash": "crash", "Chains, motor": "joints",
                 "Mobile peak:": "peak", "Dense pen: the": "pen", "Rubble collapse, 128": "collapse 128", "Fight and collapse, 128": "fight+collapse 128"}
        for start, name in names.items():
            with self.subTest(scene=name):
                row = re.search(rf"^ *\| {re.escape(start)}[^|]*\|([^|]+)\|([^|]+)\|([^|]+)\|([^|]+)\|", text, re.M)
                printed = [int(x.replace(",", "")) for x in re.findall(r"[\d,]+", " ".join(row.groups()))]
                at_5, = (r for r in parts["sessions"][name] if r["lag"] == 5)
                size = parts["sizes"][name]
                self.assertEqual(printed, [size["awake_max"], size["delta_1"]["p50"], size["delta_1"]["max"], at_5["ring_high"], at_5["image_high"]])
                self.assertEqual([r["unpredicted_frames"] for r in parts["sessions"][name]], [0] * 6)

    def test_the_points_driver_judges(self):
        """The rules of run_points.py on made-up results: a wrong tick, a lost prediction and an unseen control must fail."""
        points = _load("run_points")
        self.assertEqual((points.rank([5], 50), points.rank([4, 1, 3, 2], 50), points.rank([4, 1, 3, 2], 95), points.rank([], 50)), (5, 3, 4, 0))
        row = {"wrong_ticks": 0, "refused_restores": 0, "reruns_different": 0, "update_errors": 0, "awake_max": 4, "pairs_max": 3, "ring_high": 9, "image_high": 8, "work_high": 7,
               "overflows": 0, "delay": [0, 0, 5, 0, 1, 5], "execs": [1, 2], "delta": [10, 20], "gap": [1, 2], "back": [1], "back_c": [0], "step_ns": [1], "point_ns": [1], "base_ns": [1], "restore_ns": [1]}
        table = points.session_row([row], 3)
        self.assertEqual((table["frames"], table["late_frames"], table["unpredicted_frames"], table["delta_max"], table["gap_max"]), (3, 2, 1, 20, 2))
        self.assertTrue(points.exact(row))

        class Canned(points.Points):
            def __init__(self, **change):
                super().__init__({}, 1)
                self.row = row | change

            def sessions(self, scene, build="patched", **opts):
                return [self.row]

            def judge(self, ok, text):
                if not ok:
                    self.failures.append(text)

        lost, good, wrong = Canned(), Canned(delay=[0] * 9), Canned(delay=[0] * 9, wrong_ticks=1)
        for canned in (lost, good, wrong):
            points.part_sessions(canned, True)
        self.assertEqual((bool(lost.failures), bool(good.failures), bool(wrong.failures)), (True, False, True))
        points.part_controls(good, True)
        self.assertEqual(len(good.failures), 11, "a control that nothing sees is a failure, and so is a small pool that never waits")

    def test_rust_ffi_driver_contract_and_all_6_workloads(self):
        rs = (JOLT_V2_DIR / "jolt_v2_ffi.rs").read_text(encoding="utf-8")
        self.assertNotIn(".mul_add(", rs, "Rust FFI driver must not use fused .mul_add(")
        self.assertIn("#[inline(never)]", rs)
        self.assertIn('extern "C"', rs)
        for wid, wname in EXPECTED_WORKLOADS:
            self.assertIn(f'"{wid}"', rs)
            self.assertIn(f'"{wname}"', rs)

    def test_cpp_sources_respect_determinism_and_hygiene(self):
        bench_cpp = (JOLT_V2_DIR / "jolt_v2_bench.cpp").read_text(encoding="utf-8")
        rb_cpp = (JOLT_V2_DIR / "jolt_v2_rollback.cpp").read_text(encoding="utf-8")
        for src_name, txt in (("jolt_v2_bench.cpp", bench_cpp), ("jolt_v2_rollback.cpp", rb_cpp)):
            self.assertNotIn("std::fma", txt, f"{src_name} must not call std::fma")
            self.assertNotIn("cNumSplits = 4", txt, f"{src_name} must keep stock cNumSplits = 32")
            self.assertNotIn("JPH_DEBUG_RENDERER", txt, f"{src_name} must not enable JPH_DEBUG_RENDERER")
            self.assertNotIn("static thread_local", txt, f"{src_name} must avoid static thread_local (__emutls)")
        self.assertIn("GetTransformedShape().CastRay", bench_cpp)
        self.assertIn("AddBodiesPrepare", bench_cpp)
        self.assertIn("AddBodiesFinalize", bench_cpp)
        self.assertIn("ModifyShapes", bench_cpp)
        self.assertIn("ExtendedUpdate", bench_cpp)
        self.assertIn("DeltaRingV4", (JOLT_V2_DIR / "jolt_v2_points.h").read_text(encoding="utf-8"))
        self.assertIn("SoftBodyCreationSettings", rb_cpp)
        self.assertIn("SapphirePhysicsDeltaRecorder", rb_cpp)

    def test_every_controller_starts_from_the_span_limit(self):
        # SpanCharacterSettings sets mMaxNumHits = 255. J4, the character audit of J6 and the scenes check the limit of each character as well.
        users = {}
        for path in sorted(JOLT_V2_DIR.glob("*.[ch]*")):
            code = re.sub(r"//.*", "", path.read_text(encoding="utf-8"))
            users[path.name] = [len(re.findall(pattern, code)) for pattern in
                                (r"\bCharacterVirtualSettings\b", r"\bSpanCharacterSettings \w+;", r"\bfits_span\(")]
        self.assertEqual({name: counts for name, counts in users.items() if any(counts)},
                         {"jolt_v2_bench.cpp": [0, 2, 2], "jolt_v2_common.h": [1, 0, 1], "jolt_v2_records.h": [0, 1, 1],
                          "jolt_v2_rollback.cpp": [0, 2, 0], "jolt_v2_scenes.h": [0, 1, 1]})

    def test_readme_hygiene(self):
        readme = (JOLT_V2_DIR / "README.md").read_text(encoding="utf-8")
        self.assertNotIn("NEON", readme, "README.md must use ASIMD (check_links H06/H07)")
        self.assertNotIn("Neon", readme, "README.md must use ASIMD (check_links H06/H07)")
        self.assertNotIn("cNumSplits = 4", readme)
        for wid, _ in EXPECTED_WORKLOADS:
            self.assertIn(wid, readme)

    def test_no_private_path_or_savings_gate(self):
        """A path of one machine cannot be a default, and no code may gate on the 70% target."""
        for path in [*sorted(JOLT_V2_DIR.iterdir()), Path(__file__)]:
            if path.is_file():
                text = path.read_text(encoding="utf-8")
                self.assertNotIn("/Users" + "/", text, path.name)
                self.assertNotRegex(text, r"saved(?:_pct)? *>= *\d", path.name)
                # A line number of a design page is wrong after the next edit of that page.
                self.assertNotRegex(text, r"\bD\d+:\d", path.name)
        rs = (JOLT_V2_DIR / "jolt_v2_ffi.rs").read_text(encoding="utf-8")
        self.assertEqual(rs.count("const SAVINGS_TARGET_PCT: f64 = 70.0;"), 1)

    def test_native_run_names_the_missing_variables(self):
        global NATIVE_REQUESTED
        saved_flag, saved_env = NATIVE_REQUESTED, dict(os.environ)
        try:
            for name in ("SAPPHIRE_JOLT_SRC", "SAPPHIRE_JOLT_LIB"):
                os.environ.pop(name, None)
            NATIVE_REQUESTED = False
            self.assertEqual(_resolve_jolt_paths(), (None, None))
            NATIVE_REQUESTED = True
            with self.assertRaisesRegex(AssertionError, "SAPPHIRE_JOLT_SRC, SAPPHIRE_JOLT_LIB"):
                _resolve_jolt_paths()
            os.environ["SAPPHIRE_JOLT_LIB"] = "libJolt.a"
            with self.assertRaisesRegex(AssertionError, "not set: SAPPHIRE_JOLT_SRC"):
                _resolve_jolt_paths()
        finally:
            NATIVE_REQUESTED = saved_flag
            os.environ.clear()
            os.environ.update(saved_env)

    def test_fma_regex_detector_logic(self):
        run_jolt_v2 = _load_runner()
        for banned_arm in ("fmadd", "fmsub", "fnmadd", "fnmsub", "fmla", "fmls", "fmlal", "fmlsl", "fcmla", "fmmla", "bfmmla"):
            self.assertIsNotNone(run_jolt_v2.ARM64_FMA_RE.fullmatch(banned_arm))
        for clean_arm in ("fmul", "fadd", "fsub", "fdiv", "fsqrt"):
            self.assertIsNone(run_jolt_v2.ARM64_FMA_RE.fullmatch(clean_arm))
        for banned_x86 in ("vfmadd213sd", "vfmsub132ps", "vfnmadd231pd", "vfmaddsub213ps"):
            self.assertIsNotNone(run_jolt_v2.X86_FMA_RE.fullmatch(banned_x86))
        for banned_reloc in ("_fma", "_fmaf", "fma", "fmaf"):
            self.assertIsNotNone(run_jolt_v2.FMA_RELOC_RE.search(banned_reloc))
        table = runpy.run_path(str(TOOLS / "fp_gate" / "fused.py"))
        self.assertEqual(run_jolt_v2.ARM64_FMA_RE.pattern, table["ARM64"].pattern, "one table for every checker")

    def test_fma_scan_reads_the_opcode_column(self):
        run_jolt_v2 = _load_runner()
        x86, arm = run_jolt_v2.X86_FMA_RE, run_jolt_v2.ARM64_FMA_RE
        gnu = "0000000000000000 <f>:\n   0:\tvfmadd231ps %xmm2,%xmm2,%xmm0\n   5:\tret\n"
        self.assertEqual(run_jolt_v2.count_fused_lines(gnu, x86), 1)
        self.assertEqual(run_jolt_v2.count_fused_lines("0000\tfmadd\ts0, s0, s1, s2\n0004\tret\n", arm), 1)
        # With raw bytes in the column the scan is blind. That is why the flag must be passed.
        raw = "   0:\tc4 e2 e9 b8 c2       \tvfmadd231ps %xmm2,%xmm2,%xmm0\n"
        self.assertEqual(run_jolt_v2.count_fused_lines(raw, x86), 0)
        self.assertIn('"--no-show-raw-insn"', (JOLT_V2_DIR / "run_jolt_v2.py").read_text(encoding="utf-8"))


@unittest.skipUnless(shutil.which("clang++") or shutil.which("c++") or shutil.which("g++"), "no C++ compiler")
class JoltV2BuiltWithoutJoltTests(unittest.TestCase):
    def test_fma_scan_skips_only_the_type_hash_of_a_sanitizer_build(self):
        run_jolt_v2 = _load_runner()
        arm = run_jolt_v2.ARM64_FMA_RE
        text = "0000\t.long\t0xc105cafe\n0004\tfmsub\ts26, s12, s23, s22\n_f:\n0008\tfmadd\ts0, s0, s1, s2\n000c\tret\n"
        self.assertEqual(run_jolt_v2.count_fused_lines(text, arm, type_hashes=True), 1)
        self.assertEqual(run_jolt_v2.count_fused_lines(text, arm), 2)

    def test_pure_rules_and_fma_control(self):
        runner = _load_runner()
        with TemporaryDirectory(prefix="sapphire_jolt_v2_pure_") as td:
            self.assertEqual(runner.run_pure_check(runner.find_cxx(), Path(td)), 0)
            found = runner.check_fma_scans(runner.find_cxx(), Path(td))
            self.assertGreater(found["opcodes"], 0, "the opcode scan cannot see a fused control")
            self.assertGreater(found["relocations"], 0, "the relocation scan cannot see an fma call")

    def test_driver_labels_controls_and_exit_codes(self):
        runner = _load_runner()
        try:
            rustc = runner.find_rustc()
        except FileNotFoundError as missing:
            self.skipTest(str(missing))
        with TemporaryDirectory(prefix="sapphire_jolt_v2_driver_") as td:
            out = Path(td)
            subprocess.run([runner.find_cxx(), "-std=c++17", "-O2", "-Wall", "-Wextra", "-Werror", "-c",
                            str(JOLT_V2_DIR / "jolt_v2_ffi_check.cpp"), "-o", str(out / "bridge.o")], check=True, timeout=120)
            subprocess.run([shutil.which("ar") or "/usr/bin/ar", "rcs", str(out / "libjolt_v2_bridge.a"), str(out / "bridge.o")],
                           check=True, timeout=60)
            exe = out / "driver"
            subprocess.run([rustc, "--edition=2021", "-O", "-C", "lto=off", "-D", "warnings", str(JOLT_V2_DIR / "jolt_v2_ffi.rs"),
                            "-L", f"native={out}", "-l", "static=jolt_v2_bridge",
                            "-l", "c++" if sys.platform == "darwin" else "stdc++", "-o", str(exe)], check=True, timeout=180)

            def run(*args, fault=""):
                env = {**os.environ, "JOLT_V2_CHECK_FAULT": fault}
                return subprocess.run([str(exe), *args], env=env, capture_output=True, text=True, timeout=60)

            good = run("--json")
            self.assertEqual(good.returncode, 0, good.stderr)
            report = json.loads(good.stdout)
            rows = {w["id"]: w for w in report["workloads"]}
            self.assertEqual([(w["id"], w["name"]) for w in report["workloads"]], EXPECTED_WORKLOADS)
            self.assertEqual(report["savings_target_pct"], 70.0)
            self.assertTrue(report["all_passed"])
            self.assertEqual({i: w["savings"] for i, w in rows.items()}, {
                "J1": "below target", "J2": "meets target", "J3": "below target",
                "J4": "no fair baseline", "J5": "below target", "J6": "meets target"})
            self.assertTrue(rows["J5"]["passed"], "a small saving is not a failure")
            self.assertTrue(rows["J1"]["neg_control_ok"], "a skipped row must be noticed")
            self.assertEqual((rows["J1"]["mem_baseline_bytes"], rows["J1"]["mem_optimized_bytes"]), (65_536, 65_536 + 69_632))
            self.assertTrue(rows["J1"]["time_metric"].startswith("elapsed time"))
            self.assertEqual(rows["J2"]["time_metric"], "elapsed time")
            self.assertEqual((report["j4_split"]["contact_budget_bytes_planned"], report["j4_split"]["lane_high_water_bytes"],
                              report["j6_rollback"]["group_tap_points"]), (81_920, 56_320, 190))
            self.assertIn("0 backing heap allocations, 3 served from the arena", run().stdout)

            one = json.loads(run("--json", "--only", "J2").stdout)
            self.assertEqual([w["id"] for w in one["workloads"]], ["J2"])
            self.assertFalse({"j3_errors", "j4_split", "j6_rollback"} & set(one), "a workload that did not run has no section")
            self.assertEqual(run("--only", "J7").returncode, 2)

            stale = json.loads(run("--json", fault="stale-sleeper").stdout)["workloads"][0]
            self.assertFalse(stale["parity_ok"], "a body that falls asleep must reach the mirror")
            for fault in ("stale-sleeper", "allocation", "j5", "init"):
                self.assertEqual(run("--json", fault=fault).returncode, 1, fault)
            self.assertEqual(run("--jsno").returncode, 2)


class JoltIsolatedCli(unittest.TestCase):
    def test_points_imports_sibling_in_isolated_mode(self):
        child = subprocess.run([sys.executable, "-ISB", str(JOLT_V2_DIR / "run_points.py"), "--help"],
                               cwd=TOOLS.parent, capture_output=True, text=True, timeout=30)
        self.assertEqual(child.returncode, 0, child.stderr)
        self.assertIn("--jolt-src", child.stdout)
        self.assertIn("--jolt-lib", child.stdout)


class JoltV2NativeTests(unittest.TestCase):
    def test_native_jolt_5_7_0_all_6_workloads_pass(self):
        jolt_src, jolt_lib = _resolve_jolt_paths()
        if jolt_src is None or jolt_lib is None:
            self.skipTest("Native Jolt run skipped (set SAPPHIRE_JOLT_SRC and SAPPHIRE_JOLT_LIB)")
        if not jolt_src.is_dir() or not jolt_lib.is_file():
            self.fail(f"Native Jolt paths missing: src={jolt_src} lib={jolt_lib}")

        run_jolt_v2 = _load_runner()
        res = run_jolt_v2.build_and_run(jolt_src=jolt_src, jolt_lib=jolt_lib, build_dir=None, out_json=None)

        self.assertEqual(res["suite"], "jolt_v2")
        self.assertEqual(res["jolt_version"], "5.7.0")
        self.assertTrue(res["all_passed"], f"jolt_v2 native suite failed: {res}")
        self.assertEqual(res["total_steady_allocs"], 0, "Expected 0 steady-step backing heap allocations")

        # 0-FMA + 0-_fma-relocation proof
        fma = res["fma_audit"]
        self.assertTrue(fma["passed"], f"FMA audit failed: {fma}")
        self.assertEqual(fma["total_fma"], 0)
        self.assertEqual(fma["total_fma_relocs"], 0)

        # Cross-process D-01 determinism
        det = res["cross_process_determinism"]
        self.assertTrue(det["passed"], f"Cross-process determinism failed: {det}")
        self.assertEqual(det["run1_digest"], det["run2_digest"])

        # J2 multi-worker determinism (W in {1,2,3,4,8}, 1000 ticks, memcmp == 0)
        j2d = res["j2_determinism"]
        self.assertEqual(j2d["ticks_verified"], 1000)
        self.assertTrue(j2d["memcmp_all_zero"])
        self.assertEqual(
            len({j2d["hash_w1"], j2d["hash_w2"], j2d["hash_w3"], j2d["hash_w4"], j2d["hash_w8"]}),
            1,
            f"Worker hashes diverged: {j2d}",
        )
        # A sleeping pile, a small island or an idle pool would make that equality empty.
        self.assertEqual(j2d["awake_ticks"], 1000)
        self.assertGreater(j2d["large_island_ticks"], 500)
        self.assertGreaterEqual(j2d["threads_seen_w8"], 2)
        self.assertTrue(j2d["perturbation_seen"])

        # J3 against Jolt and against the f64 formula at 45 km; the f32 control must be worse.
        j3e = res["j3_errors"]
        self.assertLessEqual(max(j3e["against_jolt_m"], j3e["against_f64_formula_m"]), 1e-4)
        self.assertGreater(j3e["control_f32_position_m"], 1e-4)
        self.assertGreater(j3e["formula_wheels"], 0)
        self.assertGreater(j3e["wheels_on_moving_boxes"], 0)

        # J6 GroupScratch <= 512 KiB + D-03 Rollback Equivalence with restore points
        self.assertEqual(res["result_patches"], sorted(run_jolt_v2.RESULT_PATCHES))
        j6r = res["j6_rollback"]
        self.assertLessEqual(j6r["group_scratch_peak_bytes"], 524288)
        self.assertGreater(j6r["delta_snapshot_bytes"], 0)
        self.assertLess(j6r["delta_snapshot_bytes"], j6r["stock_snapshot_bytes"])
        self.assertTrue(j6r["slept_in_window"])
        self.assertLessEqual(j6r["group_tap_points"], 256)
        # Measured, so more than the 56,320 B that spill and span take by layout.
        self.assertGreater(res["j4_split"]["lane_high_water_bytes"], 56320)
        self.assertLessEqual(res["j4_split"]["lane_high_water_bytes"], 131072)
        # The dearest move is WalkStairs onto the finely cut step, and the source allows 126,080 B at most.
        self.assertEqual(res["j4_split"]["stick_scratch_peak_bytes"], 121984)
        self.assertGreater(res["j4_split"]["move_scratch_peak_bytes"], 121984)
        self.assertLessEqual(res["j4_split"]["move_scratch_peak_bytes"], 126080)
        # The span is full only in refused moves here: one query found 256 hits. J4 itself checks that its accepted
        # moves stop at 255. character_test.cpp in jolt/patches has the accepted move with 256 contacts.
        self.assertEqual(res["j4_split"]["move_contacts_max"], 256)
        self.assertGreater(j6r["character_contacts_at_k"], 0)
        # Each record equals the controller and a restored twin, and every saved field took two values.
        self.assertGreater(j6r["character_records_checked"], 10000)
        self.assertEqual(j6r["character_fields_missing"], 0)
        self.assertTrue(j6r["pending_force_refused"])
        for name in ("eq_m1_k_k1_k60", "eq_m4_k_k1_k60", "eq_m8_k_k1_k60", "eq_24_wakes_a_tick", "delta_over_limit_refused", "damaged_record_refused"):
            self.assertTrue(j6r[name], name)
        self.assertEqual(j6r["session_controls_seen"], j6r["session_controls"])
        # Ten sessions with inputs five ticks late. The desktop scenes have the desktop pool and image.
        limits = {"collapse_128": (1_572_864, 1_703_936), "fight_and_collapse_128": (1_572_864, 1_703_936), "desktop_pen_1212": (1_572_864, 1_703_936)}
        self.assertEqual(len(j6r["scenes"]), 10)
        for scene in j6r["scenes"]:
            with self.subTest(scene=scene["name"]):
                self.assertTrue(scene["exact"])
                self.assertEqual(scene["unpredicted_frames"], 0)
                self.assertGreater(scene["points"], 0)
                self.assertGreater(scene["pairs_max"], 0)
                self.assertLessEqual(scene["steps_max"], 8)
                pool, image = limits.get(scene["name"], (344_064, 344_064))
                self.assertLessEqual(scene["pool_high"], pool)
                self.assertLessEqual(scene["image_high"], image)
        awake = {scene["name"]: scene["awake_max"] for scene in j6r["scenes"]}
        self.assertEqual((awake["mobile_peak_200"], awake["dense_pen_200"], awake["desktop_pen_1212"]), (200, 200, 1212))

        # Digests and byte counts repeat, so the run must equal the kept one on this machine.
        kept = json.loads((JOLT_V2_DIR / "run-2026-12-22-arm64.json").read_text(encoding="utf-8"))
        if res["host"].split()[-1] == kept["host"].split()[-1]:
            self.assertEqual({w["id"]: w["digest"] for w in res["workloads"]}, {w["id"]: w["digest"] for w in kept["workloads"]})
            self.assertEqual(j6r["scenes"], kept["j6_rollback"]["scenes"])

        # All 6 workloads J1..J6
        workloads = res["workloads"]
        self.assertEqual([(w["id"], w["name"]) for w in workloads], EXPECTED_WORKLOADS)
        for w in workloads:
            with self.subTest(workload=f"{w['id']}:{w['name']}"):
                self.assertTrue(w["passed"], f"{w['id']} failed: {w}")
                self.assertTrue(w["parity_ok"], f"{w['id']} parity failed: {w}")
                self.assertTrue(w["neg_control_ok"], f"{w['id']} neg_control failed: {w}")
                self.assertEqual(w["steady_allocs"], 0, f"{w['id']} had steady allocs: {w}")
                self.assertIn(w["savings"], ("meets target", "below target", "no fair baseline"))
        self.assertEqual(j2d["worker_fp_entries"], j2d["worker_fp_expected"])
        self.assertEqual(j2d["callbacks_wrong_fp_mode"], 0)
        self.assertTrue(res["pure_check_passed"])

    def test_native_points_quick(self):
        jolt_src, jolt_lib = _resolve_jolt_paths()
        if jolt_src is None or jolt_lib is None:
            self.skipTest("Native Jolt run skipped (set SAPPHIRE_JOLT_SRC and SAPPHIRE_JOLT_LIB)")
        run = subprocess.run([sys.executable, str(JOLT_V2_DIR / "run_points.py"), "--quick", "--jolt-src", str(jolt_src), "--jolt-lib", str(jolt_lib)],
                             capture_output=True, text=True, timeout=1800)
        self.assertEqual(run.returncode, 0, "\n".join(line for line in run.stdout.splitlines() if not line.startswith("ok")) + run.stderr[-2000:])
        self.assertIn("\n0 failures", run.stdout)


def main() -> None:
    global NATIVE_REQUESTED
    argv = [sys.argv[0]]
    for arg in sys.argv[1:]:
        if arg == "--native":
            NATIVE_REQUESTED = True
        else:
            argv.append(arg)
    unittest.main(argv=argv)


if __name__ == "__main__":
    main()
