"""Silent strict groups and the isolated diagnostic path for trusted runtime edits."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api as api, m7_edit as edit, m7_needs as needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api as api
    import m7_edit as edit
    import m7_needs as needs


def response(code=0, err="", out=""):
    return subprocess.CompletedProcess([], code, out, err)


def controls(names):
    return "".join(f"./{name}(2,40): TypeError: Property x of table '{{ read x: number }}' is read-only\n"
                   for name in reversed(names))


def snapshot(name):
    return edit.StrictEdit(api.starter(name).split("\n", 2)[2].rstrip("\n"),
                           api.RUNTIME_STARTERS[name].wrapper, Path("user é.luau"), api.author_template(name))


class GroupProbe(unittest.TestCase):
    def test_distinct_isolated_modules_with_original_guards_and_per_argument_controls(self):
        edits = [snapshot(name) for name in ("atomic", "stage", "atomic")]
        directories = []

        def run(args, *, cwd, capture_output, encoding, timeout):
            self.assertEqual(args[:3], [Path(sys.executable).absolute(), "--mode=strict", "--solver=new"])
            names = args[3:]
            self.assertEqual(len(set(names)), len(edits))
            self.assertEqual(sorted(names), sorted(p.name for p in Path(cwd).iterdir()))
            self.assertTrue(all(Path(name).name == name and name != str(edits[0].path) for name in names))
            self.assertTrue(capture_output and encoding == "utf-8" and timeout == 5)
            texts = [Path(cwd, name).read_text(encoding="utf-8") for name in names]
            directories.append(Path(cwd))
            if len(directories) == 1:
                self.assertEqual(texts, [edit.CONTROL] * len(edits))
                return response(1, controls(names))
            for text, item in zip(texts, edits):
                self.assertTrue(text.startswith(edit.STRICT + edit.PILOT_GUARD))
                self.assertEqual(text.replace(edit.PILOT_GUARD, "", 1),
                                 item.template[0] + item.body + item.template[1])
            return response()

        with patch.object(subprocess, "run", side_effect=run):
            self.assertEqual(edit.clean_indices(edits, sys.executable), {0, 1, 2})
        self.assertEqual(len(directories), 2)
        self.assertEqual(directories[0], directories[1])
        self.assertFalse(directories[0].exists())

    def test_ambiguous_results_require_individual_checks(self):
        edits = [snapshot("sim"), snapshot("stage")]
        valid = controls(["edit0.luau", "edit1.luau"])
        for probe in (response(), response(1, valid, "extra"), response(2, valid),
                      response(1, valid.replace("edit0", "edit1")), response(1, valid.splitlines()[0]),
                      response(1, valid.replace("edit1", "other")), response(1, valid.replace("2,40", "2,41")),
                      response(1, valid + "warning\n"), OSError("unavailable")):
            with self.subTest(probe=probe), patch.object(edit, "_invoke", side_effect=[probe]) as run:
                self.assertFalse(edit.clean_indices(edits, sys.executable))
                run.assert_called_once()
        for result in (response(1), response(2), response(-1), response(0, "warning"), response(0, out="extra"),
                       subprocess.TimeoutExpired("tool", 5)):
            with self.subTest(result=result), patch.object(edit, "_invoke", side_effect=[response(1, valid), result]):
                self.assertFalse(edit.clean_indices(edits, sys.executable))
        with patch.object(edit, "_invoke") as run:
            for size in (0, 1, edit.GROUP_LIMIT + 1):
                self.assertFalse(edit.clean_indices([edits[0]] * size, sys.executable))
            run.assert_not_called()

    def test_reported_positions_only_select_one_retry_and_never_prove_success(self):
        edits = [snapshot(name) for name in ("stage", "sim", "stage", "atomic")]
        names = [f"edit{i}.luau" for i in range(4)]
        probe = response(1, controls(names))
        warning = response(0, "./edit1.luau(12,3): LocalUnused: unused\n")
        for retry, clean in ((response(), {0, 2, 3}), (warning, set()), (response(2), set()),
                             (subprocess.TimeoutExpired("tool", 5), set())):
            with patch.object(edit, "_invoke", side_effect=[probe, warning, retry]) as run:
                self.assertEqual(edit.clean_indices(edits, sys.executable), clean)
                self.assertEqual(run.call_count, 3)
                self.assertEqual(run.call_args.args[2], ["edit0.luau", "edit2.luau", "edit3.luau"])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_adjacent_modules_cannot_supply_imports_or_globals(self):
        analyzer = os.environ["LUAU_ANALYZER"]
        sim, stage = snapshot("sim"), snapshot("stage")
        for addition in ('local _peer = require("./edit1")', "local _module = Stage.ui",
                         "local _clock = os.time()", "local _draw = math.random(3)"):
            edited = sim._replace(body=sim.body + "\n" + addition)
            with self.subTest(code=addition):
                self.assertNotIn(0, edit.clean_indices([edited, stage, sim], analyzer))
                with self.assertRaisesRegex(ValueError, "TypeError"):
                    edit.analyze(edited.body, edited.wrapper, edited.path, analyzer, edited.template)


class StrictBatch(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as exc:
            raise unittest.SkipTest(str(exc))

    def test_group_limit_fresh_probes_and_singleton_tail(self):
        jobs = [("sim", Path("same.luau"))] * (2 * edit.GROUP_LIMIT + 1)
        sizes = []

        def invoke(executable, work, names, timeout):
            sizes.append(len(names))
            if Path(work, names[0]).read_text(encoding="utf-8") == edit.CONTROL:
                return response(1, controls(names))
            return response()

        with patch.object(edit, "read_source", return_value=api.starter("sim")) as read, \
                patch.object(edit, "_invoke", side_effect=invoke):
            self.assertTrue(needs.batch(jobs, sys.executable)["ok"])
            self.assertTrue(needs.batch(jobs[:2], sys.executable)["ok"])
            self.assertEqual(read.call_count, len(jobs) + 2)
        self.assertEqual(sizes, [edit.GROUP_LIMIT] * 4 + [1, 1, 2, 2])

    def test_replay_reuses_snapshots_and_never_releases_failed_grants(self):
        jobs = [("sim", Path("same é.luau"))] * 3
        sources = [api.starter("sim"), api.starter("sim").replace("ev.health", "ev.heath"), api.starter("sim")]
        with patch.object(edit, "read_source", side_effect=sources) as read, \
                patch.object(edit, "_invoke", side_effect=subprocess.TimeoutExpired("tool", 5)), \
                patch.object(edit, "analyze", side_effect=[None, ValueError("same é.luau:5:34: typo\ncontinued"),
                                                         None]) as single:
            result = needs.batch(jobs, sys.executable)
        self.assertEqual(read.call_count, 3)
        self.assertEqual([call.args[0] for call in single.call_args_list],
                         [text.split("\n", 2)[2].rstrip("\n") for text in sources])
        self.assertFalse(result["ok"])
        first, bad, last = result["results"]
        self.assertEqual(first, last)
        self.assertTrue(first["ok"])
        self.assertEqual(bad["phase"], "strict")
        self.assertFalse({"sites", "namespace_mask", "contexts", "grants"} & bad.keys())
        self.assertEqual(bad["diagnostics"], [dict(source=str(jobs[1][1]), line=5, column=34,
                                                   message="typo\ncontinued")])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_real_solver_all_starters_warnings_and_late_failure_match_individual_reports(self):
        analyzer = os.environ["LUAU_ANALYZER"]
        with tempfile.TemporaryDirectory() as tmp:
            jobs = []
            for name in api.RUNTIME_STARTERS:
                path = Path(tmp, f"{name} é.luau")
                path.write_text(api.starter(name), encoding="utf-8")
                jobs.append((name, path))
            # A sibling config must never participate in strict analysis.
            Path(tmp, ".luaurc").write_text("invalid config", encoding="utf-8")
            with patch.object(edit, "analyze", wraps=edit.analyze) as single:
                actual = needs.batch(jobs, analyzer)
                self.assertTrue(actual["ok"], actual)
                if len(jobs) % edit.GROUP_LIMIT == 1:
                    single.assert_called_once()
                    self.assertEqual(single.call_args.args[2], jobs[-1][1])
                else:
                    single.assert_not_called()
            session = needs.EditSession()
            expected = [needs.check_example(*job, analyzer, session=session) for job in jobs]
            self.assertEqual(actual["results"], expected)
            for text in (api.starter("sim") + "local unused = 3\n",
                         api.starter("sim").replace("ev.health", "ev.heath")):
                path = Path(tmp, "changed é.luau")
                path.write_text(text, encoding="utf-8")
                mixed = [("sim", path), ("stage", dict(jobs)["stage"]), ("sim", path)]
                expected = [needs.check_example(*job, analyzer, session=session) for job in mixed]
                self.assertEqual(expected[-1]["phase"], "strict")
                self.assertEqual(needs.batch(mixed, analyzer), dict(ok=False, results=expected))


if __name__ == "__main__":
    unittest.main()
