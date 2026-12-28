"""Inventory reuse must observe live inputs and detach every returned graph."""
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_api as api
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api as api


class VerifiedInventory(unittest.TestCase):
    def setUp(self):
        isolated = patch.object(api, "_last_inventory", None)
        isolated.start()
        self.addCleanup(isolated.stop)

    def test_mutations_cannot_escape_through_shared_members_grants_or_fences(self):
        documents = {}
        with patch.object(api, "_read_inventory", wraps=api._read_inventory) as parse:
            domains, members = api.inventory(documents=documents)
            for _ in range(2):
                domains[0]["modules"].clear()
                members["events.phase"]["producer"].clear()
                members["events.phase"]["rule_when_grants"][0].clear()
                members["stage.input.bind_action"]["grant_selectors"].clear()
                documents[api.D35][1].clear()
                domains, members = api.inventory(documents=documents)
                self.assertTrue(domains[0]["modules"])
                self.assertEqual(members["events.phase"]["producer"]["namespace"], "sapphire.combat")
                self.assertTrue(members["events.phase"]["rule_when_grants"][0])
                self.assertTrue(members["stage.input.bind_action"]["grant_selectors"])
                self.assertEqual(documents[api.D35][1], api.luau_blocks(api.D35))
            self.assertTrue(api.browse_members(["Rule"])[0]["members"])
            self.assertTrue(api.search_many(["Events.phase"])[0]["results"])
            parse.assert_called_once()

    def test_identical_size_and_timestamp_cannot_hide_source_or_surface_edits(self):
        def overwrite(path, data):
            stat = path.stat()
            self.assertEqual(stat.st_size, len(data))
            path.write_bytes(data)
            os.utime(path, ns=(stat.st_atime_ns, stat.st_mtime_ns))
            self.assertEqual(path.stat().st_mtime_ns, stat.st_mtime_ns)

        text, pin = api.D35.read_bytes(), api.SURFACE.read_bytes()
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            design, surface = root / api.D35.name, root / api.SURFACE.name
            design.write_bytes(text)
            surface.write_bytes(pin)
            with patch.object(api.m7, "D", root), patch.object(api, "D35", design), patch.object(api, "SURFACE", surface):
                original = api.inventory()
                replacement = b"Rng.int(stream, 0, 4)"
                edited = text.replace(b"Rng.int(stream, 0, 6)", replacement)
                self.assertNotEqual(text, edited)
                overwrite(design, edited)
                documents = {}
                self.assertEqual(original, api.inventory(documents=documents))
                self.assertIn(replacement.decode(), "".join(documents[design][1]))
                invalid = edited.replace(b"`stance`", b"`stancx`")
                self.assertNotEqual(edited, invalid)
                overwrite(design, invalid)
                with self.assertRaisesRegex(ValueError, "sapphire.combat"):
                    api.inventory()
                self.assertIn("combat.stancx", api._read_inventory({})[1])
                overwrite(design, edited)
                self.assertEqual(original, api.inventory())
                overwrite(surface, b"!" + pin[1:])
                with self.assertRaisesRegex(ValueError, "Unreviewed D35"):
                    api.inventory()
                overwrite(surface, pin)
                self.assertEqual(original, api.inventory())

    def test_shared_verbs_stay_ambiguous_after_further_repetitions(self):
        domain = dict(namespace="sapphire.sample", modules=["Primary", "Other"], mode="sim",
                      description="`launch` `Other.launch` `launch` `Other.launch` `go` `Primary.go`")
        terms = {key: value for key, _, value in api.qualified_terms([domain])}
        self.assertNotIn("sapphire.sample.launch", terms)
        self.assertEqual(terms["sapphire.sample.go"], "Primary.go")
        self.assertEqual(terms["primary.launch"], "Primary.launch")
        self.assertEqual(terms["other.launch"], "Other.launch")

    def test_common_field_shortcut_can_never_hide_a_member_override(self):
        domains, members = api.inventory()
        name = "actor.health"
        original = api.surface_records(domains, members)["sapphire.actor"]["terms"][name]
        self.assertEqual(original, {"canonical_member": "Actor.health"})
        for field, value in (("bit", 987), ("mode", "stage"), ("modules", ["Extra"]), ("wasm", False)):
            changed = dict(members)
            changed[name] = dict(members[name], **{field: value})
            term = api.surface_records(domains, changed)["sapphire.actor"]["terms"][name]
            self.assertEqual(term, dict(original, **{field: value}))


if __name__ == "__main__":
    unittest.main()
