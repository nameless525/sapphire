"""Offline link and trace controls. m7_api --check runs the VM scenarios."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api, m7_needs, m7_project, m7_signal as demo
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_needs
    import m7_project
    import m7_signal as demo


class Signal(unittest.TestCase):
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

    def test_second_project_changes_only_author_data(self):
        first, second = demo.assemble(), demo.assemble("echo")
        self.assertNotIn("-- <", first)
        self.assertEqual(set(demo.MODULES), {"whistle_map", "whistle_input", "signal_quest", "signal_hud"})
        for name in demo.MODULES:
            body = m7_api.starter(name).split("\n", 2)[2]
            self.assertEqual(first.count(body), 1, name)
            if name in ("signal_quest", "signal_hud"):
                edited = (body.replace('"signal_watch"', '"echo_drill"').replace('"answer"', '"respond"')
                          .replace('"watch_progress"', '"echo_progress"').replace("count = 2", "count = 3"))
                first = first.replace(body, edited)
        self.assertEqual(first, second)
        for forbidden in ("Quest.advance", "Rule.when", "Stage.events", "require(", "loadstring("):
            self.assertNotIn(forbidden, second)
        with self.assertRaisesRegex(ValueError, "Unknown practice"):
            demo.assemble("../other.luau")

    def test_declaration_or_grant_drift_fails_before_execution(self):
        starter, grants = m7_api.starter, m7_api.estimate_grants
        with patch.object(m7_project, "launch") as launch:
            for extra in ("Rule.when(Events.action_pressed)", "Quest.advance(q, obj, 1)", "Stage.ui.show()"):
                def changed(name):
                    return starter(name) + ("\n" + extra if name == "signal_quest" else "")
                with patch.object(m7_api, "starter", side_effect=changed), self.assertRaisesRegex(
                        ValueError, "signal_quest"):
                    demo.run()
            for field, value in (("namespace_mask", "0x01"), ("namespace_mask", "0x20"),
                                 ("namespace_mask", "0x221"), ("stage_event_mask", "0x1"),
                                 ("subscriptions", ["frame_ui"])):
                def broken(members, *args, **kwargs):
                    report = grants(members, *args, **kwargs)
                    if "Stage.ui.bind_objective" in members:
                        report[field] = value
                    return report
                with self.subTest(field=field, value=value), patch.object(
                        m7_api, "estimate_grants", side_effect=broken), self.assertRaisesRegex(ValueError, "signal_hud"):
                    demo.run()
            launch.assert_not_called()

    def test_link_checks_exact_cook_data_and_stage_references_in_both_variants(self):
        author = demo._author
        for project, name, old, new, reason in (
            ("signal", "whistle_map", 'key = "whistle"', 'key = "bell"', "input_map.key"),
            ("signal", "whistle_input", '"project_action"', '"request_skip_vote"', "bind_action.op"),
            ("signal", "signal_quest", "repeatable = true", "repeatable = 1", "repeatable"),
            ("signal", "signal_quest", "count = 2", "count = 2, count = 2", "duplicate"),
            ("signal", "signal_quest", '"whistle"', '"wrong"', "on_action"),
            ("signal", "signal_quest", "size = {240, 18}", "size = {[1]=240, [3]=18}", "size"),
            ("signal", "signal_quest", 'theme_token = ', 'other = true, theme_token = ', "other"),
            ("signal", "signal_hud", '"watch_progress"', '"different"', "bind_objective"),
            ("echo", "signal_quest", "count = 3", "count = 2", "count"),
            ("echo", "signal_hud", '"respond"', '"answer"', "objective"),
        ):
            def changed(key, variant):
                source = author(key, variant)
                if (key, variant) == (name, project):
                    self.assertIn(old, source)
                    return source.replace(old, new, 1)
                return source

            with self.subTest(name=name, project=project, change=new), patch.object(
                    m7_project, "launch") as launch, patch.object(demo, "_author", side_effect=changed), \
                    self.assertRaisesRegex(ValueError, rf"{name}\.luau:\d+:\d+: .*{reason}"):
                demo.run()
            launch.assert_not_called()

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_echo_checks_the_transformed_author_in_its_own_types(self):
        analyzer = os.environ["LUAU_ANALYZER"]
        self.assertEqual(demo.assemble("echo", analyzer=analyzer), demo.assemble("echo"))
        author = demo._author

        def changed(name, project):
            source = author(name, project)
            if (name, project) == ("signal_hud", "echo"):
                # Widen the record without changing any literal values. Only
                # the new solver can reject this against the Echo singleton types.
                return source.replace("})", "} :: {quest: string, objective: string})")
            return source

        with patch.object(m7_project, "launch") as launch, patch.object(demo, "_author", side_effect=changed), \
                self.assertRaisesRegex(ValueError, r"(?s)signal_hud\.luau:3:\d+: TypeError: .*echo_drill"):
            demo.run(analyzer=analyzer)
        launch.assert_not_called()

    def test_requires_both_complete_traces_in_order_and_matching_vm_statuses(self):
        linked = demo.assemble(), demo.assemble("echo")

        def reply(argv, runner):
            first, second = map(Path, argv[-2:])
            self.assertEqual(first.read_text(encoding="utf-8"), linked[0])
            self.assertEqual(second.read_text(encoding="utf-8"), linked[1])
            a = demo.TRACES["signal"] + f"OK pilot {first}\n"
            b = demo.TRACES["echo"] + f"OK pilot {second}\n"
            return subprocess.CompletedProcess(argv, code, response(a, b), "")

        with patch.object(m7_project, "launch", side_effect=reply):
            for code, response in (
                (1, lambda a, b: a + b),
                (0, lambda a, b: a),
                (0, lambda a, b: b + a),
                (0, lambda a, b: a + a),
                (0, lambda a, b: a + b.replace("2/3", "1/3")),
                (0, lambda a, b: a.replace("1 completion", "2 completions") + b),
                (0, lambda a, b: a.replace("OK pilot", "OK compile") + b),
            ):
                with self.assertRaises(ValueError):
                    demo.run()
            code, response = 0, lambda a, b: a + b
            with patch.object(m7_needs, "parse", wraps=m7_needs.parse) as parse:
                self.assertEqual(demo.run(), demo.TRACE)
            self.assertEqual(parse.call_count, 6)  # Two shared inputs, two quests and two panels.


if __name__ == "__main__":
    unittest.main()
