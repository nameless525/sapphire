"""M6 line 46 transfer controls for the VX4 reader and ED3 own-document cook."""
from itertools import product
from pathlib import Path
import struct
import sys
import unittest
from uuid import UUID

if __package__:
    from . import m7_foliage as foliage
    from .test_m7_palette import shader_index
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_foliage as foliage
    from test_m7_palette import shader_index


WHITE = 0xffffffff
GROUND = 0xff405060  # foliage_field::ground_word, A = 255.


class FieldRuns(unittest.TestCase):
    # Two submeshes with different dequantization, palette, fade and material.
    blocks = tuple(struct.pack("<3fI3fI4fI2fIIfII32x", 1., 2., 3., material, .5, .1, .3, 0,
                               0., 0., 1., 1., 0, 25., 8., fade, palette, .25, 40, 0x0201)
                   for material, fade, palette in ((7, 0, 3), (11, 2, 1)))

    def compare(self, chunks, *, inline, table=None):
        external = [] if table is None else table
        start = len(external)
        chunks = tuple((*chunk[:3], *(chunk[3:] or (GROUND,))) for chunk in chunks)
        expected = [(first+j, light, last) for first, count, light, last in chunks for j in range(count)]
        n, draws = foliage.field_group(chunks, 256, self.blocks, external, inline=inline)
        self.assertEqual(n, len(expected))
        self.assertEqual(len(draws), 2)
        totals = []
        for before, after in zip(self.blocks, draws):
            self.assertEqual(len(after), 112)
            # sink_grid and air survive both routes, buckets the external one.
            for a, b in ((0, 28), (32, 48), (52, 72), (76, 80)):
                self.assertEqual(before[a:b], after[a:b])
            inlined = struct.unpack_from("<I", after, 48)[0] >> 31
            self.assertEqual(after[72:76], b"\xff"*4 if inlined else before[72:76])
            decoded = [foliage.field_lookup(after, external, i) for i in range(n)]
            self.assertEqual([row[:3] for row in decoded], expected)
            totals.append(sum(row[3] for row in decoded))
        self.assertEqual(totals[0], totals[1])
        return (len(external)-start)*16, totals[0]

    def test_m6_hidden_cell_and_lamp(self):
        # M6 185b06b4 foliage_field/tests.rs:187-221,448-492. Seven
        # consecutive chunks, then keep the middle ten plants hidden.
        rows = tuple((i*(3*i-1)//2, 1+3*i, 0) for i in range(7))
        visible = rows[:3]+rows[4:]
        for chunks, work in ((rows, (16, 70)), (visible, (32, 120)),
                             (((0, 2, 101), (2, 2, 100), (4, 2, 100)), (32, 12)),
                             (((0, 2, 100), (2, 2, 100), (4, 2, 100)), (16, 6))):
            self.assertEqual(self.compare(chunks, inline=False), work)
            self.assertEqual(self.compare(chunks, inline=True), (0, 0))

    def test_mixed_groups_rebase_only_the_external_table(self):
        chunks = ((22, 1, 1), (8, 2, 0), (10, 1, 3), (4, 2, 9))
        full, trial = [], []
        for rows in (chunks[:1], chunks, chunks[:2], chunks):
            baseline = self.compare(rows, inline=False, table=full)
            candidate = self.compare(rows, inline=True, table=trial)
            self.assertEqual(candidate, baseline if len(rows) > 2 else (0, 0))
        self.assertEqual((len(full), len(trial)), (11, 8))
        self.assertEqual(trial, full[1:5]+full[-4:])

    def test_mobile_forty_draw_sensitivity(self):
        # One submesh per group. Two disjoint extents per group, then three.
        for ranges in (2, 3):
            table, compact = [], []
            for group in range(40):
                chunks = tuple((6*group+2*i, 1, 0, 0) for i in range(ranges))
                output = []
                for external, inline in ((table, False), (compact, True)):
                    n, (block,) = foliage.field_group(chunks, 240, self.blocks[:1], external,
                                                     inline=inline)
                    output.append([foliage.field_lookup(block, external, i)[:2] for i in range(n)])
                self.assertEqual(output, [[(row[0], 0) for row in chunks]]*2)
            def fit(rows):
                return 1 << (max(256, len(rows)*16)-1).bit_length()
            self.assertEqual((16*len(table), 16*len(compact), fit(table), fit(compact)),
                             (1280, 0, 2048, 256) if ranges == 2 else (1920, 1920, 2048, 2048))

    def test_fragmentation_and_order(self):
        # Compacted or shuffled placement, changing light-list ownership and
        # one to five selected chunks. Never sort by physical locality.
        for size in range(1, 6):
            for lights in product((0, WHITE), repeat=size):
                for offsets in ((0, 1, 4, 7, 8), (8, 7, 0, 1, 4)):
                    chunks = tuple((i, 1, light) for i, light in zip(offsets, lights))
                    base = self.compare(chunks, inline=False)
                    cost = self.compare(chunks, inline=True)
                    self.assertEqual(cost, (0, 0) if base[0] <= 32 else base)

    def test_split_boundary_and_no_partial_append(self):
        table = []
        for count in ((1 << 31)-1, 1 << 31):
            n, draws = foliage.field_group(((1, count, WHITE, GROUND), (0, 1, 0, 0)), count+1,
                                            self.blocks, table, inline=True)
            reads = 0 if count < (1 << 31) else 2
            self.assertEqual(foliage.field_lookup(draws[0], table, n-2), (count, WHITE, GROUND, reads))
            self.assertEqual(foliage.field_lookup(draws[1], table, n-1), (0, 0, 0, reads))
        prior = list(table)
        for bad in ((-1, 1, 1, 0), (True, 1, 1, 0), (4, 0, 0, 0), (1, 8, 0, 0), (0, 1, 1 << 32, 0),
                    (0, 1, 1, 1 << 32)):
            with self.assertRaises(ValueError):
                foliage.field_group(((1, 1, 1, 0), (3, 1, 1, 0), (5, 1, 1, 0), bad),
                                    8, self.blocks, table, inline=True)
        with self.assertRaises(ValueError):
            foliage.field_group(((0, 1, 1, 0),), 8, (bytes([1])*112,), table, inline=True)
        self.assertEqual(table, prior)


def block(descriptors, colors):
    """Fixture only. Leave unrelated bindings and shading fields untouched."""
    data = bytearray(224)
    struct.pack_into("<I", data, 136, descriptors)
    struct.pack_into(f"<{len(colors)}I", data, 160, *colors)
    return data


class MaterialReader(unittest.TestCase):
    def test_all_writer_shapes_and_opaque_black(self):
        for length in range(1, 5):
            for counts in product(range(1, 9), repeat=length):
                if sum(counts) <= 16:
                    descriptors = sum((16*n + sum(counts[:i])) * 256**i for i, n in enumerate(counts))
                    params = block(descriptors, [0xff000000] * sum(counts))
                    self.assertEqual(foliage.check_tints("Foliage", params), counts)

    def test_wrong_family_length_or_layout(self):
        white = block(0x10, [WHITE])
        for family, data in (("Terrain", white), ("Foliage", white[:-1]),
                             ("Foliage", white + b"\0"), ("Foliage", white[:160])):
            with self.assertRaises(ValueError):
                foliage.check_tints(family, data)
        # Each mutation has an otherwise compatible number of live tint words.
        for word, count in ((0, 0), (0x1000, 1), (0x01, 0), (0x90, 9), (0x11, 1),
                            (0x110010, 2), (0x1010, 2), (0x1210, 2), (0x2f7880, 16)):
            with self.subTest(word=hex(word)), self.assertRaises(ValueError):
                foliage.check_tints("Foliage", block(word, [WHITE] * count))

    def test_alpha_padding_and_streaming(self):
        for colors in ([0], [0xfeffffff], [WHITE, 1], [WHITE] + [0]*14 + [WHITE]):
            with self.assertRaises(ValueError):
                foliage.check_tints("Foliage", block(0x10, colors))
        # M6 material/tests.rs compact packing vector. Streaming touches modes.y.
        data = block(0x843110, [WHITE, 0xff0080ff, 0xffff0000, 0xff996633] + [0xff808080]*8)
        struct.pack_into("<I", data, 132, 0x0102)
        self.assertEqual(foliage.check_tints("Foliage", data), (1, 3, 8))


class Counted(dict):
    reads = 0

    def __getitem__(self, key):
        self.reads += 1
        return super().__getitem__(key)


TREE, GRASS, BARK, LEAVES, BLADES, STONE = (UUID(int=i).bytes for i in range(1, 7))


class FoliageCook(unittest.TestCase):
    def setUp(self):
        self.meshes = Counted({TREE: (TREE*2, (BARK, LEAVES)), GRASS: (GRASS*2, (BLADES,))})
        self.keys = {a: a*2 for a in (BARK, LEAVES, BLADES, STONE)}
        self.sources = Counted({(BARK, BARK*2): ("default",), (STONE, STONE*2): (),
                                (LEAVES, LEAVES*2): ("default", "varied"),
                                (BLADES, BLADES*2): ("default", "varied")})

    def test_default_forest_and_named_species(self):
        # M6 broadleaf.tree.ron:41 and meadow_grass.cover.ron:25. The generated
        # white default precedes the five sRGB colors converted to linear RGBA8.
        tree = (WHITE, 0xff64caff, 0xffbec693, 0xff4793eb, 0xff6fe2c2)
        grass = (WHITE, 0xff7ae2ff, 0xffafd6a8, 0xff5ab7e7, 0xff86e7c6)
        for name, expected in ((None, (0, 0)), ("varied", (4, 1))):
            plan = foliage.plan(((TREE, name), (GRASS, name)), self.meshes, self.keys)
            words = plan.selectors(self.sources)
            self.assertEqual(words, expected)
            if name is None:
                self.assertEqual((self.meshes.reads, self.sources.reads, plan.dependencies), (0, 0, ()))
            for word, slot, colors in ((words[0], 1, tree), (words[1], 0, grass)):
                params = block(0x5110, (WHITE,) + colors)
                self.assertEqual(foliage.check_tints("Foliage", params), (1, 5))
                for byte in range(256):
                    index = shader_index(0x5110, (word >> (2*slot)) & 3, byte)
                    drawn, = struct.unpack_from("<I", params, 160 + 4*index)
                    self.assertEqual(drawn, colors[byte*5//256] if name else WHITE)

    def test_dependency_membership_versus_slot_order(self):
        self.meshes[TREE] = TREE*2, (LEAVES, None, BARK, LEAVES, STONE)
        owner = UUID("7c4b0a9e-3f1d-4c2a-9b8e-5d6f7a8b9c0d")
        marker = (0, f"#impostors of {owner}", foliage.EMPTY_BLAKE3)
        # Compare direct per-kind enumeration to the shared plan over all
        # combinations, including a real named match at palette index zero.
        for choices in product((None, "default", "varied"), repeat=3):
            kinds = tuple(zip((TREE, GRASS, TREE), choices))
            expected = [marker]
            for mesh, name in kinds:
                if name is not None:
                    key, ids = self.meshes[mesh]
                    expected.append((1, mesh, key))
                    expected.extend((1, a, self.keys[a]) for a in ids if a is not None)
            plan = foliage.plan(kinds, self.meshes, self.keys, atlas_owner=owner.bytes)
            self.assertEqual(plan.dependencies, tuple(sorted(set(expected))))
            self.assertEqual(plan.selectors(self.sources), tuple(
                (65 if m == TREE else 1) if n == "varied" else 0 for m, n in kinds))

    def test_shared_sources_read_once_only_on_miss(self):
        self.meshes[GRASS] = GRASS*2, (LEAVES, LEAVES)
        kinds = [(TREE, "varied"), (GRASS, "varied")] * 8
        plan = foliage.plan(kinds, self.meshes, self.keys)
        self.assertEqual((self.meshes.reads, self.sources.reads), (2, 0))
        self.assertEqual(plan.selectors(self.sources), (4, 5)*8)
        self.assertEqual((self.meshes.reads, self.sources.reads), (2, 2))

    def test_name_only_edit_then_reorder_and_undo(self):
        kinds = [(TREE, "varied")]
        old = foliage.plan(kinds, self.meshes, self.keys)
        revision = b"x"*32
        self.keys[LEAVES] = revision
        new = foliage.plan(kinds, self.meshes, self.keys)
        self.assertNotEqual(old.dependencies, new.dependencies)
        with self.assertRaisesRegex(ValueError, "source revision"):
            new.selectors(self.sources)
        self.sources[LEAVES, revision] = ("default", "autumn")
        with self.assertRaisesRegex(ValueError, r"kinds\[0\].palette.*varied"):
            new.selectors(self.sources)
        self.keys[LEAVES] = b"y"*32
        self.sources[LEAVES, self.keys[LEAVES]] = ("varied", "default")
        fixed = foliage.plan(kinds, self.meshes, self.keys)
        self.assertEqual(fixed.selectors(self.sources), (0,))
        self.assertEqual(old.selectors(self.sources), (4,))
        self.keys[LEAVES] = LEAVES*2
        self.assertEqual(foliage.plan(kinds, self.meshes, self.keys), old)

    def test_mesh_revision_preserves_actual_slot_order(self):
        kinds = [(TREE, "varied")]
        old = foliage.plan(kinds, self.meshes, self.keys)
        self.meshes[TREE] = b"z"*32, (LEAVES, BARK)
        new = foliage.plan(kinds, self.meshes, self.keys)
        self.assertNotEqual(old.dependencies, new.dependencies)
        self.assertEqual(old.selectors(self.sources), (4,))
        self.assertEqual(new.selectors(self.sources), (1,))

    def test_missing_asset_even_with_another_matching_slot(self):
        with self.assertRaisesRegex(ValueError, "model"):
            foliage.plan([(TREE, None)], {}, {})
        del self.keys[BARK]
        with self.assertRaisesRegex(ValueError, "material key"):
            foliage.plan([(TREE, "varied")], self.meshes, self.keys)
        self.keys[BARK] = b""
        with self.assertRaisesRegex(ValueError, "cache key"):
            foliage.plan([(TREE, "varied")], self.meshes, self.keys)

    def test_own_document_counts(self):
        self.assertEqual(list(foliage.examples()), [
            ("None", (0, 0), (0, 0), (0, 0), (0, 0), (0,)*16),
            ("varied shared", (48, 3), (16, 1), (32, 1), (32, 2), (4,)*16),
            ("varied distinct", (48, 48), (16, 16), (32, 16), (32, 32), (4,)*16),
        ])


if __name__ == "__main__":
    unittest.main()
