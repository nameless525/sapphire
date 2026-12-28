"""Exact recommendations on misses remain separate from published uses."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_api as api, m7_context as context, m7_needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api as api
    import m7_context as context
    import m7_needs


class Suggestions(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.lookup = context.StarterUses(scope=True)

    def test_whistle_actor_edit_is_separate_from_published_uses(self):
        terms = ["Events.action_pressed", "Coop.player_actor", "Actor.is_alive"]
        query = [sys.executable, "-ISB", context.__file__, "--scope", "--mode", "sim", "--using", *terms]
        plain = subprocess.run(query, capture_output=True, text=True)
        data = subprocess.run([*query, "--json"], capture_output=True, text=True)
        self.assertEqual((plain.returncode, plain.stderr, data.returncode, data.stderr), (1, "", 1, ""))
        report = json.loads(data.stdout)
        self.assertEqual(report, self.lookup.find("sim", terms))
        self.assertEqual((report["status"], report["missing"]), ("no_direct_use", ["Coop.player_actor"]))
        self.assertFalse({"edits", "grants", "namespace_mask"} & report.keys())
        hint, = report["fixture_suggestions"]
        self.assertEqual(hint["starter"], "whistle")
        self.assertEqual(hint["direct_requested"], terms[:1])
        self.assertEqual(hint["adds"], terms[1:])
        self.assertIn("--scope --edit whistle", hint["inspect"])
        for text in (hint["inspect"], hint["replacement"], report["discovery"], report["scope"]):
            self.assertIn(text, plain.stdout)
        hint["adds"].clear()
        again = self.lookup.find("sim", [terms[0], terms[2]])
        self.assertEqual(again["status"], "no_joint_use")
        self.assertEqual(again["fixture_suggestions"][0]["adds"], terms[1:])

    def test_suggestions_only_cover_the_verified_receiver_and_transaction(self):
        for terms in ("Events.beat World.tick", "Events.objective_changed Quest.state",
                      "Stage.events.tick_receipts Stage.material.bind_receipt",
                      "Events.action_pressed Actor.is_alive Actor.health",
                      "Events.mount_result :where", "Events.phase Tx.run :atomic :priority",
                      "Events.phase tx:check :atomic", "Events.phase :atomic", "Actor.is_alive"):
            mode = "stage" if terms.startswith("Stage.") else "sim"
            with self.subTest(terms=terms):
                report = self.lookup.find(mode, terms.split())
                self.assertNotIn("fixture_suggestions", report)
                if "tx:check" in terms or "Tx.run" in terms:
                    self.assertIn("cannot nest", " ".join(report["notes"]))
        names = [s["starter"] for s in self.lookup.find("sim", ["Events.phase", ":priority"])["fixture_suggestions"]]
        self.assertEqual(names, ["atomic", "sim"])

    def test_misses_retain_quest_occurrences_keyed_results_and_real_handler_names(self):
        for event, command, incompatible in (
                ("Events.quest_completed", "Quest.complete", True),
                ("Events.action_pressed", "Quest.advance", True),
                ("Events.quest_started", "Quest.advance", False),
                ("Stage.events.sequence_ready", "Stage.input.play_haptic", False),
                ("Stage.events.craft_station_beat", "Stage.input.play_haptic", False),
                ("Stage.events.tick_receipts", "Stage.input.play_haptic", True),
                ("Stage.events.sequence_ready", "Stage.ui.request_consent_dialog", True)):
            mode = "stage" if event.startswith("Stage.") else "sim"
            with self.subTest(event=event, command=command):
                report = self.lookup.find(mode, [event, command])
                self.assertNotIn("edits", report)
                self.assertEqual(f"{event} cannot supply" in context._using_text(report), incompatible)
                fields = report["requirements"][command]
                if mode == "sim":
                    self.assertEqual(fields["quest_events"], ["Events.quest_started", "Events.objective_changed"])
                    self.assertTrue(fields["complete_input_barrier"])
                    self.assertIn(fields["signature"], context._using_text(report))
                    self.assertIn("complete confirmed inputs", fields["prerequisite"])
                    fields["quest_events"].clear()
                elif command == "Stage.input.play_haptic":
                    self.assertEqual(fields["requires_handler"], "Stage.events.when")
                    self.assertEqual(fields["definition_dependencies"], ["Stage.define.input_map"])
                    fields["definition_dependencies"].clear()
        keyed = self.lookup.find("sim", ["Events.mount_result", ":where"])
        note = keyed["requirements"]["Events.mount_result"]["keyed_result"]
        self.assertIn("Omit :where and :cooldown", note)
        self.assertIn(note, context._using_text(keyed))

    def test_same_size_source_and_template_changes_retire_suggestions(self):
        terms = ["Events.action_pressed", "Coop.player_actor"]
        starter = api.starter
        template = api.author_template

        def changed(name, **kwargs):
            source = starter(name, **kwargs)
            return source.replace("local err", "local why") if name == "whistle" else source

        def missing(name):
            before, after = template(name)
            return before.replace("player_actor", "player_wrong"), after

        for stale in (patch.object(api, "starter", side_effect=changed),
                      patch.object(api, "author_template", side_effect=missing)):
            with stale:
                report = context.StarterUses(scope=True).find("sim", terms)
                self.assertEqual(report["status"], "no_direct_use")
                self.assertNotIn("fixture_suggestions", report)
        self.assertIn("fixture_suggestions", context.StarterUses().find("sim", terms))

    def examples(self):
        yield ["Events.action_pressed", "Coop.player_actor"], "whistle", "0x0A008005"
        for bits in range(1, 8):
            steps = [term for i, term in enumerate((":cooldown", ":priority", ":confirmed_only")) if bits & 1 << i]
            for name, member in (("sim", "Tx.run"), ("atomic", ":atomic")):
                yield ["Events.phase", member, *steps], name, "0x08008060"

    def test_exact_replacements_cover_each_added_name_once(self):
        for name, digest in context.EDIT_EXAMPLES.items():
            lines = api.starter(name).removesuffix("\n").split("\n")
            self.assertEqual(context._example_digest(lines, api.author_template(name)), digest, name)
        for terms, name, _ in self.examples():
            with self.subTest(terms=terms):
                report = self.lookup.find("sim", terms)
                hint, = report["fixture_suggestions"]
                self.assertEqual(hint["starter"], name)
                source = api.starter(name)
                self.assertEqual(source.count(hint["replace"]), 1)
                changed = source.replace(hint["replace"], hint["replacement"])
                before = {site["member"] for site in api.literal_sites(source)}
                after = [site["member"] for site in api.literal_sites(changed)]
                self.assertTrue(set(terms).issubset(after))
                self.assertEqual([term for term in after if term not in before], hint["adds"])

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict edit witnesses")
    def test_real_strict_analysis_of_every_suggested_edit(self):
        with tempfile.TemporaryDirectory() as directory:
            jobs, masks = [], []
            for terms, name, mask in self.examples():
                hint, = self.lookup.find("sim", terms)["fixture_suggestions"]
                path = Path(directory, f"{name}-{len(jobs)}.luau")
                path.write_text(api.starter(name).replace(hint["replace"], hint["replacement"]), encoding="utf-8")
                jobs.append((name, path))
                masks.append(mask)
            result = m7_needs.batch(jobs, analyzer=os.environ["LUAU_ANALYZER"])
            self.assertTrue(result["ok"], [row for row in result["results"] if not row["ok"]])
            self.assertEqual([row["namespace_mask"] for row in result["results"]], masks)


if __name__ == "__main__":
    unittest.main()
