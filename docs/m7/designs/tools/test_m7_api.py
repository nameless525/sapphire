"""Check event grants and redirects against the public D35 inventory."""
import json
from io import StringIO
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_api
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api


class EventDiscovery(unittest.TestCase):
    def test_builder_receivers_are_exact_and_sim_only(self):
        for domain, names in [
            ("sapphire.flow", "where cooldown priority confirmed_only atomic run"),
            ("sapphire.query", "filter filter_hostile filter_alive sort_by top_k each first nearest "
                               "count exists min_by max_by to_mask64 to_actor_mask"),
        ]:
            for name in names.split():
                with self.subTest(name=name):
                    term = ":" + name
                    row, = m7_api.search(term)
                    self.assertEqual(row["namespace"], domain)
                    self.assertEqual(list(m7_api.search(term + "()", "sim")), [row])
                    self.assertFalse(list(m7_api.search(term, "stage")))
        for miss in (":wher", ":each_row", ":filter_*", ":filter_friend", "::where", ":when",
                     ":check", "Rule.atomic", "Rule:atomic", "Query.each", "Query:each",
                     "sapphire.flow.where", "sapphire.query.filter_alive", "Rule.do", "Fsm.when",
                     "Fsm.cancel", "Fsm.is_running", "Fsm.transit", "Fsm:transition"):
            self.assertFalse(list(m7_api.search(miss)), miss)

    def test_builder_cli_accepts_exact_receivers_and_rejects_static_forms(self):
        command = [sys.executable, "-ESB", "-X", "utf8", m7_api.__file__, "--json", "--find"]
        for valid, invalid, domain in [(":atomic", "Rule.atomic", "sapphire.flow"),
                                       (":each", "Query.each", "sapphire.query")]:
            row, = json.loads(subprocess.check_output([*command, valid], text=True))
            self.assertEqual(row["namespace"], domain)
            miss = subprocess.run([*command, invalid], capture_output=True, text=True)
            self.assertEqual(miss.returncode, 1)
            self.assertEqual(json.loads(miss.stdout), [])

    def test_every_declared_sim_hook_routes_to_its_producer(self):
        domains, members = m7_api.inventory()
        declared = {}
        for row in domains:
            if row["mode"] == "sim":
                hooks = row["description"].partition("hooks:")[2]
                for name in re.findall(r"`([a-z]\w*)`", hooks):
                    declared["Events." + name] = row["namespace"]
        indexed = {row["event"]: row["producer"]["namespace"]
                   for row in members.values() if "event" in row and row["mode"] == "sim"}
        self.assertEqual(indexed, declared)

    def test_event_grants_and_payload_sources(self):
        lines = m7_api.D35.read_text(encoding="utf-8").splitlines()
        for name, module, bit, subscription in [
            ("phase", "Combat", 6, 120), ("beat", "World", 0, 0),
            ("action_pressed", "Coop", 25, 202), ("mount_result", "Mounts", 24, 181),
            ("tame_complete", "Mounts", 24, 183),
            ("affordance_result", "Ai", 5, 26),
            ("fact_learned", "Social", 9, 65), ("road_ambush", "Nav", 4, 22),
            ("thermoreg_band", "Actor", 2, 13), ("dungeon_floor_ready", "Craft", 23, 134),
            ("coop_roster_changed", "Coop", 25, 201), ("coop_vote_resolved", "Coop", 25, 198),
        ]:
            with self.subTest(name=name):
                event = "Events." + name
                row, = m7_api.search(event)
                self.assertEqual(row["event"], event)
                self.assertEqual((row["namespace"], row["bit"]), ("sapphire.events", 15))
                self.assertEqual(row["subscription_bit"], subscription)
                producer = row["producer"]
                namespace = "sapphire." + module.lower()
                self.assertEqual((producer["module"], producer["bit"]), (module, bit))
                self.assertEqual(producer["namespace"], namespace)
                path, number = producer["source"].split("#L")
                self.assertEqual(m7_api.m7.D.parent / path, m7_api.D35)
                self.assertIn(f"`{name}`", lines[int(number) - 1].split("hooks:")[1])
                self.assertEqual(row["rule_when_grants"], [
                    {"namespace": "sapphire.flow", "bit": 27},
                    {"namespace": "sapphire.events", "bit": 15},
                    {"namespace": namespace, "bit": bit},
                ])

    def test_only_qualified_sim_events_get_producer_metadata(self):
        row, = m7_api.search("fact_learned")
        self.assertEqual(row["namespace"], "sapphire.social")
        for term in ("Events", "Events.emit", "tx:check", "Stage.events.when"):
            row, = m7_api.search(term)
            self.assertNotIn("event", row)
            self.assertNotIn("rule_when_grants", row)
        for term in ("Events.fact_learne", "Social.fact_learned", "Events.FactId",
                     "Stage.events.phase", "Events.scene_ack", "Events.coop_actio",
                     "Combat.actors_in_radius", "Stage.narrative.skip_current_lin"):
            self.assertFalse(list(m7_api.search(term)), term)

    def test_static_registration_uses_the_event_grants(self):
        event, = m7_api.search("Events.parry_clash")
        expected = event["rule_when_grants"]
        self.assertEqual([g["bit"] for g in expected], [27, 15, 6])
        expansion = "Rule.when(Events.parry_clash):run(fn)"
        command = [sys.executable, "-ESB", "-X", "utf8", m7_api.__file__, "--find"]
        for name in ("Combat.on_parry_clash", "sapphire.combat.on_parry_clash"):
            row, = json.loads(subprocess.check_output([*command, name, "--json"], text=True))
            self.assertEqual((row["namespace"], row["bit"]), ("sapphire.combat", 6))
            self.assertEqual(row["grant_context"], "Combat.on_parry_clash")
            self.assertEqual(row["expansion"], expansion)
            self.assertEqual(row["required_grants"], expected)
            self.assertNotIn("event", row)
            self.assertEqual(list(m7_api.search(name + "()", "sim")), [row])
            self.assertFalse(list(m7_api.search(name, "stage")))
        text = subprocess.check_output([*command, "Combat.on_parry_clash"], text=True)
        self.assertIn(expansion, text)
        for grant in expected:
            self.assertIn(f"{grant['namespace']} (bit {grant['bit']})", text)
        for name in ("Combat", "Combat.request_clash", "Combat.register_damage_formula",
                     "Economy.on_price_eval", "Events.parry_clash"):
            row, = m7_api.search(name)
            self.assertNotIn("required_grants", row)
            self.assertNotIn("expansion", row)
        for name in ("Combat.parry_clash", "Combat.on_parry_deflect", "Events.on_parry_clash"):
            self.assertFalse(list(m7_api.search(name)))

    def test_static_registration_requires_a_matching_d35_declaration_and_producer(self):
        source = m7_api.D35.read_text(encoding="utf-8")
        for before, after in [
            ("`Combat.on_parry_clash(fn)`", "`Combat.on_other(fn)`"),
            ("expands to `Rule.when(Events.parry_clash)", "expands to `Rule.when(Events.phase)"),
            ("`sapphire.events` and `sapphire.combat`", "`sapphire.events` and `sapphire.actor`"),
            ("`parry_deflect`, `parry_clash`", "`parry_deflect`"),
        ]:
            with self.subTest(before=before), \
                    patch.object(Path, "read_text", return_value=source.replace(before, after, 1)), \
                    self.assertRaisesRegex(ValueError, "Combat.on_parry_clash"):
                m7_api.inventory()

    def test_idl_alias_requires_one_distinct_public_declaration(self):
        command = [sys.executable, "-ESB", "-X", "utf8", m7_api.__file__, "--find"]
        for alias, mode, owners in [
            ("sapphire.flow.start", "sim", ("Timeline", "StateMachine")),
            ("sapphire.flow.define", "sim", ("Timeline", "StateMachine")),
            ("sapphire.define.actor", "cook", ("Define", "Ref")),
        ]:
            namespace, verb = alias.rsplit(".", 1)
            for owner in owners:
                row, = m7_api.search(f"{owner}.{verb}", mode)
                self.assertEqual(row["namespace"], namespace)
            self.assertFalse(list(m7_api.search(alias.upper() + "()", mode)))
            miss = subprocess.run([*command, alias, "--json"], capture_output=True, text=True)
            self.assertEqual(miss.returncode, 1)
            self.assertEqual(json.loads(miss.stdout), [])
        for alias, canonical in [("sapphire.flow.cancel", "Timeline.cancel"),
                                 ("sapphire.flow.transition", "StateMachine.transition"),
                                 ("sapphire.entity.pos", "Entity.pos"),
                                 ("sapphire.craft.dungeon_floor", "Craft.dungeon_floor")]:
            row, = m7_api.search(canonical)
            self.assertEqual(list(m7_api.search(alias)), [row])

    def test_shared_domain_aliases_preserve_module_and_receiver_spelling(self):
        for alias, canonical in [("sapphire.events.check", "tx:check"),
                                 ("sapphire.events.require", "tx:require"),
                                 ("sapphire.events.run", "Tx.run"),
                                 ("sapphire.flow.when", "Rule.when"),
                                 ("sapphire.flow.cancel", "Timeline.cancel"),
                                 ("sapphire.flow.transition", "StateMachine.transition"),
                                 ("sapphire.world.sec", "Ticks.sec")]:
            with self.subTest(alias=alias):
                row, = m7_api.search(alias)
                self.assertEqual(row["canonical_member"], canonical)
                self.assertEqual(list(m7_api.search(canonical)), [row])
                grant, = m7_api.estimate_grants([canonical], "sim")["grants"]
                self.assertEqual(grant["members"], [canonical])
                with self.assertRaisesRegex(ValueError, "exact Luau member"):
                    m7_api.estimate_grants([alias], "sim")

    def test_redirects_preserve_the_canonical_row(self):
        for alias, target in [
            ("Query.actors_in_radius", "Query.actors_near"),
            ("actors_in_radius", "Query.actors_near"),
            ("sapphire.combat.request_combat_contact()", "Combat.request_clash"),
            ("Combat.request_combat_contact", "Combat.request_clash"),
            ("stage.narrative.skip_current_line", "Stage.narrative.request_line_skip"),
            ("Stage.narrative.dialogue_turn", "Stage.events.dialogue_turn"),
            ("Stage.narrative.vo_fallback_tier", "Stage.events.vo_fallback_tier"),
            ("Events.coop_action", "Events.coop_action_rpc"),
            ("Fsm", "StateMachine"),
            ("Fsm.transition", "StateMachine.transition"),
            ("fsm.start()", "StateMachine.start"),
            ("Fsm.define", "StateMachine.define"),
            ("Fsm.current", "StateMachine.current"),
            ("Fsm.ticks_in_state", "StateMachine.ticks_in_state"),
            ("Fsm.is", "StateMachine.is"),
            ("Fsm.state_of", "StateMachine.state_of"),
            (":do", ":run"),
            (".do", ":run"),
            (":do_actions", ":run"),
        ]:
            with self.subTest(alias=alias):
                original, = m7_api.search(target)
                redirect, = m7_api.search(alias)
                self.assertEqual(redirect, dict(original, migration_target=target))
                other_mode = "stage" if original["mode"] == "sim" else "sim"
                self.assertFalse(list(m7_api.search(alias, other_mode)))
        self.assertEqual(len(m7_api.catalog()), 56)

    def test_m6_migrations_are_discovery_only_and_link_to_live_sim_members(self):
        index = m7_api.inventory()
        entries = {key: row for key, row in index[1].items() if row["mode"] == "legacy"}
        self.assertEqual(len(entries), 24)
        self.assertEqual({key for key in entries if not key.startswith("sapphire.")},
                         {"on_phase", "on_move", "on_hit", "on_defeat", "on_beat"})
        lines = m7_api.D35.read_text(encoding="utf-8").splitlines()
        for key, row in entries.items():
            with self.subTest(key=key):
                line = lines[int(row["source"].split("#L")[1]) - 1]
                self.assertIn(f"`{key.removeprefix('sapphire.')}`", line)
                self.assertIn(row["migration_signature"], line)
                self.assertIn(row["migration_note"], line)
                m7_api.estimate_grants([row["migration_target"]], "sim", index=index)
                with self.assertRaisesRegex(ValueError, "Migrate"):
                    m7_api.estimate_grants([key], "sim", index=index)
        for key, target, note in [("sapphire.position", "Entity.pos(Actor)", "Actor reads"),
                                  ("sapphire.random", "Rng.unit", "random sequence"),
                                  ("on_phase", "Events.phase", "ev.actor")]:
            row, = m7_api.search(key, "legacy")
            self.assertEqual(row["migration_target"], target)
            self.assertIn(note, row["migration_note"])
            self.assertFalse(list(m7_api.search(key, "sim")))
        for miss in ("health", "sapphire.on_phase", "sapphire.pos", "sapphire.phase"):
            self.assertFalse(list(m7_api.search(miss, "legacy")))

    def test_legacy_examples_follow_the_exact_v4_target_without_changing_permissions(self):
        legacy = [k for k, row in m7_api.inventory()[1].items() if row["mode"] == "legacy"]
        migrations = m7_api.search_many(legacy, "legacy")
        targets = [report["results"][0]["migration_target"] for report in migrations]
        for old, new in zip(migrations, m7_api.search_many(targets, "sim")):
            with self.subTest(old=old["query"]):
                row, = old["results"]
                target, = new["results"]
                self.assertEqual((row["mode"], row["bit"]), ("legacy", 18))
                self.assertEqual(row["starter_sites"], target["starter_sites"])
                self.assertTrue(all(site["mode"] == "sim" for site in row["starter_sites"]))
                self.assertEqual(row.get("starter_example"), target.get("starter_example"))
                self.assertNotIn("namespace_mask", row)
                self.assertNotIn("rule_when_grants", row)
        text = subprocess.check_output([sys.executable, "-ISB", m7_api.__file__, "--mode", "legacy",
                                        "--find", "sapphire.flag"], text=True)
        self.assertIn("Migrate sapphire.flag to World.flag", text)
        self.assertIn("v4 migration example · Sim starter", text)
        self.assertIn(m7_api.starter("ward"), text)

    def test_flat_notes_describe_the_selected_entry(self):
        names = ("flag", "set_flag", "board", "set_board", "tick", "mark", "random")
        responses = m7_api.search_many(["sapphire."+n for n in names], "legacy")
        notes = {n: a["results"][0]["migration_note"] for n, a in zip(names, responses)}
        for n in ("flag", "set_flag"):
            for term in ("one-based", "names", "signed 32-bit", "truthy", "snapshot", "Ward"):
                self.assertIn(term, notes[n])
            self.assertNotIn("slots", notes[n])
            self.assertNotIn("checksum", notes[n])
        for n in ("board", "set_board"):
            self.assertIn("0–63", notes[n])
            self.assertIn("roll back", notes[n])
        self.assertIn("tick", notes["tick"])
        self.assertIn("checksum", notes["mark"])
        self.assertIn("sequence", notes["random"])

    def test_stage_sequence_surface(self):
        for owner, names in [
            ("Stage.anim", ("start_scene", "set_scene_tempo", "set_scene_intensity", "stop_scene")),
            ("Stage.events", ("when", "sequence_ready", "scene_ack")),
        ]:
            for name in names:
                with self.subTest(name=name):
                    row, = m7_api.search(f"{owner}.{name}", "stage")
                    self.assertEqual(row["namespace"], owner)
                    self.assertNotIn("rule_when_grants", row)

    def test_stage_photo_inventory_matches_the_studio_surface(self):
        design = m7_api.m7.design_path("m7-d43-firstperson-foley-variety-photo-ops.md")
        surface, = re.findall(r"`Stage\.photo\.\{([^}]+)\}`", design.read_text(encoding="utf-8"))
        names = [name.strip() for name in surface.split(",")]
        owner, = m7_api.search("Stage.photo", "stage")
        self.assertEqual(owner["bit"], 12)
        self.assertFalse(owner["wasm"])
        _, members = m7_api.inventory()
        self.assertCountEqual(["stage.photo." + name for name in names],
                              [key for key in members if key.startswith("stage.photo.")])
        for name, returns in [("enter", "SapphireError?"), ("exit", "SapphireError?"),
                              ("is_active", "boolean"), ("is_paused", "boolean")]:
            with self.subTest(name=name):
                term = f"Stage.photo.{name}()"
                row, = m7_api.search(term, "stage")
                if name == "enter":
                    self.assertEqual(row["requires_handler"], "Stage.events.frame_ui")
                else:
                    self.assertEqual(row, dict(owner, canonical_member=f"Stage.photo.{name}", starter_sites=[]))
                self.assertIn(f"`{name}() -> {returns}`", owner["description"])
                self.assertFalse(list(m7_api.search(term, "sim")))
        for miss in ("Stage.photo.pause", "Stage.photo.is_pause", "Stage.photo.enter(slot)"):
            self.assertFalse(list(m7_api.search(miss)), miss)

    def test_stage_example_masks_include_context_grants(self):
        d2 = m7_api.m7.design_path("m7-d2-multi-actor-scenes.md")
        scene = m7_api.scene_example(m7_api.luau_blocks(d2))
        presentation = m7_api.receipt_example(m7_api.examples())
        listener = presentation[presentation.index("Stage.events.tick_receipts("):]
        _, members = m7_api.inventory()
        # Only inspect the literal sites in the two published examples.
        for path, body, expected in [(d2, scene, 0x208), (m7_api.D35, listener, 0x221),
                                     (m7_api.D35, presentation, 0x2221)]:
            mask = 0
            names = re.findall(r"\bStage\.\w+\.\w+", body)
            for name in names:
                row = members[name.casefold()]
                self.assertEqual(row["mode"], "stage")
                mask |= 1 << row["bit"]
                for grant in row.get("required_grants", []):
                    mask |= 1 << grant["bit"]
            self.assertEqual(mask, expected)
            self.assertIn(f"`0x{mask:08X}`", path.read_text(encoding="utf-8"))
            estimate = m7_api.estimate_grants(names, "stage")
            self.assertEqual(estimate["namespace_mask"], f"0x{mask:08X}")
            self.assertEqual(estimate["combined_mask"], f"0x{mask:08X}00000000")
            self.assertEqual(estimate["stage_event_mask"], f"0x{12 if path == d2 else 1:016X}")
            self.assertEqual([s["event"] for s in estimate["subscriptions"]],
                             ["Stage.events.scene_ack", "Stage.events.sequence_ready"] if path == d2
                             else ["Stage.events.tick_receipts"])

    def test_required_grants_are_specific_to_member_and_context(self):
        _, members = m7_api.inventory()
        for context, terms, expected in [
            ("Actor filters", (":filter_alive", ":filter_hostile"),
             [("sapphire.query", 12), ("sapphire.actor", 2)]),
            ("Entity.pos(Actor)", ("Entity.pos", "Entity.pos(Actor)", "sapphire.entity.pos"),
             [("sapphire.entity", 1), ("sapphire.actor", 2)]),
            ("D2 scene control", ("Stage.events.scene_ack", "Stage.events.sequence_ready",
                                  "Stage.anim.start_scene", "Stage.anim.set_scene_tempo",
                                  "Stage.anim.set_scene_intensity", "Stage.anim.stop_scene"),
             [("Stage.events", 9), ("Stage.anim", 3)]),
        ]:
            for term in terms:
                row = members[term.casefold()]
                self.assertEqual(row["grant_context"], context)
                self.assertEqual(row["required_grants"], [dict(namespace=n, bit=b) for n, b in expected])
            command = [sys.executable, "-ESB", "-X", "utf8", m7_api.__file__, "--find", terms[0]]
            output = subprocess.check_output(command, text=True)
            self.assertIn(context, output)
            for namespace, bit in expected:
                self.assertIn(f"{namespace} (bit {bit})", output)
            result, = json.loads(subprocess.check_output([*command, "--json"], text=True))
            sites = result.pop("starter_sites")
            self.assertEqual(bool(result.pop("starter_example", None)), bool(sites))
            self.assertEqual(bool(sites), context != "Entity.pos(Actor)")
            self.assertEqual(result, members[terms[0].casefold()])
        for term in ("Query", ":filter", ":each", "Query.actors_near", "Entity.vel",
                     "Stage.events.when", "Stage.anim.play_cue"):
            row, = m7_api.search(term)
            self.assertNotIn("required_grants", row)
        for term in ("Entity.pos(number)", "Entity.pos(Actor)()", "Actor.pos", "Query.filter_alive"):
            self.assertFalse(list(m7_api.search(term)))
        self.assertFalse(list(m7_api.search("Entity.pos(Actor)", "stage")))
        self.assertFalse(list(m7_api.search("Stage.anim.start_scene", "sim")))
        position, = m7_api.search("Entity.pos(Actor)", "sim")
        self.assertEqual(position, dict(members["entity.pos"], starter_sites=[]))
        self.assertIn("Entity.pos(Actor) -> vector?", position["description"])
        self.assertIn("Reject numeric casts", position["description"])

    def test_grant_hints_require_the_corresponding_d35_row(self):
        source = m7_api.D35.read_text(encoding="utf-8")
        for before in ("Actor filters require", "`Entity.pos(Actor)` requires", "D2 scene control requires"):
            with patch.object(Path, "read_text", return_value=source.replace(before, "", 1)), \
                    self.assertRaisesRegex(ValueError, "grant context"):
                m7_api.inventory()

    def test_b2_sim_namespace_mask_includes_both_filter_reads(self):
        # This extraction is specific to D35's bounded example, never a script scanner.
        b2, = (body for body in m7_api.examples() if "Rule.when(Events.field_reaction," in body)
        _, members = m7_api.inventory()
        mask = 0
        calls = re.findall(r"\b[A-Z]\w*\.\w+|:\w+", b2)
        for call in calls:
            row = members[call.casefold()]
            self.assertEqual(row["mode"], "sim")
            mask |= 1 << row["bit"]
            for grant in row.get("required_grants", []) + row.get("rule_when_grants", []):
                mask |= 1 << grant["bit"]
        self.assertEqual(mask, 0x0800F0C4)
        self.assertIn(f"B2 example alone the required Sim namespace mask is `0x{mask:08X}`",
                      m7_api.D35.read_text(encoding="utf-8"))
        estimate = m7_api.estimate_grants(calls, "sim")
        self.assertEqual(estimate["namespace_mask"], "0x0800F0C4")
        self.assertEqual(estimate["combined_mask"], "0x000000000800F0C4")
        actor, *others = estimate["grants"]
        self.assertEqual(actor["members"], [":filter_alive", ":filter_hostile"])
        self.assertEqual([g["bit"] for g in others], [6, 7, 12, 13, 14, 15, 27])

    def test_conflicting_producers_and_subscriptions_are_rejected(self):
        source = m7_api.D35.read_text(encoding="utf-8")
        for before, after, error in [
            ("hooks: `beat`", "hooks: `phase`", "Duplicate producer"),
            ("(bit `201`)", "(bit `134`)", "subscription bit"),
            ("(bit `134`)", "(bit `224`)", "subscription bit"),
            ("(bit `134`)", "(bit `184`)", "subscription bit"),
            ("`bit 134 = dungeon_floor_ready`", "`bit 134 = coop_ping`", "subscription bit"),
            ("(bit `134`)", "(bit 134)", "subscription bit"),
            ("(bit `134`)", "(bit `-1`)", "subscription bit"),
            ("(bit `134`)", "", "subscription bit"),
            ("`phase`, `move`", "`phase` `move`", "Invalid Sim hook"),
            ("`sensor_enter`/`sensor_exit`", "`sensor_enter`//`sensor_exit`", "Invalid Sim hook"),
            ("migration spelling `Events.coop_action`", "migration spelling `Events.beat`",
             "Ambiguous migration"),
            ("`actors_in_radius` →", "`actors_near` →", "Ambiguous SAP009"),
            ("`:each(fn)`", "`:atomic()`", "Ambiguous owner for :atomic"),
        ]:
            with patch.object(Path, "read_text", return_value=source.replace(before, after)), \
                    self.assertRaisesRegex(ValueError, error):
                m7_api.catalog()
        with patch.object(Path, "read_text", return_value=source.replace("hooks: `phase`,", "hooks:")):
            with self.assertRaisesRegex(ValueError, "sapphire.events"):
                list(m7_api.search("Events.phase"))

    def test_close_spellings_help_without_resolving_or_granting(self):
        for name, mode, expected in (
            ("Events.coop_roster_change", "sim", ["Events.coop_roster_changed"]),
            ("Ai.set_brian", "sim", ["Ai.set_brain"]),
            ("Stage.ui.bind_targe()", "stage", ["Stage.ui.bind_target"]),
            ("tx:chek", "sim", ["tx:check"]),
            (":colodown", "sim", [":cooldown"]),
            ("sapphire.flow.start", "sim", ["StateMachine.start", "Timeline.start"]),
            ("Stage.ui.bind_targe", "sim", []), ("Actor.set_brain", "sim", []),
            ("Fsm.transitoin", "sim", []), ("Entity.pos(42)", "sim", []),
            ("Stage.input.bind_action(unknown)", "stage", []),
        ):
            with self.subTest(name=name, mode=mode):
                hints = []
                self.assertEqual(list(m7_api.search(name, mode, hints=hints)), [])
                self.assertEqual(hints, expected)
                with self.assertRaises(ValueError) as failure:
                    m7_api.estimate_grants([name], mode)
                if not name.endswith("()"):
                    for candidate in expected:
                        self.assertIn(candidate, str(failure.exception))
        with self.assertRaisesRegex(ValueError, "Check Ai.set_brain"):
            m7_api.estimate_grants(["ai.set_brain"], "sim")

    def test_typo_distance_includes_each_single_edit_and_excludes_identical_names(self):
        for word in ("brain", "health", "force_move"):
            edits = {word + "a"}
            for i in range(len(word)):
                edits.update((word[:i] + word[i+1:], word[:i] + "z" + word[i+1:],
                              word[:i] + "z" + word[i:], word[:i] + word[i:i+2][::-1] + word[i+2:]))
            for other in edits - {word}:
                self.assertTrue(m7_api.one_typo(word, other))
                self.assertTrue(m7_api.one_typo(other, word))
            for other in (word, word[2:], "zz" + word[2:], word[::-1]):
                self.assertFalse(m7_api.one_typo(word, other))

    def test_cli_miss_does_not_put_suggestions_into_machine_results(self):
        cmd = [sys.executable, "-ISB", m7_api.__file__, "--find", "Ai.set_brian"]
        human = subprocess.run(cmd, capture_output=True, text=True)
        self.assertEqual((human.returncode, human.stdout), (1, ""))
        self.assertIn("Ai.set_brain", human.stderr)
        machine = subprocess.run([*cmd, "--json"], capture_output=True, text=True)
        self.assertEqual((machine.returncode, json.loads(machine.stdout), machine.stderr), (1, [], ""))

    def test_cli_outputs_and_exact_miss(self):
        command = [sys.executable, "-ESB", "-X", "utf8", m7_api.__file__, "--find"]
        data = subprocess.check_output([*command, "Events.fact_learned", "--json"], text=True)
        row, = json.loads(data)
        self.assertEqual(row["event"], "Events.fact_learned")
        self.assertIn("FactId", row["event_note"])
        self.assertEqual(row["producer"]["module"], "Social")
        self.assertEqual(row["subscription_bit"], 65)
        text = subprocess.check_output([*command, "Events.coop_roster_changed"], text=True)
        for fragment in ("Rule.when(Events.coop_roster_changed)", "sapphire.coop (bit 25)",
                         "sapphire.flow (bit 27)", "sapphire.events (bit 15)", "subscription bit 201"):
            self.assertIn(fragment, text)
        miss = subprocess.run([*command, "Events.coop_roster_change", "--json"],
                              capture_output=True, text=True)
        self.assertEqual(miss.returncode, 1)
        self.assertEqual(json.loads(miss.stdout), [])


class StarterDiscovery(unittest.TestCase):
    def test_s70_matches_the_actual_authoring_inventory(self):
        checks = m7_api.m7.parse()[2]["S70"]["checks"]
        total = len(m7_api.STARTERS)
        runtime = m7_api.RUNTIME_STARTERS
        sim = sum(spec.mode == "sim" for spec in runtime.values())
        stage = sum(spec.mode == "stage" for spec in runtime.values())
        self.assertRegex(checks, rf"all `?\d+`? \[authoring starters\]\([^)]+\) \(`{total} v4`")
        self.assertRegex(checks, rf"`?{len(runtime)}`? (?:`v4` )?runtime starters \(`?{sim}`? Sim and `?{stage}`? Stage\)")

    def test_exact_lookups_retain_members_and_only_relevant_examples(self):
        for term, canonical, names in [
            ("SAPPHIRE.AI.SET_BRAIN()", "Ai.set_brain", ["atomic", "sim"]),
            ("sapphire.events.check", "tx:check", ["sim"]),
            ("Fsm.transition", "StateMachine.transition", ["quest"]),
            ("Events.phase", "Events.phase", ["atomic", "sim"]),
            ("Stage.ui.bind_target", "Stage.ui.bind_target", ["stage", "receipts"]),
            ("Stage.ui.bind_target(prompt)", "Stage.ui.bind_target", []),
            ("Stage.input.bind_action(request_skip_vote)", "Stage.input.bind_action", []),
            ("Stage.input.bind_action(project_action)", "Stage.input.bind_action", ["whistle_input"]),
            ("Stage.input.bind_action", "Stage.input.bind_action", ["whistle_input"]),
            ("Stage.define.input_map", "Stage.define.input_map", ["whistle_map"]),
            ("Events.action_pressed", "Events.action_pressed", ["whistle"]),
            ("on_beat", "Events.beat", ["ward", "ward_order"]),
            ("sapphire.flag", "World.flag", ["ward", "ward_order"]),
            ("World.set_flag", "World.set_flag",
             ["ward", "whistle", "witness", "ward_order", "saddle", "beacon"]),
            ("sapphire.actor.by_role", "Actor.by_role", ["ward_order"]),
            ("Actor.is_alive", "Actor.is_alive", ["ward_order"]),
            ("Stage.ui.bind_panel", "Stage.ui.bind_panel", ["ward_panel"]),
            ("Events.tame_complete", "Events.tame_complete", ["saddle"]),
            ("Events.mount_result", "Events.mount_result", ["saddle"]),
            ("sapphire.mounts.mount", "Mounts.mount", ["saddle"]),
            ("Mounts.mount_state", "Mounts.mount_state", ["saddle"]),
            ("Mounts.dismount", "Mounts.dismount", []),
            ("Ai.give_brain", "Ai.give_brain", []),
            ("t:step_ticks", "t:step_ticks", ["case"]),
            ("Stage.define.ui", "Stage.define.ui", ["signal_quest", "cook"]),
            ("Stage.ui.bind_objective", "Stage.ui.bind_objective", ["signal_hud"]),
            ("Define.quest", "Define.quest", ["signal_quest"]),
            ("Actor.citizen", "Actor.citizen", ["case"]),
        ]:
            with self.subTest(term=term):
                row, = m7_api.search(term)
                self.assertEqual(row["canonical_member"], canonical)
                self.assertEqual(list(dict.fromkeys(s["starter"] for s in row["starter_sites"])), names)
                self.assertIn("#L", row["source"])
        for term in ("Ai", "sapphire.ai", "set_brain", "Fsm"):
            row, = m7_api.search(term)
            self.assertNotIn("canonical_member", row)
            self.assertNotIn("starter_sites", row)

    def test_all_sites_round_trip_to_published_and_exported_utf8_bytes(self):
        starters = {item["name"]: item for item in m7_api.list_starters()}
        files = {item["source"]: (m7_api.m7.D.parent / item["source"]).read_text(encoding="utf-8").split("\n")
                 for item in starters.values()}
        scripts = {name: m7_api.starter(name).splitlines() for name in starters}
        members = {member for item in starters.values() for member in item["members"]}
        sites = set()
        with patch.object(subprocess, "run") as run:
            for member in members:
                row, = m7_api.search(member)
                self.assertEqual(row["canonical_member"], member.partition("(")[0])
                order = []
                for site in row["starter_sites"]:
                    name = site["starter"]
                    self.assertEqual(starters[name]["source"], site["source"])
                    self.assertEqual(starters[name]["mode"], site["mode"])
                    raw = files[site["source"]][site["line"] - 1]
                    self.assertEqual(scripts[name][site["starter_line"] - 1], raw)
                    self.assertEqual(site["example"], raw.strip())
                    self.assertTrue(raw.encode("utf-8")[site["column"] - 1:].startswith(row["canonical_member"].encode()))
                    order.append((len(scripts[name]), name, site["starter_line"], site["column"]))
                    sites.add((name, site["starter_line"], site["column"]))
                self.assertEqual(order, sorted(order))
                self.assertEqual({it[1] for it in order},
                                 {name for name, item in starters.items() if member in item["members"]})
            run.assert_not_called()
        self.assertEqual((len(members), len(sites)), (82, 144))

    def test_comments_strings_and_malformed_literals_never_supply_examples(self):
        prefix = """local label = "é \\" Ai.set_brain()"; """
        text = ("-- Ai.set_brain()\n--[=[ :run()\nEvents.phase ]=]\n"
                "local s = [==[ Rule.when() ]==]; local t = 'Combat.damage()'\n"
                + prefix + "Ai.set_brain() -- Combat.force_move()")
        self.assertEqual(list(m7_api.literal_sites(text)), [
            dict(member="Ai.set_brain", line=5, column=1 + len(prefix.encode("utf-8")))])
        chain = "Rule.when(--[[signal]] Events.phase) -- :atomic()\n    :run(f)"
        self.assertEqual([s["member"] for s in m7_api.literal_sites(chain)],
                         ["Rule.when", "Events.phase", ":run"])
        for bad in ('"', "'", "[[", "--[=[", "\x60"):
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "literal"):
                list(m7_api.literal_sites(bad + "Ai.set_brain()"))
        for bad in ("Ai.set_brain(", "Ai.set_brain(]", "local f = Ai.set_brain", "other:run()"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                list(m7_api.literal_sites(bad))

    def test_ambiguous_markdown_and_stale_member_fail_before_discovery(self):
        read = Path.read_text
        original = read(m7_api.D35, encoding="utf-8")
        example = m7_api.starter("surge")
        for source, message in [
            (original + "\n<!--\n" + example + "-->\n", "published location"),
            (original.replace(example, example.replace("Rng.int(", "Rng.invalid(")), "Rng.invalid"),
        ]:
            def changed(path, **kwargs):
                return source if path == m7_api.D35 else read(path, **kwargs)

            with patch.object(Path, "read_text", changed), self.assertRaisesRegex(ValueError, message):
                list(m7_api.search("Combat.damage"))

    def test_published_calls_cannot_be_supplied_by_comments_or_quoted_text(self):
        for name, site, message in (
                ("atomic", ":atomic()", "atomic Knell"),
                ("sim", "local err = Tx.run(function(tx)", "outer Tx.run"),
                ("receipts", "Stage.events.tick_receipts(function(receipts)", "receipt listener"),
                ("receipts", "local err = Stage.ui.request_consent_dialog({", "prompt result")):
            source = m7_api.starter(name)
            replacement = site.replace("local err = ", "").replace(":atomic()", "").replace(
                "Stage.events.tick_receipts", "Stage.events.frame_ui")
            for hidden in ("-- " + site, "--[=[ " + site + " ]=]", 'local note = "' + site + '"'):
                with self.subTest(name=name, hidden=hidden):
                    changed = source.replace(site, hidden + "\n    " + replacement)
                    with patch.object(Path, "read_text", return_value=changed), self.assertRaisesRegex(ValueError, message):
                        m7_api.starter(name, blocks={m7_api.D35: [changed]})

    def test_ward_exports_require_the_atomic_order_and_real_panel(self):
        for name, token in [("ward_order", ":atomic()"), ("ward_order", "Actor.by_role("),
                            ("ward_order", "Combat.force_move("), ("ward_panel", "Stage.ui.bind_panel(")]:
            source = m7_api.starter(name)
            self.assertEqual(source.count(token), 1)
            for replacement in (token + token, "-- " + token, '"' + token + '"'):
                with self.subTest(name=name, replacement=replacement), \
                        patch.object(Path, "read_text", return_value=source.replace(token, replacement)), \
                        self.assertRaisesRegex(ValueError, "one direct"):
                    m7_api.starter(name)

    def test_published_saddle_requires_one_live_matching_result_key(self):
        source = m7_api.starter("saddle")
        site = 'Rule.when(Events.mount_result, {key = "take_saddle"}):run(function(ev)'
        for changed in [site.replace("take_saddle", "Take_saddle"),
                        site.replace("Events.mount_result", '"mount_result"'),
                        site.replace(":run", ":cooldown(1):run"),
                        "local myRule = Rule\nmy" + site,
                        "-- " + site, site + " end)\n" + site]:
            trial = source.replace(site, changed) + "\n--[=[ " + site + " ]=]\n"
            with self.subTest(site=changed), patch.object(Path, "read_text", return_value=trial), \
                    self.assertRaisesRegex(ValueError, "result listener for take_saddle"):
                m7_api.starter("saddle")
        hidden = source.replace("local mountErr", "--[[\n    local mountErr").replace("end)", "end)\n    ]]", 1)
        with patch.object(Path, "read_text", return_value=hidden), self.assertRaisesRegex(ValueError, "Mounts.mount"):
            m7_api.starter("saddle")

    def test_complete_scripts_preserve_transactions_bindings_and_test_mode(self):
        for term, starter, required in [
                ("Ai.set_brain", "atomic", ":atomic()"),
                ("tx:check", "sim", "Tx.run("),
                ("Combat.damage", "surge", ":atomic()"),
                ("Stage.ui.bind_objective", "signal_hud", "})"),
                ("Stage.define.input_map", "whistle_map", "--@cook"),
                ("Actor.citizen", "case", "--@test")]:
            with self.subTest(term=term):
                result, = m7_api.search(term)
                preview = result["starter_example"]
                self.assertEqual(preview["name"], starter)
                self.assertEqual(preview["text"], m7_api.starter(starter))
                self.assertIn(required, preview["text"])
                self.assertEqual(preview["mode"], m7_api.STARTERS[starter].mode)
                use = result["starter_sites"][0]
                self.assertEqual(use["starter"], starter)
                self.assertEqual(preview["source"], use["source"])
                self.assertEqual(preview["source_line"] + use["starter_line"] - 1, use["line"])
                self.assertNotIn("namespace_mask", preview)
        # No borrowed default binding for a specific selector with no sample.
        self.assertNotIn("starter_example", next(m7_api.search("Stage.ui.bind_target(prompt)")))

    def test_cli_previews_shortest_and_lists_each_starter_once(self):
        command = [sys.executable, "-ISB", "-X", "utf8", m7_api.__file__, "--find", "Ai.set_brain"]
        row, = json.loads(subprocess.check_output([*command, "--json"], text=True))
        text = subprocess.check_output(command, text=True)
        self.assertIn(row["canonical_member"], text)
        self.assertIn(row["starter_sites"][0]["example"], text)
        self.assertIn(row["starter_example"]["text"], text)
        self.assertEqual(text.count("--!strict"), 1)
        self.assertLess(text.index("--starter atomic"), text.index("--starter sim"))
        for site in row["starter_sites"]:
            self.assertIn("{source}:{line}:{column}".format(**site), text)
        command[-1] = ":run"
        text = subprocess.check_output(command, text=True)
        self.assertEqual(text.count("--starter quest"), 1)


class StageBindings(unittest.TestCase):
    command = [sys.executable, "-ISB", "-X", "utf8", m7_api.__file__, "--mode", "stage"]
    action = "Stage.input.bind_action"
    target = "Stage.ui.bind_target"

    def test_static_shapes_have_exact_masks_and_no_subscriptions(self):
        source = m7_api.D35.read_text(encoding="utf-8").splitlines()
        for member, field, mask, bits in [
            (self.target, "prompt", 0x22, [5, 1]),
            (self.action, "project_action", 0x2, [1]),
            (self.action, "send_coop_action", 0x2, [1]),
            (self.action, "request_skip_vote", 0x10002, [1, 16]),
            (self.action, "request_line_skip", 0x802, [1, 11]),
        ]:
            selector = f"{member}({field})"
            with self.subTest(selector=selector):
                base, = m7_api.search(member)
                self.assertIn(selector, base["grant_selectors"])
                self.assertEqual(base["selector_required"], member == self.action)
                row, = m7_api.search(selector, "stage")
                self.assertFalse(list(m7_api.search(selector, "sim")))
                self.assertEqual(row["grant_context"], selector)
                self.assertEqual(row["canonical_member"], member)
                self.assertEqual(row["namespace_mask"], f"0x{mask:08X}")
                self.assertEqual([g["bit"] for g in row["required_grants"]], bits)
                definitions = ["Stage.define.ui"] if member == self.target else []
                self.assertEqual(row["definition_dependencies"], definitions + ["Stage.define.input_map"])
                line = source[int(row["source"].split("#L")[1]) - 1]
                self.assertIn(row["declaration"], line)
                self.assertIn(selector, line)
                report = m7_api.estimate_grants([selector, selector], "stage")
                self.assertEqual(report["namespace_mask"], row["namespace_mask"])
                self.assertEqual(report["combined_mask"], f"0x{mask:08X}00000000")
                self.assertEqual(report["stage_event_mask"], "0x0000000000000000")
                self.assertEqual(report["subscriptions"], [])
                self.assertEqual([g["bit"] for g in report["grants"]], sorted(bits))
                for grant in report["grants"]:
                    self.assertEqual(grant["members"], [selector])
                context, = report["contexts"]
                for key in ("grant_context", "source", "declaration", "definition_dependencies"):
                    self.assertEqual(context[key], row[key])
        base = m7_api.estimate_grants([self.target], "stage")
        self.assertEqual(base["namespace_mask"], "0x00000020")
        self.assertEqual(base["contexts"][0]["definition_dependencies"], ["Stage.define.ui"])

    def test_direct_ui_requests_count_frame_only_when_named(self):
        for member, mask in [("Stage.input.submit_intent", 2), ("Stage.input.send_coop_action", 2),
                             ("Stage.photo.enter", 0x1000),
                             ("Stage.cinema.request_skip_vote", 0x10000),
                             ("Stage.narrative.request_line_skip", 0x800)]:
            with self.subTest(member=member):
                report = m7_api.estimate_grants([member], "stage")
                self.assertEqual(report["namespace_mask"], f"0x{mask:08X}")
                self.assertEqual(report["subscriptions"], [])
                self.assertEqual(report["contexts"][0]["requires_handler"], "Stage.events.frame_ui")
                full = m7_api.estimate_grants([member, "Stage.events.frame_ui"], "stage")
                self.assertEqual(full["namespace_mask"], f"0x{mask | 0x220:08X}")
                self.assertEqual(full["stage_event_mask"], "0x0000000000000002")

    def test_cli_separates_selectors_from_source_and_cook_definitions(self):
        selector = self.target + "(prompt)"
        row, = json.loads(subprocess.check_output([*self.command, "--find", selector, "--json"], text=True))
        for flag in ("--find", "--grants"):
            text = subprocess.check_output([*self.command, flag, selector], text=True)
            for value in (selector, row["declaration"], row["namespace_mask"], *row["definition_dependencies"]):
                self.assertIn(value, text)
        for miss in (self.action, self.action + "(submit_intent)", self.action + "(request_skip)",
                     self.target + "(Prompt)", selector + "()", row["declaration"], "Stage.define.input_map"):
            bad = subprocess.run([*self.command, "--grants", self.target, miss, "--json"],
                                 capture_output=True, text=True)
            self.assertEqual((bad.returncode, bad.stdout), (2, ""))
            if miss == self.action:
                self.assertIn("Stage.input.bind_action(request_skip_vote)", bad.stderr)
        for miss in ("Stage.input.bind_target(prompt)", "Stage.ui.prompt", self.action + "(prompt)",
                     self.action + "(submit_intent)", selector + "()", row["declaration"]):
            self.assertFalse(list(m7_api.search(miss)), miss)

    def test_invalid_stage_bindings_fail_before_estimation(self):
        source = m7_api.D35.read_text(encoding="utf-8")
        prompt = next(line for line in source.splitlines() if line.startswith("| `Stage.ui.bind_target(prompt)"))
        for before, after in [(prompt, ""), (prompt, prompt + "\n" + prompt),
                              ("| `0x00000022` |", "| `0x00000020` |"),
                              ("| `0x00010002` |", "| `0x00000802` |"),
                              ('{op = "request_skip_vote"}', '{op = "request_line_skip"}'),
                              ("`ui`, `input_map`", "`ui`, `other`"),
                              ("`bind_action(key, route)`", "`other(key, route)`")]:
            self.assertIn(before, source)
            with self.subTest(before=before), patch.object(Path, "read_text", return_value=source.replace(before, after)), \
                    self.assertRaisesRegex(ValueError, "Stage binding"):
                m7_api.inventory()


class StageSubscriptions(unittest.TestCase):
    command = [sys.executable, "-ISB", "-X", "utf8", m7_api.__file__, "--mode", "stage"]

    def test_scene_example_checks_both_immediate_submission_errors(self):
        scene = m7_api.starter("scene")
        for name in ("Stage.anim.start_scene", "Stage.anim.set_scene_tempo"):
            first, rest = scene.split(name)
            for wrong in (rest.replace("if err ~= nil", "if err == nil", 1),
                          rest.replace("return --", "--", 1),
                          rest[:rest.index("\n    if err")] + rest[rest.index("\nend)"):]):
                with self.subTest(name=name, wrong=wrong), self.assertRaisesRegex(ValueError, name):
                    m7_api.scene_example([first + name + wrong])

    def test_scene_example_ignores_commented_guards_and_checks_each_submission(self):
        scene = m7_api.starter("scene")
        for call in ("Stage.anim.start_scene(ev.sequence, ev.binding)", "Stage.anim.set_scene_tempo(sequence, 1.0)"):
            start = scene.index("    local err = " + call)
            end = scene.index("\nend)", start) + len("\nend)")
            guard = scene[start:end]
            inactive = "--[=[\n" + guard + "\n]=]\n"
            self.assertEqual(m7_api.scene_example([scene + inactive]), scene + inactive)
            for edit in ("    " + call + "\nend)\n" + inactive, "    " + call + "\n" + guard):
                with self.subTest(call=call, edit=edit), self.assertRaisesRegex(ValueError, "D2 must check"):
                    m7_api.scene_example([scene.replace(guard, edit)])

    def test_receipt_pilot_uses_the_complete_published_listener(self):
        example = m7_api.receipt_example(m7_api.examples())
        source = m7_api.assemble("receipts", author=example)
        self.assertIn(example.split("\n", 2)[2].rstrip(), source)
        listener = example[example.index("Stage.events.tick_receipts("):]
        terms = re.findall(r"\bStage\.\w+\.\w+", listener)
        grants = m7_api.estimate_grants(terms, "stage")
        literal, = re.findall(r"local listenerMask = (0x[\da-fA-F]+)", source)
        self.assertEqual(int(literal, 16), int(grants["namespace_mask"], 16))
        for wrong in ([], [example, example], [example.replace("tick_receipts", "frame_ui")]):
            with self.assertRaises(ValueError):
                m7_api.receipt_example(wrong)

    def test_typed_stage_fixture_exercises_each_registration_once(self):
        _, members = m7_api.inventory()
        source = m7_api.stage_signal_fixture(members)
        self.assertEqual(source.count("ev.probe"), 11)
        self.assertNotRegex(source, r"\b(any|unknown)\b|--!nocheck|Stage\.narrative")
        for row in members.values():
            if "registration" in row and "migration_target" not in row:
                prefix = row["registration"].removesuffix("fn)")
                name = row["event"].split(".")[-1]
                self.assertEqual(source.count(prefix + f'function(ev: {{read probe: "{name}"}})'), 1)

    def test_standalone_and_explicit_subscriptions_use_the_same_stage_grants(self):
        events = [
            ("tick_receipts", "sim_read", 0x201), ("frame_ui", "ui", 0x220),
            ("sequence_ready", "anim", 0x208), ("scene_ack", "anim", 0x208),
            ("timeline", "cinema", 0x10200), ("craft_station_beat", "events", 0x200),
            ("dialogue_turn", "narrative", 0xA00), ("vo_fallback_tier", "narrative", 0xA00),
        ]
        names = []
        for bit, (name, producer, mask) in enumerate(events):
            key = "Stage.events." + name
            names.append(key)
            with self.subTest(key=key):
                row, = m7_api.search(key, "stage")
                self.assertEqual(row["namespace"], "Stage.events")
                self.assertFalse(row["wasm"])
                self.assertEqual(row["producer"]["namespace"], "Stage." + producer)
                self.assertEqual(row["subscription_bit"], bit)
                registration = key + "(fn)" if bit < 2 else f"Stage.events.when({key}, fn)"
                self.assertEqual(row["registration"], registration)
                self.assertFalse(list(m7_api.search(key, "sim")))
                self.assertFalse(list(m7_api.search("Events." + name)))
                self.assertEqual(sum(1 << g["bit"] for g in row["required_grants"]), mask)
                for terms in ([key], [key, "Stage.events.when", key]):
                    report = m7_api.estimate_grants(terms, "stage")
                    self.assertEqual(report["namespace_mask"], f"0x{mask:08X}")
                    self.assertEqual(report["combined_mask"], f"0x{mask:08X}00000000")
                    self.assertEqual(report["stage_event_mask"], f"0x{1 << bit:016X}")
                    sub, = report["subscriptions"]
                    self.assertEqual(sub, dict(event=key, producer=row["producer"], subscription_bit=bit,
                                               registration=registration, members=[key]))
        report = m7_api.estimate_grants(names * 2, "stage")
        self.assertEqual(report["stage_event_mask"], "0x00000000000000FF")
        self.assertEqual(report["namespace_mask"], "0x00010A29")
        self.assertNotIn("stage_event_mask", m7_api.estimate_grants(["Events.phase"], "sim"))

    def test_reads_descriptors_and_commands_never_imply_a_subscription(self):
        for name, mask in [("Stage.events.when", 0x200), ("Stage.anim.stop_scene", 0x208),
                           ("Stage.ui.request_consent_dialog", 0x221), ("Stage.ui.bind_consent_prompt", 0x221), ("Stage.sim_read.mandate_info", 1),
                           ("Stage.narrative.request_line_skip", 0x800), ("Stage.cinema.play", 0x10000),
                           ("Stage.foley.bind_receipt", 0x2000)]:
            report = m7_api.estimate_grants([name], "stage")
            self.assertEqual(report["namespace_mask"], f"0x{mask:08X}")
            self.assertEqual(report["stage_event_mask"], "0x0000000000000000")
            self.assertEqual(report["subscriptions"], [])
        craft = m7_api.estimate_grants(["Stage.events.craft_station_beat", "Stage.audio.post_event"], "stage")
        self.assertEqual(craft["namespace_mask"], "0x00000210")

    def test_required_context_and_signature_apply_to_every_spelling(self):
        for name, context, event, mask in [
            ("Quest.get", "definition", None, 0x100000),
            ("Quest.start", "quest activation", None, 0x100000),
            ("Quest.advance", "quest occurrence", None, 0x08108000),
            ("Quest.complete", "quest occurrence", None, 0x08108000),
            ("Quest.fail", "quest occurrence", None, 0x08108000),
            ("Mounts.mount", "Events.mount_result", "Events.mount_result", 0x09008000),
            ("Mounts.dismount", "Events.mount_result", "Events.mount_result", 0x09008000),
            ("Ai.reserve_affordance", "Events.affordance_result", "Events.affordance_result", 0x08008020),
            ("Stage.ui.bind_objective", "released objective", None, 0x21),
        ]:
            row, = m7_api.search(name)
            self.assertTrue(row["signature"].startswith(name + "("))
            self.assertEqual(row["grant_context"], context)
            self.assertEqual(row.get("requires_result"), event)
            if row["mode"] == "sim":
                alias, = m7_api.search(row["namespace"] + "." + name.split(".")[-1])
                self.assertEqual(alias["prerequisite"], row["prerequisite"])
            estimate = m7_api.estimate_grants([name], row["mode"])
            self.assertEqual(int(estimate["namespace_mask"], 16), mask)
            self.assertEqual(estimate["contexts"][0]["prerequisite"], row["prerequisite"])
            self.assertEqual(estimate["subscriptions"], [])
        self.assertIn("activation", next(m7_api.search("Quest.advance"))["prerequisite"])

    def test_quest_commands_use_live_occurrences_without_inventing_a_listener(self):
        live = ["Events.quest_started", "Events.objective_changed"]
        changes = ["Quest.advance", "Quest.complete", "Quest.fail"]
        report = m7_api.estimate_grants(changes + ["Quest.start", "Quest.get"], "sim")
        self.assertEqual(report["subscriptions"], [])
        self.assertEqual(report["namespace_mask"], "0x08108000")
        for grant in report["grants"]:
            if grant["namespace"] != "sapphire.quest":
                self.assertEqual(grant["members"], changes)
        for context in report["contexts"]:
            name = context["member"]
            self.assertEqual(bool(context.get("complete_input_barrier")), name != "Quest.get")
            if name in changes:
                self.assertEqual(context["quest_events"], live)
                self.assertIn("activation", context["prerequisite"])
            else:
                self.assertNotIn("quest_events", context)
        for key in live + ["Events.quest_completed", "Events.phase"]:
            sub, = m7_api.estimate_grants([key, *changes], "sim")["subscriptions"]
            self.assertEqual((sub["event"], sub["members"]), (key, [key]))

    def test_quest_context_drift_fails_closed(self):
        source = m7_api.D35.read_text(encoding="utf-8")
        for name in ("Quest.start", "Quest.advance", "Quest.complete", "Quest.fail"):
            line, = (line for line in source.splitlines() if line.startswith("| `" + name + "("))
            for replacement in ("", line.replace("complete confirmed inputs", "inputs")):
                with self.subTest(name=name, replacement=replacement), \
                        patch.object(Path, "read_text", return_value=source.replace(line, replacement)), \
                        self.assertRaisesRegex(ValueError, name):
                    m7_api.inventory()

    def test_ward_roles_and_released_panels_keep_separate_grants(self):
        rows = {r["name"]: r for r in m7_api.list_starters()}
        order = rows["ward_order"]
        self.assertEqual(order["namespace_mask"], "0x08008045")
        self.assertIn("Events.beat", order["members"])
        self.assertIn(":atomic", order["members"])
        self.assertEqual(rows["ward_panel"]["members"], ["Stage.ui.bind_panel"])
        self.assertEqual(rows["ward_panel"]["stage_event_mask"], "0x0000000000000000")
        for name, mode, signature, mask in (
            ("Actor.by_role", "sim", "Actor.by_role(key) -> Actor?", "0x00000004"),
            ("Stage.ui.bind_panel", "stage", "Stage.ui.bind_panel(panel, fields) -> ()", "0x00000021"),
        ):
            row, = m7_api.search(name)
            self.assertEqual(row["signature"], signature)
            report = m7_api.estimate_grants([name], mode)
            self.assertEqual(report["contexts"][0]["signature"], signature)
            self.assertEqual(report["namespace_mask"], mask)
            self.assertEqual(report["subscriptions"], [])
            with self.assertRaisesRegex(ValueError, "incompatible"):
                m7_api.estimate_grants([name], "stage" if mode == "sim" else "sim")
        source = m7_api.D35.read_text(encoding="utf-8")
        for expected in ("| `Actor.by_role(key) -> Actor?` | scenario role",
                         "| `Stage.ui.bind_panel(panel, fields) -> ()` | released flag",
                         "For `bind_panel` require `Stage.ui` and `Stage.sim_read` (`0x00000021`)"):
            self.assertEqual(source.count(expected), 1)
            with patch.object(Path, "read_text", return_value=source.replace(expected, "")), \
                    self.assertRaises(ValueError):
                m7_api.inventory()

    def test_foley_contacts_borrow_receipts_without_subscribing(self):
        reader, handler = "Stage.foley.contacts", "Stage.events.tick_receipts"
        row, = m7_api.search(reader, "stage")
        self.assertEqual(row["requires_handler"], handler)
        self.assertEqual({g["bit"] for g in row["required_grants"]}, {0, 9, 13})
        for names, bit in [([reader], 0), ([reader, handler], 1)]:
            report = m7_api.estimate_grants(names, "stage")
            self.assertEqual(report["namespace_mask"], "0x00002201")
            self.assertEqual(report["stage_event_mask"], f"0x{bit:016X}")
            self.assertEqual(report["contexts"][0]["requires_handler"], handler)
            self.assertEqual([s["members"] for s in report["subscriptions"]], [[handler]] if bit else [])
        source = m7_api.D35.read_text(encoding="utf-8")
        with patch.object(Path, "read_text", return_value=source.replace("0x00002201", "0x00002000")), \
                self.assertRaisesRegex(ValueError, "Stage.foley.contacts"):
            m7_api.inventory()

    def test_cli_reports_stage_registration_and_rejects_noncanonical_keys(self):
        args = [*self.command, "--grants", "Stage.events.when", "Stage.events.dialogue_turn"]
        text = subprocess.check_output(args, text=True)
        self.assertNotIn("Rule.when", text)
        self.assertNotIn("Stage.anim", text)
        for term in ("Stage.events.when(Stage.events.dialogue_turn, fn)", "0x00000A00",
                     "StageEventMask 0x0000000000000040", "subscription bit 6", "Stage.narrative"):
            self.assertIn(term, text)
        original = json.loads(subprocess.check_output([*args, "--json"], text=True))
        self.assertEqual(original, m7_api.estimate_grants(args[-2:], "stage"))
        for name in ("Stage.narrative.dialogue_turn", "Stage.narrative.vo_fallback_tier",
                     "Stage.anim.sequence_ready", "Stage.cinema.timeline", "Events.phase",
                     "Stage.events.Dialogue_turn", "Stage.events.dialogue_turn()"):
            result = subprocess.run([*self.command, "--grants", name, "--json"], capture_output=True, text=True)
            self.assertEqual((result.returncode, result.stdout), (2, ""))
            self.assertIn(name, result.stderr)

    def test_conflicting_stage_registrations_fail_closed(self):
        source = m7_api.D35.read_text(encoding="utf-8")
        for old, new in [
            ("| `7` | `Stage.narrative`", "| `6` | `Stage.narrative`"),
            ("| `7` | `Stage.narrative`", "| `32` | `Stage.narrative`"),
            ("| `0x00010200` |", "| `0x00000200` |"),
            ("| `Stage.cinema` |", "| `Stage.debug` |"),
            ("| `Stage.events.frame_ui(fn)`", "| `Stage.events.tick_receipts(fn)`"),
            ("| `Stage.events.frame_ui(fn)`", "| `Hidden.frame_ui(fn)`"),
            ("`Stage.narrative.dialogue_turn`", "`Stage.narrative.timeline`"),
        ]:
            self.assertIn(old, source)
            with self.subTest(old=old), patch.object(Path, "read_text", return_value=source.replace(old, new)), \
                    self.assertRaisesRegex(ValueError, "Stage"):
                m7_api.inventory()


class CommandOptions(unittest.TestCase):
    def test_cli_emits_utf8_for_redirected_discovery_and_starters(self):
        def output(encoding, *args):
            return subprocess.check_output([sys.executable, "-SB", m7_api.__file__, *args],
                                           env={**os.environ, "PYTHONIOENCODING": encoding})

        human = output("ascii", "--find", "Combat.force_move").decode("utf-8")
        self.assertIn(m7_api.starter("atomic"), human)
        machine = output("ascii", "--find", ":filter_hostile", "--json")
        self.assertEqual(json.loads(machine.decode("utf-8")), list(m7_api.search(":filter_hostile")))
        self.assertEqual(output("utf-16", "--starter", "sim"), m7_api.starter("sim").encode("utf-8"))

    def test_late_starter_failure_releases_no_batch_results_or_hints(self):
        queries = ["Ai.set_brian", "Quest.advance", "Stage.anim.start_scene"]
        read = Path.read_text

        def drift(path, **kwargs):
            text = read(path, **kwargs)
            return text.replace("Stage.anim.start_scene", "Stage.anim.old") if path == m7_api.D2 else text

        with patch.object(Path, "read_text", drift):
            hints = []
            with self.assertRaisesRegex(ValueError, "D2 must check"):
                m7_api.search_many(queries, hints=hints)
            self.assertEqual(hints, [])
            # This operation is also demonstrated by a cross-mode offline test.
            with self.assertRaisesRegex(ValueError, "D2 must check"):
                list(m7_api.search("Actor.citizen"))
            for flags in ([], ["--json"]):
                with patch.object(sys, "argv", ["m7_api.py", "--find-many", *queries, *flags]), \
                        patch.object(sys, "stdout", StringIO()) as out, patch.object(sys, "stderr", StringIO()) as err, \
                        self.assertRaises(SystemExit) as stop:
                    m7_api.main()
                self.assertEqual((stop.exception.code, out.getvalue()), (2, ""))
                self.assertIn("D2 must check", err.getvalue())
                self.assertNotIn("Check Ai.set_brain", err.getvalue())

    def test_batch_preserves_single_search_rows_duplicates_and_misses(self):
        queries = ["Ai.set_brain", "Stage.input.bind_action", "Stage.input.bind_action(project_action)",
                   "Stage.input.bind_action(request_skip_vote)", "Actor.citizen", "t:step_ticks", "Fsm.transition",
                   "sapphire.position", "sapphire.flow.start", "Ai.set_brian", "quest active", "Ai.set_brain"]
        script = [sys.executable, "-ISB", m7_api.__file__, "--find-many", *queries, "--json"]
        for mode in (None, "sim", "stage"):
            flags = ["--mode", mode] if mode else []
            result = subprocess.run([*script, *flags], capture_output=True, text=True)
            self.assertEqual((result.returncode, result.stderr), (1, ""))
            self.assertEqual(json.loads(result.stdout), [
                dict(query=q, results=list(m7_api.search(q, mode))) for q in queries])

    def test_batch_text_labels_hints_and_respects_success(self):
        script = [sys.executable, "-ISB", m7_api.__file__, "--find-many", "Ai", "Fsm.transition"]
        out = subprocess.check_output(script, text=True)
        self.assertIn("--find 'Ai'", out)
        self.assertIn("Migrate Fsm.transition to StateMachine.transition", out)
        miss = subprocess.run([*script, "Ai.set_brian", "Ai.fake"], text=True, capture_output=True)
        self.assertEqual(miss.returncode, 1)
        self.assertIn("'Ai.set_brian'  No exact match. Check Ai.set_brain.", miss.stderr)
        self.assertIn("'Ai.fake'  No matching domains.", miss.stderr)
        self.assertNotIn("No exact match", miss.stdout)

    def test_repeated_scalar_options_cannot_replace_the_first_target(self):
        script = [sys.executable, "-ISB", m7_api.__file__]
        source = str(m7_api.PILOT / "knell.luau")
        for flag, values, other in (
            ("--find", ("", "Actor"), []),
            ("--find-many", ("Ai", "Actor"), []),
            ("--starter", ("sim", "stage"), []),
            ("--check-example", ("stage", "sim"), ["--source", source, "--analyzer", "unused"]),
            ("--source", ("missing", source), ["--check-example", "sim", "--analyzer", "unused"]),
            ("--analyzer", ("missing", "unused"), ["--check-example", "sim", "--source", source]),
            ("--mode", ("sim", "sim"), ["--list-starters"]),
        ):
            with self.subTest(flag=flag):
                result = subprocess.run([*script, *other, flag, values[0], f"{flag}={values[1]}"],
                                        capture_output=True, text=True)
                self.assertEqual((result.returncode, result.stdout), (2, ""))
                self.assertIn(f"exactly one {flag}", result.stderr)

    def test_repeated_grants_still_combine(self):
        script = [sys.executable, "-ISB", m7_api.__file__, "--mode", "sim", "--json"]
        output = subprocess.check_output([*script, "--grants", "Actor.health", "--grants", "Events.phase"])
        self.assertEqual(json.loads(output), m7_api.estimate_grants(["Actor.health", "Events.phase"], "sim"))


class GrantEstimate(unittest.TestCase):
    command = [sys.executable, "-ESB", "-X", "utf8", m7_api.__file__, "--grants"]

    def test_rng_and_public_codex_declarations_retain_exact_aliases(self):
        _, members = m7_api.inventory()
        for module, verbs in [
            ("Rng", "fork int u32 unit chance weighted"),
            ("Codex", "is_discovered discovered_count has_annotation annotation_count "
                      "discover add_annotation remove_annotation"),
        ]:
            names = [f"{module}.{verb}" for verb in verbs.split()]
            grant, = m7_api.estimate_grants(names, "sim")["grants"]
            self.assertEqual(grant["members"], sorted(names))
            for name in names:
                self.assertEqual(members[name.casefold()], members["sapphire." + name.casefold()])
        for verb in ("note_count", "add_note", "remove_note"):
            self.assertNotIn("codex." + verb, members)
            self.assertNotIn("sapphire.codex." + verb, members)

    def test_one_inventory_and_stable_provenance_for_signals_and_expansions(self):
        static = m7_api.estimate_grants(["Combat.on_parry_clash"], "sim")
        self.assertEqual(static["namespace_mask"], "0x08008040")
        self.assertEqual(static["subscriptions"][0]["event"], "Events.parry_clash")
        names = ["Events.phase", "Combat.on_parry_clash", "Events.parry_clash",
                 "Events.dungeon_floor_ready", "Events.coop_roster_changed", "tx:check"]
        with patch.object(m7_api, "inventory", wraps=m7_api.inventory) as read:
            report = m7_api.estimate_grants(names * 2, "sim")
            read.assert_called_once_with()
        self.assertEqual(report, m7_api.estimate_grants(names[::-1], "sim"))
        self.assertEqual(report["namespace_mask"], "0x0A808040")
        self.assertEqual(report["contexts"], [dict(member="Combat.on_parry_clash",
                                                  grant_context="Combat.on_parry_clash",
                                                  expansion="Rule.when(Events.parry_clash):run(fn)")])
        self.assertEqual([(s["event"], s["producer"]["module"], s["subscription_bit"])
                          for s in report["subscriptions"]], [
            ("Events.coop_roster_changed", "Coop", 201),
            ("Events.dungeon_floor_ready", "Craft", 134),
            ("Events.parry_clash", "Combat", 127), ("Events.phase", "Combat", 120)])
        self.assertEqual(report["subscriptions"][2]["members"], sorted(names[1:3]))
        combat, events, craft, coop, flow = report["grants"]
        self.assertEqual(combat["members"], sorted(names[:3]))
        self.assertEqual(events["members"], sorted(names))
        self.assertEqual(flow["members"], sorted(names[:-1]))
        self.assertEqual(coop["source"], report["subscriptions"][0]["producer"]["source"])
        self.assertEqual(craft["bit"], 23)

    def test_cli_text_and_json(self):
        text = subprocess.check_output([*self.command, "Combat.on_parry_clash", "Events.coop_roster_changed",
                                        "Entity.pos", "--mode", "sim"], text=True)
        for expected in ("Estimate for named calls only", "sapphire.actor (bit 2)", "Entity.pos(Actor)",
                         "expands to Rule.when(Events.parry_clash):run(fn)", "subscription bit 127",
                         "subscription bit 201"):
            self.assertIn(expected, text)
        raw = subprocess.check_output([*self.command, "Stage.map.world_to_screen", "--mode", "stage",
                                       "--json"], text=True)
        report = json.loads(raw)
        self.assertEqual(report["mode"], "stage")
        self.assertEqual(report["namespace_mask"], "0x00040000")
        self.assertEqual(report["combined_mask"], "0x0004000000000000")
        self.assertEqual(m7_api.estimate_grants(["Entity.pos(Actor)"], "sim")["namespace_mask"], "0x00000006")
        self.assertEqual(m7_api.estimate_grants(["Rule.when"], "sim")["namespace_mask"], "0x08000000")

    def test_claim_results_require_keys_in_lookup_and_grant_hints(self):
        notices = m7_api.browse_members(["Events"])[0]["keyed_results"]
        for event in ("Events.mount_result", "Events.affordance_result"):
            lookup = subprocess.check_output([sys.executable, "-ISB", m7_api.__file__, "--find", event], text=True)
            grants = subprocess.check_output([*self.command, event, "--mode", "sim"], text=True)
            for text in (lookup, grants):
                self.assertIn(f"Rule.when on {event} with the request's literal key", text)
                self.assertNotIn(f"Rule.when({event})", text)
                self.assertIn(notices[event], text)
            row, = m7_api.search(event, "sim")
            subscription, = m7_api.estimate_grants([event], "sim")["subscriptions"]
            self.assertEqual(row["keyed_result"], notices[event])
            self.assertEqual(subscription["keyed_result"], notices[event])
        rows = json.loads(subprocess.check_output([sys.executable, "-ISB", m7_api.__file__, "--json",
                                                   "--find-many", *notices, "Events.phase", "Actor.citizen"]))
        for report in rows:
            row, = report["results"]
            self.assertEqual(row.get("keyed_result"), notices.get(report["query"]))
        actor, = rows[-1]["results"]
        self.assertEqual(actor["mode"], "sim")
        self.assertEqual({site["mode"] for site in actor["starter_sites"]}, {"test"})
        grants = json.loads(subprocess.check_output([*self.command, *notices, "Events.phase",
                                                     "--mode", "sim", "--json"]))
        self.assertEqual({s["event"]: s["keyed_result"] for s in grants["subscriptions"]
                          if "keyed_result" in s}, notices)

    def test_reject_search_terms_idl_aliases_partial_names_and_arguments(self):
        for name in ("", " ", "phase", "Events", "sapphire.combat", "Stage.ui", "sapphire.flow.start",
                     "sapphire.actor.health", "actor.health", "Actor.Health", "Actor.health()", "Actor.health ",
                     "Entity.pos(Actor)()", "Entity.pos(42)", "42", "0x0200", "Events.phas", "Tx:check"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "exact Luau member"):
                m7_api.estimate_grants(["Actor.health", name], "sim")

    def test_invalid_cli_never_returns_partial_mask(self):
        for args, message in [
            ("Events.phase", "--mode sim"),
            ("Define.actor --mode cook", "--mode sim"),
            ("Stage.debug.draw_sphere --mode stage", "dev mode"),
            ("Test.case --mode sim", "test mode"),
            ("Events.phase --mode stage --mode sim", "exactly one"),
            ("Stage.photo.enter --grants Events.phase --mode sim", "stage mode"),
            ("Events.phase Events.phas --mode sim", "Events.phas"),
            ("Events.coop_action --mode sim", "Events.coop_action_rpc"),
            ("Fsm.start --mode sim", "StateMachine.start"),
            (":do --mode sim", ":run"),
            ("Query.actors_in_radius --mode sim", "Query.actors_near"),
            ("Actor.health --mode sim --find Actor", "--find"),
            ("Actor.health --mode sim --find ''", "--find"),
        ]:
            with self.subTest(args=args):
                result = subprocess.run([*self.command, *shlex.split(args), "--json"], capture_output=True, text=True)
                self.assertEqual((result.returncode, result.stdout), (2, ""))
                self.assertIn(message, result.stderr)


class SimSignalFixture(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.snippets = m7_api.examples()
        cls.members = m7_api.inventory()[1]

    def test_every_signature_has_a_typed_call(self):
        source, count = m7_api.signal_fixture(self.snippets, self.members)
        events = {key.split(".")[1] for key, row in self.members.items()
                  if key.startswith("events.") and key.count(".") == 1
                  and "event" in row and "migration_target" not in row}
        self.assertEqual(count, len(events))
        self.assertGreaterEqual(count, 129)
        expected = sorted(events | {f"_pad{i}" for i in range(256 - count)})
        self.assertEqual(len(expected), 256)
        for pattern in [r'read (\w+): Signal<.+, "\1"(?:, \{.+\}\??)?>,',
                        r'Rule\.when\(Events\.(\w+)[),]']:
            self.assertEqual(sorted(re.findall(pattern, source)), expected)
        self.assertEqual(source.count("= ev.probe"), 250)
        self.assertNotRegex(source, r"\b(any|unknown|_when)\b|--!nocheck")
        for body in self.snippets:
            if body.startswith("--!strict\n--@sim\n") and not body.startswith("--!strict\n--@sim\n--@grants"):
                self.assertIn(body.split("\n", 2)[2], source)

    def test_one_generic_signature_preserves_identity_and_filter_arity(self):
        source, _ = m7_api.signal_fixture(self.snippets, self.members)
        self.assertEqual(source.count("read when:"), 1)
        self.assertIn("read when: <T, K, F...>(Signal<T, K, F...>, F...) -> Builder<T>", source)
        self.assertIn('read phase: Signal<Phase, "phase">', source)
        self.assertIn('read field_reaction: Signal<Field, "field_reaction", {reaction: "arcane_overload"}?>', source)
        for key in ("quest_started", "quest_completed", "quest_failed"):
            self.assertIn(f'read {key}: Signal<QuestEvent, "{key}", {{key: "harbor_watch"}}?>', source)
        timing, _ = m7_api.signal_fixture(self.snippets, self.members, benchmark=True)
        for name, key in (("mount_result", "take_saddle"), ("affordance_result", "use_bench")):
            declaration = f'read {name}: Signal<{{read probe: "{name}"}}, "{name}"'
            self.assertIn(f'{declaration}, {{key: "{key}"}}>,', source)
            self.assertIn(f'Rule.when(Events.{name}, {{key = "{key}"}}):run(', source)
            self.assertIn(f'{declaration}>,', timing)
            self.assertIn(f'Rule.when(Events.{name}):run(', timing)

    def test_missing_inventory_or_nonliteral_example_fails(self):
        missing = {key: row for key, row in self.members.items() if row.get("event") != "Events.phase"}
        with self.assertRaisesRegex(ValueError, "catalogue"):
            m7_api.signal_fixture(self.snippets, missing)
        for change in ("Rule.when(key)", "_when.phase(Events.phase)", "Rule.when(Events.phase_other)",
                       "Rule.when(Events.phase)\nRule.when(key)",
                       "Rule.when(Events.phase)\nRule.when(Events.phase)",
                       "--[[Rule.when(Events.phase)]]", 'local ghost = "Rule.when(Events.phase)"'):
            edited = [body.replace("Rule.when(Events.phase)", change) for body in self.snippets]
            with self.assertRaises(ValueError):
                m7_api.signal_fixture(edited, self.members)

        commented = [body + "\n-- Rule.when(Events.phase)" for body in self.snippets]
        _, count = m7_api.signal_fixture(commented, self.members)
        self.assertEqual(count, 131)

    def test_strict_controls_point_to_the_mutation(self):
        expected_sites = ["ev.heath ", "ev.health = 0", "arcane_overlod", 'key = "harbor_watch"',
                          "{bad = 1}", "= Events.fact_learned", 'local _tag: "_pad1"',
                          ":where(function() return true end):where(", ":atomic():where(", ":atomic():atomic()",
                          "= Events.quest_failed", "Rule.when({})", 'Rule.when("phase")', "Events.phase.signature",
                          "Rule.when(Events.phase, {key", "harbor_wotch", "Rule.when = Rule.when",
                          'function() return 1, "phase" end', "setmetatable({}, {})", '__metatable = "Event"',
                          "getmetatable(Events.phase)", "Events.phase()", "Events.phase, nil", " :: string",
                          "Rule.when(Events.mount_result)", 'Events.mount_result, {key = "unknown_request"',
                          "Rule.when(Events.affordance_result)", 'Events.affordance_result, {key = "unknown_request"']
        with tempfile.TemporaryDirectory() as work, patch.object(m7_api, "typecheck") as analyze, \
                patch("builtins.print"):
            m7_api.check_signals("analyzer", Path(work), self.snippets, self.members)
            positive, *negatives = analyze.call_args_list
            self.assertFalse(positive.kwargs)
            source = positive.args[1].read_text(encoding="utf-8").splitlines()
            self.assertEqual(len(negatives), len(expected_sites))
            for check, marker in zip(negatives, expected_sites):
                line, token = check.kwargs["expected"]
                self.assertTrue(token)
                bad = check.args[1].read_text(encoding="utf-8").splitlines()
                self.assertEqual(bad[:line-1], source[:line-1])
                self.assertNotEqual(bad[line-1], source[line-1])
                self.assertIn(marker, bad[line-1])


if __name__ == "__main__":
    unittest.main()
