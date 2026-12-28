"""The first-edit command only invokes the analyzer on an isolated copy."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_api, m7_edit
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api
    import m7_edit


class EditExample(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.source = Path(work.name, "my rule (new).luau")
        self.probe = subprocess.CompletedProcess([], 1, "",
            "./example.luau(2,40): TypeError: Property x of table '{ read x: number }' is read-only\n")

    def cli(self, *args):
        out, err = StringIO(), StringIO()
        with patch.object(sys, "argv", [m7_api.__file__, *args]), redirect_stdout(out), redirect_stderr(err):
            try:
                status = m7_api.main()
            except SystemExit as error:
                status = error.code
        return status, out.getvalue(), err.getvalue()

    def invoke(self, name):
        return self.cli("--check-example", name, "--source", str(self.source), "--analyzer", sys.executable)

    def test_list_and_export_the_same_typed_examples(self):
        expected = {
            "sim": {"sim", "atomic", "witness", "quest", "surge", "beacon", "whistle", "saddle", "ward", "ward_order"},
            "stage": {"stage", "scene", "receipts", "consent", "whistle_input", "signal_hud", "ward_panel"},
            "cook": {"cook", "whistle_map", "signal_quest"},
            "test": {"case"},
        }
        status, text, error = self.cli("--list-starters")
        self.assertEqual((status, error), (0, ""))
        rows = json.loads(self.cli("--list-starters", "--json")[1])
        self.assertEqual(len(rows), sum(map(len, expected.values())))
        self.assertEqual(len(text.splitlines()), len(rows) + 1)
        for mode, names in expected.items():
            selection = json.loads(self.cli("--list-starters", "--mode", mode, "--json")[1])
            self.assertEqual(selection, [row for row in rows if row["mode"] == mode])
            self.assertEqual({row["name"] for row in selection}, names)
        for row in rows:
            name = row["name"]
            with self.subTest(name=name):
                self.assertIn(row["purpose"], text)
                source = m7_api.starter(name)
                self.assertEqual(self.cli("--starter", name), (0, source, ""))
                self.assertEqual(source.splitlines()[:2], ["--!strict", "--@" + row["mode"]])
                self.assertIn(source, (m7_api.m7.D.parent / row["source"]).read_text(encoding="utf-8"))
                if row["mode"] in ("cook", "test"):
                    self.assertNotIn("namespace_mask", row)
                    self.assertNotIn("stage_event_mask", row)
                    expected_call = {"case": "Test.case", "cook": "Define.pack_manifest",
                                     "whistle_map": "Stage.define.input_map", "signal_quest": "Define.quest"}[name]
                    self.assertIn(expected_call, row["members"])
                    continue
                estimate = m7_api.estimate_grants(row["members"], row["mode"])
                self.assertEqual(row["namespace_mask"], estimate["namespace_mask"])
                self.assertEqual(row.get("stage_event_mask"), estimate.get("stage_event_mask"))
        self.assertEqual({row["name"]: row["namespace_mask"] for row in rows if row["name"] in m7_api.RUNTIME_STARTERS}, {
            "sim": "0x08008060", "atomic": "0x08008060", "witness": "0x0800A201",
            "quest": "0x08108000", "surge": "0x0800F0C4", "stage": "0x00000020",
            "scene": "0x00000208", "receipts": "0x00002221", "consent": "0x00000221",
            "signal_hud": "0x00000021",
            "beacon": "0x0C10A001", "whistle": "0x0A008001", "whistle_input": "0x00000002",
            "saddle": "0x09008001", "ward": "0x08008001",
            "ward_order": "0x08008045", "ward_panel": "0x00000021",
        })

    def test_wrong_mode_is_rejected_before_invoking_the_analyzer(self):
        with patch.object(subprocess, "run") as run:
            for name, spec in m7_api.STARTERS.items():
                with self.subTest(name=name):
                    wrong = "sim" if spec.mode == "stage" else "stage"
                    self.source.write_text(f"--!strict\n--@{wrong}\nprint(1)", encoding="utf-8")
                    status, out, err = self.invoke(name)
                    self.assertEqual((status, out), (1, ""))
                    self.assertIn(f"{self.source}:2:1: expected --@{spec.mode}", err)
            run.assert_not_called()

    def test_stale_documents_and_wrapper_fail_without_partial_source_or_traceback(self):
        for name in ("quest", "surge", "scene", "receipts", "cook", "case"):
            source = m7_api.starter(name)
            for blocks in ([], [source, source]):
                with self.subTest(name=name, count=len(blocks)), patch.object(m7_api, "luau_blocks", return_value=blocks):
                    status, out, err = self.cli("--starter", name)
                    self.assertEqual((status, out), (2, ""))
                    self.assertIn("Expected one", err)
                    self.assertNotIn("Traceback", err)
        with patch.object(Path, "read_text", return_value="--!strict\n"), patch.object(subprocess, "run") as run:
            self.assertIn("insertion point for atomic in sim.luau", self.invoke("atomic")[2])
            run.assert_not_called()

    def test_receipt_selection_ignores_unrelated_stage_examples(self):
        receipts = m7_api.starter("receipts")
        self.assertEqual(m7_api.receipt_example([m7_api.starter("stage"), receipts]), receipts)
        with self.assertRaisesRegex(ValueError, "strict D35 receipt listener"):
            m7_api.receipt_example([receipts.replace("--@stage", "--@sim")])

    def test_shared_knell_host_reports_the_real_wrapper_and_the_edited_file(self):
        self.assertEqual(m7_api.author_template("sim"), m7_api.author_template("atomic"))
        self.source.write_text(m7_api.starter("atomic"), encoding="utf-8")
        first = m7_api.author_template("atomic")[0].count("\n") + 2
        report = (f"./example.luau({first},1): TypeError: bad call\n"
                  "./example.luau(3,2): TypeError: bad host\n")
        with patch.object(subprocess, "run", side_effect=[self.probe, subprocess.CompletedProcess([], 1, "", report)]):
            status, out, err = self.invoke("atomic")
        self.assertEqual((status, out), (1, ""))
        self.assertIn(f"{self.source}:3:1: TypeError: bad call", err)
        self.assertIn("pilot wrapper (sim.luau):2:2: TypeError: bad host", err)

    def test_starter_typos_and_incompatible_flags_do_not_emit_scripts(self):
        for flags in (["--starter", "sceen"], ["--check-example", "reciepts"],
                      ["--starter", "quest", "--json"], ["--list-starters", "--source", "script"],
                      ["--list-starters", "--mode", "dev"], ["--list-starters", "--mode", "sim", "--mode", "stage"],
                      ["--list-starters", "--check"], ["--list-starters", "--find", "Combat"]):
            with self.subTest(flags=flags):
                status, out, err = self.cli(*flags)
                self.assertEqual((status, out), (2, ""))
                self.assertIn("error", err)

    def test_strict_analyzer_only_on_private_copy_of_each_edit(self):
        def analyze(args, *, cwd, capture_output, encoding, timeout):
            self.assertEqual(args, [Path(sys.executable).absolute(), "--mode=strict", "--solver=new", "example.luau"])
            self.assertTrue(capture_output and timeout > 0)
            self.assertNotEqual(Path(cwd), self.source.parent)
            generated = Path(cwd, args[-1])
            self.assertEqual(list(Path(cwd).iterdir()), [generated])
            text = generated.read_text(encoding=encoding)
            if text == m7_edit.CONTROL:
                return self.probe
            guard = text.splitlines()[1]
            self.assertIn('local require: "imports disabled"', guard)
            self.assertIn("local os: nil = nil", guard)
            self.assertIn("local math: PilotMath = math", guard)
            for key in ("abs", "min", "floor", "lerp", "pi", "tau"):
                self.assertIn(f"read {key}: typeof(math.{key})", guard)
            for key in ("random", "randomseed", "noise"):
                self.assertNotIn(f"math.{key}", guard)
            self.assertEqual(text.replace(guard + "\n", ""), m7_api.assemble(name, author=edit))
            return subprocess.CompletedProcess(args, 0, "", "")

        for name in m7_api.STARTERS:
            edit = m7_api.starter(name) + '-- require stays local\ntype Count = number\nassert(type(2) == "number")\n'
            original = edit.replace("\n", "\r\n").encode()
            self.source.write_bytes(original)
            with self.subTest(name=name), patch.object(subprocess, "run", side_effect=analyze) as run:
                status, out, err = self.invoke(name)
                self.assertEqual((status, err), (0, ""))
                self.assertIn("passed strict analysis", out)
                self.assertEqual(run.call_count, 2)
                self.assertFalse(Path(run.call_args.kwargs["cwd"]).exists())
                self.assertEqual(self.source.read_bytes(), original)

    def test_edit_positions_exclude_headers_and_preserve_columns(self):
        edit = m7_api.starter("sim").replace("ev.phase == 1 and ev.health > 0", "ev.heath > 0 and ev.phase == 1")
        self.source.write_text(edit, encoding="utf-8")
        generated = m7_api.assemble("sim", author=edit)
        line = generated.count("\n", 0, generated.index("ev.heath")) + 2  # plus the import guard
        report = (f"./example.luau({line},16): TypeError: Unknown field 'heath'\n"
                  "  inferred as Phase\n"
                  f"./example.luau({line+1},5): SyntaxError: Expected ')' (to close '(' at line {line-1})\n")
        error = subprocess.CompletedProcess([], 1, "", report)
        with patch.object(subprocess, "run", side_effect=[self.probe, error]):
            status, out, err = self.invoke("sim")
        self.assertEqual((status, out), (1, ""))
        self.assertIn(f"{self.source}:5:16: TypeError: Unknown field 'heath'\n  inferred as Phase", err)
        self.assertIn(f"{self.source}:6:5: SyntaxError", err)
        self.assertIn(f"at {self.source}:4", err)
        self.assertNotIn("example.luau", err)
        self.assertIn("The probe checks the diagnostic format and not the version. "
                      "Confirm that this analyzer is Luau 0.740", err)

    def test_native_path_separators_in_probe_and_diagnostics(self):
        self.source.write_text(m7_api.starter("sim"), encoding="utf-8")
        first = m7_api.author_template("sim")[0].count("\n") + 2
        for prefix in ("", "./", ".\\"):
            probe = subprocess.CompletedProcess([], 1, "", self.probe.stderr.replace("./", prefix))
            report = f"{prefix}example.luau({first},13): TypeError: bad call\n"
            with self.subTest(prefix=prefix), patch.object(subprocess, "run", side_effect=[
                    probe, subprocess.CompletedProcess([], 1, "", report)]):
                status, out, err = self.invoke("sim")
                self.assertEqual((status, out), (1, ""))
                self.assertIn(f"{self.source}:3:13: TypeError: bad call", err)
        other = r"..\example.luau(25,5): TypeError: foreign file"
        self.assertEqual(m7_edit.diagnostics(other, self.source, "sim", 21, 32), other)

    def test_lint_references_point_to_the_previous_author_line(self):
        for message, line, previous in [
            ("DuplicateCondition: Condition has already been checked on", 24, 23),
            ("DuplicateFunction: Duplicate function definition: 'f' also defined on", 22, 21),
            ("DuplicateLocal: Variable 'v' already defined on", 22, 21),
            ("TableLiteral: Table field 'at line 12' is a duplicate; previously defined at", 22, 21),
            ("TypeError: Redefinition of type 'T', previously defined at", 23, 22),
        ]:
            with self.subTest(message=message):
                report = f"./example.luau({line},13): {message} line {previous}"
                self.assertEqual(m7_edit.diagnostics(report, self.source, "sim", 21, 32),
                                 f"{self.source}:{line - 18}:13: {message} {self.source}:{previous - 18}")

    def test_echoed_literals_and_types_are_not_line_references(self):
        message = """TypeError: Expected this to be '"tolling"', but got '"at line 12"'
  inferred as { value: "on line 21" }"""
        report = f"./example.luau(27,45): {message}"
        self.assertEqual(m7_edit.diagnostics(report, self.source, "sim", 21, 32), f"{self.source}:9:45: {message}")

    def test_syntax_error_can_have_two_references_and_an_echoed_token(self):
        report = ("./example.luau(33,1): SyntaxError: Expected 'end' (to close 'function' at line 21), "
                  "got \"at line 12\"; did you forget to close 'else' at line 23?")
        self.assertEqual(m7_edit.diagnostics(report, self.source, "sim", 21, 32),
                         f"pilot wrapper (sim.luau):21:1: SyntaxError: Expected 'end' (to close 'function' at {self.source}:3), "
                         f"got \"at line 12\"; did you forget to close 'else' at {self.source}:5?")

    def test_wrapper_locations_and_warnings_do_not_implicate_author_lines(self):
        report = ("./example.luau(2,7): LocalUnused: require\n"
                  "./example.luau(3,1): LocalUnused: prefix\n"
                  "./example.luau(12,1): LocalUnused: suffix\n")
        # The four HUD body lines replace one marker, plus the import guard.
        self.source.write_text(m7_api.starter("stage") + "\n\n", encoding="utf-8")
        warning = subprocess.CompletedProcess([], 0, "", report)
        with patch.object(subprocess, "run", side_effect=[self.probe, warning]):
            status, out, err = self.invoke("stage")
        self.assertEqual((status, out), (1, ""))
        self.assertIn("pilot import guard:1:7", err)
        self.assertIn("pilot wrapper (stage.luau):2:1", err)
        self.assertIn("pilot wrapper (stage.luau):8:1", err)
        self.assertNotIn(str(self.source), err)

    def test_reject_invalid_input_before_any_subprocess(self):
        header = b"--!strict\n--@sim\n"
        with patch.object(subprocess, "run") as run:
            for data in (b"", header, header + b"  \n", header + b"\0", header + b"\xff",
                         header + b"\rprint(1)", header + b" " * m7_edit.LIMIT,
                         b"--!strict \n--@sim\nprint(1)", b"--!strict\n--@stage\nprint(1)",
                         header + b"--@stage\nprint(1)", header + b"--!nocheck\nprint(1)",
                         header + b"type function DoWork() end", header + b"type --[[gap]] function F() end"):
                self.source.write_bytes(data)
                with self.subTest(data=data[:40]):
                    status, out, err = self.invoke("sim")
                    self.assertEqual((status, out), (1, ""))
                    self.assertIn(str(self.source), err)
            self.source = self.source.parent
            self.assertIn("regular source file", self.invoke("sim")[2])
            run.assert_not_called()

    def test_missing_or_silent_analyzer_cannot_pass(self):
        self.source.write_text(m7_api.starter("sim"), encoding="utf-8")
        with patch.object(subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "", "")) as run:
            self.assertIn("read-only diagnostic", self.invoke("sim")[2])
            run.assert_called_once()
        with patch.object(m7_edit.shutil, "which", return_value=None):
            self.assertIn("Cannot find executable", self.invoke("sim")[2])

    def test_nonempty_output_cannot_become_silent_during_diagnostic_mapping(self):
        self.source.write_text(m7_api.starter("sim"), encoding="utf-8")
        for stdout, stderr in (("\n", ""), ("", " \t\n")):
            result = subprocess.CompletedProcess([], 0, stdout, stderr)
            with patch.object(m7_edit, "_invoke", side_effect=[self.probe, result]):
                status, out, err = self.invoke("sim")
                self.assertEqual((status, out), (1, ""))
                self.assertIn("analyzer failed", err)

    def test_nested_property_retries_are_only_hints(self):
        names = [f"edit{i}.luau" for i in range(4)]
        header = "./edit1.luau(52,59): TypeError: Expected this to be"
        long = header + "\n\t'{ y: { z: number } }'\nbut got\n\t'{ y: { z: string } }'; \n"
        short = header + " 'One', but got 'Two'; \n"
        reason = "Expected property `y.z` to be exactly `number`, but got `string`\n"
        warning = "edit0.luau(50,11): LocalUnused: unused\n"
        for message in (long, short):
            self.assertEqual(m7_edit._retry_names(message + reason + warning, names), names[2:])
        bullets = short + "this is because \n\t * " + reason + "\t * " + reason.replace("y.z", "y.x")
        self.assertEqual(m7_edit._retry_names(bullets + warning, names), names[2:])
        for bad in (bullets.replace("y.x", ""), bullets.replace("\t * ", "    ", 1), bullets + "unknown\n"):
            self.assertEqual(m7_edit._retry_names(bad, names), [])
        for bad in (long, short, reason, long + "oops\n", long.replace("but got", "warning") + reason,
                    long + reason + "foreign output\n", long + reason + warning.replace("edit0", "edit5")):
            self.assertEqual(m7_edit._retry_names(bad, names), [])
        template = m7_api.author_template("sim")
        edits = [m7_edit.StrictEdit("print(1)", "sim", self.source, template)] * 4
        probe = self.probe.stderr
        controls = "".join(probe.replace("example.luau", n) for n in names)
        for retry, accepted in (("", {0, 2, 3}), (warning, set()), ("\n", set())):
            with patch.object(m7_edit, "_invoke", side_effect=[
                    subprocess.CompletedProcess([], 1, "", controls),
                    subprocess.CompletedProcess([], 1, "", long + reason),
                    subprocess.CompletedProcess([], 0, "", retry)]) as run:
                self.assertEqual(m7_edit.clean_indices(edits, sys.executable), accepted)
                self.assertEqual(run.call_args.args[2], [names[0], *names[2:]])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_real_nested_denial_and_undo_under_the_same_path(self):
        analyzer = os.environ["LUAU_ANALYZER"]
        good = m7_api.starter("sim").split("\n", 2)[2].rstrip("\n")
        bad = good + "\nlocal function _f(x:{y:{z:string}}):{y:{z:number}} return x end"
        edit = m7_edit.StrictEdit(good, "sim", self.source, m7_api.author_template("sim"))
        for body, expected in ((good, {0, 1, 2}), (bad, {0, 2}), (good, {0, 1, 2})):
            group = [edit, edit._replace(body=body), edit]
            self.assertEqual(m7_edit.clean_indices(group, analyzer), expected)
        with self.assertRaisesRegex(ValueError, "Expected property `y.z`"):
            m7_edit.analyze(bad, edit.wrapper, edit.path, analyzer, edit.template)

    def test_cli_arguments_cannot_route_edits_to_runtime_or_search(self):
        action = ["--check-example", "stage"]
        source = ["--source", str(self.source)]
        analyzer = ["--analyzer", sys.executable]
        for flags in [action + source, action + analyzer, source, source + ["--check"],
                      action + ["--check"], action + ["--find", "Combat"],
                      action + source + analyzer + ["--json"], action + source + analyzer + ["--mode", "stage"]]:
            with self.subTest(flags=flags), patch.object(sys, "argv", ["m7_api.py", *flags]), \
                    redirect_stderr(StringIO()), self.assertRaises(SystemExit) as exit_code:
                m7_api.main()
            self.assertEqual(exit_code.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
