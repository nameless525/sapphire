"""Exercise the validation CLI against a tiny checkout, never this suite recursively."""
from contextlib import redirect_stderr, redirect_stdout
from copy import deepcopy
from hashlib import sha256
from io import StringIO
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import check_links, luau_check, m7, m7_api, m7_core_truth, m7_dispatch, m7_experiments, m7_reference, m7_staffing
    from . import m7_check as check
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links
    import luau_check
    import m7
    import m7_api
    import m7_check as check
    import m7_core_truth
    import m7_dispatch
    import m7_experiments
    import m7_reference
    import m7_staffing


class RetainedPlayback(unittest.TestCase):
    def test_builds_match_archive_order_and_published_trails(self):
        tools = Path(__file__).resolve().parent
        record = json.loads((tools / 'playback-arm64.json').read_text(encoding='utf-8'))
        builds = record["builds"]
        self.assertEqual(tuple(row["commit"] for row in builds), check.SOURCE_PINS)
        self.assertEqual(record["historical_cross_controls_passed"], 2 * (len(builds) - 1))
        self.assertEqual(record["cases_per_archive"], {"v1": 39, "v2": 13})
        self.assertEqual(record["target"], "aarch64-apple-darwin")
        self.assertTrue(record["frozen"] and record["distinct_target_directories"])
        table = (tools.parent / 'm7-optimization.md').read_text(encoding='utf-8').splitlines()
        self.assertEqual(len(set(b["executable_sha256"] for b in builds)), len(builds))
        for row in builds:
            rev = row["commit"]
            self.assertEqual(row["archive_sha256"], check.REPLAYS[rev])
            for key in ("lock_sha256", "executable_sha256", "trail_sha256"):
                self.assertRegex(row[key], r"^[a-f0-9]{64}$")
            self.assertEqual((row["completed"], row["ticks"], row["replay_tests"],
                              row["host_allocations_in_fixed_steps_excluding_vm"]), (52, 90558, 30, 0))
            suffix = f"/tree/{rev}/tests/replays) | 52/52 | 90,558 | 0 | `{row['trail_sha256']}` |"
            self.assertEqual(sum(line.endswith(suffix) for line in table), 1, rev)


class CheckCommand(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.cwd = Path(temp.name).resolve()
        self.root = self.cwd / "sample project"
        self.tools = self.root / "designs/tools"
        self.tools.mkdir(parents=True)
        root = patch.object(check, "ROOT", self.root)
        root.start()
        self.addCleanup(root.stop)
        self.cli = self.tools / "m7_check.py"
        shutil.copyfile(check.__file__, self.cli)
        self.pins = f"def source_citations(root): return dict.fromkeys({check.SOURCE_PINS!r}, [])\n"
        (self.tools / "m7_reference.py").write_text(self.pins, encoding="utf-8")
        (self.tools / "m7_dispatch.py").write_text("def check(*, include_lifetime): return ['trace'] if include_lifetime else []\n", encoding="utf-8")
        (self.tools / "m7_query.py").write_text("def check(): pass\n", encoding="utf-8")
        (self.tools / "m7_replays.py").write_text("def check_terminal(): pass\n", encoding="utf-8")
        for name in ("m7.py", "check_links.py", "m7_experiments.py", "m7_api.py"):
            (self.tools / name).write_text(
                "import os, sys\nfrom pathlib import Path\n"
                "assert __debug__ and sys.dont_write_bytecode and sys.flags.no_site\n"
                "assert Path.cwd() == Path(__file__).parents[2]\n"
                "assert not {'GIT_DIR','PYTHONPATH','PYTHONOPTIMIZE'} & os.environ.keys()\n"
                "assert '--write' not in sys.argv\n"
                "if Path(__file__).name == 'm7_experiments.py': print('group', *sys.argv[1:])\n",
                encoding="utf-8")
        sample = (
            "import sys, unittest\nfrom pathlib import Path\n"
            "class Test(unittest.TestCase):\n"
            "    def test_isolated(self):\n"
            "        self.assertTrue(sys.flags.isolated and __debug__)\n"
            "        self.assertNotIn(str(Path.cwd()), sys.path)\n")
        for name in check.CORE_TEST_MODULES:
            (self.tools / f"{name}.py").write_text(sample, encoding="utf-8")

    def invoke(self, *args, recursive=False, local_temp=False):
        env = dict(os.environ, PYTHONPATH=str(self.cwd), PYTHONOPTIMIZE="2", GIT_DIR="unrelated")
        env.pop(check.ACTIVE, None)
        if recursive:
            env[check.ACTIVE] = "1"
        if local_temp:
            env["TMPDIR"] = str(self.root)
        return subprocess.run([sys.executable, "-BO", self.cli, *args], cwd=self.cwd, env=env,
                              capture_output=True, text=True, timeout=15)

    def assert_groups(self, result, jobs=1):
        before, tests, _ = result.stdout.partition("[M7 tests]")
        self.assertTrue(tests)
        self.assertEqual([line for line in before.splitlines() if line.startswith("group")],
                         [f"group --all --jobs {jobs}"])

    def test_default_runs_discovery_and_pilot_from_other_directory(self):
        (self.tools / "test_m7_new.py").write_text(
            "import unittest\nclass New(unittest.TestCase):\n"
            "    def test_new(self): print('Additional test ran')\n", encoding="utf-8")
        result = self.invoke()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_groups(result)
        self.assertIn("Additional test ran", result.stdout)
        self.assertIn("42,000 whole steps", result.stdout)
        self.assertIn("six ARM64 G1 terminal records", result.stdout)
        self.assertIn("[m7_api.py]", result.stdout)
        self.assertFalse(list(self.root.rglob("__pycache__")))

    def stale_cache(self, name, passing, failing):
        """Make a timestamp-valid bytecode cache for the previous, passing source."""
        import py_compile
        path = self.tools / name
        path.write_text(passing, encoding="utf-8")
        old = path.stat()
        with patch.object(sys, "pycache_prefix", None):
            cached = py_compile.compile(str(path), doraise=True, optimize=0,
                                        invalidation_mode=py_compile.PycInvalidationMode.TIMESTAMP)
        path.write_text(failing, encoding="utf-8")
        os.utime(path, ns=(old.st_atime_ns, old.st_mtime_ns))
        self.assertEqual(old.st_size, path.stat().st_size)
        return Path(cached)

    def test_discovery_and_workers_read_source_without_touching_old_bytecode(self):
        passing = (self.tools / "test_m7.py").read_text(encoding="utf-8")
        passing += "    def test_current(self): self.assertEqual(1, 1)\n"
        cache = self.stale_cache("test_m7.py", passing, passing.replace("1, 1", "1, 0"))
        before = cache.read_bytes()
        for options in ((), ("--jobs", "2")):
            with self.subTest(options=options):
                result = self.invoke(*options)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn("AssertionError: 1 != 0", result.stderr)
                self.assertNotIn("checks passed", result.stdout)
                self.assertEqual(cache.read_bytes(), before)

    def test_checker_and_child_scripts_read_current_imports(self):
        passing = "def check():\n    if 0: raise ValueError('capture changed')\n"
        self.stale_cache("m7_query.py", passing, passing.replace("if 0", "if 1"))
        result = self.invoke()
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("capture changed", result.stderr)
        self.stale_cache("current_helper.py", "STATUS = 0\n", "STATUS = 9\n")
        (self.tools / "m7.py").write_text("import current_helper\nraise SystemExit(current_helper.STATUS)\n",
                                         encoding="utf-8")
        self.assertEqual(self.invoke().returncode, 9)

    def test_edit_after_checks_cannot_pass_even_with_same_size_and_mtime(self):
        (self.root / "README.md").write_bytes(b"old")
        (self.tools / "m7_api.py").write_text(
            "import os\nfrom pathlib import Path\n"
            "path = Path('README.md')\noriginal = path.stat()\n"
            "path.write_bytes(b'new')\n"
            "os.utime(path, ns=(original.st_atime_ns, original.st_mtime_ns))\n", encoding="utf-8")
        result = self.invoke()
        self.assertEqual(result.returncode, 1)
        self.assertIn("inputs changed during validation: README.md", result.stderr)
        self.assertIn("Rerun m7_check.py", result.stderr)
        self.assertNotIn("checks passed", result.stdout)

    def test_citation_failure_identifies_edited_spec(self):
        engine = self.cwd / "engine"
        (engine / ".git").mkdir(parents=True)
        (self.root / "designs/m7-plan.md").write_bytes(b"first citation")
        report = dict(revision=check.HISTORICAL, assumptions=check.HISTORICAL,
                      release_handoff="unverified", citations=dict(count=2, errors=[]))
        (self.tools / "m7_reference.py").write_text(
            self.pins.replace("[]", "[1]") +
            "GROUPS = ()\ndef compare(revision, blobs): return {}\n"
            "if __name__ == '__main__':\n"
            "    from pathlib import Path\n"
            "    Path('designs/m7-plan.md').write_bytes(b'two citations')\n"
            f"    print({json.dumps(report)!r})\n", encoding="utf-8")
        result = self.invoke("--engine", engine)
        self.assertEqual(result.returncode, 1)
        self.assertIn("inputs changed during validation: designs/m7-plan.md", result.stderr)
        self.assertNotIn("unexpected source metadata or citations", result.stderr)
        self.assertNotIn("checks passed", result.stdout)

    def test_added_and_removed_inputs_reported_without_losing_child_exit(self):
        (self.tools / "old.csv.gz").touch()
        (self.tools / "m7_experiments.py").write_text(
            "from pathlib import Path\nPath('designs/tools/old.csv.gz').unlink()\n"
            "Path('designs/new.luau').touch()\nraise SystemExit(23)\n", encoding="utf-8")
        result = self.invoke()
        self.assertEqual(result.returncode, 23)
        self.assertIn("designs/new.luau, designs/tools/old.csv.gz", result.stderr)

    def test_ignores_scratch_files_and_does_not_follow_symlinks(self):
        outside = self.cwd / "outside"
        outside.mkdir()
        (outside / "external.md").touch()
        (self.tools / "alias.md").symlink_to(outside / "external.md")
        (self.tools / "link").symlink_to(outside, target_is_directory=True)
        before = check.input_hashes(self.root)
        for name in ("other.md", "designs/.DS_Store", "designs/.git/config.md", "designs/.cache/x.json",
                     "designs/tools/__pycache__/x.py", "designs/tools/log.tmp", "designs/tools/target/x.rs"):
            path = self.root / name
            path.parent.mkdir(exist_ok=True)
            path.touch()
        (outside / "external.md").write_bytes(b"changed")
        self.assertEqual(check.input_hashes(self.root), before)

    def test_reproduction_scripts_and_attribution_are_watched(self):
        expected = ("run.sh", "probe.c", "LICENSE", "NOTICE", "LICENSE-MIT", "LICENSE-APACHE")
        before = check.input_hashes(self.root)
        for name in expected:
            (self.tools / name).write_bytes(b"new")
        added = check.input_hashes(self.root).keys() - before.keys()
        self.assertEqual(added, {(self.tools / name).relative_to(self.root) for name in expected})

    def test_renamed_core_suites_cannot_be_replaced_by_other_tests(self):
        missing = ("dag", "gpu", "i20", "native_receipts", "reference", "registry", "water", "release_review")
        for name in missing:
            (self.tools / f"test_m7_{name}.py").rename(self.tools / f"test_m7_other_{name}.py")
        result = self.invoke()
        self.assertEqual(result.returncode, 1)
        for name in missing:
            self.assertIn(f"test_m7_{name}", result.stderr)
        self.assertNotIn("[m7_api.py]", result.stdout)
        self.assertNotIn("checks passed", result.stdout)

    def test_empty_or_wholly_skipped_core_suite_fails_validation(self):
        (self.tools / "test_m7.py").write_text("", encoding="utf-8")
        (self.tools / "test_m7_optimizations.py").write_text(
            "import unittest\n"
            "@unittest.skip('disabled')\nclass Test(unittest.TestCase):\n"
            "    def test_placeholder(self): pass\n", encoding="utf-8")
        result = self.invoke()
        self.assertEqual(result.returncode, 1)
        self.assertIn("test_m7, test_m7_optimizations", result.stderr)
        self.assertNotIn("[m7_api.py]", result.stdout)

    def test_worker_bounds_and_isolation(self):
        for n in ("0", "-1", "9", "1.0"):
            with self.subTest(n=n):
                self.assertEqual(self.invoke("--jobs", n).returncode, 2)
        (self.tools / "test_m7_added.py").write_text(
            "import unittest\n"
            "seen=[]\n"
            "def setUpModule(): seen.append('installed')\n"
            "def tearDownModule(): print('Teardown count', len(seen))\n"
            "class A(unittest.TestCase):\n"
            "    def test_first(self): self.assertEqual(len(seen),1); seen.append('ran')\n"
            "class B(unittest.TestCase):\n"
            "    def test_second(self): self.assertEqual(seen,['installed','ran'])\n", encoding="utf-8")
        result = self.invoke("--jobs", "2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_groups(result, jobs=2)
        self.assertEqual(result.stdout.count("Teardown count 2"), 1)
        self.assertIn(f"Ran {len(check.CORE_TEST_MODULES) + 2} tests", result.stderr)
        self.assertIn("[m7_api.py]", result.stdout)
        self.assertFalse(list(self.root.rglob("__pycache__")))

    def test_parallel_rejects_inactive_suites_and_discovery_errors(self):
        blocked = self.tools / "test_m7.py"
        blocked.write_text("import unittest\n"
                           "@unittest.skip('inactive')\n"
                           "class A(unittest.TestCase):\n    def test_stub(self): pass\n", encoding="utf-8")
        result = self.invoke("--jobs", "3")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("inactive M7 test suites: test_m7", result.stderr)
        self.assertNotIn("[m7_api.py]", result.stdout)
        blocked.write_text("raise ValueError('broken M7 test')\n", encoding="utf-8")
        result = self.invoke("--jobs", "2")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("ValueError: broken M7 test", result.stderr)
        self.assertNotIn("checks passed", result.stdout)

    def test_skip_reasons_survive_passing_workers(self):
        (self.tools / "test_m7.py").write_text(
            "import unittest\nclass Choice(unittest.TestCase):\n"
            "    def test_main(self): pass\n"
            "    @unittest.skip('only on another host')\n"
            "    def test_extra(self): pass\n", encoding="utf-8")
        for jobs in ("1", "2"):
            result = self.invoke("--jobs", jobs)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("Skipped test_m7.Choice.test_extra: only on another host", result.stderr)

    def test_timed_native_suites_never_share_the_machine(self):
        # Each stub records its span. A timed suite may overlap nothing.
        log = self.cwd / "spans"
        log.mkdir()
        body = ("import time, unittest\nfrom pathlib import Path\n"
                "class A(unittest.TestCase):\n    def test_span(self):\n"
                "        start = time.monotonic(); time.sleep(0.05)\n"
                f"        Path({str(log)!r}, __name__).write_text(f'{{start}} {{time.monotonic()}}')\n")
        timed = sorted(check._TIMED_MODULES)
        self.assertEqual(len(timed), 10)
        self.assertLess(check._TIMED_MODULES, check.CORE_TEST_MODULES)
        for name in ("test_m7", "test_m7_query", "test_m7_zone", *timed):
            (self.tools / f"{name}.py").write_text(body, encoding="utf-8")
        result = self.invoke("--jobs", "4")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr.count("Ran "), 1)
        self.assertIn(f"Ran {len(check.CORE_TEST_MODULES)} tests", result.stderr)
        spans = {p.name: tuple(map(float, p.read_text().split())) for p in log.iterdir()}
        self.assertEqual(len(spans), 13)
        for name in timed:
            start, end = spans[name]
            for other, (first, last) in spans.items():
                if other != name:
                    self.assertTrue(last <= start or end <= first, f"{name} overlaps {other}")

    def test_core_truth_names_the_eight_native_suites(self):
        self.assertEqual(set(m7_core_truth.CORE), {
            "render_core_v2", "anim_core_v2", "world_render_core_v2", "physics_core_v2", "world_sim_core_v2",
            "ops_studio_core_v2", "procgen_core_v2", "sim_kernel_vm_v1"})
        for name, (tests, digest) in m7_core_truth.CORE.items():
            with self.subTest(suite=name):
                self.assertIn("test_m7_" + name.replace("_vm_v1", "_vm"), check._TIMED_MODULES)
                # Both cells land together at the final pin step.
                if "PENDING" in (tests, digest):
                    self.assertEqual((tests, digest), ("PENDING", "PENDING"))
                else:
                    self.assertGreater(tests, 0)
                    self.assertRegex(digest, r"\A0x[0-9a-f]{16}\Z")

    def test_fast_hygiene_scan_equals_the_line_scan_for_glued_units(self):
        # One file per sample. A shared file would supply the missing words.
        rules = check_links._compiled_hygiene(tuple(check_links.FORBIDDEN_PATTERNS))
        page = self.cwd / "page.md"
        for text, rule in (("80.5d", "H25"), ("16.10w", "H25"), ("976.0KiB", "H26"), ("144.0KiB(9p)", "H27"),
                           ("88(93ext)/79/58/36", "H24"), ("60/53/38/26", "H24"), ("xm7-review1", "H04"),
                           ("x-fp-contract=offx", "H11"), ("aNVIDIA-RTX/STBNb", "H12"),
                           ("world_birth_origin_min:i32", "H20"),
                           ("stage.narrative.skip_current_lines mutate L4", "H32"),
                           ("O8a=@23", "H29"), ("O6v2 @binding(24)", "H29")):
            with self.subTest(text=text):
                slow = list(check_links._hygiene_line_by_line(text, rules, False))
                self.assertEqual([reason[:3] for _, reason in slow], [rule])
                self.assertEqual(list(check_links.hygiene_errors(page, text=text)), slow)

    def test_hygiene_messages_name_no_perishable_value(self):
        reasons = {reason[:3]: reason for _, reason in check_links.FORBIDDEN_PATTERNS}
        self.assertIn("api_version in luau_api_idl.toml", reasons["H18"])
        self.assertIn("reviewed revision", reasons["H22"])
        self.assertIn("printed by m7.py", reasons["H25"])
        self.assertNotRegex(reasons["H18"] + reasons["H25"], r"v5\.\d|137\.5|\b74\b")

    def test_help_names_the_native_prerequisites(self):
        # The checker runs this suite with ACTIVE set, and then main() refuses every call.
        with patch.dict(os.environ, {check.ACTIVE: ""}), redirect_stdout(StringIO()) as out, \
                self.assertRaises(SystemExit):
            check.main(["--help"])
        text = " ".join(out.getvalue().split())
        self.assertIn("eight native kernel suites require rustc on PATH or in ~/.cargo/bin", text)
        self.assertIn("Does not select the compiler for the native kernel suites.", text)
        self.assertIn("--playback runs two to seven", text)
        self.assertIn("--line78", text)
        self.assertNotIn("No download, checkout, benchmark", text)

    def test_review_tables_account_for_all_outside_paths_once(self):
        import re
        # Independent digest for the human review table, the machine ledger
        # also pins the split between watched and outside paths in check_line46.
        page = (Path(__file__).resolve().parents[1] / "m7-m6-update.md").read_text(encoding="utf-8")
        table = page.split("## Review beyond the watches\n")[1].split("\n## ")[0]
        paths = sorted(re.findall(r"`((?:apps|bench|content|crates|docs|tests|tools)/[^`]+)`", table))
        self.assertEqual((len(paths), len(set(paths))), (62, 62))
        self.assertEqual(sha256("\n".join(paths).encode("utf-8")).hexdigest(),
                         "46ad7607aba2f506abfd58d16de3d7b7a6049f073ea06dbc9cd9b703b46cc6ba")

    def test_capture_failures_stop_offline_validation(self):
        for module, method in (("m7_query", "check"), ("m7_replays", "check_terminal")):
            path = self.tools / f"{module}.py"
            original = path.read_bytes()
            with self.subTest(module=module):
                path.write_text(f"def {method}(): raise ValueError('invalid {module} capture')\n",
                                encoding="utf-8")
                result = self.invoke()
                path.write_bytes(original)
                self.assertEqual(result.returncode, 1)
                self.assertIn(f"invalid {module} capture", result.stderr)
                self.assertNotIn("[m7_experiments.py]", result.stdout)
                self.assertNotIn("checks passed", result.stdout)

    def test_failure_stops_before_pilot_and_preserves_exit(self):
        (self.tools / "m7_experiments.py").write_text("raise SystemExit(23)\n", encoding="utf-8")
        result = self.invoke()
        self.assertEqual(result.returncode, 23)
        self.assertNotIn("[m7_api.py]", result.stdout)
        self.assertNotIn("checks passed", result.stdout)

    def test_parallel_experiments_report_all_failures_in_request_order(self):
        (self.tools / "m7_experiments.py").write_text(
            "import sys\n"
            "assert sys.argv[1:] == ['--all', '--jobs', '2'], sys.argv\n"
            "print('failed group 9', file=sys.stderr)\n"
            "raise SystemExit(9)\n", encoding="utf-8")
        result = self.invoke("--jobs", "2")
        self.assertEqual(result.returncode, 9, result.stderr)
        self.assertEqual([line for line in result.stderr.splitlines() if line.startswith("failed group")],
                         ["failed group 9"])
        self.assertNotIn("[M7 tests]", result.stdout)
        self.assertNotIn("checks passed", result.stdout)

    def test_parallel_pilot_cannot_be_hidden_by_a_successful_or_failing_audit(self):
        from threading import Barrier
        engine = self.cwd / "engine"
        (engine / ".git").mkdir(parents=True)

        def run(command, **options):
            if check.TOOLS / "m7_api.py" in command:
                overlap.wait()
                return subprocess.CompletedProcess(command, 7, b"", b"pilot failed\n")
            if check.TOOLS / "m7_reference.py" in command and check.HISTORICAL in command:
                overlap.wait()
                if audit_error:
                    raise subprocess.CalledProcessError(8, command, output=b"audit failed\n")
            return subprocess.CompletedProcess(command, 0, b"{}", b"")

        for audit_error in (False, True):
            overlap = Barrier(2, timeout=5)
            with self.subTest(audit_error=audit_error), patch.dict(os.environ, {check.ACTIVE: ""}), \
                    redirect_stdout(StringIO()) as out, redirect_stderr(StringIO()) as err, \
                    patch.object(check, "evidence", return_value=([], dict.fromkeys(check.PINS, 1))), \
                    patch.object(check, "reference_report"), patch.object(check, "replay_archive"), \
                    patch.object(check, "check_crossed"), patch.object(check, "check_artifacts"), \
                    patch.object(subprocess, "run", side_effect=run):
                status = check.main(["--engine", str(engine), "--jobs", "2", "--rustc", sys.executable])
                self.assertEqual(status, 8 if audit_error else 7, err.getvalue())
                self.assertEqual("audit failed" in err.getvalue(), audit_error)
                self.assertIn("pilot failed", err.getvalue())
                self.assertNotIn("[Build AK16 selector]", out.getvalue())
                self.assertNotIn("checks passed", out.getvalue())

    def test_usage_version_and_recursion_guards(self):
        with patch.object(sys, "version_info", (3, 8)), redirect_stderr(StringIO()) as err, \
             self.assertRaises(SystemExit):
            check.main([])
        self.assertIn("Python 3.9", err.getvalue())
        for args in (("--write",), ("--engine", "."), ("--analyzer", "."), ("--cxx", "absent"), ("--rustc", "absent"),
                     ("--playback", sys.executable, sys.executable), ("--playback", sys.executable)):
            with self.subTest(args=args):
                self.assertEqual(self.invoke(*args).returncode, 2)
        self.assertIn("recursive", self.invoke(recursive=True).stderr)
        self.assertIn("TMPDIR", self.invoke(local_temp=True).stderr)

    def test_native_build_is_temporary_and_runs_only_the_trace(self):
        done = subprocess.CompletedProcess([], 0, b"trace\n")
        with patch.dict(os.environ, {check.ACTIVE: "", "LUAU_ANALYZER": "ambient"}), redirect_stdout(StringIO()), \
             patch.object(check, "evidence", return_value=(["trace"], {})), \
             patch.object(subprocess, "run", return_value=done) as run:
            self.assertEqual(check.main(["--cxx", sys.executable]), 0)
        tests = next(c for c in run.call_args_list if "--run-tests" in c.args[0])
        self.assertNotIn("LUAU_ANALYZER", tests.kwargs["env"])
        build, trace = [call.args[0] for call in run.call_args_list[-2:]]
        self.assertIn("-std=c++17", build)
        self.assertIn("-ffp-contract=off", build)
        self.assertIn(check.TOOLS / "luau_dispatch.cpp", build)
        binary = build[build.index("-o") + 1]
        self.assertEqual(trace, (binary, "--check-all"))
        self.assertFalse(binary.parent.exists())
        self.assertFalse(binary.is_relative_to(check.ROOT))

    def test_grid_trace_is_required_after_selector_parity(self):
        lines = (b"dense=false queries=1296 scalar=24696 indexed=3960 no_match=288\n"
                 b"dense=true queries=1296 scalar=14328 indexed=14328 no_match=288 grid_probes=1296\n"
                 b"varied queries=1296 scalar=23724 indexed=23724 no_match=144 grid_probes=1296\n"
                 b"first queries=1296 scalar=1296 indexed=1296 no_match=0 grid_probes=1296\n"
                 b"Exact winners and refusals matched. Standalone fixture only.\n")
        done = subprocess.CompletedProcess([], 0, lines)
        with patch.dict(os.environ, {check.ACTIVE: ""}), redirect_stdout(StringIO()), \
             redirect_stderr(StringIO()) as err, patch.object(check, "evidence", return_value=(["trace"], {})), \
             patch.object(subprocess, "run", return_value=done) as run:
            self.assertEqual(check.main(["--rustc", sys.executable]), 1)
        self.assertIn("grid conversion differs", err.getvalue())
        build, trace = [call.args[0] for call in run.call_args_list[-2:]]
        self.assertIn(check.TOOLS / "grid_check.rs", build)
        binary = build[build.index("-o") + 1]
        self.assertEqual(trace, (binary,))
        self.assertFalse(binary.parent.exists())

    def test_rust_controls_require_named_cases_and_clean_totals(self):
        def report(names):
            lines = [f"test {name} ... ok" for name in names]
            lines.append(f"test result: ok. {len(names)} passed; 0 failed; 0 ignored; "
                         "0 measured; 0 filtered out; finished in 0.01s")
            return "\r\n".join(lines).encode()

        def run(label, binary, *options, capture):
            self.assertTrue(capture)
            self.assertIn("--color=never", options)
            return output

        for cases, count, panics in ((check.MESH_CASES, 2, 0), (check.AK16_CASES, 12, 4)):
            names = sorted(cases)
            self.assertEqual(len(names), count)
            output = report(names + ["extra"])
            self.assertEqual(output.count(b" - should panic"), panics)
            self.assertIn("extra ... ok", check.rust_tests(run, "controls", "binary", cases))
            invalid = [b"", report([]), report(names + names[:1]), output.replace(b"0 ignored", b"1 ignored"),
                       output.replace(b"0 filtered", b"1 filtered")]
            invalid.extend(report(names[:i] + names[i+1:]) for i in range(count))
            if panics:
                invalid.append(output.replace(b" - should panic", b"", 1))
            for output in invalid:
                self.assertRaisesRegex(ValueError, "controls", check.rust_tests, run, "controls", "binary", cases)

    def test_recovery_build_is_temporary_and_rejects_incomplete_trace(self):
        done = subprocess.CompletedProcess([], 0, b"unrelated")
        with patch.dict(os.environ, {check.ACTIVE: "", "AK16_BENCHMARK_ROWS": "rolling"}), \
             redirect_stdout(StringIO()), \
             redirect_stderr(StringIO()) as err, patch.object(check, "evidence", return_value=(["trace"], {})), \
             patch.object(subprocess, "run", return_value=done) as run:
            self.assertEqual(check.main(["--rustc", sys.executable]), 1)
        self.assertIn("AK16 selector differs", err.getvalue())
        self.assertNotIn("AK16_BENCHMARK_ROWS", run.call_args.kwargs["env"])
        build, trace = [call.args[0] for call in run.call_args_list[-2:]]
        self.assertIn(check.TOOLS / "recovery_selector.rs", build)
        binary = build[build.index("-o") + 1]
        self.assertEqual(trace, (binary,))
        self.assertFalse(binary.parent.exists())
        self.assertFalse(binary.is_relative_to(check.ROOT))

    def test_reject_a_successful_executable_returning_unrelated_signatures(self):
        other = subprocess.CompletedProcess([], 0, b"different digest\n")
        with patch.dict(os.environ, {check.ACTIVE: ""}), redirect_stdout(StringIO()), \
             redirect_stderr(StringIO()) as err, patch.object(check, "evidence", return_value=(["trace"], {})), \
             patch.object(subprocess, "run", return_value=other):
            self.assertEqual(check.main(["--cxx", sys.executable]), 1)
        self.assertIn("native trace differs", err.getvalue())

    def test_unknown_commit_and_missing_pin_fail_offline(self):
        def link(oid):
            return f"[src](https://github.com/nameless525/sapphire/blob/{oid}/missing.rs#L999)\n"

        unknown = "a" * 40
        for revisions, rejected in ((check.SOURCE_PINS + (unknown,), unknown),
                                    (check.SOURCE_PINS[:-1], check.LINE78),
                                    (tuple(p for p in check.SOURCE_PINS if p != check.LINE77), check.LINE77),
                                    (check.PINS, check.WRITER),
                                    ((check.HISTORICAL, check.DEVELOPMENT), check.BENCHMARK),
                                    ((check.HISTORICAL,), check.DEVELOPMENT)):
            (self.root / "README.md").write_text("".join(map(link, revisions)), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, rejected):
                check.evidence()

    def test_writer_checks_exact_line_ranges_without_a_replay_claim(self):
        self.assertEqual(check.WRITER, m7.M6_WRITER_REFERENCE)
        self.assertNotIn(check.WRITER, check.PINS)
        good = {check.WRITER: [("D12:1", "view.rs", "L1-L2")]}
        with patch.object(m7_reference, "snapshot", return_value=(check.WRITER, {"view.rs": b"a\nb\n"})), \
                redirect_stdout(StringIO()):
            check.writer_sources(".", good)
            for rows in ({}, {check.WRITER: []},
                         {check.WRITER: [("D12:1", "view.rs", "L1-L3")]},
                         {check.WRITER: [("D12:1", "other.rs", "L1")]}):
                with self.assertRaises(ValueError):
                    check.writer_sources(".", rows)

    def test_optional_paths_and_all_source_audits(self):
        engine = self.cwd / "engine copy"
        (engine / ".git").mkdir(parents=True)
        analyzer = self.cwd / "strict analyzer"
        analyzer.touch(mode=0o700)
        counts = {check.HISTORICAL: 2, check.BENCHMARK: 5, check.DEVELOPMENT: 3}
        done = subprocess.CompletedProcess([], 0, b'{"report": 1}')
        with patch.dict(os.environ, {check.ACTIVE: ""}), redirect_stdout(StringIO()), \
             patch.object(check, "evidence", return_value=(["trace"], counts)), \
             patch.object(check, "reference_report") as verify, \
             patch.object(check, "check_artifacts") as artifacts, patch.object(check, "check_crossed") as cross, \
             patch.object(check, "replay_archive") as archive, \
             patch.object(subprocess, "run", return_value=done) as run:
            self.assertEqual(check.main(["--engine", str(engine), "--analyzer", str(analyzer)]), 0)
        artifacts.assert_called_once_with(engine)
        self.assertEqual([call.args[2] for call in cross.call_args_list], [None, None])
        pilot, historical, benchmark, current = [call.args[0] for call in run.call_args_list[-4:]]
        tests = next(c for c in run.call_args_list if "--run-tests" in c.args[0])
        self.assertEqual(tests.kwargs["env"]["LUAU_ANALYZER"], str(analyzer))
        self.assertEqual(pilot[-3:], ("--check", "--analyzer", str(analyzer)))
        self.assertEqual(historical[-7:], ("--engine", str(engine), "--rev", check.HISTORICAL,
                                           "--check", "--citations", "--json"))
        self.assertEqual(benchmark[-6:], ("--engine", str(engine), "--rev", check.BENCHMARK, "--citations", "--json"))
        self.assertEqual(current[-6:], ("--engine", str(engine), "--rev", check.DEVELOPMENT, "--citations", "--json"))
        self.assertEqual([call.args for call in verify.call_args_list],
                         [({"report": 1}, oid, count) for oid, count in counts.items()])
        self.assertEqual([call.args for call in archive.call_args_list],
                         [(engine, oid) for oid in counts])

    def test_playback_refuses_reused_runner_even_through_a_link(self):
        engine = self.cwd / "engine"
        (engine / ".git").mkdir(parents=True)
        old, new, soft, hard = [self.cwd / r for r in ("old", "new", "soft", "hard")]
        old.touch(mode=0o700)
        new.touch(mode=0o700)
        soft.symlink_to(new)
        os.link(new, hard)
        extra = self.cwd / "extra"
        extra.touch(mode=0o700)
        for pair in ((new, new), (old, new, soft), (old, new, hard),
                     (old, extra, new, hard), (old, extra, new, soft)):
            with self.subTest(runners=pair):
                result = self.invoke("--engine", str(engine), "--playback", *map(str, pair))
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("distinct executable", result.stderr)

    def test_fourth_runner_checks_its_own_revision_after_the_line46_audit(self):
        engine, source = self.cwd / "engine", self.cwd / "line46"
        for repo in (engine, source):
            (repo / ".git").mkdir(parents=True)
        runners = []
        for oid in check.SOURCE_PINS[:4]:
            binary = self.cwd / oid
            binary.touch(mode=0o700)
            runners.append(str(binary))
        counts = {oid: 3 for oid in check.SOURCE_PINS[:4]}
        done = subprocess.CompletedProcess([], 0, b"{}")
        for current, host, code in ((engine, "aarch64", 0), (source, "aarch64", 0), (source, "x86_64", 1)):
            args = ["--engine", str(engine), "--playback", *runners]
            if current != engine:
                args += ["--line46", str(current)]
            with patch.dict(os.environ, {check.ACTIVE: ""}), redirect_stdout(StringIO()), \
                 redirect_stderr(StringIO()), patch.object(check, "evidence", return_value=([], counts)) as cited, \
                 patch.object(check, "reference_report") as reports, patch.object(subprocess, "run", return_value=done), \
                 patch.object(check, "check_artifacts"), patch.object(check, "check_line46") as line, \
                 patch.object(check, "replay_archive", side_effect=lambda repo, rev: rev) as archive, \
                 patch.object(check, "run_playback", side_effect=["aarch64"] * 3 + [host]) as native, \
                 patch.object(check, "check_crossed") as cross:
                self.assertEqual(check.main(args), code)
            line.assert_called_once_with(current.resolve())
            cited.assert_called_once_with(current.resolve())
            self.assertEqual([call.args[1] for call in reports.call_args_list], list(check.PINS))
            self.assertEqual(archive.call_args.args, (current.resolve(), check.WRITER))
            self.assertEqual([call.args[:2] for call in native.call_args_list], list(zip(counts, runners)))
            self.assertEqual(cross.call_count, 3 if code == 0 else 2)
            if code == 0:
                self.assertEqual(cross.call_args.args[:3], (check.HISTORICAL, check.WRITER, (runners[0], runners[3])))

    def test_fifth_runner_checks_both_later_sources_and_the_fifth_archive(self):
        engine, source = self.cwd / "engine", self.cwd / "line47"
        for repo in (engine, source):
            (repo / ".git").mkdir(parents=True)
        runners = []
        for oid in check.SOURCE_PINS[:5]:
            binary = self.cwd / oid
            binary.touch(mode=0o700)
            runners.append(str(binary))
        counts = dict.fromkeys(check.SOURCE_PINS[:5], 3)
        done = subprocess.CompletedProcess([], 0, b"{}")
        for current in (engine, source):
            args = ["--engine", str(engine), "--playback", *runners]
            if current != engine:
                args += ["--line47", str(current)]
            with patch.dict(os.environ, {check.ACTIVE: ""}), redirect_stdout(StringIO()), \
                 redirect_stderr(StringIO()), patch.object(check, "evidence", return_value=([], counts)) as cited, \
                 patch.object(check, "reference_report"), patch.object(subprocess, "run", return_value=done), \
                 patch.object(check, "check_artifacts"), patch.object(check, "check_line46") as older, \
                 patch.object(check, "check_line47") as newer, \
                 patch.object(check, "replay_archive", side_effect=lambda repo, rev: rev) as archive, \
                 patch.object(check, "run_playback", return_value="aarch64") as native, \
                 patch.object(check, "check_crossed") as cross:
                self.assertEqual(check.main(args), 0)
            older.assert_called_once_with(current.resolve())
            newer.assert_called_once_with(current.resolve())
            cited.assert_called_once_with(current.resolve(), current.resolve())
            self.assertEqual(archive.call_args.args, (current.resolve(), check.LINE47))
            self.assertEqual([call.args[:2] for call in native.call_args_list], list(zip(counts, runners)))
            self.assertEqual(cross.call_count, 4)
            self.assertEqual(cross.call_args.args[:3], (check.HISTORICAL, check.LINE47, (runners[0], runners[4])))

    def test_sixth_runner_checks_every_later_source(self):
        engine = self.cwd / "engine"
        (engine / ".git").mkdir(parents=True)
        runners = []
        for oid in check.SOURCE_PINS[:6]:
            binary = self.cwd / oid
            binary.touch(mode=0o700)
            runners.append(str(binary))
        counts, path = dict.fromkeys(check.SOURCE_PINS[:6], 3), engine.resolve()
        with patch.dict(os.environ, {check.ACTIVE: ""}), redirect_stdout(StringIO()), \
             redirect_stderr(StringIO()), patch.object(check, "evidence", return_value=([], counts)) as cited, \
             patch.object(check, "reference_report"), \
             patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, b"{}")), \
             patch.object(check, "check_artifacts"), patch.object(check, "check_line46") as first, \
             patch.object(check, "check_line47") as second, patch.object(check, "check_line77") as third, \
             patch.object(check, "replay_archive", side_effect=lambda repo, rev: rev), \
             patch.object(check, "run_playback", return_value="aarch64") as native, \
             patch.object(check, "check_crossed") as cross:
            self.assertEqual(check.main(["--engine", str(engine), "--playback", *runners]), 0)
        for audit in (first, second, third):
            audit.assert_called_once_with(path)
        cited.assert_called_once_with(path, path, path)
        self.assertEqual([call.args[:2] for call in native.call_args_list], list(zip(counts, runners)))
        self.assertEqual(cross.call_args.args[:3], (check.HISTORICAL, check.LINE77, (runners[0], runners[5])))
        self.assertEqual(cross.call_args.kwargs, dict(revision=check.LINE77))

    def test_seventh_runner_verifies_distinct_source_despite_identical_replay_inputs(self):
        engine = self.cwd / "engine"
        (engine / ".git").mkdir(parents=True)
        self.assertEqual(check.LINE78, m7.M6_LINE78)
        self.assertNotEqual(check.LINE78, check.LINE77)
        self.assertEqual(check.REPLAYS[check.LINE78], check.REPLAYS[check.LINE77])
        counts = dict.fromkeys(check.SOURCE_PINS, 3)
        runners = []
        for oid in counts:
            binary = self.cwd / oid
            binary.touch(mode=0o700)
            runners.append(str(binary))
        with patch.dict(os.environ, {check.ACTIVE: ""}), redirect_stdout(StringIO()), \
             redirect_stderr(StringIO()), patch.object(check, "evidence", return_value=([], counts)) as cited, \
             patch.object(check, "reference_report"), \
             patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, b"{}")), \
             patch.object(check, "check_artifacts"), patch.object(check, "check_line46") as first, \
             patch.object(check, "check_line47") as second, patch.object(check, "check_line77") as third, \
             patch.object(check, "check_line78") as fourth, \
             patch.object(check, "replay_archive", side_effect=lambda repo, rev: rev) as archive, \
             patch.object(check, "run_playback", return_value="aarch64") as native, \
             patch.object(check, "check_crossed") as cross:
            self.assertEqual(check.main(["--engine", str(engine), "--playback", *runners]), 0)
        for audit in (first, second, third, fourth):
            audit.assert_called_once_with(engine.resolve())
        cited.assert_called_once_with(*([engine.resolve()] * 4))
        self.assertEqual([call.args[1] for call in archive.call_args_list], list(counts))
        self.assertEqual([call.args[:2] for call in native.call_args_list], list(zip(counts, runners)))
        self.assertEqual(cross.call_args.args[:3], (check.HISTORICAL, check.LINE78, (runners[0], runners[6])))
        self.assertEqual(cross.call_args.kwargs, dict(revision=check.LINE78))
        result = self.invoke("--engine", str(engine), "--playback", *runners[:6], runners[5])
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("distinct executable", result.stderr)

    def test_playback_orders_pins_and_requires_a_common_host(self):
        engine = self.cwd / "engine"
        (engine / ".git").mkdir(parents=True)
        binaries = [self.cwd / name for name in ("old", "benchmark", "current")]
        for path in binaries:
            path.touch(mode=0o700)
        done = subprocess.CompletedProcess([], 0, b'{}')
        counts = {check.HISTORICAL: 2, check.BENCHMARK: 5, check.DEVELOPMENT: 3}
        for hosts, code in ((["aarch64"] * 2, 0), (["aarch64"] * 3, 0),
                            (["aarch64", "x86_64"], 1), (["aarch64", "aarch64", "x86_64"], 1)):
            runners = [str(p) for p in binaries[:len(hosts)]]
            with patch.dict(os.environ, {check.ACTIVE: ""}), redirect_stdout(StringIO()), \
                 redirect_stderr(StringIO()), patch.object(check, "evidence", return_value=([], counts)), \
                 patch.object(check, "reference_report"), patch.object(subprocess, "run", return_value=done), \
                 patch.object(check, "check_artifacts"), patch.object(check, "check_crossed") as cross, \
                 patch.object(check, "replay_archive", side_effect=lambda repo, rev: rev), \
                 patch.object(check, "run_playback", side_effect=hosts) as native:
                self.assertEqual(check.main(["--engine", str(engine), "--playback", *runners]), code)
            self.assertEqual([call.args[:2] for call in native.call_args_list], list(zip(counts, runners)))
            expected = list(counts)[1:] if code == 0 else list(counts)[1:len(hosts)-1]
            self.assertEqual([call.args[:3] for call in cross.call_args_list],
                             [(check.HISTORICAL, oid, (runners[0], runners[i]) if i < len(runners) else None)
                              for i, oid in enumerate(expected, 1)])


class Line46(unittest.TestCase):
    def test_approved_source_is_separate_from_release(self):
        if __package__:
            from . import m7, m7_release_review as review
        else:
            import m7
            import m7_release_review as review
        case = dict(mode="rehearsal", revision=m7.M6_WRITER_REFERENCE, baseline=check.DEVELOPMENT,
                    tag_object=None, release_handoff="unverified", changed_rows=3,
                    tree_diff={"covered": ["docs/a"], "unreviewed": ["src/b"]},
                    changed_files=list(range(8)), review_support=["G4b", "V14b", "W15"],
                    changed_input_text=[], missing_or_wrong_type=[], review_writer_versions=[],
                    observations=[{"observed": 8, "reserved_writer": 9}], objects={"path": {}}, supporting_rows={"G4b": {}})
        with patch.object(check, "LINE46_CHANGED_PATHS", check.path_digest(case)), \
                patch.object(check, "LINE46_REPORT", check.line46_digest(case)), \
                patch.object(review, "inventory", return_value=case) as inventory, redirect_stdout(StringIO()):
            check.check_line46("repo")
            inventory.assert_called_once_with("repo", m7.M6_WRITER_REFERENCE)
            # A later reservation does not rewrite this evidence.
            inventory.return_value = dict(case, observations=[{"observed": 8, "reserved_writer": 10}])
            check.check_line46("repo")
            for field, value in (("mode","tag"), ("revision",check.DEVELOPMENT), ("review_support",[]),
                                 ("tree_diff",{"covered":["src/b"], "unreviewed":["docs/a"]}),
                                 ("objects",{}), ("supporting_rows",{}), ("observations",[{"observed": 9}]),
                                 ("review_writer_versions",["Foliage"]), ("release_handoff","verified")):
                inventory.return_value = dict(case, **{field: value})
                with self.subTest(field=field), self.assertRaisesRegex(ValueError, "line 46"):
                    check.check_line46("repo")


class ReferenceReports(unittest.TestCase):
    def report(self, oid):
        # Model complete reports with synthetic line numbers and no review
        # markers except W10. The real immutable signatures require engine Git.
        report = m7_reference.compare(oid, {})
        report["citations"] = dict(count=1, errors=[])
        changes = check.EXPECTED[oid]
        rows = []
        for group in m7_reference.GROUPS:
            for row in report[group]:
                key = group, row["name"]
                value = changes[key][1] if key in changes else row["expected"]
                row.update(observed=value, matches=key not in changes, line=None if group == "asset_slots" else 1)
                rows.append((*key, row["path"], row["line"], value))
        signature = sha256(json.dumps(sorted(rows)).encode()).hexdigest()
        patcher = patch.dict(check.OBSERVATIONS, {oid: signature})
        patcher.start()
        self.addCleanup(patcher.stop)
        return json.loads(json.dumps(report))

    def test_complete_reports_require_unique_identities_also_for_matches(self):
        for oid in check.PINS:
            report = self.report(oid)
            with redirect_stdout(StringIO()):
                check.reference_report(report, oid, 1)
            for group in m7_reference.GROUPS:
                rows = report[group]
                for bad in (rows[1:], rows[1:] + [rows[-1]]):
                    with self.subTest(oid=oid, group=group), self.assertRaisesRegex(ValueError, group):
                        check.reference_report(dict(report, **{group: bad}), oid, 1)

    def test_occupied_zone_is_not_reusable_between_the_two_development_builds(self):
        for pin, observed in ((check.BENCHMARK, 30), (check.DEVELOPMENT, 31)):
            report = self.report(pin)
            for group in ("source_pins", "cooked_versions"):
                bad = deepcopy(report)
                row = next(item for item in bad[group] if item["name"] == "Zone")
                self.assertEqual(row["observed"], observed)
                row.update(observed=61 - observed)
                with self.subTest(pin=pin, group=group), self.assertRaisesRegex(ValueError, "Zone"):
                    check.reference_report(bad, pin, 1)

    def test_rejects_fabricated_matches_metadata_values_and_statuses(self):
        oid = check.DEVELOPMENT
        report = self.report(oid)
        for key, change in (
            ("citations", dict(count=True)), ("citations", dict(count=2)),
            ("citations", dict(errors=["broken"])), ("source_pins", dict(observed=999)),
            ("source_pins", dict(expected=999, observed=999)),
            ("asset_slots", dict(observed=[])), ("cooked_versions", dict(matches=1)),
            ("cooked_versions", dict(path="other.rs")), ("inputs", dict(observed="review")),
            ("inputs", dict(line=2)), ("inputs", dict(expected="review")),
        ):
            bad = deepcopy(report)
            target = bad[key] if key == "citations" else bad[key][0]
            target.update(change)
            with self.subTest(group=key, change=change), self.assertRaises(ValueError):
                check.reference_report(bad, oid, 1)
        for key, name in check.CHANGES:
            bad = deepcopy(report)
            next(row for row in bad[key] if row["name"] == name)["matches"] = True
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, name):
                check.reference_report(bad, oid, 1)


class StandaloneOptions(unittest.TestCase):
    def test_partial_flags_fail_before_any_command_runs(self):
        # Guard each operation even on regression. A mistyped --write must
        # never refresh the very files being audited by this test suite.
        for tool, args, owner, action in (
            (m7, ["--w"], m7, "parse"),
            (m7_experiments, ["--w"], m7_experiments, "measure"),
            (check_links, ["--no-h"], check_links, "audit"),
            (luau_check, ["--comp", "sample.luau"], luau_check, "build"),
            (m7_api, ["--ch"], m7_api, "check_pilot"),
            (m7_staffing, ["--js"], m7, "parse"),
            (m7_reference, ["--js", "--engine", "."], m7_reference, "snapshot"),
            (check, ["--an", sys.executable], subprocess, "run"),
        ):
            with self.subTest(tool=tool.__name__), patch.dict(os.environ, {check.ACTIVE: ""}), \
                    patch.object(sys, "argv", [tool.__file__, *args]), \
                    patch.object(owner, action, side_effect=AssertionError("operation started")):
                with redirect_stderr(StringIO()) as err, self.assertRaises(SystemExit) as failure:
                    tool.main()
                self.assertEqual(failure.exception.code, 2)
                self.assertIn(args[0], err.getvalue().splitlines()[-1])


class NativeCapture(unittest.TestCase):
    sample = m7_dispatch.SAMPLE.read_text(encoding="utf-8")
    report = m7_dispatch.REPORT.read_text(encoding="utf-8")

    def test_both_runs_yield_one_complete_trace(self):
        lines = m7_dispatch.validate(self.sample, self.report)
        self.assertEqual(len(lines), 13)
        self.assertEqual({tuple(line.split()[:2]) for line in lines[1:]},
                         {(profile, case) for profile in m7_dispatch.LAYOUTS for case in m7_dispatch.CASES})

    def test_capture_rejects_changes_even_in_both_sessions(self):
        for before, after, diagnostic in (
                ("0x6dc29866b43937c9", "0x0123456789abcdef", "capture changed"),
                ("0xfd228a9f3f6bc525", "0x1", "capture changed"),
                ("156.09", "999999.00", "dispatch summary"),
                ("26.51", "26.52", "capture changed"),
                ("448.00 14.00", "448.00 15.00", "visits or calls"),
                ("9.00 0x10a0", "8.00 0x10a0", "crossover")):
            with self.subTest(before=before), self.assertRaisesRegex(ValueError, diagnostic):
                m7_dispatch.validate(self.sample.replace(before, after), self.report)

    def test_summary_is_checked_against_measurements(self):
        for before, after in (("63.73–65.55", "63.74–65.55"), ("144.29", "144.99"),
                              ("156.09", "15..09"), ("156.09", "1,5,6.09"),
                              ("65.55%", "77.78%"),
                              ("9 batches", "8 batches"), ("3,805.50", "3,805.00")):
            with self.subTest(before=before), self.assertRaises(ValueError):
                m7_dispatch.validate(self.sample, self.report.replace(before, after))

    def test_hidden_tables_do_not_count_as_published(self):
        hidden = self.report.replace("| MC · 1 of 16", "<!--\n| MC · 1 of 16", 1)
        hidden = hidden.replace("| DA · 1 of 32", "-->\n| DA · 1 of 32", 1)
        with self.assertRaisesRegex(ValueError, "missing dispatch summary"):
            m7_dispatch.validate(self.sample, hidden)
        start, end = m7_experiments.START, m7_experiments.END
        body = self.report.replace(start, "~~~\n" + start).replace(end, end + "\n~~~")
        with self.assertRaisesRegex(ValueError, "hidden"):
            m7_experiments.replace_table(body, self.report.split(start)[1].split(end)[0])


if __name__ == "__main__":
    unittest.main()
