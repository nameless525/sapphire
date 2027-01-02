"""Cross-check packed wire tags, migration versions and the two subsystem projections."""
import re
import unittest

if __package__:
    from . import check_links, m7, m7_reference
    from .m7_release_review import WRITERS
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links
    import m7
    import m7_reference
    from m7_release_review import WRITERS


# FORMATS holds the historical versions. These versions are already
# occupied at the 08a72450 development revision and cannot be allocated to a new writer.
DEVELOPMENT = {"Zone": 33, "Enemy": 2, "Foliage": 8, "Material": 20, "Mesh": 19, "TerrainLayers": 5,
               "WaterMesh": 5}
NEW_NAMES = (
    "AmbientField ObjectArchetype AuthoredDocument BiomeSpec MacroStamp ProgressionSpec DiscourseRules "
    "StoryletDeck MorphologySpec ModManifest UiTheme CartographyTile SecondLifeCatalog CultureSpec "
    "ClinicalSpec QuestDef LootTable ContraptionBp SignedUgc Physique "
    "SoftProp PropColliders Destructible SoftTissueTet InteriorCell HeightPatch TacticalPolicy "
    "CharacterDna WorldTopology EpisodicRag RetargetMap BoneSdfAtlas PrefabCompiled"
).split()
# Numbers that were given out and aren't used any more. They stay free, so that the kinds after them keep theirs.
# 84 was for a document beside a prop's, which has its seats and holds itself now. 85 was for a scene of several
# people, which is a timeline now.
FREE = {84, 85}
NEW_VERSIONS = {73: "2", 82: "2", 88: "2", 92: "3.1", 95: "2"}

# Architecture and D25 list named descriptors. Physique has a separate
# optional writer after its core version. D20 lists both migration endpoints.
DESCRIPTOR = re.compile(r"`(\d+) (\w+) \((\.\w+) v(\d+(?:\.\d+)?)(?:→(\d+(?:\.\d+)?(?:/\d+)*))?(?: [^)`]*)?\)`")
MIGRATION = re.compile(r"`(\w+)\((\.\w+)(?:,(\d+))?\) (\d+)->(\d+(?:\.\d+)?)`")
ASSIGNMENT = re.compile(r"`(\d+)=(\.\w+)(?: (v[\d.]+|\(v[\d.]+\)))?`")


def partitions(path):
    rows = {letter: [] for letter in "ABCD"}
    for line in check_links.prose(path):
        match = re.match(r"^\s*(?:\|\s*\*\*|-\s*\*Partition )([ABCD])\s", line)
        if match:
            rows[match[1]].append(line)
    return {letter: "\n".join(lines) for letter, lines in rows.items()}


class RegistryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.arch = partitions(m7.D / "m7-architecture.md")
        cls.d20 = partitions(m7.design_path("m7-d20-*.md"))
        cls.d25 = partitions(m7.design_path("m7-d25-*.md"))

    def test_expanded_field_layout_is_disjoint(self):
        # Vertex and fragment visibility cannot authorize two resource
        # types at the same binding number in a shared pipeline layout.
        # The grass field binds 0-5. Its trail adds 6-8 and weather uses 12-16.
        fixed = set(range(9)) | set(range(12, 17))
        for path in (m7.D/"m7-architecture.md", m7.D/"m7-capacity.md",
                     m7.D/"m7-m6-update.md", m7.design_path("m7-d14-*.md"),
                     m7.design_path("m7-d15-*.md")):
            bindings = re.findall(r"G2 @(11/\d+/\d+)\b", path.read_text(encoding="utf-8"))
            for spec in bindings:
                if spec != "11/12/13":  # isolated M6 reference
                    group = set(map(int, spec.split("/")))
                    self.assertEqual(len(group), 3)
                    self.assertTrue(group.isdisjoint(fixed), path)
        self.assertTrue({11, 12, 13} & fixed)  # retain the counterexample

    def test_inherited_tags_and_migrations(self):
        base, migrations, targets = [], [], []
        tags = {}
        for tag, (name, old, _, _) in enumerate(m7_reference.FORMATS, 1):
            ext = check_links.M6_PACKED_EXTS[tag - 1]
            version = str(DEVELOPMENT.get(name, old))
            writer = str(WRITERS[tag]) if tag in WRITERS else ""
            tags[name] = str(tag)
            base.append((str(tag), name, ext, version, writer))
            if writer:
                migrations.append((name, ext, version, writer))
                targets.append((str(tag), name, ext, writer, ""))
        self.assertEqual(len(base), 42)
        self.assertEqual(len(migrations), 26)
        arch_found = DESCRIPTOR.findall(self.arch["A"])
        self.assertIn(("14", "Strings", ".sloc", "1", "3.1"), arch_found)
        self.assertIn(("21", "Script", ".sscript", "1", "5"), arch_found)
        arch_norm = [
            (tag, name, ext, ver, target.split("/")[0].split(".")[0] if target else "")
            for tag, name, ext, ver, target in arch_found
        ]
        self.assertEqual(arch_norm, base)
        observed = []
        for name, suffix, tag, old, new in MIGRATION.findall(self.d20["A"]):
            if tag:
                self.assertEqual(tag, tags.get(name), name)
            observed.append((name, suffix, old, new))
        # Verify exact Round 6 D20 Partition A migration endpoints (Strings .sloc 1->3.1, Script .sscript 1->5).
        self.assertIn(("Strings", ".sloc", "1", "3.1"), observed)
        self.assertIn(("Script", ".sscript", "1", "5"), observed)
        d20_norm = [
            (name, suffix, old, new.split(".")[0])
            for name, suffix, old, new in observed
        ]
        self.assertCountEqual(d20_norm, migrations)
        d25_found = DESCRIPTOR.findall(self.d25["A"])
        self.assertIn(("14", "Strings", ".sloc", "3.1", ""), d25_found)
        d25_norm = [(tag, name, ext, ver.split(".")[0], new) for tag, name, ext, ver, new in d25_found]
        self.assertCountEqual(d25_norm, targets)

    def test_new_tags_names_extensions_and_versions(self):
        suffixes = check_links.M7_EXP_EXTS + check_links.M7_CORE_EXTS
        used = [tag for tag in range(64, 99) if tag not in FREE]
        self.assertEqual(len(NEW_NAMES), len(used))
        self.assertEqual(len(suffixes), len(used))
        place = {tag: i for i, tag in enumerate(used)}
        for partition, ids in (("C", range(64, 83)), ("D", range(83, 99))):
            named, compact = [], []
            for tag in (t for t in ids if t in place):
                ext = suffixes[place[tag]]
                version = NEW_VERSIONS.get(tag, "1")
                named.append((str(tag), NEW_NAMES[place[tag]], ext, version, ""))
                compact.append((str(tag), ext, version))
            self.assertEqual(DESCRIPTOR.findall(self.arch[partition]), named)
            for doc in (self.d20, self.d25):
                assignments = ASSIGNMENT.findall(doc[partition])
                self.assertEqual([(tag, ext, v.strip("()").removeprefix("v") or "1")
                                  for tag, ext, v in assignments], compact)
        for doc in (self.arch, self.d20, self.d25):
            for tag in FREE:
                self.assertIn(f"`{tag}` free", doc["D"])
            self.assertIn("43..=63", doc["B"])
            self.assertFalse(DESCRIPTOR.search(doc["B"]) or ASSIGNMENT.search(doc["B"]))


if __name__ == "__main__":
    unittest.main()
