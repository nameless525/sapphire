"""Checked owner browsing, failure boundaries and batch work counts."""
from io import StringIO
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


class OwnerDiscovery(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.domains, cls.members = api.inventory()
        names = list(dict.fromkeys(owner for row in cls.domains for owner in (row["namespace"], *row["modules"])))
        cls.reports = {row["owner"]: row for row in api.browse_members(names)}
        cls.command = [sys.executable, "-ISB", api.__file__, "--members"]

    def test_modules_partition_the_reviewed_names_and_preserve_bank_and_provenance(self):
        all_names = []
        for domain in self.domains:
            namespace = domain["namespace"]
            report = self.reports[namespace]
            expected = {row["canonical_member"] for row in self.members.values()
                        if row["namespace"] == namespace and "migration_target" not in row}
            self.assertEqual(report["members"], sorted(expected))
            names = []
            for module in domain["modules"]:
                group = self.reports[module]
                for field in ("namespace", "bank", "mode", "bit", "source"):
                    self.assertEqual(group[field], domain[field])
                self.assertIn("No SDK bindings", group["scope"])
                names.extend(group["members"])
            self.assertCountEqual(names, expected)
            all_names.extend(names)
        self.assertEqual(len(set(all_names)), 1187)
        self.assertEqual(len(all_names), 1187)
        for name in ("Cond", "legacy_m6_flat"):
            self.assertEqual(self.reports[name]["members"], [])

    def test_shared_domains_do_not_turn_builders_receivers_or_siblings_into_aliases(self):
        names = {owner: row["members"] for owner, row in self.reports.items()}
        self.assertEqual(names["Tx"], ["Tx.run", "tx:check", "tx:require"])
        self.assertTrue(all(name.startswith("Events.") for name in names["Events"]))
        self.assertTrue(all(name.startswith(("Test.", "t:")) for name in names["Test"]))
        self.assertEqual(names["Rule"], [":atomic", ":confirmed_only", ":cooldown", ":priority",
                                         ":run", ":where", "Rule.on", "Rule.when"])
        self.assertIn(":filter_hostile", names["Query"])
        self.assertEqual(names["Ref"], ["Ref.actor"])
        self.assertIn("Define.actor", names["Define"])
        for module in ("Timeline", "StateMachine"):
            self.assertIn(module + ".start", names[module])
            self.assertTrue(all(name.startswith(module + ".") for name in names[module]))
        self.assertNotIn("sapphire.flow.start", names["sapphire.flow"])
        keyed = self.reports["Events"]["keyed_results"]
        self.assertEqual(set(keyed), set(api.CLAIM_RESULTS.values()))
        for command, event in api.CLAIM_RESULTS.items():
            for expected in (command, "exactly one", "literal key", ":where", ":cooldown", "#claim-results"):
                self.assertIn(expected, keyed[event])

    def test_exact_sites_round_trip_including_test_mode_and_the_routed_action(self):
        published = {}
        count = 0
        for domain in self.domains:
            report = self.reports[domain["namespace"]]
            for term, sites in report["starter_sites"].items():
                for site in sites:
                    count += 1
                    self.assertEqual(site["mode"], api.STARTERS[site["starter"]].mode)
                    path = api.m7.D.parent / site["source"]
                    if path not in published:
                        published[path] = path.read_bytes().splitlines()
                    line = published[path][site["line"] - 1]
                    self.assertTrue(line[site["column"] - 1:].startswith(term.partition("(")[0].encode()))
        self.assertEqual(count, 144)
        tests = self.reports["Actor"]["starter_sites"]["Actor.citizen"]
        self.assertIn(("case", "test"), [(s["starter"], s["mode"]) for s in tests])
        action = "Stage.input.bind_action"
        bindings = self.reports["Stage.input"]
        self.assertNotIn(action, bindings["starter_sites"])
        self.assertTrue(bindings["selectors"][action]["required"])
        self.assertFalse(self.reports["Stage.ui"]["selectors"]["Stage.ui.bind_target"]["required"])
        self.assertEqual(set(bindings["starter_sites"]), {action + "(project_action)"})
        for selector in bindings["selectors"][action]["choices"]:
            self.assertNotIn(selector, bindings["members"])
            self.assertIn(selector.casefold(), self.members)

    def test_cli_order_misses_modes_and_suggestions(self):
        queries = ["tx", "Qeust", "sapphire.flow.start", "Fsm", "Stage.ui", "tx"]
        result = subprocess.run([*self.command, *queries, "--mode", "sim", "--json"],
                                capture_output=True, text=True)
        self.assertEqual((result.returncode, result.stderr), (1, ""))
        reports = json.loads(result.stdout)
        self.assertEqual([row["query"] for row in reports], queries)
        self.assertEqual([row["owner"] for row in reports], ["Tx", None, None, None, None, "Tx"])
        self.assertEqual(reports[0], reports[-1])
        self.assertEqual(reports[1]["suggestions"], ["Quest"])
        self.assertEqual(reports[3]["suggestions"], ["StateMachine"])
        self.assertEqual(reports[4]["required_mode"], "stage")
        for row in reports[1:-1]:
            self.assertNotIn("members", row)
        result = subprocess.run([*self.command, "Stage.input", "Ai", "Qeust"], capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("Check Quest.", result.stderr)
        self.assertNotIn("Qeust", result.stdout)
        self.assertIn("Ai.set_brain  --starter atomic (sim)", result.stdout)
        self.assertIn("--grants selector (required)", result.stdout)
        self.assertIn("'Stage.input.bind_action(project_action)'  --starter whistle_input (stage)", result.stdout)
        for flags in ([], ["Tx", "--members", "Ai"], ["Rule", "--find", "Ai"]):
            result = subprocess.run([*self.command, *flags], capture_output=True)
            self.assertEqual((result.returncode, result.stdout), (2, b""))

    def test_duplicates_are_independent_and_share_one_validated_snapshot(self):
        with patch.object(api, "inventory", wraps=api.inventory) as inventories, \
                patch.object(api, "literal_sites", wraps=api.literal_sites) as sites:
            first, second, combat, namespace, repeat = api.browse_members(
                ["Stage.input", "Stage.input", "Combat", "sapphire.combat", "Combat"])
        self.assertEqual(first, second)
        inventories.assert_called_once()
        self.assertEqual(sites.call_count, len(api.STARTERS))
        first["selectors"]["Stage.input.bind_action"]["choices"].clear()
        next(iter(first["starter_sites"].values()))[0].clear()
        self.assertEqual(second, self.reports["Stage.input"])
        phase = next(item for item in combat["produced_events"] if item["event"] == "Events.phase")
        phase["producer"].clear()
        phase["starter_sites"][0].clear()
        phase["rule_when_grants"][0].clear()
        combat["produced_events"].clear()
        self.assertEqual(namespace, self.reports["sapphire.combat"])
        self.assertEqual(repeat, self.reports["Combat"])

    def test_producer_browse_cli_separates_registrations_from_members(self):
        owners = ["Quest", "Mounts", "Stage.sim_read", "Stage.anim", "Ticks"]
        output = subprocess.check_output([*self.command, *owners], text=True)
        self.assertEqual(output.count("  Produced events\n"), 4)
        self.assertIn("Rule.when(Events.quest_completed)  (subscription bit 146)  --starter beacon (sim)", output)
        self.assertIn("Stage.events.tick_receipts(fn)  (subscription bit 0)", output)
        self.assertIn("Stage.events.when(Stage.events.sequence_ready, fn)  (subscription bit 2)", output)
        self.assertIn("Omit :where and :cooldown", output)
        self.assertNotIn("Rule.when(Events.mount_result)", output)
        entries = json.loads(subprocess.check_output([*self.command, *owners, "--json"]))
        self.assertEqual(entries, [self.reports[owner] for owner in owners])
        self.assertEqual(entries[-1]["produced_events"], [])

    def test_bad_publication_releases_no_rows_or_suggestions(self):
        read = Path.read_text
        for source, addition in [(api.D35, "\0"), (api.STARTERS["whistle_map"].source, "--@sim\n"),
                                 (api.STARTERS["consent"].source, '-- "\0"\n')]:
            def damaged(path, **kwargs):
                return read(path, **kwargs) + (addition if path == source else "")

            with self.subTest(source=source), patch.object(Path, "read_text", damaged), \
                    patch.object(sys, "argv", ["m7_api.py", "--members", "Ai", "Qeust", "--json"]), \
                    patch.object(sys, "stdout", StringIO()) as out, patch.object(sys, "stderr", StringIO()) as err, \
                    self.assertRaises(SystemExit) as stop:
                api.main()
            self.assertEqual((stop.exception.code, out.getvalue()), (2, ""))
            self.assertNotIn("Check Quest", err.getvalue())
            self.assertNotIn("Traceback", err.getvalue())
        with patch.object(Path, "read_bytes", return_value=b""), self.assertRaisesRegex(ValueError, "Unreviewed"):
            api.browse_members(["Rule"])

    def test_fence_selection_needs_a_live_call_in_the_selected_body(self):
        for name in ("quest", "surge", "cook", "case"):
            header, mode, body = api.starter(name).split("\n", 2)
            for decoy in ("--[[\n" + body + "]]", "local example = [=[\n" + body + "]=]"):
                source = "\n".join((header, mode, decoy))
                with self.subTest(name=name, decoy=decoy[:10]), self.assertRaisesRegex(ValueError, "one direct"):
                    api.starter(name, blocks={api.D35: [source]})


class BatchDiscovery(unittest.TestCase):
    def test_indexes_are_local_lazy_and_built_once_per_batch(self):
        queries = ["Qeust.start", "Ai.set_brian", "sapphire.flow.start", "tx:chek", "Stage.ui.bind_targe",
                   "sapphire.define.actor", ":colodown", "Ai.set_brian", "Stage.uibind_target"]
        with patch.object(api, "_spellings", wraps=api._spellings) as lookup:
            api.search_many(queries)
            api.search_many(["Ai.set_brain", "Quest.advance"], hints=[])
            lookup.assert_not_called()
            hints = []
            self.assertTrue(all(not r["results"] for r in api.search_many(queries, hints=hints)))
            lookup.assert_called_once()
            self.assertEqual(hints, [[], ["Ai.set_brain"], ["StateMachine.start", "Timeline.start"],
                                     ["tx:check"], ["Stage.ui.bind_target"], ["Define.actor", "Ref.actor"],
                                     [":cooldown"], ["Ai.set_brain"], ["Stage.ui.bind_target"]])
            hints = []
            api.search_many(queries, "stage", hints=hints)
            self.assertEqual(lookup.call_count, 2)
            self.assertEqual([h for h in hints if h], [["Stage.ui.bind_target"]] * 2)

    def test_nested_results_for_aliases_and_overlapping_terms_are_detached(self):
        queries = ["Events.phase", "sapphire.events.phase", "Quest.advance", "Quest.advance",
                   "Quest", "quest active"]
        first, second, third, fourth, owner, text = api.search_many(queries)
        phase = first["results"][0]
        phase["starter_example"].clear()
        phase["starter_sites"][0].clear()
        phase["rule_when_grants"][0].clear()
        phase["producer"].clear()
        third["results"][0]["quest_events"].clear()
        owner["results"][0]["modules"].clear()
        for report in (second, fourth, text):
            self.assertEqual(report["results"], list(api.search(report["query"])))


if __name__ == "__main__":
    unittest.main()
