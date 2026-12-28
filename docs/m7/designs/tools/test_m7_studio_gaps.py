"""Studio glyph uploads and cell snapshots. Run with --benchmark for host-only costs."""
from pathlib import Path
from random import Random
from statistics import median
import sys
from time import process_time_ns
import tracemalloc
import unittest
from unittest.mock import patch

if __package__:
    from .experiments import studio as s
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import studio as s


def glyphs(slots):
    rng = Random(41)
    rects, data = [], bytearray()
    for page, x, y in slots:
        rects.append(s.Rect(page, x*8, y*16, 8, 16, len(data)))
        data.extend(rng.randbytes(128))
    rng.shuffle(rects)
    return rects, data, 512


def control(*args):
    bands, data = s._bands(*args)
    s._fold(bands)
    return bands, data


def gaps():
    return glyphs((0, x, y) for y in range(16) for x in range(0, 64, 2))


def checkerboard():
    return glyphs((0, x, y) for y in range(16) for x in range(y%2, 64, 2))


def dense():
    return glyphs((0, i % 64, i // 64) for i in range(1000))


def staged_digests(tree, new):
    return sum(len(a) for left, right in zip(new.levels, tree.levels)
               for a, b in zip(left, right) if a is not b)


def flat_edit(cells, nodes, changes):
    """Same final-value tests and candidate ownership, with two flat copies."""
    dirty = []
    last = -1
    for i, value in changes:
        if type(i) is not int or not last < i < s._LEAVES or type(value) is not bytes:
            raise ValueError("invalid edit")
        last = i
        if cells[i] != value:
            dirty.append((i, value))
    if not dirty:
        return cells, nodes
    values = list(cells)
    for i, value in dirty:
        values[i] = value
    if len(dirty) == s._LEAVES:
        return values, s._rebuild(values)
    out = nodes.copy()
    work = [s._BASE + i for i, _ in dirty]
    while work:
        parents = []
        for index in work:
            out[index] = s._digest(out, index, values)
            if index:
                parent = (index-1) // 4
                if not parents or parents[-1] != parent:
                    parents.append(parent)
        work = parents
    return values, out


class StudioGaps(unittest.TestCase):
    def compare(self, args):
        original, raw, side = args
        before, payload = control(*args)
        after, packed = s.pack_glyphs(iter(original), raw, side)
        self.assertEqual(len(payload), len(packed))
        self.assertLessEqual(len(after), len(before))
        pages = s._paint(after, packed, side)
        self.assertEqual(pages, s._paint(before, payload, side))
        if all(u.width == 8 and u.height == 16 for u in original):
            # Independent direct writes include every untouched sentinel.
            self.assertEqual(pages, s._paint(original, raw, side))
        return len(before), len(after), len(packed)

    def test_alternating_dense_and_warm_replacement(self):
        args = gaps()
        self.assertEqual(self.compare(args), (512, 32, 65536))
        before = s.pack_glyphs(*args)
        args[1][:] = bytes(len(args[1]))
        self.assertEqual(self.compare(args), (512, 32, 65536))
        self.assertNotEqual(before[1], s.pack_glyphs(*args)[1])
        self.assertEqual(self.compare(dense()), (2, 2, 128000))
        self.assertEqual(self.compare(checkerboard()), (512, 512, 65536))
        self.assertEqual(self.compare(([], b"", 512)), (0, 0, 0))

    def test_pages_holes_padding_and_unaligned_layout(self):
        rng = Random(20)
        for n in (1, 2, 15, 31, 32, 120, 1000):
            slots = rng.sample(range(4096), n)
            self.compare(glyphs((i // 1024, 2*(i % 32), (i // 32) % 32) for i in slots))
        self.compare(([s.Rect(0, 3, 0, 8, 16, 0), s.Rect(0, 11, 0, 4, 4, 128),
                       s.Rect(0, 3, 16, 12, 6, 144)], rng.randbytes(216), 32))
        split = [(p, x, y) for p in (0, 14) for x in (0, 2) for y in (0, 1, 3, 4)]
        self.assertEqual(self.compare(glyphs(split)), (16, 8, 2048))

    def test_no_partial_result_for_bad_batch(self):
        row = s.Rect(0, 0, 0, 8, 16, 0)
        later = s.Rect(0, 0, 16, 8, 16, 128)
        for rect in (row, later._replace(y=1), later._replace(page=65536), later._replace(x=False), later._replace(offset=129),
                     later._replace(width=8.0), later._replace(y=31), later._replace(height=-1)):
            with self.assertRaises(ValueError):
                s.pack_glyphs([row, rect], bytes(256), 32)
        with self.assertRaises(ValueError):
            s.pack_glyphs([row], memoryview(bytes(256)).cast("H"), 32)
        # The shorter first glyph owns its band's padding. A later write
        # there is invalid even though the glyphs themselves don't overlap.
        with self.assertRaisesRegex(ValueError, "overlapping"):
            s.pack_glyphs([row._replace(height=4), row._replace(x=8), later._replace(y=4)],
                          bytes(256), 32)

    def test_previous_generations_and_whole_tree(self):
        rng = Random(41)
        cells = [rng.randbytes(48) for _ in range(4096)]
        original = snapshot = s.CellTree.build(cells)
        for n in (0, 1, 64, 63, 255, 781, 3071, 3072, 4095, 4096):
            edits = [(i, rng.randbytes(48)) for i in sorted(rng.sample(range(4096), n))]
            expected, flat = flat_edit(cells, s._rebuild(cells), edits)
            new, count = snapshot.edit(iter(edits))
            self.assertEqual(new, s.CellTree.build(expected))
            self.assertEqual(flat, s._rebuild(expected))
            self.assertEqual([digest for level in reversed(new.levels)
                              for chunk in level for digest in chunk], flat)
            self.assertEqual(snapshot, s.CellTree.build(cells))
            self.assertLessEqual(count, min(7*n, 5461))
            self.assertEqual(count == 5461, n >= 3072)
            same, count = new.edit(edits)
            self.assertIs(same, new)
            self.assertEqual(count, 0)
            cells, snapshot = expected, new
        self.assertNotEqual(original, snapshot)

    def test_sparse_staging_sizes_and_invalid_edits(self):
        tree = s.CellTree.build([b""] * 4096)
        for n, count in ((1, 7), (64, 88)):
            new, calls = tree.edit((i, b"a") for i in range(n))
            self.assertEqual(calls, count)
            self.assertEqual(staged_digests(tree, new), 277)
            self.assertEqual(sum(a is not b for a, b in zip(new.cells, tree.cells)), 1)
        for bad in (-1, 0, False, 1.0, 4096):
            with patch.object(s, "sha256", side_effect=AssertionError("hashed before checking")):
                with self.assertRaises(ValueError):
                    tree.edit([(0, b"x"), (bad, b"y")])
                with self.assertRaises(ValueError):
                    s._check_tree([], [], iter((0, bad)))
        with self.assertRaises(ValueError):
            tree.edit([(3, bytearray(b"x"))])
        with self.assertRaises(ValueError):
            tree.edit([(3, b""), (2, b"")])
        cells = [bytearray(b"a")] * 4096
        for operation in (lambda: s._check_tree([], cells, [0]), lambda: s.CellTree.build(cells)):
            with self.assertRaises(ValueError):
                operation()
            self.assertEqual(cells[0], b"a")

    def test_mixed_horizontal_and_vertical_partition(self):
        # One full horizontal shelf (row 0, x=0..7) plus two isolated vertical
        # columns (x=10, x=12, y=0..7). Partitioning coalesces all three instead
        # of aborting vertical coalescing on the first touching horizontal pair.
        slots = ([(0, x, 0) for x in range(8)]
                 + [(0, 10, y) for y in range(8)]
                 + [(0, 12, y) for y in range(8)])
        args = glyphs(slots)
        before, after, size = self.compare(args)
        self.assertEqual((before, after, size), (17, 3, 24 * 128))

    def test_staged_blit_single_page_write_exact_bytes(self):
        # D19: 0 UI compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm —
        # canonical UiAtlasBatchV2 legal 256 B-aligned copy_buffer_to_texture (+0 PSOs).
        d19 = (Path(__file__).resolve().parents[1] / "subsystems" / "05-ux-studio-and-liveops"
               / "m7-d19-motion-ui-interactive-audio-loc.md").read_text(encoding="utf-8")
        self.assertIn("UI_KINETIC_SDF", d19)
        self.assertIn("UiAtlasBatchV2", d19)
        self.assertIn("copy_buffer_to_texture", d19)
        self.assertIn("`0` `RENDER_ATTACHMENT` on `R8Unorm`", d19)
        self.assertNotIn("Zero-Compute Render-Pass Instanced Quad Glyph Blit", d19)
        for fixture, expected_ops in ((dense, 2), (gaps, 512), (checkerboard, 512)):
            args = fixture()
            batches = s.stage_linear_shelf_aligned(*args, align=256)
            self.assertEqual(sum(len(b.ops) for b in batches), expected_ops)
            for b in batches:
                for op in b.ops:
                    self.assertEqual(op.bytes_per_row % 256, 0)
            self.assertEqual(s._paint_aligned(batches, args[2]), s._paint(*args))

    def test_legal_256b_aligned_linear_shelf_and_occupied_gap_guard(self):
        # 1. Generational bump-shelf packs 512 freshly rasterized 8x16 glyphs into 1 legal 256 B-aligned copy!
        rng = Random(2026)
        payloads = [rng.randbytes(128) for _ in range(512)]
        rects, raw, batches = s.pack_bump_shelf_aligned(payloads, width=8, height=16, side=512, align=256)
        self.assertEqual(len(batches), 1)
        self.assertLessEqual(len(batches[0].ops), 4)
        self.assertEqual(len(batches[0].ops), 1)
        self.assertEqual(batches[0].ops[0].bytes_per_row, 512)
        self.assertEqual(batches[0].ops[0].bytes_per_row % 256, 0)
        self.assertEqual(s._paint_aligned(batches, 512), s._paint(rects, raw, 512))

        # 2. Dense 1,000-glyph shelf coalesces to 2 legal 256 B-aligned GPU copies (zero illegal bytes_per_row=8).
        d_args = dense()
        d_batches = s.stage_linear_shelf_aligned(*d_args, align=256)
        self.assertEqual(len(d_batches), 1)
        self.assertEqual(len(d_batches[0].ops), 2)
        for op in d_batches[0].ops:
            self.assertEqual(op.bytes_per_row % 256, 0)
            self.assertGreaterEqual(op.bytes_per_row, op.width)
        self.assertEqual(s._paint_aligned(d_batches, 512), s._paint(*d_args))

        # 3. Occupied-gap guard: alternating columns NEVER overwrite untouched sentinel gaps,
        #    and every emitted GPU copy enforces bytes_per_row % 256 == 0.
        g_args = gaps()
        g_batches = s.stage_linear_shelf_aligned(*g_args, align=256)
        for op in g_batches[0].ops:
            self.assertEqual(op.bytes_per_row % 256, 0)
        self.assertEqual(s._paint_aligned(g_batches, 512), s._paint(*g_args))
        with self.assertRaises(ValueError):
            s.stage_linear_shelf_aligned(*d_args, align=8)

    def test_st8_6ch_count_sat_speedlines_red_and_dark_gate(self):
        report = s.st8_6ch_speedline_red_check()
        thresh = report["threshold"]
        self.assertLess(report["speedlines"]["rising"], thresh)
        self.assertLess(report["speedlines"]["falling"], thresh)
        self.assertGreaterEqual(report["speedlines"]["union"], thresh)
        self.assertGreater(report["speedlines"]["grating"], 0)
        self.assertLess(report["saturated_red"]["union_luma"], thresh)
        self.assertGreaterEqual(report["saturated_red"]["rising_red"], thresh)
        self.assertEqual(report["bright_suppressed"]["union_luma"], 0)

    def test_cell_tree_16_oracle_and_domain_separation(self):
        rng = Random(99)
        cells = [rng.randbytes(48) for _ in range(4096)]
        original = snapshot = s.CellTree16.build(cells, zone=3)
        self.assertEqual(s._NODES16, 273)
        self.assertNotEqual(original.levels[-1], s.CellTree16.build(cells, zone=4).levels[-1])
        # Signed (shard_x, shard_z) domain separation: negative shard (-1, 0) != origin (0, 0).
        self.assertNotEqual(
            s.CellTree16.build(cells, zone=3, shard_x=-1, shard_z=0).levels[-1],
            s.CellTree16.build(cells, zone=3, shard_x=0, shard_z=0).levels[-1],
        )
        # D41 exact 16-ary 4x4-block Merkle counts: 1->3, aligned 64->6 (-98.7%), full 4096->273 (-95.0%).
        blank = s.CellTree16.build([b""] * 4096, zone=7)
        for n, expected_hashes in ((1, 3), (64, 6), (4096, 273)):
            _, calls = blank.edit((i, b"a") for i in range(n))
            self.assertEqual(calls, expected_hashes)
        for n in (0, 1, 63, 64, 255, 781, 4095, 4096):
            edits = [(i, rng.randbytes(48)) for i in sorted(rng.sample(range(4096), n))]
            expected = list(cells)
            for i, v in edits:
                expected[i] = v
            new, count = snapshot.edit(iter(edits))
            self.assertEqual(new, s.CellTree16.build(expected, zone=3))
            self.assertEqual(snapshot, s.CellTree16.build(cells, zone=3))
            self.assertLessEqual(count, s._NODES16)
            same, zero = new.edit(edits)
            self.assertIs(same, new)
            self.assertEqual(zero, 0)
            cells, snapshot = expected, new


def benchmark():
    """Alternating median process microseconds and one separately traced call."""
    if tracemalloc.is_tracing():
        raise RuntimeError("run outside an existing tracing session")

    def compare(name, *methods):
        costs = [[], []]
        for cycle in range(13):
            for i in (cycle % 2, 1 - cycle % 2):
                start = process_time_ns()
                methods[i]()
                if cycle >= 2:
                    costs[i].append((process_time_ns() - start) / 1000)
        peaks = []
        for method in methods:
            tracemalloc.start()
            try:
                result = method()
                peaks.append(tracemalloc.get_traced_memory()[1])
                del result
            finally:
                tracemalloc.stop()
        print(name, *map(median, costs), *peaks)

    for name, args in (("gaps", gaps()), ("dense", dense()), ("checker", checkerboard())):
        compare(name, lambda: control(*args), lambda: s.pack_glyphs(*args))
    rng = Random(41)
    cells = [rng.randbytes(48) for _ in range(4096)]
    nodes, tree = s._rebuild(cells), s.CellTree.build(cells)
    compare("cold tree", lambda: (cells.copy(), s._rebuild(cells)), lambda: s.CellTree.build(cells))
    for name, keys in (("noop", range(64)), ("one", [43]), ("aligned", range(64)),
                       ("scatter", sorted(rng.sample(range(4096), 64))), ("all", range(4096))):
        changes = [(i, cells[i] if name == "noop" else rng.randbytes(48)) for i in keys]
        compare(name, lambda: flat_edit(cells, nodes, changes), lambda: tree.edit(changes))


def comparison_rows():
    # 1-2. Generational bump-shelf allocator: 512 freshly rasterized 8x16 glyphs packed into 1 legal
    #      256 B-aligned GPU copy (bytes_per_row=512, 65,536 B staging vs 2,097,152 B scattered).
    rng = Random(41)
    payloads = [rng.randbytes(128) for _ in range(512)]
    b_rects, b_raw, b_batches = s.pack_bump_shelf_aligned(payloads, width=8, height=16, side=512, align=256)
    s._check(s._paint_aligned(b_batches, 512) == s._paint(b_rects, b_raw, 512), "bump shelf atlas changed")
    b_ops = sum(len(b.ops) for b in b_batches)
    b_staging = sum(len(b.slab) for b in b_batches)
    scattered_staging = 512 * 256 * 16  # 512 legal bytes_per_row=256 scattered 8x16 copies = 2,097,152 B
    bump_scope = (
        "512 scattered 8×16 WebGPU copies (bytes_per_row=256) vs UiAtlasBatchV2 generational bump-shelf "
        "copy_buffer_to_texture (1 legal bytes_per_row=512 copy, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm)."
    )
    yield "D19 bump-shelf 512 glyphs", "atlas writes", 512, b_ops, bump_scope
    yield "D19 bump-shelf 512 glyphs", "staging bytes", scattered_staging, b_staging, bump_scope

    # 3. Occupied-gap in-place overwrite (checkerboard): honestly emits 512 legal bytes_per_row=256 copies (0 cross-gap clobber).
    cb_args = checkerboard()
    cb_before, cb_payload = control(*cb_args)
    cb_batches = s.stage_linear_shelf_aligned(*cb_args, align=256)
    s._check(s._paint_aligned(cb_batches, cb_args[2]) == s._paint(*cb_args), "checkerboard aligned atlas changed")
    cb_ops = sum(len(b.ops) for b in cb_batches)
    yield ("D19 occupied-gap overwrite", "atlas writes", len(cb_before), cb_ops,
           "Checkerboard 8×16 in-place overwrites with live occupied gaps: legal bytes_per_row=256 copies remain "
           "512 -> 512 (0 cross-gap clobber, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm).")

    # 4. Dense 1,000-glyph shelves: 16 horizontal bands -> 2 legal bytes_per_row=512 GPU copies (-87.50%).
    d_args = dense()
    d_bands, _ = s._bands(*d_args)
    d_batches = s.stage_linear_shelf_aligned(*d_args, align=256)
    s._check(s._paint_aligned(d_batches, d_args[2]) == s._paint(*d_args), "dense aligned atlas changed")
    d_ops = sum(len(b.ops) for b in d_batches)
    yield ("D19 dense shelves", "atlas writes", len(d_bands), d_ops,
           "M6 horizontal bands vs legal bytes_per_row=512 vertical-folded copy_buffer_to_texture on 1,000 dense "
           "8×16 R8 glyphs (16 -> 2 GPU copies, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm).")

    cells = [b""] * s._LEAVES
    nodes, tree16 = s._rebuild(cells), s.CellTree16.build(cells, zone=7)
    for name, size in (("D41 aligned edits", 64), ("D41 entire shard", len(cells))):
        edits = [(i, b"a") for i in range(size)]
        values, flat = flat_edit(cells, nodes, edits)
        new16, _ = tree16.edit(edits)
        s._check(new16 == s.CellTree16.build(values, zone=7), "16-ary snapshot differs")
        yield (name, "new digest slots", len(flat), staged_digests(tree16, new16),
               f"Flat 4-ary vs chunked 16-ary 4×4-block snapshot with prior generation pinned. "
               f"First {size} cells change. Counts retained digest references only, excluding directory and scratch costs.")


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark"]:
        benchmark()
    else:
        unittest.main()
