"""Exercise the Ward Order link without running edited files."""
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
    from . import m7_needs as needs, m7_ward as ward
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_needs as needs
    import m7_ward as ward


class WardProject(unittest.TestCase):
    def setUp(self):
        home = tempfile.TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.base = Path(home.name)
        self.sim, self.stage = [ward.api.starter(n) for n in ward.MODULES]

    def pair(self, sim, stage, analyzer=None):
        for name, text in zip(ward.MODULES, (sim, stage)):
            (self.base / (name+".luau")).write_text(text, encoding="utf-8")
        with patch.object(ward.project, "launch", side_effect=AssertionError):
            return ward.check(self.base, analyzer=analyzer)

    def test_preview(self):
        report = self.pair(self.sim, self.stage)
        self.assertEqual((report["ok"], report["analyzed"]), (True, False))
        self.assertEqual(report["project"]["role"], "ward_guard")
        self.assertEqual(report["grants"]["ward_order"]["namespace_mask"], "0x08008045")
        self.assertEqual(report["grants"]["ward_panel"]["namespace_mask"], "0x00000021")
        self.assertEqual(int(report["grants"]["ward_panel"]["stage_event_mask"], 16), 0)
        self.assertFalse(ward.check(self.base / "missing")["ok"])

    def test_signed_changes_and_renamed_local(self):
        for value in (-2147483648, -7, 2, 2147483647):
            order = self.sim.replace("ward_answered", "echo_answer").replace(" 1)", f" {value})")
            order = order.replace("local guard", "local other").replace("not guard", "not other")
            order = order.replace("(guard", "(other")
            panel = self.stage.replace("ward_answered", "echo_answer").replace(" = 1}", f" = {value}"+"}")
            result = self.pair(order, panel, os.environ.get("LUAU_ANALYZER"))
            self.assertTrue(result["ok"], result)
            self.assertEqual((result["project"]["answer"], result["project"]["value"]),
                             ("echo_answer", value))
            self.assertEqual(result["analyzed"], bool(os.environ.get("LUAU_ANALYZER")))

    def test_unused_beat_parameter_preserves_the_rule(self):
        for arg in ("_ev: Beat", "_", "ev"):
            order = self.sim.replace("function()", f"function({arg})")
            result = self.pair(order, self.stage, os.environ.get("LUAU_ANALYZER"))
            self.assertTrue(result["ok"], result)
        for bad in (order.replace("Actor.is_alive(guard)", "Actor.is_alive(ev)"),
                    order.replace("function(ev)", "function(World)")):
            self.assertFalse(self.pair(bad, self.stage)["ok"])

    def test_literal_key_limits_and_answer_domain(self):
        for key, valid in (("x", True), ("A_7"*32, True), ("A"*97, False),
                           ("ward_lit", False), ("", False), ("bad-key", False)):
            with self.subTest(key=key):
                report = self.pair(self.sim.replace("ward_answered", key),
                                   self.stage.replace("ward_answered", key))
                self.assertEqual(report["ok"], valid, report)
                self.assertEqual("grants" in report, valid)
        for value in ("-2147483649", "2147483648", "-0", "0.5", "1e999", "0 / 0"):
            with self.subTest(value=value):
                report = self.pair(self.sim.replace('", 1)', '", '+value+')'),
                                   self.stage.replace("equals = 1", "equals = "+value))
                self.assertFalse(report["ok"])
                self.assertNotIn("grants", report)

    def test_crossed_key_and_value_both_diagnosed_before_analyzer(self):
        panel = self.stage.replace("ward_answered", "later").replace(" = 1}", " = -1}")
        with patch.object(ward.edit, "analyze", side_effect=AssertionError):
            report = self.pair(self.sim, panel, "unused")
        self.assertFalse(report["ok"] or report["analyzed"])
        self.assertNotIn("grants", report)
        key, value = report["diagnostics"]
        self.assertEqual((key["symbol"], key["actual"], key["expected"]), ("answer", "later", "ward_answered"))
        self.assertEqual((value["symbol"], value["actual"], value["expected"]), ("value", -1, 1))
        for item in (key, value):
            self.assertEqual(item["line"], 4)
            self.assertEqual(item["declaration"]["line"], 12)
            self.assertIn("Use", item["repair"])

    def test_repair_a_write_only_change_at_all_three_consumers(self):
        order = self.sim.replace('"ward_answered", 1', '"echo_answer", -7')
        with patch.object(ward.edit, "analyze", side_effect=AssertionError):
            report = self.pair(order, self.stage, "unused")
        self.assertFalse(report["ok"] or report["analyzed"])
        self.assertNotIn("grants", report)
        edits = report["diagnostics"]
        self.assertEqual([(d["consumer"], d["symbol"], d["line"]) for d in edits],
                         [("predicate", "answer", 5), ("panel", "answer", 4), ("panel", "value", 4)])
        sources = {name: (self.base / (name+".luau")).read_text() for name in ward.MODULES}
        # Follow the JSON positions on both sides. Replace right-to-left so
        # two stale references on the same line retain their original offsets.
        for issue in reversed(edits):
            name = Path(issue["file"]).stem
            lines = sources[name].splitlines(keepends=True)
            line, start = issue["line"] - 1, issue["column"] - 1
            old, new = json.dumps(issue["actual"]), json.dumps(issue["expected"])
            self.assertEqual(issue["repair"], "Use " + new + " here.")
            self.assertTrue(lines[line].startswith(old, start))
            target = issue["declaration"]
            self.assertEqual(Path(target["file"]), self.base / "ward_order.luau")
            self.assertTrue(order.splitlines()[target["line"] - 1].startswith(new, target["column"] - 1))
            lines[line] = lines[line][:start] + new + lines[line][start+len(old):]
            sources[name] = "".join(lines)
        repaired = self.pair(sources["ward_order"], sources["ward_panel"], os.environ.get("LUAU_ANALYZER"))
        self.assertTrue(repaired["ok"], repaired)
        self.assertEqual((repaired["project"]["answer"], repaired["project"]["value"]), ("echo_answer", -7))

    def test_gate_and_atomic_repairs_preserve_the_selected_key(self):
        for before, after, hint in (
            (">= 1", "<= 1", 'World.flag("ward_lit") >= 1 and World.flag("echo_answer") == 0'),
            (" and ", " or ", 'World.flag("ward_lit") >= 1 and World.flag("echo_answer") == 0'),
            (":atomic()", "", ":atomic() between :where(...) and :run(...)"),
            ('"echo_answer", 1', '"echo_answer", 0', "nonzero signed integer"),
        ):
            with self.subTest(before=before):
                order = self.sim.replace("ward_answered", "echo_answer").replace(before, after)
                issue, = self.pair(order, self.stage)["diagnostics"]
                self.assertIn(hint, issue["message"])
                self.assertEqual(Path(issue["file"]), self.base / "ward_order.luau")
                self.assertGreater(issue["line"], 2)

    def test_an_in_place_edit_cannot_become_the_reference(self):
        altered = ward.api.STARTERS["ward_order"]._replace(source=self.base / "ward_order.luau")
        with patch.dict(ward.api.STARTERS, ward_order=altered):
            for before, after in ((">= 1", "<= 1"), (" and ", " or "), ("== 0", "== 1")):
                report = self.pair(self.sim.replace(before, after), self.stage, os.environ.get("LUAU_ANALYZER"))
                self.assertFalse(report["ok"] or report["analyzed"])
                self.assertNotIn("grants", report)
                self.assertIn("Restore the published", report["diagnostics"][0]["message"])

    def test_replay_rechecks_both_published_sources_at_assembly(self):
        for name, source in zip(ward.MODULES, (self.sim, self.stage)):
            with self.subTest(name=name), patch.object(ward.api, "starter", return_value=source+"-- edited\n"), \
                    patch.object(ward.project, "launch", side_effect=AssertionError):
                with self.assertRaisesRegex(ValueError, "Restore the published"):
                    ward._host(name, self.base, None, None, "-- <author>", "")

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_type_failure_in_either_module_withholds_the_link_and_grants(self):
        for index, target in enumerate(ward.MODULES):
            sources = [self.sim, self.stage]
            sources[index] = sources[index].replace(" 1)" if index == 0 else " 1}",
                                                   " 1 :: string)" if index == 0 else " 1 :: string}")
            report = self.pair(*sources, analyzer=os.environ["LUAU_ANALYZER"])
            self.assertFalse(report["ok"] or report["analyzed"])
            self.assertNotIn("grants", report)
            self.assertNotIn("project", report)
            issue = report["diagnostics"][0]
            self.assertEqual((Path(issue["file"]).stem, issue["line"]), (target, (12, 4)[index]))
            self.assertIn("TypeError", issue["message"])

    def test_reject_crossed_authority_and_different_lesson(self):
        for before, after in [('>= 1', '<= 1'), ('>= 1', '> 1'), ('== 0', '~= 0'),
                              (' and ', ' or '), ('"ward_guard"', '"guard"'),
                              ('"overhead"', '"another"'), ('ward_lit', 'ward_answered'),
                              (':atomic()', ''), ('"ward_answered", 1', '"ward_answered", 0'),
                              ('"ward_answered", 1', '"ward_answered", 2147483648'),
                              ('"ward_answered", 1', '"ward_answered", true'),
                              ('"ward_answered", 1', '"other", 1'),
                              ('if not guard', 'if guard'), (' then return end', ' then end')]:
            self.assertIn(before, self.sim)
            result = self.pair(self.sim.replace(before, after, 1), self.stage)
            self.assertFalse(result["ok"], (before, after, result))
        for before, after in [('ward_reply', 'wrong'), ('equals = 1', 'equals = true'),
                              ('equals = 1', 'equals = 1, extra = 3'),
                              ('equals = 1', 'equals = 1, equals = 1'),
                              ('equals = 1', 'equals = (1+0)'),
                              ('visible_when', 'visible'), ('--@stage', '--@sim')]:
            report = self.pair(self.sim, self.stage.replace(before, after))
            self.assertFalse(report["ok"], (before, report))

    def test_exact_signed_projection(self):
        lines = ["ward-answer\t%d\t%d" % (30*i, -2 if i == 3 else int(i >= 14))
                 for i in range(1,16)] + ["pilot ward_order\t10\t7\t1"]
        self.assertIn("{90,-2}", ward._projection(lines))
        for bad in (lines[:-1], lines[:1]+lines, lines[1:], lines[::-1]):
            self.assertRaises(ValueError, ward._projection, bad)
        for i, text in ((0,"ward-answer\t30\t+0"), (2, "ward-answer\t90\t0"),
                        (12, "ward-answer\t390\t1"), (14,"ward-answer\t450\t0")):
            self.assertRaises(ValueError, ward._projection, lines[:i]+[text]+lines[i+1:])

    def test_trusted_lesson(self):
        self.assertEqual(ward.run(analyzer=os.environ.get("LUAU_ANALYZER")), ward.TRACE)
        with patch.object(ward, "_host", return_value=[]) as host:
            self.assertRaises(ValueError, ward.run)
            self.assertEqual(host.call_count, 1)

    def test_replay_refuses_partial_or_ambiguous_host_output(self):
        acknowledgement = f"OK pilot {self.base / 'ward_order.luau'}\n"
        for code, out, err in ((1, acknowledgement, ""), (0, acknowledgement, "warning"),
                               (0, "", ""), (0, "OK pilot other.luau\n", "")):
            process = subprocess.CompletedProcess([], code, out, err)
            with self.subTest(code=code, out=out, err=err), patch.object(ward.project, "launch", return_value=process):
                with self.assertRaises(ValueError):
                    ward._host("ward_order", self.base, None, None, "-- <ward-release>", ward._EMIT)
        with patch.object(ward, "_projection", return_value="{420,1}"), \
                patch.object(ward, "_host", side_effect=[[], ["pilot ward_panel\t1", "ward-first\t390"]]):
            self.assertRaisesRegex(ValueError, "wrong released panel", ward.run)

    def test_cli_failed_link_has_actionable_text_and_machine_output(self):
        self.pair(self.sim.replace('"ward_answered", 1', '"echo_answer", -7'), self.stage)
        output, error = StringIO(), StringIO()
        with redirect_stdout(output), redirect_stderr(error):
            self.assertEqual(ward.main(["--check", str(self.base), "--json"]), 1)
            self.assertEqual(error.getvalue(), "")
            report = json.loads(output.getvalue())
            self.assertNotIn("grants", report)
            self.assertEqual(len(report["diagnostics"]), 3)
            self.assertEqual(ward.main(["--check", str(self.base)]), 1)
        for issue in report["diagnostics"]:
            self.assertIn("{file}:{line}:{column}".format(**issue), error.getvalue())
            self.assertIn("Written at {file}:{line}:{column}".format(**issue["declaration"]), error.getvalue())
            self.assertIn(issue["repair"], error.getvalue())

    def test_cli(self):
        for options in (("--check","a","--check","b"), ("--json",), ("--analyzer","a","--analyzer","b")):
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit) as bad:
                ward.main(options)
            self.assertEqual(bad.exception.code, 2)

    def test_cold_tmpdir_replay_emits_zero_build_stderr(self):
        with tempfile.TemporaryDirectory(prefix="sapphire-cold-ward-") as cold_tmp:
            env = dict(os.environ, TMPDIR=cold_tmp)
            env.pop("SAPPHIRE_LUAU_VERBOSE", None)
            run = subprocess.run(
                [sys.executable, "-ISB", ward.__file__],
                env=env, capture_output=True, text=True, timeout=180,
            )
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(run.stderr, "")
        self.assertEqual(run.stdout, ward.TRACE)

    def test_parser_binary_defaults_quiet_even_on_tty(self):
        with patch.dict(os.environ, {}, clear=False), \
                patch.object(needs.luau_check, "build_helper", return_value=Path("/bin/true")) as bh:
            os.environ.pop("SAPPHIRE_LUAU_VERBOSE", None)
            needs.parser_binary()
            self.assertIs(bh.call_args.kwargs["quiet"], True)
            os.environ["SAPPHIRE_LUAU_VERBOSE"] = "1"
            needs.parser_binary()
            self.assertIs(bh.call_args.kwargs["quiet"], False)


if __name__ == "__main__":
    unittest.main()
