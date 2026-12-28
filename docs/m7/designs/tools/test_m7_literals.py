"""String filter and comparison checks use the real offline AST and the selected host."""
import os
from pathlib import Path
import shutil
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api, m7_edit, m7_literals, m7_needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_edit
    import m7_literals
    import m7_needs


class FixtureTests(unittest.TestCase):
    def test_closed_choices_follow_the_wrapper_and_reject_open_types(self):
        prefix = m7_api.author_template("whistle")[0]
        record = m7_literals.PAYLOADS["whistle"]["Events.action_pressed"]
        changed = prefix.replace('"wave"', '"dance"')
        self.assertEqual(m7_literals.choices(changed, *record)["key"], ("whistle", "dance"))
        with self.assertRaisesRegex(ValueError, "ActionPressed.key"):
            m7_literals.choices(prefix.replace('"wave"', "string"), *record)


class ComparisonTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error))
        cls.session = m7_needs.EditSession()

    def check(self, name, source):
        root = m7_needs.parse(source, binary=self.session.binary, edit=True)
        m7_literals.check(root, name, m7_api.author_template(name)[0])

    def test_pilot_reports_exact_literal_before_analysis_or_grants(self):
        cases = [
            ("saddle", 'ev.operation ~= "mount"', 'ev.operation ~= "ride"', "ride", "operation",
             ("mount", "dismount")),
            ("saddle", 'ev.outcome ~= "accepted"', '"denied" == ev.outcome', "denied", "outcome",
             ("accepted", "rejected")),
            ("saddle", 'if not ev.current', 'if ev.key == "bad_saddle" then return end\n    if not ev.current',
             "bad_saddle", "key", ("take_saddle",)),
            ("whistle", 'ev.key == "whistle"', '(ev.key :: string) == --[[é]] "whistl"',
             "whistl", "key", ("whistle", "wave")),
            ("whistle", 'ev.key == "whistle"', '("wvae") ~= (ev.key)',
             "wvae", "key", ("whistle", "wave")),
            ("whistle", 'ev.key == "whistle"', '(ev :: ActionPressed)["key"] == --[[é]] "whislte"',
             "whislte", "key", ("whistle", "wave")),
            ("whistle", 'ev.key == "whistle"', r'"whisle" ~= ev["\x6bey"]',
             "whisle", "key", ("whistle", "wave")),
            ("quest", '"harbor_watch"', '"habror_watch"', "habror_watch", "Rule.when.key",
             ("Events.quest_started", "harbor_watch")),
            ("beacon", '"harbor_watch"', '--[[é]] ("habror_watch" :: string)', "habror_watch", "Rule.when.key",
             ("Events.objective_changed", "harbor_watch")),
            ("beacon", '"recover_lens"', '"foreign_goal"', "foreign_goal", "objective",
             ("recover_lens", "light_beacon")),
            ("beacon", 'ev.objective == "recover_lens"', 'ev["objective"] == "unknown"',
             "unknown", "objective", ("recover_lens", "light_beacon")),
            ("beacon", 'ev.outcome == "failed"', '"failure" == ev.outcome', "failure", "outcome",
             ("failed", "completed", "progress")),
            ("scene", '"start_scene"', '"start_scen"', "start_scen", "command",
             ("start_scene", "stop_scene")),
        ]
        path = Path("my example.luau")
        for name, old, new, bad, field, choices in cases:
            source = m7_api.starter(name).replace(old, new, 1)
            before = source.split(f'"{bad}"')[0]
            line, column = before.count("\n") + 1, len(before.split("\n")[-1].encode()) + 1
            with self.subTest(bad=bad), patch.object(m7_edit, "read_source", return_value=source), \
                    patch.object(m7_edit, "analyze") as analyze:
                report = m7_needs.check_example(name, path, "unused", session=self.session)
                self.assertFalse(report["ok"])
                analyze.assert_not_called()
                self.assertEqual(report["phase"], "pilot")
                self.assertNotIn("namespace_mask", report)
                diag, = report["diagnostics"]
                self.assertEqual((diag["source"], diag["line"], diag["column"]), (str(path), line, column))
                for token in (bad, field, *choices):
                    self.assertIn(token, diag["message"])

    def test_filter_keys_follow_the_wrapper_even_with_named_handlers(self):
        prefix = m7_api.author_template("quest")[0].replace('"harbor_watch"', '"night_watch" | "day_watch"')
        for signal in ("quest_failed", "quest_completed", "objective_changed"):
            source = (f'Rule.when(Events.{signal}, {{ ["key"] = "harbor_watch" }})'
                      ':where(watching):atomic():run(finish)')
            with self.subTest(signal=signal):
                for key in ("day_watch", r"night_\119atch"):
                    root = m7_needs.parse(source.replace("harbor_watch", key), binary=self.session.binary, edit=True)
                    m7_literals.check(root, "quest", prefix)
                root = m7_needs.parse(source, binary=self.session.binary, edit=True)
                with self.assertRaisesRegex(ValueError, f"{signal}.*harbor_watch.*night_watch.*day_watch"):
                    m7_literals.check(root, "quest", prefix)

    def test_computed_filter_keys_reach_strict_analysis(self):
        for name in ("beacon", "quest"):
            source = m7_api.starter(name).replace('"harbor_watch"', '"harbor_" .. "watch"', 1)
            with self.subTest(name=name), patch.object(m7_edit, "read_source", return_value=source), \
                    patch.object(m7_edit, "analyze", side_effect=ValueError("strict check")) as analyze:
                report = m7_needs.check_example(name, Path("example.luau"), "unused", session=self.session)
                analyze.assert_called_once()
                self.assertEqual(report["phase"], "strict")
                self.assertNotIn("namespace_mask", report)

    def test_valid_alternatives_and_dynamic_expressions(self):
        self.check("beacon", m7_api.starter("beacon").replace("recover_lens", "light_beacon")
                   .replace('"failed"', '"completed"'))
        for expr in ('"wave" ~= ev.key', r'ev.key == "whist\108e"', 'ev.key == candidate',
                     'ev.key == "x" .. suffix', 'ev.key == nil', 'ev["key"] == "wave"',
                     'ev[key] == "other"', 'ev["k" .. suffix] ~= "foreign"',
                     'other(ev, "key") == "foreign"', '(ev and "key") == "foreign"'):
            with self.subTest(expr=expr):
                self.check("whistle", m7_api.starter("whistle").replace('ev.key == "whistle"', expr))

    def test_patrol_changes_use_the_harbor_objectives_and_outcomes(self):
        source = m7_api.starter("quest") + (
            'Rule.when(Events.objective_changed, { key = "harbor_watch" })\n'
            '    :where(function(ev) return ev.objective == "light_beacon" end)\n'
            '    :atomic():run(function(ev) assert(ev.outcome == "progress") end)\n'
        )
        self.check("quest", source)
        for field, before in (("objective", "light_beacon"), ("outcome", "progress")):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, f"objective_changed {field}"):
                self.check("quest", source.replace(before, "typo"))

    def test_parameter_identity_and_capture(self):
        call = 'Rule.when(Events.action_pressed):where(function(msg) return true end):run(function(msg)\n'
        for body in ('local msg = {key="other"}; assert(msg.key == "other")',
                     'local msg = {key="other"}; assert(msg["key"] == "other")',
                     'local function nested(msg) return msg.key == "other" end',
                     'msg = other; assert(msg.key == "other")'):
            with self.subTest(body=body):
                self.check("whistle", call + body + "\nend)")
        with self.assertRaisesRegex(ValueError, 'action_pressed.*wrong'):
            self.check("whistle", call + 'local function nested() return msg.key ~= "wrong" end\nend)')
        self.check("whistle", 'local Rule = fake\n' + call + 'assert(msg.key == "wrong") end)')

    def test_inline_handlers_and_bad_non_identifier_literals(self):
        for name, old, new, expected in [
            ("surge", "Query.actors_near", 'if ev.reaction ~= "oops" then return end\n Query.actors_near',
             "arcane_overload"),
            ("scene", "ev.error ~= nil", 'ev.error ~= "stale"', "stale_handle"),
            ("scene", "local err", 'if ev.binding == "bad" then return end\n local err', "arrival"),
            ("whistle", '"whistle"', r'"whi\255stle"', "whistle"),
            ("whistle", 'ev.key == "whistle"', 'ev["key"] == `whislte`', "whistle"),
        ]:
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, expected):
                self.check(name, m7_api.starter(name).replace(old, new, 1))


if __name__ == "__main__":
    unittest.main()
