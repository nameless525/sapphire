"""Discovery work bounds and live-source controls, independent of wall-clock timing."""
from pathlib import Path
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_api as api
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api as api


class DiscoveryCost(unittest.TestCase):
    def test_independent_batch_replies(self):
        for query in ("Ai.set_brain", "Ai"):
            a, b = api.search_many([query, query])
            self.assertEqual(a, b)
            first, second = a["results"][0], b["results"][0]
            self.assertIsNot(first, second)
            if "starter_sites" in first:
                self.assertTrue(first["starter_sites"])
                first["starter_sites"].clear()
                self.assertTrue(second["starter_sites"])
            first.clear()
            self.assertTrue(second)

    def test_all_published_names_share_one_review_and_one_pass_over_the_starters(self):
        names = sorted({member for row in api.list_starters() for member in row["members"]})
        queries = names + ["Actor.citizen", "sapphire.ai.set_brain", "Ai.set_brain()", "Ai"]
        reads = []
        read = Path.read_text

        def counted(path, **kwargs):
            reads.append(path)
            return read(path, **kwargs)

        with patch.object(Path, "read_text", counted), \
                patch.object(api, "inventory", wraps=api.inventory) as inventory, \
                patch.object(api, "literal_sites", wraps=api.literal_sites) as sites:
            reports = api.search_many(queries)
        inventory.assert_called_once()
        self.assertCountEqual(reads, {spec.source for spec in api.STARTERS.values()})
        self.assertEqual(sites.call_count, len(api.STARTERS))
        self.assertEqual([r["query"] for r in reports], queries)
        self.assertEqual(sum(len(r["results"][0]["starter_sites"]) for r in reports[:len(names)]), 144)
        self.assertEqual(reports[-2]["results"], reports[-3]["results"])
        self.assertNotIn("starter_sites", reports[-1]["results"][0])

    def test_owner_search_and_misses_need_no_starter_reads(self):
        with patch.object(api, "starter") as starter:
            results = api.search_many(["Ai", "sapphire.actor", "Ai.set_brian", "tx:check"], mode="stage")
            self.assertTrue(all(not result["results"] for result in results))
            self.assertTrue(api.search_many(["Ai", "sapphire.actor"])[0]["results"])
            starter.assert_not_called()

    def test_requirements_reach_aliases_in_one_member_scan(self):
        class CountedMembers(dict):
            scans = 0

            def items(self):
                self.scans += 1
                return super().items()

        apply_requirements = api.index_prerequisites

        def measure(domains, members, requirements):
            counted = CountedMembers(members)
            apply_requirements(domains, counted, requirements)
            self.assertLessEqual(counted.scans, 1)
            members.update(counted)

        # Drop the cached D35 parse. Otherwise inventory() skips the measured call.
        with patch.object(api, "_last_inventory", None), \
                patch.object(api, "index_prerequisites", side_effect=measure) as indexed:
            _, members = api.inventory()
        indexed.assert_called_once()
        for key in ("quest.advance", "mounts.mount", "ai.reserve_affordance"):
            self.assertIn("prerequisite", members[key])
            self.assertEqual(members[key], members["sapphire." + key])

    def test_repeated_queries_observe_edits_and_recheck_surface(self):
        original, = api.search("Quest.advance")
        read = Path.read_text

        def shift(path, **kwargs):
            text = read(path, **kwargs)
            return "\n" + text if path == api.D35 else text

        with patch.object(Path, "read_text", shift):
            moved, = api.search("Quest.advance")
        location, line = original["source"].split("#L")
        self.assertEqual(moved["source"], f"{location}#L{int(line) + 1}")
        self.assertEqual(list(api.search("Quest.advance")), [original])
        with patch.object(Path, "read_bytes", return_value=b""):
            for query in (lambda: list(api.search("Quest.advance")), lambda: list(api.list_starters()),
                          lambda: api.search_many(["Ai", "Quest.advance"]),
                          lambda: api.estimate_grants(["Quest.advance"], "sim")):
                with self.assertRaisesRegex(ValueError, "Unreviewed D35"):
                    query()


if __name__ == "__main__":
    unittest.main()
