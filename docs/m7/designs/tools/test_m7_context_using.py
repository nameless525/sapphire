"""Match exact direct uses against the public starter list and full edit bundle."""
from contextlib import redirect_stderr, redirect_stdout
from hashlib import sha256
from io import StringIO
from itertools import combinations
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
from types import SimpleNamespace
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


CMD = [sys.executable, "-ISB", context.__file__]
API = [sys.executable, "-ISB", api.__file__]


class UsingOptions(unittest.TestCase):
    def refused(self, args, expected="error:"):
        out, err = StringIO(), StringIO()
        with redirect_stdout(out), redirect_stderr(err), self.assertRaises(SystemExit) as stop:
            context.main(args)
        self.assertEqual((stop.exception.code, out.getvalue()), (2, ""))
        self.assertIn(expected, err.getvalue())
        self.assertNotIn("Traceback", err.getvalue())

    def test_invalid_options_precede_all_document_reads(self):
        query = ["--mode", "sim", "--using", "Save.state"]
        with patch.object(api, "inventory") as inventory:
            for args in (["--using"], ["--using", "Save.state"], ["--mode", "sim"],
                         ["--mode", "cook", "--using", "Define.quest"], ["--mode", "sim", "--using"],
                         ["--mode", "sim", "--us", "Save.state"], [*query, "--using", "Rule.when"],
                         [*query, "--mode", "sim"], [*query, "--json", "--json"],
                         ["sim", *query], [*query, "--edits"], [*query, "--edit", "sim"],
                         [*query, "--bundle", "edits"], ["--mode", "stage", "--bundle", "packs"]):
                with self.subTest(args=args):
                    self.refused(args)
            inventory.assert_not_called()

    def test_exact_spelling_selectors_migration_and_mode_are_mandatory(self):
        for mode, term, reason in [
            ("sim", "actor.is_alive", "Actor.is_alive"), ("sim", "Actor.is_allive", "Actor.is_alive"),
            ("sim", "Stage.ui.bind_objective", "belongs to stage"), ("stage", "Rule.when", "belongs to sim"),
            ("stage", "Stage.input.bind_action", "needs a route"),
            ("stage", "Stage.input.bind_action(prompt)", "exact Luau member"),
            ("sim", "sapphire.world.tick", "World.tick"), ("sim", "Fsm.transition", "Migrate"),
            ("sim", "Rule.when()", "exact Luau member"), ("sim", "", "exact Luau member"),
        ]:
            first = "Ai.set_brain" if mode == "sim" else "Stage.ui.bind_target"
            with self.subTest(term=term):
                self.refused(["--mode", mode, "--using", first, term, "--json"], reason)

    def test_response_and_publication_fail_as_a_whole(self):
        query = ["--mode", "sim", "--using", "Quest.advance", "--json"]
        # The view fits, but the complete JSON envelope would overflow.
        with patch.object(context, "CAP", max(map(len, context.packs(edits=True).values())) + 1):
            self.refused(query, "--using response")
        # Even a separate, unselected fixture must pass the bundle checks.
        original = api.author_template

        def damaged(name):
            if name == "scene":
                raise ValueError("missing insertion point")
            return original(name)

        with patch.object(api, "author_template", side_effect=damaged):
            self.refused(query, "missing insertion point")
        with patch.object(api, "inventory", side_effect=ValueError("stale surface")):
            self.refused(query, "stale surface")

    def test_related_project_counts_toward_the_entire_response_cap(self):
        snapshot = context.StarterUses()
        terms = ["Events.action_pressed", "Quest.advance"]
        result = snapshot.find("sim", terms)
        self.assertIn("related_project", result)
        size = len(json.dumps(result, indent=2, ensure_ascii=False).encode()) + 1
        with patch.object(context, "StarterUses", return_value=snapshot), patch.object(context, "CAP", size):
            self.refused(["--mode", "sim", "--using", *terms, "--json"], "--using response")


class PublishedUses(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.snapshot = context.StarterUses()
        cls.views = json.loads(subprocess.check_output([*CMD, "--bundle", "edits"]))
        cls.rows = {mode: json.loads(subprocess.check_output(
            [*API, "--list-starters", "--mode", mode, "--json"])) for mode in ("sim", "stage")}

    def test_every_runtime_singleton_and_pair_against_independent_list_and_bundle(self):
        for mode, rows in self.rows.items():
            names = sorted({member for row in rows for member in row["members"]})
            lengths = {row["name"]: len(api.starter(row["name"]).splitlines()) for row in rows}
            hits = misses = related = 0
            for terms in (*combinations(names, 1), *combinations(names, 2)):
                candidates = [row for row in rows if set(terms).issubset(row["members"])]
                result = self.snapshot.find(mode, terms)
                self.assertEqual(self.snapshot.find(mode, [*reversed(terms), *terms]), result)
                self.assertEqual((result["mode"], result["terms"]), (mode, list(terms)))
                if not candidates:
                    self.assertEqual(result["status"], "no_joint_use")
                    self.assertFalse({"edits", "namespace_mask", "missing"} & result.keys())
                    projects = [p for p in context.PROJECTS
                                if all(any(term in row["members"] and row["name"] in p.MODULES for row in rows)
                                       for term in terms)]
                    if len(projects) == 1:
                        self.assertEqual(result["related_project"]["starter_modules"], list(projects[0].MODULES))
                        related += 1
                    else:
                        self.assertNotIn("related_project", result)
                    misses += 1
                    continue
                self.assertNotIn("related_project", result)
                name = min((len(set(row["members"]) - set(terms)), lengths[row["name"]], row["name"])
                           for row in candidates)[2]
                self.assertEqual(result["status"], "same_module")
                self.assertIn("different handlers", result["scope"])
                self.assertEqual(result["edits"], {name: self.views[name]})
                hits += len(terms) == 2
            self.assertEqual((len(names), hits, misses), (44, 285, 661) if mode == "sim" else (16, 31, 89))
            self.assertEqual(related, 63 if mode == "sim" else 1)

    def test_project_hint_is_read_only_and_preserves_handler_warnings(self):
        for mode, terms, project in (
                ("sim", ["Events.action_pressed", "Quest.advance"], context.m7_harbor),
                ("stage", ["Stage.input.bind_action(project_action)", "Stage.ui.bind_objective"], context.m7_signal)):
            args = [*CMD, "--mode", mode, "--using", *terms]
            plain = subprocess.run(args, capture_output=True, text=True)
            data = subprocess.run([*args, "--json"], capture_output=True, text=True)
            self.assertEqual((plain.returncode, data.returncode, plain.stderr, data.stderr), (1, 1, "", ""))
            result = json.loads(data.stdout)
            self.assertEqual(result["status"], "no_joint_use")
            self.assertFalse({"edits", "grants", "namespace_mask", "stage_event_mask"} & result.keys())
            hint = result["related_project"]
            self.assertEqual(hint["project"], Path(project.__file__).stem)
            self.assertEqual(hint["scope"], "Separate modules. No common handler or combined grants.")
            for text in (hint["scope"], hint["inspect"], result["discovery"], *result["notes"]):
                self.assertIn(text, plain.stdout)
            if mode == "sim":
                self.assertIn("Events.action_pressed cannot supply the context for Quest.advance", plain.stdout)
            command = shlex.split(hint["inspect"])
            self.assertEqual(command, ["python3", "-ISB", "designs/tools/m7_context.py", "--bundle", "edits",
                                       "--only", *project.MODULES])
            self.assertEqual(json.loads(subprocess.check_output([*CMD, *command[3:]])),
                             {name: self.views[name] for name in project.MODULES})
            prior = self.snapshot.find(mode, terms)
            prior["related_project"]["starter_modules"].clear()
            self.assertEqual(self.snapshot.find(mode, terms)["related_project"]["starter_modules"],
                             list(project.MODULES))

    def test_ambiguous_partial_and_wrong_mode_coverage_cannot_suggest_a_project(self):
        terms = ["Events.action_pressed", "Quest.advance"]
        other = SimpleNamespace(MODULES=("whistle", "beacon"), __file__="other.py")
        with patch.object(context, "PROJECTS", (*context.PROJECTS, other)):
            result = context.StarterUses().find("sim", terms)
        self.assertEqual(result["status"], "no_joint_use")
        self.assertNotIn("related_project", result)
        for extra in ("Coop.player_actor", "Actor.is_alive", "Actor.citizen"):
            self.assertNotIn("related_project", self.snapshot.find("sim", [*terms, extra]))
        self.assertNotIn("related_project", self.snapshot.find("sim", ["Events.action_pressed", "Actor.is_alive"]))
        with self.assertRaisesRegex(ValueError, "belongs to stage"):
            self.snapshot.find("sim", ["Events.action_pressed", "Stage.input.bind_action(project_action)"])

    def test_typo_indexes_are_lazy_local_to_each_snapshot_and_mode(self):
        with patch.object(api, "_spellings", wraps=api._spellings) as build:
            snapshot = context.StarterUses()
            snapshot.find("sim", ["World.flag"])
            snapshot.find("stage", ["Stage.ui.bind_target"])
            build.assert_not_called()
            for mode in ("sim", "stage"):
                for term, hint in (("Ai.set_brian", "Ai.set_brain"), ("Stage.ui.bind_targe", "Stage.ui.bind_target")):
                    with self.assertRaises(ValueError) as error:
                        snapshot.find(mode, [term])
                    self.assertEqual(hint in str(error.exception), hint.startswith("Stage.") == (mode == "stage"))
            self.assertEqual([call.args[1] for call in build.call_args_list], ["sim", "stage"])
            with self.assertRaisesRegex(ValueError, "Ai.set_brain"):
                context.StarterUses().find("sim", ["Ai.set_brian"])
            self.assertEqual(build.call_count, 3)

    def test_direct_site_locations_match_member_discovery_including_routed_calls(self):
        for mode, rows in self.rows.items():
            owners = {api.member_module(self.snapshot.members[name.casefold()])
                      for row in rows for name in row["members"]}
            uses = {term: sites for report in api.browse_members(sorted(owners), mode)
                    for term, sites in report["starter_sites"].items()}
            for row in rows:
                name, source = row["name"], row["source"]
                result = self.snapshot.find(mode, row["members"])
                text = result["edits"][name]["text"]
                start = int(text.split(source + "#L", 1)[1].split()[0])
                table = text.split("```text\n", 1)[1].split("\n```", 1)[0]
                for line in table.splitlines():
                    term, _, _, positions = line.split("  ")
                    sites = [s for s in uses[term] if s["starter"] == name and s["mode"] == mode]
                    self.assertEqual({s["source"] for s in sites}, {source})
                    self.assertEqual(positions.split(", "), [f"{s['line'] - start + 1}:{s['column']}" for s in sites])

    def test_misses_distinguish_coverage_from_availability_and_skip_offline_uses(self):
        for mode, terms, missing in (
            ("sim", ["Quest.get", "Quest.advance"], ["Quest.get"]),
            ("sim", ["Actor.citizen"], ["Actor.citizen"]),
            ("sim", [":cooldown"], [":cooldown"]),
            ("sim", ["Coop.player_actor", "Actor.is_alive"], ["Coop.player_actor"]),
            ("stage", ["Stage.ui.bind_target(prompt)"], ["Stage.ui.bind_target(prompt)"]),
            ("stage", ["Stage.input.bind_action(send_coop_action)"], ["Stage.input.bind_action(send_coop_action)"]),
            ("sim", ["Tx.run", ":atomic"], None),
        ):
            with self.subTest(terms=terms):
                run = subprocess.run([*CMD, "--using", *terms, "--mode", mode, "--json"], capture_output=True)
                self.assertEqual((run.returncode, run.stderr), (1, b""))
                result = json.loads(run.stdout)
                self.assertEqual(result["status"], "no_direct_use" if missing else "no_joint_use")
                self.assertEqual(result.get("missing"), missing)
                self.assertEqual(result.get("offline_test_examples"),
                                 {"Actor.citizen": ["case"]} if "Actor.citizen" in terms else None)
                self.assertFalse({"edits", "namespace_mask", "grants", "stage_event_mask"} & result.keys())
                self.assertIn("unknown", result["scope"])
                lookup = missing or sorted(terms)
                self.assertEqual(shlex.split(result["discovery"]), ["python3", "-ISB", "designs/tools/m7_api.py",
                                 "--find" if len(lookup) == 1 else "--find-many", *lookup, "--json"])

    def test_nested_result_metadata_does_not_escape_the_snapshot(self):
        terms = ["Quest.advance", "Events.quest_completed"]
        report = self.snapshot.find("sim", terms)
        report["requirements"]["Quest.advance"]["quest_events"].clear()
        report["edits"]["beacon"].clear()
        again = self.snapshot.find("sim", terms)
        self.assertEqual(again["requirements"]["Quest.advance"]["quest_events"],
                         ["Events.quest_started", "Events.objective_changed"])
        self.assertEqual(again["edits"]["beacon"], self.views["beacon"])

    def test_only_selected_starters_are_hashed_once_per_snapshot(self):
        with patch.object(context, "manifest", wraps=context.manifest) as build:
            snapshot = context.StarterUses()
            snapshot.find("sim", ["Quest.get"])
            build.assert_not_called()
            row = snapshot.find("sim", ["Quest.advance"])["edits"]["beacon"]
            row["text"] = "discarded"
            second = snapshot.find("sim", ["Quest.advance", "World.set_flag"])
            self.assertEqual(second["edits"]["beacon"], self.views["beacon"])
            build.assert_called_once()
            context.StarterUses().find("sim", ["Quest.advance"])
            self.assertEqual(build.call_count, 2)

    def test_large_event_and_quest_lookup_groups_the_same_context_constraint_once(self):
        terms = sorted(row["canonical_member"] for row in api.canonical_members(self.snapshot.members)
                       if row["mode"] == "sim" and row["canonical_member"].startswith(("Events.", "Quest.")))
        self.assertGreater(len(terms), 100)
        for flags in ([], ["--json"]):
            run = subprocess.run([*CMD, "--using", *terms, "--mode", "sim", *flags], capture_output=True)
            self.assertEqual((run.returncode, run.stderr), (1, b""))
            self.assertLess(len(run.stdout), context.CAP)
            self.assertEqual(run.stdout.count(b"cannot supply the context"), 1)
        report = json.loads(run.stdout)
        self.assertEqual(report["terms"], terms)
        shared, = [note for note in report["notes"] if "cannot supply" in note]
        self.assertIn("Events.quest_completed", shared)
        for command in ("Quest.advance", "Quest.complete", "Quest.fail"):
            self.assertIn(command, shared)
            self.assertEqual(report["requirements"][command]["quest_events"],
                             ["Events.quest_started", "Events.objective_changed"])

    def test_same_module_does_not_make_one_event_the_origin_of_another_command(self):
        for name, terms in [
            ("sim", ["Rule.when", "Tx.run", "Ai.set_brain", "Combat.force_move"]),
            ("beacon", ["Events.objective_changed", "Quest.advance", "World.set_flag"]),
            ("beacon", ["Events.quest_completed", "Quest.advance"]),
            ("scene", ["Stage.events.sequence_ready", "Stage.anim.set_scene_tempo"]),
            ("saddle", ["Mounts.mount", "Events.mount_result"]),
            ("ward_order", ["Actor.by_role", "Actor.is_alive", "Combat.force_move", "World.set_flag"]),
            ("ward_panel", ["Stage.ui.bind_panel"]),
            ("whistle_input", ["Stage.input.bind_action(project_action)"]),
        ]:
            mode = self.views[name]["mode"]
            command = [*CMD, "--mode", mode, "--using", *terms]
            plain = subprocess.check_output(command)
            data = subprocess.check_output([*command, "--json"])
            report = json.loads(data)
            self.assertEqual(report, self.snapshot.find(mode, terms))
            self.assertLess(max(len(plain), len(data)), context.CAP)
            view = report["edits"][name]
            self.assertEqual(view, self.views[name])
            edit = view["text"].encode()
            self.assertTrue(plain.endswith(edit))
            self.assertEqual((view["bytes"], view["sha256"]), (len(edit), sha256(edit).hexdigest()))
            self.assertIn(b"different handlers", plain[:200])
            if name == "beacon":
                self.assertEqual(report["requirements"]["Quest.advance"]["quest_events"],
                                 ["Events.quest_started", "Events.objective_changed"])
                self.assertEqual(b"Events.quest_completed cannot supply" in plain, "Events.quest_completed" in terms)
            if name == "saddle":
                self.assertEqual(report["requirements"]["Mounts.mount"]["requires_result"], "Events.mount_result")
                self.assertIn(b"separate keyed listener", plain)
                note = report["requirements"]["Events.mount_result"]["keyed_result"]
                self.assertEqual(note, api.browse_members(["Events"])[0]["keyed_results"]["Events.mount_result"])
                self.assertIn(note.encode(), plain)
            if name == "whistle_input":
                self.assertIn(b"Stage.define.input_map for whistle", edit)

    def test_fresh_snapshot_tracks_real_sites_and_excludes_quoted_or_commented_text(self):
        original = Path.read_text
        target = api.STARTERS["beacon"].source

        def without_discovery(path, **kwargs):
            text = original(path, **kwargs)
            if path == target:
                text = text.replace("Codex.discover(", 'local _ = "Codex.discover()" -- Codex.discover(')
            return text

        terms = ["Rule.when", "Codex.discover"]
        with patch.object(Path, "read_text", without_discovery), \
                patch.object(api, "inventory", wraps=api.inventory) as review:
            snapshot = context.StarterUses()
            self.assertEqual(snapshot.find("sim", terms)["missing"], ["Codex.discover"])
            self.assertEqual(snapshot.find("sim", ["Tx.run"])["status"], "same_module")
            review.assert_called_once()
        self.assertEqual(context.StarterUses().find("sim", terms)["status"], "same_module")

    @unittest.skipUnless(os.environ.get("LUAU_ANALYZER"), "set LUAU_ANALYZER for strict and AST parity")
    def test_exported_edit_sites_match_the_offline_parser_and_pass_strict_check(self):
        session = m7_needs.EditSession()
        with tempfile.TemporaryDirectory() as folder:
            for mode, rows in self.rows.items():
                for row in rows:
                    name = row["name"]
                    view = self.snapshot.find(mode, row["members"])["edits"][name]["text"]
                    path = Path(folder, name + ".luau")
                    source = view.split("```luau\n", 1)[1].split("```", 1)[0]
                    self.assertEqual(source, api.starter(name))
                    path.write_text(source, encoding="utf-8")
                    result = m7_needs.check_example(name, path, os.environ["LUAU_ANALYZER"], session=session)
                    self.assertTrue(result["ok"], result)
                    locations = [{key: site[key] for key in ("member", "line", "column")}
                                 for site in result["sites"]]
                    self.assertEqual(locations, list(api.literal_sites(source)))


if __name__ == "__main__":
    unittest.main()
