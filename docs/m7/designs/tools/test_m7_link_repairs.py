"""Apply only the advertised literal spans to temporary linked Luau examples."""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_api as api, m7_edit, m7_project, m7_signal, m7_ward
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api as api
    import m7_edit
    import m7_project
    import m7_signal
    import m7_ward


class LinkedRepairs(unittest.TestCase):
    def setUp(self):
        home = tempfile.TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.directory = Path(home.name)
        launch = patch.object(m7_project, "launch", side_effect=AssertionError("do not execute edits"))
        launch.start()
        self.addCleanup(launch.stop)

    def repair(self, project, sources, expected):
        paths = {}
        for name in project.MODULES:
            path = self.directory / (name + ".luau")
            paths[path] = sources[name].replace("\n", "\r\n").encode("utf-8")
            path.write_bytes(paths[path])
        with patch.object(m7_edit, "read_body", wraps=m7_edit.read_body) as read, \
                patch.object(m7_edit, "clean_indices", side_effect=AssertionError("link before analysis")):
            report = project.check(self.directory, analyzer="unused")
        self.assertEqual(read.call_count, len(paths))
        self.assertFalse(report["ok"] or report["analyzed"])
        self.assertFalse({"grants", "project"} & report.keys())
        issues = json.loads(json.dumps(report))["diagnostics"]
        self.assertEqual([issue["original"] for issue in issues], expected)
        self.assertEqual({path: path.read_bytes() for path in paths}, paths)
        # Use byte columns on the actual CRLF files. Changing later sites first
        # keeps earlier offsets valid even when a replacement removes a line.
        for issue in sorted(issues, key=lambda item: (item["line"], item["column"]), reverse=True):
            path = Path(issue["file"])
            data = paths[path]
            lines = data.splitlines(keepends=True)
            begin = sum(map(len, lines[:issue["line"] - 1])) + issue["column"] - 1
            end = sum(map(len, lines[:issue["end_line"] - 1])) + issue["end_column"] - 1
            self.assertEqual(data[begin:end].decode().replace("\r\n", "\n"), issue["original"])
            replacement = issue["replacement"].replace("\n", "\r\n").encode()
            paths[path] = data[:begin] + replacement + data[end:]
        for path, data in paths.items():
            path.write_bytes(data)
        return project.check(self.directory, analyzer=os.environ.get("LUAU_ANALYZER"))

    def test_signal_all_five_references_with_multiline_and_escaped_keys(self):
        sources = {name: api.starter(name) for name in m7_signal.MODULES}
        raw = "[==[\nwhistle]==]"
        action = r'"whi\x73tle"'
        hud = r'"watch_\x70rogress"'
        sources["whistle_map"] = sources["whistle_map"].replace('"whistle"', '"bell"')
        sources["whistle_input"] = sources["whistle_input"].replace('"whistle"', "--[[鐘]] " + raw)
        sources["signal_quest"] = (sources["signal_quest"].replace('"whistle"', action)
            .replace('"answer"', '"call"').replace('"watch_progress"', '"chimes"')
            .replace('"signal_watch"', '"clock"'))
        sources["signal_hud"] = (sources["signal_hud"].replace('"answer"', "--[[鐘]] 'answer'")
            .replace('"watch_progress"', hud))
        report = self.repair(m7_signal, sources, [raw, action, hud, '"signal_watch"', "'answer'"])
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["project"], dict(action="bell", hud="chimes", quest="clock",
                                                  objective="call", count=2))
        self.assertEqual(report["analyzed"], bool(os.environ.get("LUAU_ANALYZER")))

    def test_ward_same_line_repairs_preserve_comments_and_annotations(self):
        escaped = r'"ward_\x61nswered"'
        for literal, value in (("-0x01", -7), ("-0b1 :: number", 7), ("- --[[鐘]]\n  1", 7)):
            with self.subTest(literal=literal):
                sources = self.ward_sources(literal, value, escaped)
                report = self.repair(m7_ward, sources, ["'ward_answered'", escaped, literal])
                self.assertTrue(report["ok"], report)
                self.assertEqual(report["project"]["value"], value)
                self.assertEqual(report["project"]["answer"], "echo_answer")
                panel = (self.directory / "ward_panel.luau").read_text(encoding="utf-8")
                for token in (":: number", "--[[鐘]]"):
                    self.assertEqual(panel.count(token), sources["ward_panel"].count(token))

    @staticmethod
    def ward_sources(literal, value, escaped):
        order = api.starter("ward_order").replace('"ward_answered", 1', f'"echo_answer", {value}')
        order = order.replace('"ward_answered"', "--[[鐘]] 'ward_answered'")
        panel = api.starter("ward_panel").replace('"ward_answered"', "--[[鐘]] " + escaped)
        return dict(ward_order=order, ward_panel=panel.replace("equals = 1", "equals = " + literal))

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict checks")
    def test_repair_does_not_conceal_a_wrong_annotation(self):
        literal = "(0x01) :: string"
        sources = self.ward_sources(literal, -7, "'later'")
        report = self.repair(m7_ward, sources, ["'ward_answered'", "'later'", literal])
        self.assertFalse(report["ok"] or report["analyzed"])
        self.assertFalse({"grants", "project"} & report.keys())
        self.assertIn("TypeError", report["diagnostics"][0]["message"])


if __name__ == "__main__":
    unittest.main()
