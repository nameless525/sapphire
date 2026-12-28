"""Prevent a change to D35 prose from silently changing discovery or permissions."""
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_api as api
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api as api


class DiscoverySurface(unittest.TestCase):
    def setUp(self):
        self.source = api.D35.read_text(encoding="utf-8")

    def test_prose_does_not_declare_calls_or_rename_existing_ones(self):
        target = next(s for s in self.source.splitlines() if "`sapphire.combat` ·" in s)
        for candidate in (target.replace("hooks:", "removed `obsolete_call`; hooks:"),
                          target.replace("`stance`", "`pose`"),
                          target.replace("`Combat`", "`Combat` / `Moves`")):
            self.assertNotEqual(candidate, target)
            with self.subTest(edit=candidate[:48]), patch.object(
                    Path, "read_text", return_value=self.source.replace(target, candidate)):
                with self.assertRaisesRegex(ValueError, "sapphire.combat"):
                    api.estimate_grants(["Combat.obsolete_call"], "sim")

    def test_test_receiver_is_scoped_and_mode_must_match(self):
        target = next(s for s in self.source.splitlines() if "`sapphire.combat` ·" in s)
        trial = target.replace("hooks:", "test-only `t:unknown`; hooks:")
        with patch.object(Path, "read_text", return_value=self.source.replace(target, trial)):
            self.assertNotIn("t:unknown", api.inventory()[1])
        for before, after in (("Sim + `W4`", "**`--@test` / `IS_DEV`**"),
                              ("Dev-only (`SAP007`", "Published (`SAP007`")):
            changed = self.source.replace(before, after, 1)
            self.assertNotEqual(changed, self.source)
            with patch.object(Path, "read_text", return_value=changed), self.assertRaisesRegex(ValueError, "mode"):
                api.inventory()

    def test_source_locations_are_live_but_do_not_shift_the_lock(self):
        old_domains, old = api.inventory()
        text = "\n\n" + self.source.replace("Buses,", "Bus descriptions,")
        with patch.object(Path, "read_text", return_value=text):
            domains, new = api.inventory()
        for name, row in old.items():
            _, line = row["source"].split("#L")
            self.assertTrue(new[name]["source"].endswith(f"#L{int(line) + 2}"))
        self.assertEqual(api.surface_records(old_domains, old), api.surface_records(domains, new))

    def test_grants_producers_and_redirects_are_protected(self):
        domains, members = api.inventory()
        expected = list(api.surface_lines(api.surface_records(domains, members)))
        for term, field, value in (("events.phase", "producer", {"namespace": "sapphire.ai", "bit": 5}),
                                   ("actor.by_role", "signature", "Actor.by_role(key) -> Actor"),
                                   ("stage.ui.bind_panel", "required_grants", []),
                                   ("mounts.mount", "requires_result", "Events.mount_change"),
                                   ("stage.foley.contacts", "required_grants", []),
                                   ("fsm.start", "migration_target", "Timeline.start"),
                                   ("save.kv_set", "complete_input_barrier", False)):
            trial = {**members, term: dict(members[term], **{field: value})}
            self.assertNotEqual(expected, list(api.surface_lines(api.surface_records(domains, trial))))

    def test_review_matches_checked_identity_and_never_writes(self):
        command = [sys.executable, "-ISB", api.__file__, "--review-surface"]
        original = api.SURFACE.read_bytes()
        self.assertEqual(subprocess.check_output(command).splitlines(), original.splitlines())
        groups = json.loads(subprocess.check_output([*command, "--json"]))
        self.assertEqual(len(groups), 56)
        self.assertEqual(sum(len(group["terms"]) for group in groups.values()), 2219)
        actor = groups["sapphire.actor"]["terms"]
        self.assertEqual(actor["actor.by_role"], actor["sapphire.actor.by_role"])
        self.assertEqual(actor["actor.by_role"]["signature"], "Actor.by_role(key) -> Actor?")
        panel = groups["Stage.ui"]["terms"]["stage.ui.bind_panel"]
        self.assertEqual(panel["signature"], "Stage.ui.bind_panel(panel, fields) -> ()")
        self.assertEqual(panel["required_grants"], [{"bit": 0, "namespace": "Stage.sim_read"},
                                                    {"bit": 5, "namespace": "Stage.ui"}])
        self.assertEqual(groups["sapphire.events"]["terms"]["events.action_pressed"]["subscription_bit"], 202)
        self.assertEqual(api.SURFACE.read_bytes(), original)
        with patch.object(Path, "read_bytes", return_value=original + original.splitlines(True)[0]), \
                self.assertRaisesRegex(ValueError, "repetition"):
            api.inventory()


if __name__ == "__main__":
    unittest.main()
