"""Shared Luau project checks must isolate reports and preserve edited snapshots."""
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_api, m7_edit, m7_harbor, m7_needs, m7_project
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api
    import m7_edit
    import m7_harbor
    import m7_needs
    import m7_project


class ProjectPreflight(unittest.TestCase):
    def test_report_mutation_cannot_rewrite_the_shared_inventory(self):
        source = m7_api.starter("ward_order")
        with patch.object(m7_needs, "parser_binary", wraps=m7_needs.parser_binary) as parser, \
                patch.object(m7_api, "inventory", wraps=m7_api.inventory) as inventory:
            checks = m7_project.Preflight()
            _, first = checks.check("ward_order", source)
            first["subscriptions"][0]["producer"].clear()
            _, second = checks.check("ward_order", source)
        self.assertEqual(second["subscriptions"][0]["producer"]["namespace"], "sapphire.world")
        self.assertEqual((parser.call_count, inventory.call_count), (1, 1))

    def test_sim_options_are_closed_against_the_published_module(self):
        checks = m7_project.Preflight()
        queue = []
        for name, before, after, expected in (
                ("surge", "max_hits", "max_hit", "unexpected Query.actors_near field 'max_hit'"),
                ("surge", "reaction =", "extra = 0, reaction =", "unexpected Rule.when field 'extra'"),
                ("ward_order", "Events.beat)", "Events.beat, {extra = true})", "no Rule.when record")):
            with self.subTest(name=name, field=before):
                source = m7_api.starter(name).replace(before, after)
                with self.assertRaises(ValueError) as error:
                    checks.check(name, source, path=Path("custom.luau"), strict_edits=queue)
                self.assertIn(expected, str(error.exception))
                self.assertRegex(str(error.exception), r"^custom\.luau:\d+:\d+: ")
                self.assertFalse(queue)
        checks.check("surge", m7_api.starter("surge").replace("max_hits = 8", "max_hits = 6"),
                     strict_edits=queue)
        self.assertEqual(len(queue), 1)
        self.assertIn("max_hits = 6", queue[0].body)

    def test_linked_check_preserves_distinct_snapshots_even_with_one_path(self):
        checks = m7_project.Preflight()
        edits = []
        for label in ("first", "second", "third"):
            checks.check("whistle_map", m7_api.starter("whistle_map") + f"\n-- {label}", strict_edits=edits)
        with patch.object(m7_edit, "clean_indices", return_value={1}) as grouped, \
                patch.object(m7_api, "author_template", side_effect=AssertionError):
            pending = list(m7_project.replay(edits, "analyzer", [('"whistle"', '"reply"')]))
        all_edits = grouped.call_args.args[0]
        self.assertEqual([item.body for item in all_edits], [item.body for item in edits])
        self.assertEqual(pending, [all_edits[0], all_edits[2]])
        for original, checked in zip(edits, all_edits):
            self.assertIn('"whistle"', original.template[0])
            self.assertIn('"reply"', checked.template[0])

    def test_missing_explicit_schema_and_conflicting_strict_modes_fail_closed(self):
        with self.assertRaisesRegex(ValueError, "missing project declarations for ward_panel"):
            m7_project.Preflight().check("ward_panel", m7_api.starter("ward_panel"))
        with self.assertRaisesRegex(ValueError, "either immediate or linked"):
            m7_project.Preflight("unused").check("whistle", m7_api.starter("whistle"), strict_edits=[])

    def test_harbor_cannot_skip_a_registration_and_keep_the_expected_mask(self):
        project = m7_harbor.load()
        originals = {name: m7_api.starter(name) for name in m7_harbor.MODULES}
        for name, block, position, event in (
            ("whistle", "do return end", "3:4", "Events.action_pressed"),
            ("quest", "if true then return end", "28:14", "Events.quest_completed"),
            ("beacon", "while true do end", "18:14", "Events.quest_completed"),
        ):
            source = originals[name]
            offset = source.rindex("Rule.when")
            edited = source[:offset] + block + "\n" + source[offset:]
            with self.subTest(name=name), patch.object(m7_edit, "clean_indices", side_effect=AssertionError):
                with self.assertRaises(ValueError) as failure:
                    m7_harbor._preflight(project, dict(originals, **{name: edited}), "unused")
                line = source.count("\n", 0, offset) + 2
                self.assertEqual(str(failure.exception),
                                 f"{name}.luau:{position}: module control flow can skip {event} at {line}:1. "
                                 "Keep registrations ahead of module exits and loops")


if __name__ == "__main__":
    unittest.main()
