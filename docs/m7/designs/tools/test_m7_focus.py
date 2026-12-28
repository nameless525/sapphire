"""Package and design selection, separate from full acceptance."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_focus as focus
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_focus as focus

check = focus.check


class Selection(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.index = focus.work.WorkIndex()
        cls.all = focus.select(list(cls.index.phase) + list(focus.work.m7.SLICES), tools=True)

    def test_all_registered_suites_are_reachable(self):
        # Discovery also runs unregistered additions. A new handoff suite
        # must be linked and pinned before a focused selection can use it.
        self.assertEqual({path.stem for path in check.TOOLS.glob("test_m7*.py")},
                         check.CORE_TEST_MODULES)
        self.assertEqual(len(self.all["designs"]), 44)
        self.assertEqual(set(self.all["modules"]), check.CORE_TEST_MODULES)
        self.assertEqual(len(self.all["modules"]), len(check.CORE_TEST_MODULES))
        from_designs = focus.select(designs=[f"D{i}" for i in range(1, 45)], tools=True)
        self.assertEqual(len(from_designs["work"]), 424)
        self.assertEqual(from_designs["modules"], self.all["modules"])
        for entry in self.all["designs"].values():
            self.assertTrue(entry["direct"])
        self.assertEqual(len(self.all["work"]), 424 + 74 + 34)

    def test_design_is_never_inferred_from_work_prefix(self):
        result = focus.select(["D3", "R3.mobile", "D3"])
        self.assertEqual([s["node"] for s in result["work"]], ["D3", "R3.mobile", "D3"])
        self.assertEqual(list(result["designs"]), ["D7", "D3"])
        self.assertIn("test_m7_physics_core", result["modules"])
        self.assertIn("test_m7_recovery_native", result["modules"])
        self.assertEqual(result["modules"], sorted(set(result["modules"])))
        self.assertNotIn("test_m7_focus", result["modules"])
        self.assertIn("test_m7_focus", focus.select(tools=True)["modules"])
        by_design = focus.select(designs=["D3"])
        self.assertIn("R3", [i["package"] for i in by_design["work"]])
        self.assertNotIn("D7", by_design["designs"])

    def test_receipt_scope_and_mutable_reply_isolation(self):
        data = focus.select(["NV5"])
        self.assertIn("test_m7_guest_quest", data["modules"])
        self.assertIn("test_m7_signal", data["modules"])
        check_row = data["designs"]["D37"]["receipts"]["S77"]
        self.assertEqual(check_row["nodes"], ["NV5"])
        self.assertIn("test_m7_guest_quest", check_row["modules"])
        self.assertEqual(check_row["line"], self.index.lines["S77"])
        row = self.index.receipt_checks("NV5")
        row["S77"]["modules"].clear()
        self.assertIn("test_m7_guest_quest", self.index.receipt_checks("NV5")["S77"]["modules"])
        pair = focus.select(["UX5a", "UX5", "UX5a"])["designs"]["D19"]
        self.assertEqual(pair["receipts"], focus.select(["UX5"])["designs"]["D19"]["receipts"])
        for info in pair["receipts"].values():
            self.assertEqual(info["nodes"], ["UX5"])
        self.assertFalse(focus.select(["SC3.idl"])["designs"]["D35"]["receipts"])
        self.assertIn("test_m7_surface", focus.select(["SC1"])["modules"])

    def test_missing_names_and_unregistered_links_never_run(self):
        with self.assertRaises(ValueError):
            check._discover(())
        with self.assertRaises(ValueError):
            check._discover(("not_a_suite",))
        with patch.object(check, "run_tests", side_effect=AssertionError("unexpected run")), \
                patch.object(focus.experiments, "_linked_trials", return_value=({}, {"test_m7_other": 7})):
            with self.assertRaisesRegex(ValueError, "Unregistered"):
                focus.select(["NV5"])
        with patch.object(check, "_run_suite", return_value=(True, {"test_m7_motion"}, 1, 2)), \
                patch.object(check, "_discover", return_value=unittest.TestSuite()):
            from io import StringIO
            from contextlib import redirect_stderr
            with redirect_stderr(StringIO()) as err:
                self.assertEqual(check.run_tests(selected=("test_m7_motion", "test_m7_pose_join")), 1)
            self.assertIn("test_m7_pose_join", err.getvalue())

    def test_work_brief_links_to_selection_and_wrong_namespace_points_to_real_work(self):
        for key in ("D3", "UX5a", "R3.mobile"):
            brief = self.index.lookup(key)
            self.assertEqual(brief["focus"], f"python3 -ISB designs/tools/m7_focus.py {key}")
            self.assertIn(brief["focus"], focus.work.render(brief).splitlines())
        with self.assertRaisesRegex(ValueError, "SC0.*--design D35"):
            self.index.lookup("D35")
        with self.assertRaisesRegex(ValueError, "such as D0,"):
            self.index.lookup("D350")

    def test_line_links_skip_comments_and_code(self):
        index = focus.work.WorkIndex()
        index._scenario_checks["S77"] = (
            "[live](tools/test_m7_contacts.py#L1) "
            + chr(96) + "[code](tools/test_m7_handoff.py)" + chr(96) +
            " <!-- [comment](tools/test_m7_signal.py) --> [file](tools/test_m7_no_module.py)")
        self.assertEqual(index.receipt_checks("NV5")["S77"]["modules"], ["test_m7_contacts"])
        strict = index.receipt_checks("NV5", registered=check.CORE_TEST_MODULES)
        self.assertEqual(strict["S77"]["modules"], ["test_m7_contacts"])

    def test_missing_design_and_acceptance_sources_stop_before_discovery(self):
        from contextlib import redirect_stderr
        from io import StringIO

        design = self.all["designs"]["D5"]
        direct, receipt = "test_m7_deform_cloth", "test_m7_motion_lint"
        self.assertIn(direct, design["direct"])
        self.assertIn(receipt, design["receipts"]["S31"]["modules"])
        is_file = Path.is_file
        for name in (direct, receipt):
            missing = check.TOOLS / (name + ".py")
            with self.subTest(name=name), patch.object(Path, "is_file", lambda p: p != missing and is_file(p)), \
                    patch.object(check, "run_tests") as run, redirect_stderr(StringIO()) as err:
                with self.assertRaises(SystemExit) as failure:
                    focus.main(["--design", "D5", "--run", "--jobs", "2"])
                self.assertEqual(failure.exception.code, 2)
                self.assertIn("missing test modules: " + name, err.getvalue())
                run.assert_not_called()

    def test_exact_suites_accept_only_registered_names_and_do_not_load_the_work_graph(self):
        with patch.object(focus.work, "WorkIndex", side_effect=AssertionError("unexpected plan load")):
            choice = focus.select(suites=("needs", "test_m7_needs.py", "needs.py", "test_m7"))
            self.assertEqual(choice["modules"], ["test_m7", "test_m7_needs"])
            self.assertEqual(choice["modules"], choice["explicit"])
            self.assertFalse(choice["designs"])
            for name in ("needs*", "test_m7.py.py", "foo.needs", "../test_m7_needs.py", "no_such"):
                with self.subTest(name=name), self.assertRaisesRegex(ValueError, "Unknown M7 suite"):
                    focus.select(suites=("needs", name))
        self.assertIn("test_m7_focus", focus.select(["NV5"], suites=["focus"])["modules"])

    def test_executes_exact_suites_from_another_directory(self):
        cmd = [sys.executable, "-ISB", str(Path(focus.__file__).resolve()), "--suite", "animation_quality"]
        module = "test_m7_animation_quality"
        if __package__:
            module = f"{__package__}.{module}"
        expected = unittest.TestLoader().loadTestsFromName(module).countTestCases()
        self.assertGreaterEqual(expected, 6)
        with tempfile.TemporaryDirectory() as tmp:
            for jobs in ("1", "2"):
                result = subprocess.run([*cmd, "--suite", "test_m7_animation_quality.py", "--run",
                                         "--jobs", jobs], cwd=tmp, capture_output=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(b"1 selected suite\n", result.stdout)
                self.assertIn(b"Selected suites passed", result.stdout)
                self.assertIn(f"Ran {expected} tests".encode(), result.stderr)
            bad = subprocess.run([*cmd, "--suite", "unknown", "--run"], cwd=tmp, capture_output=True)
            self.assertEqual((bad.returncode, bad.stdout), (2, b""))
            self.assertIn(b"Unknown M7 suite", bad.stderr)

    def test_cli_from_other_directory(self):
        cmd = [sys.executable, "-ISB", str(Path(focus.__file__).resolve())]
        with tempfile.TemporaryDirectory() as tmp:
            result = subprocess.run([*cmd, "--design", "D3", "D3", "--json"],
                                    cwd=tmp, capture_output=True, check=True)
            selection = json.loads(result.stdout)
            self.assertEqual(set(selection["designs"]), {"D3", "D7"})
            self.assertEqual(result.stderr, b"")
            for bad in ([], ["SC1", "SC3.no", "--run"], ["--design", "D45", "--json"],
                        ["--tools", "--jobs", "3"], ["SC1", "--run", "--json"]):
                result = subprocess.run([*cmd, *bad], cwd=tmp, capture_output=True)
                self.assertEqual((result.returncode, result.stdout), (2, b""))
                self.assertNotIn(b"Traceback", result.stderr)


if __name__ == "__main__":
    unittest.main()
