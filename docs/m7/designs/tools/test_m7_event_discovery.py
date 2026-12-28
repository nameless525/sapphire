"""Cross-check producer browsing and exact event hints against the reviewed D35 inventory."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check, m7_api as api, m7_needs as needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api as api
    import m7_needs as needs


class ProducerDiscovery(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.index = api.inventory()
        domains, members = cls.index
        owners = dict.fromkeys(name for row in domains for name in (row["namespace"], *row["modules"]))
        cls.browse = {r["owner"]: r for r in api.browse_members(owners)}
        cls.events = {key: row for key, row in members.items()
                      if row.get("event", "").casefold() == key and "migration_target" not in row}

    def test_every_producer_and_direct_site_matches_exact_event_discovery(self):
        names = [row["event"] for row in self.events.values()]
        exact = {r["query"]: r["results"][0] for r in api.search_many(names)}
        counts = {"sim": 0, "stage": 0}
        for owner, group in self.browse.items():
            expected = sorted(name for name, row in exact.items()
                              if owner in (row["producer"]["module"], row["producer"]["namespace"]))
            self.assertEqual([item["event"] for item in group["produced_events"]], expected)
            for item in group["produced_events"]:
                name = item["event"]
                row = exact[name]
                mode = row["mode"]
                if owner == item["producer"]["module"]:
                    counts[mode] += 1
                self.assertEqual(item["producer"]["source"], group["source"])
                self.assertEqual(group["mode"], mode)
                grants = "rule_when_grants" if mode == "sim" else "required_grants"
                for key in ("source", "producer", "subscription_bit", grants, "event_note", "keyed_result"):
                    self.assertEqual(item.get(key), row.get(key), (name, key))
                self.assertEqual(item["registration"], api.registration_hint(row))
                sites = [{k: site[k] for k in ("starter", "mode", "source", "line", "column")}
                         for site in row["starter_sites"]]
                self.assertEqual(item["starter_sites"], sites, name)
                if name != "Stage.events.craft_station_beat":
                    self.assertNotIn(name, group["members"])
                    self.assertNotIn(name, group["starter_sites"])
        self.assertEqual(counts, {"sim": 131, "stage": 11})
        self.assertEqual(sum(row["subscription_bit"] is None for row in exact.values()), 0)

    def test_real_members_and_migrations_win_over_signal_suggestions(self):
        inputs = {}
        for row in self.events.values():
            event, producer = row["event"], row["producer"]
            for owner in (producer["module"], producer["namespace"]):
                inputs[owner + "." + event.rsplit(".", 1)[1]] = event
        hints = []
        reports = api.search_many(inputs, hints=hints)
        hits, cache = set(), {}
        for (term, expected), report, suggestions in zip(inputs.items(), reports, hints):
            self.assertEqual(report["query"], term)
            if term.casefold() in self.index[1]:
                hits.add(term)
                self.assertEqual(suggestions, [])
                self.assertEqual(report["results"][0]["canonical_member"],
                                 self.index[1][term.casefold()]["canonical_member"])
                continue
            self.assertEqual(report["results"], [])
            self.assertEqual(suggestions, [expected], term)
            with self.assertRaises(ValueError):
                api.grant_member(term, self.index[1], self.events[expected.casefold()]["mode"], hint_cache=cache)
        self.assertEqual(len(inputs) - len(hits), 264)
        self.assertEqual(hits, {
            "Actor.breakthrough", "sapphire.actor.breakthrough", "Combat.boss_phase",
            "sapphire.combat.boss_phase", "Craft.contraption_state", "sapphire.craft.contraption_state",
            "Stage.narrative.dialogue_turn", "Stage.narrative.vo_fallback_tier",
            "Stage.events.craft_station_beat",
        })

    def test_exact_producer_hints_require_no_extra_indexes_or_starter_reads(self):
        queries = ["Combat.phase", "mounts.MOUNT_result", "Entity.sdf_carved", "sapphire.world.beat",
                   "Stage.sim_read.tick_receipts", "Stage.anim.sequence_ready", "Combat.phase"]
        hints = []
        with patch.object(api, "inventory", wraps=api.inventory) as inventory, \
                patch.object(api, "starter", side_effect=AssertionError), \
                patch.object(api, "_spellings", side_effect=AssertionError):
            rows = api.search_many(queries, hints=hints)
        inventory.assert_called_once()
        self.assertTrue(all(not row["results"] for row in rows))
        self.assertEqual(hints, [["Events.phase"], ["Events.mount_result"], ["Events.sdf_carved"],
                                 ["Events.beat"], ["Stage.events.tick_receipts"],
                                 ["Stage.events.sequence_ready"], ["Events.phase"]])
        hints[0].clear()
        self.assertEqual(hints[-1], ["Events.phase"])

    def test_no_cross_mode_sibling_spurious_or_migration_candidate(self):
        for mode, queries in (
            ("sim", ["Stage.anim.sequence_ready", "Ticks.beat", "Combat.phas", "Coop.coop_action",
                     "Quest.phase", "Combat:phase", "Combat.phase(ev)", "Combatt.phase"]),
            ("stage", ["Combat.phase", "Stage.anim.tick_receipts", "Stage.sequence_ready"]),
            ("legacy", ["Combat.phase", "Stage.ui.frame_ui"]),
        ):
            hints = []
            rows = api.search_many(queries, mode, hints=hints)
            self.assertEqual(hints, [[] for _ in queries])
            self.assertFalse(any(row["results"] for row in rows))

    def test_when_accepts_only_public_keys_even_for_producers_with_real_commands(self):
        members = self.index[1]
        for row in self.events.values():
            event, mode, producer = row["event"], row["mode"], row["producer"]
            if mode == "stage" and not row["registration"].startswith("Stage.events.when("):
                self.assertIn("--members Stage.events", api.when_key_error(event, members, mode))
                continue
            self.assertIsNone(api.when_key_error(event, members, mode))
            for receiver in {producer["module"], producer["namespace"], row["namespace"]}:
                key = receiver + "." + event.rsplit(".", 1)[1]
                if key != event:
                    self.assertIn(f"Check {event}.", api.when_key_error(key, members, mode), key)
            self.assertIn(f"Check {event}.", api.when_key_error(event.lower(), members, mode))
        self.assertEqual(api.grant_member("Combat.boss_phase", members, "sim")["canonical_member"], "Combat.boss_phase")

    def test_registration_hints_are_specific_to_the_receiver_mode_and_registration(self):
        members = self.index[1]
        for key, expected in (
            ("Quest.complete", "Events.quest_completed"), ("sapphire.quest.failed", "Events.quest_failed"),
            ("Events.quest_falied", "Events.quest_failed"), ("Events.coop_action", "Events.coop_action_rpc"),
            ("Stage.events.scene_akc", "Stage.events.scene_ack"),
        ):
            mode = "stage" if key.startswith("Stage.") else "sim"
            self.assertIn(f"Check {expected}.", api.when_key_error(key, members, mode), key)
        for mode, owner, keys in (
            ("sim", "Events", ["Stage.anim.sequence_ready", "Stage.events.timeline", "Quest.phase", "Ticks.beat",
                               "Events.emti", "Events.emit", "Combat.damage", "Combatt.phase", "Events.quest"]),
            ("stage", "Stage.events", ["Events.phase", "Combat.phase", "Stage.events.tick_receipt",
                                       "Stage.sequence_ready", "Stage.ui.frame_ui", "Stage.events.wheh",
                                       "Stage.anim.timeline"]),
        ):
            for key in keys:
                error = api.when_key_error(key, members, mode)
                self.assertIn(f"m7_api.py --members {owner}", error)
                self.assertNotIn("Check ", error)
                self.assertNotIn("Try --find", error)

    def test_unique_event_ending_is_discoverable_without_granting_or_breaking_ties(self):
        key, event = "Events.action_press", "Events.action_pressed"
        hints = []
        reports = api.search_many([key, "Events.is_subscrib"], "sim", hints=hints)
        self.assertFalse(any(row["results"] for row in reports))
        self.assertEqual(hints, [[event], []])
        members = self.index[1].copy()
        with self.assertRaises(ValueError):
            api.grant_member(key, members, "sim")
        # The same edit could mean either filed or failed in this synthetic inventory.
        other = "Events.quest_filed"
        members[other.casefold()] = dict(members["events.quest_failed"], canonical_member=other, event=other)
        self.assertIn("--members Events", api.when_key_error("Events.quest_faled", members, "sim"))

    def test_real_edits_point_at_the_key_and_never_expose_partial_grants(self):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            self.skipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            self.skipTest(str(error))
        cases = [
            ("beacon", "Events.quest_completed", "Quest.completed", 18, 11),
            ("sim", "Events.phase", "Combat.phase", 3, 11),
            ("whistle", "Events.action_pressed", "Events.action_press", 3, 11),
            ("scene", "Stage.events.sequence_ready", "Stage.anim.sequence_ready", 3, 19),
        ]
        with tempfile.TemporaryDirectory() as work:
            jobs = []
            for name, event, typo, _, _ in cases:
                path = Path(work, name + ".luau")
                path.write_text(api.starter(name).replace(event, typo, 1), encoding="utf-8")
                jobs.append((name, path))
            for batch in (needs.batch(jobs, "unused"), needs.batch((None, path) for _, path in jobs)):
                self.assertFalse(batch["ok"])
                for (_, event, typo, line, column), report in zip(cases, batch["results"]):
                    self.assertEqual((report["ok"], report["phase"]), (False, "grants"), report)
                    self.assertFalse(report.keys() & {"grants", "namespace_mask", "sites"})
                    issue, = report["diagnostics"]
                    self.assertEqual((issue["line"], issue["column"]), (line, column))
                    self.assertIn(f"got '{typo}'. Check {event}.", issue["message"])

    def test_cli_hints_stay_out_of_json_and_fail_closed_on_review_errors(self):
        command = [sys.executable, "-ISB", api.__file__, "--find", "Combat.phase"]
        plain = subprocess.run(command, capture_output=True, text=True)
        self.assertEqual((plain.returncode, plain.stdout), (1, ""))
        self.assertIn("Check Events.phase.", plain.stderr)
        data = subprocess.run([*command, "--json"], capture_output=True, text=True)
        self.assertEqual((data.returncode, data.stderr, json.loads(data.stdout)), (1, "", []))
        hints = []
        with patch.object(Path, "read_bytes", return_value=b""), self.assertRaisesRegex(ValueError, "Unreviewed"):
            api.search_many(["Combat.phase", "Events.phase"], hints=hints)
        self.assertEqual(hints, [])


if __name__ == "__main__":
    unittest.main()
