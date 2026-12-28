"""Context-sensitive D35 grants and the corresponding direct-call pilot checks."""
from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api, m7_needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_needs


HAPTIC = "Stage.input.play_haptic"
CRAFT = "Stage.events.craft_station_beat"


class ContextTests(unittest.TestCase):
    def test_whistle_public_grant_queries_and_declaration(self):
        def estimate(mode, *names):
            command = [sys.executable, "-ISB", m7_api.__file__, "--mode", mode,
                       "--grants", *names, "--json"]
            result = subprocess.run(command, capture_output=True, check=True)
            self.assertEqual(result.stderr, b"")
            return json.loads(result.stdout)

        stage = estimate("stage", "Stage.input.bind_action(project_action)")
        self.assertEqual((stage["namespace_mask"], stage["stage_event_mask"], stage["subscriptions"]),
                         ("0x00000002", "0x0000000000000000", []))
        binding, = stage["contexts"]
        self.assertEqual(binding["definition_dependencies"], ["Stage.define.input_map"])
        self.assertEqual(binding["declaration"], m7_api.starter("whistle_input").splitlines()[2])
        names = ("Rule.when", "Events.action_pressed", ":where", ":run", "World.set_flag")
        sim = estimate("sim", *names)
        self.assertEqual(sim["namespace_mask"], "0x0A008001")
        subscription, = sim["subscriptions"]
        self.assertEqual((subscription["event"], subscription["subscription_bit"]),
                         ("Events.action_pressed", 202))
        actor = estimate("sim", *names, "Coop.player_actor", "Actor.is_alive")
        self.assertEqual(actor["namespace_mask"], "0x0A008005")
        self.assertEqual(actor["subscriptions"], sim["subscriptions"])

    def test_haptic_requires_a_cooked_signal_without_subscribing(self):
        row, = m7_api.search(HAPTIC, "stage")
        self.assertEqual(row["requires_handler"], "Stage.events.when")
        self.assertEqual(row["signal_example"], CRAFT)
        self.assertEqual(row["definition_dependencies"], ["Stage.define.input_map"])
        self.assertEqual(row["literal_key_type"], "HapticKey")
        for signals, mask, event_mask, hint in [
            ([], 2, 0, True), (["Stage.events.when"], 0x202, 0, True),
            (["Stage.events.frame_ui"], 0x222, 2, True),
            ([CRAFT], 0x202, 32, False), (["Stage.events.dialogue_turn"], 0xA02, 64, False),
        ]:
            with self.subTest(signals=signals):
                report = m7_api.estimate_grants([HAPTIC, *signals], "stage")
                self.assertEqual(int(report["namespace_mask"], 16), mask)
                self.assertEqual(int(report["stage_event_mask"], 16), event_mask)
                context, = report["contexts"]
                for key in ("requires_handler", "signal_example", "definition_dependencies", "literal_key_type"):
                    self.assertEqual(context[key], row[key])
                with redirect_stdout(io.StringIO()) as output:
                    m7_api.print_estimate(report)
                self.assertEqual("List the signal separately" in output.getvalue(), hint)
                self.assertIn("Stage.define.input_map", output.getvalue())
                self.assertNotIn("receipt batch", output.getvalue())

    def test_save_capability_is_local_to_kv_calls(self):
        report = m7_api.estimate_grants(["Save.state", "Save.board", "Save.kv_set", "Save.kv_get"], "sim")
        self.assertEqual(report["namespace_mask"], "0x00002000")
        self.assertEqual([item["member"] for item in report["contexts"]], ["Save.kv_get", "Save.kv_set"])
        for context in report["contexts"]:
            name = context["member"]
            row, = m7_api.search(name)
            self.assertEqual([row], list(m7_api.search("sapphire." + name.lower())))
            self.assertEqual(context["required_capability"], "DesktopAAA")
            self.assertEqual(context["complete_input_barrier"], name == "Save.kv_set")
        with redirect_stdout(io.StringIO()) as output:
            m7_api.print_estimate(report)
        self.assertIn("--@capability(DesktopAAA)", output.getvalue())
        self.assertEqual(output.getvalue().count("complete-input commit"), 1)

    def test_drift_in_binding_or_profile_fails_inventory(self):
        source = m7_api.D35.read_text(encoding="utf-8")
        for old, new in [
            ("inside a newly released `Stage.events.when`", "inside `Stage.events.frame_ui`"),
            ("total here, event bit 5", "total here, event bit 6"),
            ("`--@capability(DesktopAAA)` `kv_get`", "`kv_get`"),
            ("`kv_set` (complete-input barrier)", "`kv_set`"),
        ]:
            self.assertIn(old, source)
            with self.subTest(old=old), patch.object(Path, "read_text", return_value=source.replace(old, new)), \
                    self.assertRaises(ValueError):
                m7_api.inventory()

    def test_search_refuses_repeated_modes(self):
        for args in ([], ["--find", "Save.kv_get"]):
            command = [sys.executable, "-ISB", m7_api.__file__, *args, "--json", "--mode", "stage", "--mode", "sim"]
            result = subprocess.run(command, capture_output=True)
            self.assertEqual((result.returncode, result.stdout), (2, b""))
            self.assertIn(b"exactly one --mode", result.stderr)


class OfflineContextTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error))
        cls.binary = m7_needs.parser_binary()
        cls.index = m7_api.inventory()

    def preview(self, source):
        root = m7_needs.parse("--!strict\n--@stage\n" + source, binary=self.binary)
        return m7_needs.infer(root, "stage", self.index)

    def test_haptic_call_shape_and_enclosing_callback(self):
        call = f'{HAPTIC}("forge_tap")'
        inside = f"Stage.events.when({CRAFT}, function() %s end)"
        report = self.preview(inside % f"if {call} ~= nil then return end")
        self.assertEqual(report["namespace_mask"], "0x00000202")
        self.assertEqual(report["stage_event_mask"], "0x0000000000000020")
        for source in (call, f"Stage.events.frame_ui(function() {call} end)",
                       f"Stage.events.tick_receipts(function() {call} end)",
                       inside % f"local function later() {call} end"):
            with self.subTest(source=source), self.assertRaisesRegex(ValueError, r"^3:\d+: .*Stage.events.when"):
                self.preview(source)
        for args in ("", '""', "key", '"forge_" .. "tap"', '"forge_tap", 1'):
            with self.subTest(args=args), self.assertRaisesRegex(ValueError, r"^3:\d+: .*literal HapticKey"):
                self.preview(inside % f"{HAPTIC}({args})")

    def test_direct_glyph_read_needs_a_cooked_action_without_a_ui_target(self):
        report = self.preview('local glyph, label = Stage.input.action_glyph("dodge")')
        self.assertEqual(report["namespace_mask"], "0x00000002")
        self.assertEqual(report["subscriptions"], [])
        context, = report["contexts"]
        self.assertEqual(context["definition_dependencies"], ["Stage.define.input_map"])
        with self.assertRaisesRegex(ValueError, "literal ActionKey"):
            self.preview("local key = 'dodge'\nStage.input.action_glyph(key)")

    def test_dialog_error_must_be_checked_in_the_edit_pilot(self):
        def parse(source):
            return m7_needs.parse(source, binary=self.binary, edit=True)

        source = m7_api.starter("receipts")
        published = parse(source)
        tested = source.replace("local err = Stage.", "if Stage.").replace("})\n    if err then", "}) then")
        m7_needs.check_shapes(parse(tested), published)
        for bad in (source.replace("local err = ", "").replace("if err then return end", ""),
                    source.replace("if err then", "err = nil\n    if err then"),
                    source.replace("if err then return end", "if slot then return end")):
            with self.assertRaisesRegex(ValueError, "SAP013.*Stage.ui.request_consent_dialog"):
                m7_needs.check_shapes(parse(bad), published)

    def test_saddle_requires_the_exact_result_listener_even_with_matching_grants(self):
        def preview(source):
            root = m7_needs.parse(source, binary=self.binary)
            return m7_needs.infer(root, "sim", self.index)

        source = m7_api.starter("saddle")
        report = preview(source)
        self.assertEqual(report["namespace_mask"], "0x09008001")
        self.assertEqual([s["event"] for s in report["subscriptions"]],
                         ["Events.mount_result", "Events.tame_complete"])
        context, = report["contexts"]
        self.assertEqual((context["member"], context["requires_result"]), ("Mounts.mount", "Events.mount_result"))
        wrong = source.replace('key = "take_saddle"', 'key = "wrong_mount"')
        self.assertEqual(list(m7_api.literal_sites(source)), list(m7_api.literal_sites(wrong)))
        with self.assertRaisesRegex(ValueError, r'Events\.mount_result, \{key = "take_saddle"\}.*Mounts\.mount'):
            preview(wrong)


if __name__ == "__main__":
    unittest.main()
