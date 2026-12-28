"""One registry, separate module constraints, no author execution."""
from contextlib import redirect_stderr, redirect_stdout
from hashlib import sha256
from io import StringIO
from itertools import permutations
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_compose as c
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_compose as c


class Composition(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.source = {n: c.m7_api.starter(n) for n in (*c.m7_signal.MODULES, *c.m7_ward.MODULES)}
        self.write()
        block = patch.object(c.m7_project, "launch", side_effect=AssertionError("unexpected execution"))
        block.start()
        self.addCleanup(block.stop)

    def write(self, *edits, crlf=False):
        for name, source in self.source.items():
            for old, new in edits:
                source = source.replace(old, new)
            if crlf:
                source = (source + "\n\n").replace("\n", "\r\n")
            (self.base / (name + ".luau")).write_bytes(source.encode())

    def rejected(self, result):
        self.assertEqual(set(result), {"ok", "analyzed", "diagnostics"})
        self.assertFalse(result["ok"] or result["analyzed"])
        self.assertTrue(result["diagnostics"])
        return result["diagnostics"]

    def apply_and_recheck(self, issues, *, legacy=False):
        # Apply only the advertised bytes to these temporary copies, working
        # backwards so changing a key leaves adjacent value offsets intact.
        changes = [item for row in issues for item in (row, *row.get("related_repairs", ()))]
        paths = {self.base / (name + ".luau") for name in self.source}
        for change in sorted(changes, key=lambda row: (row["line"], row["column"]), reverse=True):
            path = Path(change["file"])
            self.assertIn(path, paths)
            data = path.read_bytes()
            lines = data.splitlines(keepends=True)
            start = sum(map(len, lines[:change["line"] - 1])) + change["column"] - 1
            end = sum(map(len, lines[:change["end_line"] - 1])) + change["end_column"] - 1
            self.assertEqual(data[start:end].decode().replace("\r\n", "\n"), change["original"])
            newline = "\r\n" if b"\r\n" in data else "\n"
            path.write_bytes(data[:start] + change["replacement"].replace("\n", newline).encode() + data[end:])
        analyzer = os.environ.get("LUAU_ANALYZER")
        checked = c.check(self.base, c.LESSONS, m6_ward=legacy, analyzer=analyzer)
        self.assertTrue(checked["ok"], checked)
        self.assertEqual(checked["analyzed"], bool(analyzer))

    def test_map_only_rename_follows_selected_owner(self):
        self.source["whistle_map"] = self.source["whistle_map"].replace('"whistle"', '"bell"')
        self.write()
        args = ["--check", str(self.base), "--projects", *c.LESSONS, "--analyzer", "unused"]
        with patch.object(c.m7_edit, "clean_indices", side_effect=AssertionError("too early")), \
                redirect_stdout(StringIO()) as out, redirect_stderr(StringIO()) as err:
            self.assertEqual(c.main(args + ["--json"]), 1)
            self.assertEqual(c.main(args), 1)
        issue, = self.rejected(json.loads(out.getvalue()))
        self.assertEqual(issue["declaration"], dict(file=str(c.m7_harbor.PROJECT), pointer="/action/key"))
        self.assertEqual(Path(issue["file"]), self.base / "whistle_map.luau")
        self.assertEqual((issue["line"], issue["column"], issue["end_line"], issue["end_column"]), (3, 31, 3, 37))
        self.assertEqual((issue["original"], issue["replacement"]), ('"bell"', '"whistle"'))
        self.assertNotIn("related_repairs", issue)
        self.assertIn("whistle_map.luau:3:31", err.getvalue())
        self.assertIn("harbor.json#/action/key", err.getvalue())
        self.assertNotIn("whistle_input", err.getvalue())
        local = self.rejected(c.m7_signal.check(self.base))
        self.assertEqual([row["replacement"] for row in local], ['"bell"', '"bell"'])
        self.assertEqual(self.rejected(c.check(self.base, ("signal", "ward"))), local)
        self.apply_and_recheck([issue])

    def test_write_only_rename_follows_selected_owner(self):
        self.source["ward_order"] = self.source["ward_order"].replace('"ward_answered", 1', '"met_guide", -7')
        self.write()
        local = self.rejected(c.m7_ward.check(self.base))
        self.assertEqual([row["expected"] for row in local], ["met_guide", "met_guide", -7])
        self.assertEqual(self.rejected(c.check(self.base, c.LESSONS)), local)
        issues = self.rejected(c.check(self.base, c.LESSONS, m6_ward=True, analyzer="unused"))
        self.assertEqual([(row["line"], row["original"], row["replacement"]) for row in issues],
                         [(12, '"met_guide"', '"ward_answered"'), (12, "-7", "1")])
        for row in issues:
            self.assertEqual(row["declaration"]["revision"], c.WARD_REFERENCE)
            self.assertNotIn("related_repairs", row)
        self.apply_and_recheck(issues, legacy=True)

    def test_mixed_renames_repair_only_wrong_literals_in_one_snapshot(self):
        self.source["whistle_map"] = self.source["whistle_map"].replace('"whistle"', '--[[鐘]] [=[\nbell]=]')
        self.source["whistle_input"] = self.source["whistle_input"].replace('"whistle"', r'"b\101ll"')
        self.source["ward_order"] = self.source["ward_order"].replace('"ward_answered", 1', '"later", -7')
        self.source["ward_panel"] = self.source["ward_panel"].replace("equals = 1", "equals = -8 :: number")
        self.write(("ward_answered", "later"), crlf=True)
        before = {path: path.read_bytes() for path in self.base.glob("*.luau")}
        with patch.object(c.m7_edit, "read_body", wraps=c.m7_edit.read_body) as reader, \
                patch.object(c.m7_edit, "clean_indices", side_effect=AssertionError("too early")):
            issues = self.rejected(c.check(self.base, reversed(c.LESSONS), m6_ward=True, analyzer="unused"))
        self.assertEqual(reader.call_count, 6)
        self.assertEqual(before, {path: path.read_bytes() for path in before})
        self.assertEqual([row["symbol"] for row in issues], ["action", "answer", "value"])
        self.assertEqual([[r["actual"] for r in row["related_repairs"]] for row in issues],
                         [["bell"], ["later", "later"], [-8]])
        self.apply_and_recheck(issues, legacy=True)
        self.assertIn(":: number", (self.base / "ward_panel.luau").read_text())

    def test_occupied_names_block_only_their_own_reference_repairs(self):
        self.source["signal_quest"] = (self.source["signal_quest"].replace("signal_watch", "harbor_watch")
            .replace("watch_progress", "ward_reply").replace('"answer"', '"reply"'))
        self.source["ward_order"] = self.source["ward_order"].replace('"ward_answered", 1', '"signal_heard", 1')
        self.write()
        issues = self.rejected(c.check(self.base, c.LESSONS))
        self.assertEqual([row["symbol"] for row in issues], ["hud", "quest", "answer", "objective"])
        self.assertEqual([row.get("replacement") for row in issues], [None, None, None, '"reply"'])
        self.assertEqual([Path(row["file"]).stem for row in issues],
                         ["signal_quest", "signal_quest", "ward_order", "signal_hud"])

    def test_all_permutations_and_exact_grants(self):
        result = c.check(self.base, c.LESSONS, m6_ward=True)
        self.assertTrue(result["ok"], result)
        self.assertFalse(result["analyzed"])
        self.assertEqual(result["m6_ward_reference"], c.m7.M6_LINE47)
        for names in permutations(c.LESSONS):
            self.assertEqual(result, c.check(self.base, names, m6_ward=True))
        rows = result["modules"]
        self.assertEqual(len(rows), 9)
        self.assertEqual({n for n, row in rows.items() if "estimate" not in row}, {"whistle_map", "signal_quest"})
        self.assertEqual({n for n, row in rows.items() if row["mode"] == "stage"},
                         {"whistle_input", "signal_hud", "ward_panel"})
        self.assertEqual(rows["ward_order"]["estimate"], dict(namespace_mask="0x08008045", events=["Events.beat"]))
        self.assertEqual(rows["whistle"]["estimate"]["events"], ["Events.action_pressed"])
        self.assertEqual(rows["whistle_input"]["estimate"]["namespace_mask"], "0x00000002")
        self.assertEqual(len(result["requirements"]), 4)
        self.write(crlf=True)
        self.assertEqual(c.check(self.base, c.LESSONS, m6_ward=True), result)

    def test_two_independent_successes_still_conflict(self):
        for escaped in [False, True]:
            self.write(("ward_answered", r"met_\103uide" if escaped else "met_guide"),
                       ("watch_progress", r"ward_\114eply" if escaped else "ward_reply"),
                       ("signal_watch", r"harbor_\119atch" if escaped else "harbor_watch"),
                       ("whistle", r"whi\115tle" if escaped else "whistle"), crlf=escaped)
            self.assertTrue(c.m7_signal.check(self.base)["ok"])
            self.assertTrue(c.m7_ward.check(self.base)["ok"])
            with patch.object(c.m7_edit, "clean_indices", side_effect=AssertionError("too early")):
                issues = self.rejected(c.check(self.base, c.LESSONS, m6_ward=True, analyzer="unused"))
            self.assertEqual([i["actual"] for i in issues], ["ward_reply", "harbor_watch", "met_guide"])
            self.assertEqual(issues[0]["declaration"]["line"], 3)
            self.assertEqual(issues[0]["declaration"]["column"], 21)
            self.assertEqual(issues[1]["declaration"]["pointer"], "/quest/key")
            self.assertEqual(issues[2]["declaration"]["line"], 17)
            self.assertEqual(issues[2]["declaration"]["revision"], c.WARD_REFERENCE)
            for issue in issues:
                row = Path(issue["file"]).read_bytes().splitlines()[issue["line"]-1]
                self.assertEqual(row[issue["column"]-1:][:1], b'"')
            self.assertEqual(len(self.rejected(c.check(self.base, ("signal", "ward")))), 1)

    def test_public_flags_are_scoped(self):
        for i, key in enumerate(c.m7_harbor.load()["public_flags"]):
            self.write(("ward_answered", key))
            self.assertTrue(c.check(self.base, ("ward", "signal"))["ok"])
            errors = self.rejected(c.check(self.base, ("ward", "harbor")))
            self.assertEqual(errors[0]["declaration"]["pointer"], f"/public_flags/{i}")

    def test_separate_domains_quest_scope_and_case(self):
        for mapping in (
            [("ward_answered", "whistle"), ("signal_watch", "whistle"),
             ('"answer"', '"whistle"'), ("watch_progress", "whistle")],
            [("signal_watch", "night_watch"), ('"answer"', '"recover_lens"'), ("count = 2", "count = 3")],
            [("signal_watch", "Harbor_watch"), ("watch_progress", "Ward_reply"), ("ward_answered", "Used_diagram")],
            [("signal_watch", "watch_progress"), ("whistle", "whistle")],
        ):
            self.write(*mapping)
            result = c.check(self.base, c.LESSONS, analyzer=os.environ.get("LUAU_ANALYZER"))
            self.assertTrue(result["ok"], result)
            self.assertEqual(result["analyzed"], bool(os.environ.get("LUAU_ANALYZER")))

    def test_action_route_only_shared_when_selected(self):
        self.write(("whistle", "market_bell"), ("ward_answered", "market_bell"))
        self.assertTrue(c.check(self.base, ("signal", "ward"))["ok"])
        err, = self.rejected(c.check(self.base, ("signal", "harbor")))
        self.assertEqual((err["actual"], err["symbol"]), ("market_bell", "action"))
        # No implicit loading of neighbors, even files named like published modules.
        for name in (*c.m7_signal.MODULES, *c.HARBOR_STORY):
            (self.base / (name + ".luau")).write_bytes(b"\x00")
        independent = c.check(self.base, ("ward", "harbor"))
        self.assertEqual(len(independent["modules"]), 7)
        self.assertEqual(set(c.check(self.base, ("harbor",))["modules"]), set(c.m7_harbor.MODULES))

    def test_legacy_sentinel_is_opt_in(self):
        self.write(("ward_answered", "ward_active"), ('"ward_active", 1)', '"ward_active", -7)'),
                   ("equals = 1", "equals = -7"))
        self.assertEqual(c.check(self.base, c.LESSONS)["projects"]["ward"]["value"], -7)
        errors = self.rejected(c.check(self.base, c.LESSONS, m6_ward=True))
        self.assertEqual([row["symbol"] for row in errors], ["answer", "value"])
        self.write()
        with patch.object(c.m7, "M6_LINE47", "changed"):
            self.rejected(c.check(self.base, c.LESSONS, m6_ward=True))

    def test_invalid_lesson_and_manifest_do_not_start_analysis(self):
        with patch.object(c.m7_edit, "clean_indices", side_effect=AssertionError("too early")):
            for selected in ((), ("signal", "signal"), ("ward", "other")):
                self.rejected(c.check(self.base, selected, analyzer="unused"))
            self.rejected(c.check(self.base, ("signal",), m6_ward=True, analyzer="unused"))
            for data in (None, {}, {"quest": []}, dict(c.m7_harbor.load(), grants={}),
                         dict(c.m7_harbor.load(), grants={"beacon": [{}, {}]}),
                         dict(c.m7_harbor.load(), grants={"beacon": ["sapphire.world", 1]})):
                with patch.object(c.m7_harbor, "load", return_value=data):
                    self.rejected(c.check(self.base, c.LESSONS, analyzer="unused"))
            (self.base / "signal_hud.luau").write_text("bad")
            (self.base / "ward_order.luau").write_text("bad")
            errors = self.rejected(c.check(self.base, c.LESSONS, analyzer="unused"))
            self.assertEqual(len(errors), 2)

    def test_one_reference_read_per_fixed_source(self):
        with patch.object(c.m7_api, "starter", wraps=c.m7_api.starter) as read:
            result = c.check(self.base, c.LESSONS)
        self.assertTrue(result["ok"], result)
        for name in c.HARBOR_STORY:
            self.assertEqual([call.args[0] for call in read.call_args_list].count(name), 1)

    def test_drifted_published_story(self):
        load = c.m7_api.starter

        def drift(name):
            return load(name) + ("\n" if name == "beacon" else "")

        with patch.object(c.m7_api, "starter", side_effect=drift):
            err, = self.rejected(c.check(self.base, c.LESSONS))
        self.assertIn("published beacon", err["message"])

    def test_one_read_one_strict_group_even_if_source_changes(self):
        self.write(("watch_progress", "new_panel"), ("ward_answered", "flag_one"))
        expected = {i.stem: i.read_bytes().rstrip(b"\n") for i in self.base.glob("*.luau")}

        def probe(edits, analyzer):
            self.assertEqual(len(edits), 9)
            self.assertEqual(analyzer, "probe")
            self.write()
            for edit in edits:
                if edit.path.stem in expected:
                    self.assertEqual(edit.body.encode(), expected[edit.path.stem].split(b"\n", 2)[-1])
            return set(range(9))

        with patch.object(c.m7_edit, "read_body", wraps=c.m7_edit.read_body) as reader, \
                patch.object(c.m7_edit, "clean_indices", side_effect=probe) as invoke:
            result = c.check(self.base, c.LESSONS, analyzer="probe")
        self.assertTrue(result["analyzed"], result)
        self.assertEqual(reader.call_count, 6)
        self.assertEqual(invoke.call_count, 1)
        for name, source in expected.items():
            self.assertEqual(result["modules"][name]["sha256"], sha256(source).hexdigest())

    def test_partial_strict_failure_reports_original_location_only(self):
        def diagnostic(body, wrapper, path, analyzer, template):
            raise ValueError(f"{path}:4:9: simulated strict failure")

        with patch.object(c.m7_edit, "clean_indices", return_value=set(range(9)) - {3}), \
                patch.object(c.m7_edit, "analyze", side_effect=diagnostic):
            problem, = self.rejected(c.check(self.base, c.LESSONS, analyzer="probe"))
        self.assertEqual(Path(problem["file"]), self.base / "signal_hud.luau")
        self.assertEqual((problem["line"], problem["column"]), (4, 9))

    def test_cli_is_explicit_and_machine_readable(self):
        args = ["--check", str(self.base), "--projects", "signal", "ward", "harbor", "--json"]
        with redirect_stdout(StringIO()) as out:
            self.assertEqual(c.main(args), 0)
        self.assertTrue(json.loads(out.getvalue())["ok"])
        self.write(("watch_progress", "ward_reply"))
        with redirect_stdout(StringIO()) as out:
            self.assertEqual(c.main(args), 1)
        self.rejected(json.loads(out.getvalue()))
        with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
            c.main(args + ["--projects", "signal"])


if __name__ == "__main__":
    unittest.main()
