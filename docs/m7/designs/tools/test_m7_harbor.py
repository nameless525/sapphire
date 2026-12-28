"""Check the Harbor Watch link independently of its execution in m7_api --check."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api, m7_harbor as demo, m7_needs, m7_project
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_harbor as demo
    import m7_needs
    import m7_project


class Harbor(unittest.TestCase):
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

    def test_link_includes_the_real_exports_once(self):
        with patch.object(m7_api, "literal_sites", side_effect=AssertionError("use the Luau AST")):
            text = demo.assemble()
        self.assertNotIn("-- <", text)
        self.assertEqual(len(demo.MODULES), 5)
        for name in demo.MODULES:
            self.assertEqual(text.count(m7_api.starter(name).split("\n", 2)[2]), 1, name)
        self.assertEqual(text.count("Rule.when(Events.quest_completed,"), 2)
        with patch.object(demo.PROJECT.__class__, "read_text", return_value='{"action":1,"action":2}'), \
                self.assertRaisesRegex(ValueError, "Duplicate"):
            demo.load()

    def test_inconsistent_project_is_refused_before_installation(self):
        cases = {
            "action": {"key": "bell", "route": "send_coop_action", "context": "menu",
                       "owner": "whistle", "listener": "beacon", "slot": 0},
            "quest": {"key": "unlisted", "repeatable": 1, "start_on_first_rise": "unbound",
                      "initial": "light_beacon", "on_fail": None, "lights": 1, "reward_per_completion": True},
        }
        with patch.object(m7_project, "launch") as launch:
            for group, changes in cases.items():
                for key, value in changes.items():
                    project = demo.load()
                    project[group][key] = value
                    with self.subTest(group=group, key=key), self.assertRaisesRegex(ValueError, f"{group}[.]{key}"):
                        demo.run(project)
            for key in ("diagram", "public_flags"):
                project = demo.load()
                del project[key]
                with self.assertRaisesRegex(ValueError, key):
                    demo.run(project)
        launch.assert_not_called()

    def test_permissions_are_scoped_per_export(self):
        for name, grants in demo.load()["grants"].items():
            for missing in grants:
                project = demo.load()
                project["grants"][name].remove(missing)
                with self.subTest(module=name, missing=missing), self.assertRaisesRegex(ValueError, name):
                    demo.assemble(project)
        project = demo.load()
        project["grants"]["whistle_input"].append("Stage.ui")
        with self.assertRaisesRegex(ValueError, "whistle_input"):
            demo.assemble(project)

    def test_linked_whistle_requires_the_project_action_on_its_own_event(self):
        starter = m7_api.starter
        source = starter("whistle")
        predicate = ':where(function(ev)\n        return ev.key == "whistle"\n    end)'
        self.assertIn(predicate, source)
        # The standalone wrapper admits wave to exercise its negative control.
        standalone = m7_project.Preflight(os.environ.get("LUAU_ANALYZER"))
        standalone.check("whistle", source.replace('"whistle"', '"wave"'))
        for replacement, position in (
            (predicate.replace('"whistle"', '"wave"'), "5:26"),
            (predicate.replace('== "whistle"', '~= "wave"'), "5:16"),
            (predicate.replace('ev.key == "whistle"', 'true'), "5:16"),
            (predicate.replace('ev.key', 'ev.slot'), "5:16"),
            (predicate.replace('return', 'local ev\n        return'), "6:16"),
            (predicate.replace('return', 'local key = ev.key\n        return'), "4:12"),
            (predicate.replace('return', 'local answer ='), "4:12"),
            (predicate.replace('return', 'local answer =').replace('    end)', '    return end)'), "4:12"),
            ("", "3:1"),
        ):
            edited = source.replace(predicate, replacement)
            with self.subTest(predicate=replacement), patch.object(m7_project, "launch") as launch, \
                    patch.object(m7_api, "starter", side_effect=lambda key: edited if key == "whistle" else starter(key)), \
                    self.assertRaisesRegex(ValueError, rf"whistle\.luau:{position}: .*:where.*whistle"):
                demo.run()
            launch.assert_not_called()

        renamed = source.replace(predicate, predicate.replace("ev", "press"))
        with patch.object(m7_api, "starter", side_effect=lambda key: renamed if key == "whistle" else starter(key)):
            self.assertIn(renamed.split("\n", 2)[2], demo.assemble())

    def test_real_calls_and_filters_checked_before_the_vm(self):
        starter = m7_api.starter
        for name, old, new, reason in (
            ("whistle_map", '"play"', '"menu"', "context"),
            ("whistle_map", "--@cook", "--@cook\nlocal unused", "direct project declarations"),
            ("whistle_input", '"whistle"', '"wave"', "bind_action"),
            ("whistle_input", "--@stage", "--@stage\ndo return end", "direct project declarations"),
            ("whistle", 'ev.key == "whistle"', 'ev.key == "typo"', "action_pressed"),
            ("whistle", 'return ev.key', 'World.set_flag("signal_heard", true)\n        return ev.key', "SAP011"),
            ("quest", "Events.quest_failed", "Events.objective_changed", "listeners"),
            ("quest", '"harbor_watch"', '"other_quest"', "Rule.when.key"),
            ("quest", ":atomic()", "", "SAP013"),
            ("beacon", ":confirmed_only()", "", "Quest.advance"),
            ("beacon", '"light_beacon", 1', '"light_beacon", 0', "delta"),
            ("beacon", "local journal", "local _ = Save.kv_get('key')\nlocal journal", "DesktopAAA"),
            ("beacon", "local journal", "local _ = World.set_flag\nlocal journal", "alias"),
        ):
            source = starter(name)
            self.assertIn(old, source)
            edited = source.replace(old, new, 1)
            with self.subTest(name=name, reason=reason), patch.object(m7_project, "launch") as launch, \
                    patch.object(m7_api, "starter", side_effect=lambda key: edited if key == name else starter(key)), \
                    self.assertRaisesRegex(ValueError, f"{name}.*{reason}"):
                demo.run()
            launch.assert_not_called()

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict analysis")
    def test_strict_check_targets_the_linked_snapshot(self):
        starter = m7_api.starter
        edited = starter("beacon").replace('World.set_flag("used_diagram", true)', 'World.set_flag("used_diagram", 1)')
        with patch.object(m7_project, "launch") as launch, patch.object(
                m7_api, "starter", side_effect=lambda key: edited if key == "beacon" else starter(key)), \
                self.assertRaisesRegex(ValueError, r"beacon\.luau:\d+:\d+: TypeError: .*boolean"):
            demo.run(analyzer=os.environ["LUAU_ANALYZER"])
        launch.assert_not_called()

    def test_incomplete_or_failed_player_cannot_certify_link(self):
        linked = demo.assemble()

        def reply(code, trace):
            def run(argv, runner):
                path = Path(argv[-1])
                self.assertEqual(path.read_text(encoding="utf-8"), linked)
                return subprocess.CompletedProcess(argv, code, trace + "OK pilot " + str(path) + "\n", "")
            return run

        for code, trace in ((1, demo.TRACE), (0, ""), (0, demo.TRACE.replace("1 reward", "2 rewards")),
                            (0, demo.TRACE.splitlines(True)[0] + demo.TRACE.splitlines(True)[-1])):
            with patch.object(m7_project, "launch", side_effect=reply(code, trace)), self.assertRaises(ValueError):
                demo.run()
        with patch.object(m7_project, "launch", side_effect=reply(0, demo.TRACE)):
            self.assertEqual(demo.run(), demo.TRACE)


if __name__ == "__main__":
    unittest.main()
