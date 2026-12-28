"""Read-only Signal Watch edits, including linkage across all four snapshots."""
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api, m7_edit, m7_needs, m7_project, m7_signal as demo
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_edit
    import m7_needs
    import m7_project
    import m7_signal as demo


class SignalArguments(unittest.TestCase):
    def test_repeated_paths_fail_before_checking_files(self):
        for flag, args in (
            ("--check", ["--check", "missing", "--check", str(m7_api.PILOT)]),
            ("--analyzer", ["--check", str(m7_api.PILOT), "--analyzer", "missing", "--analyzer=unused"]),
        ):
            with self.subTest(flag=flag), patch.object(demo, "check") as check, redirect_stderr(io.StringIO()) as err:
                with self.assertRaises(SystemExit) as failure:
                    demo.main(args)
                self.assertEqual(failure.exception.code, 2)
                self.assertIn(f"exactly one {flag}", err.getvalue())
                check.assert_not_called()


class SignalEdit(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Project preflight needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error))
        parser = patch.object(m7_needs, "parser_binary", return_value=m7_needs.parser_binary())
        parser.start()
        cls.addClassCleanup(parser.stop)

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.files = {name: self.root / (name + ".luau") for name in demo.MODULES}
        self.write()
        launch = patch.object(m7_project, "launch", side_effect=AssertionError("never execute edits"))
        launch.start()
        self.addCleanup(launch.stop)

    def write(self, **changes):
        for name, path in self.files.items():
            body = m7_api.starter(name)
            for before, after in changes.get(name, ()):
                self.assertIn(before, body)
                body = body.replace(before, after, 1)
            path.write_text(body, encoding="utf-8")

    def cli(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = demo.main(["--check", str(self.root), *args])
        return code, out.getvalue(), err.getvalue()

    def test_custom_keys_and_counts_without_execution_or_mutation(self):
        self.write(whistle_map=[('"whistle"', '"bell"')], whistle_input=[('"whistle"', '"bell"')],
                   signal_quest=[('"whistle"', '"bell"'), ('"signal_watch"', '"tower"'),
                                 ('"answer"', '"ring"'), ('"watch_progress"', '"chimes"'),
                                 ("count = 2", "count = 0xffffffff")],
                   signal_hud=[('"watch_progress"', '"chimes"'), ('"signal_watch"', '"tower"'),
                               ('"answer"', '"ring"')])
        (self.root / "unrelated.luau").write_bytes(b"not a starter")
        before = {p: p.read_bytes() for p in self.root.iterdir()}
        with patch.object(m7_needs, "parse", wraps=m7_needs.parse) as parse, \
                patch.object(m7_edit, "clean_indices", side_effect=AssertionError), \
                patch.object(m7_edit, "analyze") as strict:
            code, out, err = self.cli("--json")
        self.assertEqual((code, err, parse.call_count), (0, "", 4))
        strict.assert_not_called()
        result = json.loads(out)
        self.assertTrue(result["ok"])
        self.assertFalse(result["analyzed"])
        self.assertEqual(result["diagnostics"], [])
        self.assertEqual(result["project"], dict(action="bell", quest="tower", objective="ring", hud="chimes",
                                                 count=4294967295))
        self.assertEqual(set(result["grants"]), set(demo.STAGE))
        for name, mask in demo.STAGE.items():
            self.assertEqual(int(result["grants"][name]["namespace_mask"], 16), mask)
            self.assertEqual(int(result["grants"][name]["stage_event_mask"], 16), 0)
        self.assertEqual(before, {p: p.read_bytes() for p in self.root.iterdir()})

    def test_all_five_links_use_the_actual_utf8_sites_and_definitions(self):
        gap = "--[[鐘]] "
        shift = len(gap.encode())
        self.write(whistle_map=[('"whistle"', gap + '"ring"')],
                   whistle_input=[('"whistle"', gap + '"blow"')],
                   signal_quest=[('"signal_watch"', gap + '"tower"'), ('"answer"', '"listen"'),
                                 ('"whistle"', gap + '"shout"'), ('"watch_progress"', '"chimes"')],
                   signal_hud=[('"answer"', gap + '"hear"')])
        for path in self.files.values():
            path.write_bytes(path.read_bytes().replace(b"\n", b"\r\n"))
        with patch.object(m7_edit, "clean_indices", side_effect=AssertionError), \
                patch.object(m7_edit, "analyze") as strict:
            code, out, err = self.cli("--json", "--analyzer", "unused")
        strict.assert_not_called()
        self.assertEqual((code, err), (1, ""))
        result = json.loads(out)
        self.assertFalse(result["ok"])
        self.assertNotIn("grants", result)
        self.assertNotIn("project", result)
        self.assertEqual(len(result["diagnostics"]), 5)
        code, out, err = self.cli()
        self.assertEqual((code, out), (1, ""))
        for entry, (symbol, actual, expected, source, line, col, owner, row, byte) in zip(result["diagnostics"], (
            ("action", "blow", "ring", "whistle_input", 3, 25 + shift, "whistle_map", 3, 31 + shift),
            ("action", "shout", "ring", "signal_quest", 7, 49 + shift, "whistle_map", 3, 31 + shift),
            ("hud", "watch_progress", "chimes", "signal_hud", 3, 25, "signal_quest", 11, 17),
            ("quest", "signal_watch", "tower", "signal_hud", 4, 13, "signal_quest", 4, 11 + shift),
            ("objective", "hear", "listen", "signal_hud", 5, 17 + shift, "signal_quest", 7, 16),
        )):
            self.assertEqual((entry["symbol"], entry["actual"], entry["expected"]), (symbol, actual, expected))
            self.assertEqual((entry["file"], entry["line"], entry["column"]), (str(self.files[source]), line, col))
            self.assertEqual(entry["declaration"], dict(file=str(self.files[owner]), line=row, column=byte))
            self.assertIn(f'"{expected}"', entry["repair"])
            self.assertIn(f"{self.files[source]}:{line}:{col}:", err)
            self.assertIn(f"{self.files[owner]}:{row}:{byte}", err)
            self.assertIn(entry["repair"], err)

    def test_keeps_literal_shapes_and_fixed_route(self):
        for name, old, new, reason in (
            ("whistle_map", '"whistle"', '""', "literal action"),
            ("whistle_map", '"whistle"', '"' + "x" * 97 + '"', "literal action"),
            ("whistle_map", '"play"', '"menu"', "context"),
            ("whistle_input", '"project_action"', '"send_coop_action"', "op"),
            ("signal_quest", '"whistle"', '"whist" .. "le"', "literal action"),
            ("signal_quest", '"answer"', 'require("elsewhere")', "literal objective"),
            ("signal_quest", "count = 2", "count = 1, count = 2", "duplicate"),
            ("signal_quest", "repeatable = true", "repeatable = false", "repeatable"),
            ("signal_quest", "{240, 18}", "{[1]=240, [2]=18}", "size"),
            ("signal_quest", '"accent_crimson"', '"other"', "theme_token"),
            ("signal_hud", '"watch_progress"', '"watch-progress"', "literal hud"),
            ("signal_hud", "})", "})\nStage.ui.show()", "expected only"),
            ("signal_hud", "--@stage", "--@cook", "expected --@stage"),
        ):
            with self.subTest(edit=new):
                self.write(**{name: [(old, new)]})
                result = demo.check(self.root)
                self.assertFalse(result["ok"])
                diagnostic, = result["diagnostics"]
                self.assertEqual(diagnostic["file"], str(self.files[name]))
                self.assertIn(reason, diagnostic["message"])

    def test_first_unexpected_call_has_its_own_location(self):
        hud = m7_api.starter("signal_hud").split("\n", 2)[2]
        for name, old, new, line in (
            ("signal_hud", hud, hud + "  " + hud, 7),
            ("signal_quest", "Stage.define.ui", "  Stage.ui.show()\nStage.define.ui", 11),
        ):
            with self.subTest(name=name):
                self.write(**{name: [(old, new)]})
                diagnostic, = demo.check(self.root)["diagnostics"]
                self.assertEqual((diagnostic["file"], diagnostic["line"], diagnostic["column"]),
                                 (str(self.files[name]), line, 3))

    def test_invalid_containers_describe_fields_and_cardinality(self):
        entry = '{key = "answer", count = 2, on_action = "whistle"},'
        for replacement, reason in (
            ("", "Define.quest.objectives requires a list with exactly one item"),
            (entry * 2, "Define.quest.objectives requires a list with exactly one item"),
            ("false,", "Define.quest.objectives[1] requires a record with fields count, key, on_action"),
        ):
            with self.subTest(replacement=replacement):
                self.write(signal_quest=[(entry, replacement)])
                code, out, err = self.cli("--json")
                self.assertEqual((code, err), (1, ""))
                diagnostic, = json.loads(out)["diagnostics"]
                self.assertEqual(diagnostic["message"], reason)

    def test_only_declarations_can_install_the_project(self):
        for name, before, line in (("signal_hud", "Stage.ui.bind_objective", 3),
                                   ("signal_quest", "Stage.define.ui", 11)):
            with self.subTest(name=name):
                self.write(**{name: [(before, "  do return end\n" + before)]})
                code, out, err = self.cli("--json")
                self.assertEqual((code, err), (1, ""))
                result = json.loads(out)
                self.assertFalse(result["ok"])
                self.assertNotIn("grants", result)
                self.assertNotIn("project", result)
                diagnostic, = result["diagnostics"]
                self.assertEqual((diagnostic["file"], diagnostic["line"], diagnostic["column"]),
                                 (str(self.files[name]), line, 3))
                self.assertIn("direct project declarations", diagnostic["message"])

    def test_count_requires_one_direct_u32_literal(self):
        for value in ("0", "-1", "1.5", "4294967296", "1e999", "1 + 1", '"2"', "true", "2 :: number"):
            with self.subTest(value=value):
                self.write(signal_quest=[("count = 2", "count = " + value)])
                diagnostic, = demo.check(self.root)["diagnostics"]
                self.assertEqual((diagnostic["line"], diagnostic["column"]), (7, 34))
                self.assertIn("1..4294967295", diagnostic["message"])
        self.write(signal_quest=[("count = 2", "count = 1")])
        self.assertEqual(demo.check(self.root)["project"]["count"], 1)

    def test_missing_input_and_grant_drift_cannot_report_success(self):
        self.files["signal_hud"].unlink()
        code, out, err = self.cli("--json")
        self.assertEqual((code, err), (1, ""))
        self.assertEqual(json.loads(out)["diagnostics"][0]["file"], str(self.files["signal_hud"]))
        self.write()
        infer = m7_needs.infer
        with patch.object(m7_needs, "infer", side_effect=lambda *args: dict(infer(*args), namespace_mask="0x04")):
            result = demo.check(self.root)
        self.assertFalse(result["ok"])
        self.assertNotIn("grants", result)
        self.assertIn("whistle_input", result["diagnostics"][0]["message"])

    def test_group_fallback_keeps_the_original_snapshot_and_first_failing_path(self):
        path = self.files["whistle_input"]
        original = path.read_text(encoding="utf-8")

        def unconfirmed(edits, analyzer):
            path.write_text(original.replace("whistle", "changed"), encoding="utf-8")
            return {0, 2}

        with patch.object(m7_edit, "clean_indices", side_effect=unconfirmed), \
                patch.object(m7_edit, "analyze", side_effect=ValueError(f"{path}:3:23: strict failure")) as single:
            result = demo.check(self.root, analyzer="unused")
        self.assertFalse(result["ok"] or result["analyzed"])
        self.assertNotIn("grants", result)
        self.assertEqual(result["diagnostics"], [
            dict(file=str(path), line=3, column=23, message="strict failure")])
        self.assertEqual(single.call_count, 1)
        self.assertEqual(single.call_args.args[0], original.split("\n", 2)[2].rstrip("\n"))
        self.assertFalse(demo.check(self.root)["ok"])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_strict_analysis_specializes_all_four_snapshots_simultaneously(self):
        analyzer = os.environ["LUAU_ANALYZER"]
        self.write(whistle_map=[('"whistle"', '"answer"')], whistle_input=[('"whistle"', '"answer"')],
                   signal_quest=[('"whistle"', '"SWAP"'), ('"answer"', '"whistle"'), ('"SWAP"', '"answer"'),
                                 ('"signal_watch"', '"SWAP"'), ('"watch_progress"', '"signal_watch"'),
                                 ('"SWAP"', '"watch_progress"')],
                   signal_hud=[('"answer"', '"whistle"'), ('"signal_watch"', '"SWAP"'),
                               ('"watch_progress"', '"signal_watch"'), ('"SWAP"', '"watch_progress"')])
        with patch.object(m7_edit, "read_body", wraps=m7_edit.read_body) as read, \
                patch.object(m7_api, "author_template", wraps=m7_api.author_template) as template, \
                patch.object(m7_edit, "clean_indices", wraps=m7_edit.clean_indices) as group, \
                patch.object(m7_edit, "analyze", wraps=m7_edit.analyze) as analyze:
            result = demo.check(self.root, analyzer=analyzer)
        self.assertTrue(result["analyzed"], result)
        self.assertEqual((read.call_count, template.call_count, group.call_count), (4, 4, 1))
        self.assertEqual([item.path for item in group.call_args.args[0]], list(self.files.values()))
        analyze.assert_not_called()
        self.write(whistle_map=[('"whistle"', '"play"')], whistle_input=[('"whistle"', '"play"')],
                   signal_quest=[('"whistle"', '"play"')])
        self.assertTrue(demo.check(self.root, analyzer=analyzer)["analyzed"])
        self.write(signal_hud=[("})", "} :: {quest: string, objective: string})")])
        result = demo.check(self.root, analyzer=analyzer)
        self.assertFalse(result["ok"])
        self.assertNotIn("grants", result)
        first = result["diagnostics"][0]
        self.assertEqual((first["file"], first["line"]), (str(self.files["signal_hud"]), 3))
        self.assertIn("TypeError", first["message"])


if __name__ == "__main__":
    unittest.main()
