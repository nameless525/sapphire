"""D15 ML forest, D18 terrain incidence and splat controls. No device fit implied."""

from math import ceil
from pathlib import Path
from random import Random
import unittest


DESIGN, = Path(__file__).resolve().parents[1].glob("subsystems/*/m7-d15-*.md")
TEXT = DESIGN.read_text(encoding="utf-8")
PAGE = 16_384
HARD = 160
COMFORT = HARD * 17 // 20


def pages(size):
    return ceil(size / PAGE)


def chain(side, block, stride):
    payload = staged = 0
    while side:
        rows = ceil(side / block)
        row_bytes = rows * stride
        payload += rows * row_bytes
        staged += rows * 256 * ceil(row_bytes / 256)
        side //= 2
    return payload, staged


def refills(rects, packed):
    """Keep draw order. Only combine complete one-row halo windows."""
    pending = []
    used = 0
    for rect in rects:
        _, _, w, h = rect
        if not (1 <= w <= 128 and 1 <= h <= 56):
            raise ValueError("split at BI4 window boundaries first")
        samples = (w+2)*(h+2)
        if pending and (not packed or used + samples > 512):
            yield pending, used
            pending, used = [], 0
        pending.append((rect, used))
        used += samples
    if pending:
        yield pending, used


def reserve(samples):
    # Two four-byte planes. A clipped single row has 256-byte pitch alignment.
    return 2 * (ceil(samples / 64) * 256 if samples <= 512 else ceil(samples / 512) * 2048)


def owner_runs(start, count, first, cells):
    """Signed height-sample coordinates, never square or hole indices."""
    if (any(type(i) is not int for i in (start, count, first, cells))
            or min(count, cells) <= 0 or not -(1 << 31) <= first <= first + cells - 1 < 1 << 31
            or not first * 128 <= start
            or start + count - 1 > (first + cells) * 128):
        raise ValueError("outside authored samples")
    end = start + count
    while start < end:
        key = max(first, (start - 1) // 128)
        stop = min(end, (key + 1) * 128 + 1)
        yield key, start - key * 128, stop - start
        start = stop


def gather(rect, shape, pages, revision):
    """One BI4 preflight against a pinned table of M6-compatible samples."""
    x, z, width, height = rect
    if (any(type(v) is not int for v in (x, z, width, height, revision))
            or not 0 <= revision < 1 << 64 or not (1 <= width <= 128 and 1 <= height <= 56)):
        raise ValueError("split first")
    across = tuple(owner_runs(x - 1, width + 2, *shape[0]))
    down = tuple(owner_runs(z - 1, height + 2, *shape[1]))
    target = [None] * ((width + 2)*(height + 2))
    for b, v, h in down:
        for a, u, w in across:
            page = pages.get((a, b))
            if (type(page) is not tuple or len(page) != 2 or type(page[0]) is not int
                    or page[0] != revision or type(page[1]) not in (tuple, list)
                    or len(page[1]) != 129**2):
                raise ValueError("unavailable page")
            # A decoder can reuse the same scratch on the next lookup. Copy
            # the checked owner now. No part of the target escapes on failure.
            source, src = page[1], 129*v + u
            dst = (128*b + v - z + 1) * (width + 2) + 128*a + u - x + 1
            for _ in range(h):
                target[dst:dst+w] = source[src:src+w]
                src += 129
                dst += width + 2
    return target, len(across) * len(down)


class SampleOwners(unittest.TestCase):
    def test_shared_decode_scratch_at_corner_and_late_failure(self):
        class Rolling:
            def __init__(self, stale=False):
                self.samples = [None] * 129**2
                self.lookups = []
                self.stale = stale

            def get(self, key):
                self.lookups.append(key)
                self.samples[:] = [key] * len(self.samples)
                return (6 if self.stale and key == (0, 0) else 7), self.samples

        shape = ((-1, 2),) * 2
        pages = Rolling()
        samples, reads = gather((1, 1, 1, 1), shape, pages, 7)
        self.assertEqual(reads, 4)
        self.assertEqual(pages.lookups, [(-1, -1), (0, -1), (-1, 0), (0, 0)])
        self.assertEqual(samples, [(x, z) for z in (-1, 0, 0) for x in (-1, 0, 0)])
        stale = Rolling(stale=True)
        with self.assertRaisesRegex(ValueError, "unavailable page"):
            gather((1, 1, 1, 1), shape, stale, 7)
        self.assertEqual(stale.lookups, pages.lookups)

    def test_generation_alias_never_rebinds_a_seam_owner(self):
        page = (0,) * 129**2
        shape = ((-1, 2),) * 2
        table = {(x, y): (1, page) for x in (-1, 0) for y in (-1, 0)}
        for alias in (True, 1.0, -1, 2**64):
            with self.assertRaises(ValueError):
                gather((1, 1, 1, 1), shape, {**table, (-1, -1): (alias, page)}, 1)
            with self.assertRaises(ValueError):
                gather((1, 1, 1, 1), shape, table, alias)
            with self.assertRaises(ValueError):
                gather((1, 1, alias, 1), shape, table, 1)
        self.assertEqual(gather((1, 1, 1, 1), shape, table, 1), ([0]*9, 4))

    def test_every_axis_seam_and_finite_endpoint(self):
        for first in (-2**31, -3, 0, 2**31 - 4):
            for start in range(513):
                n = min(130, 513 - start)
                runs = tuple(owner_runs(128 * first + start, n, first, 4))
                self.assertLessEqual(len(runs), 3)
                # Independent M6 TerrainShape::locate on unsigned offsets.
                expected = []
                for sample in range(start, start + n):
                    cell = min(3, max(0, sample - 1) // 128)
                    expected.append((first + cell, sample - cell * 128))
                self.assertEqual([(k, u+i) for k, u, w in runs for i in range(w)], expected)
        for args in ((-257, 1, -2, 4), (256, 2, -2, 4), (0, 0, 0, 1),
                     (128 * 2**31 + 1, 1, 2**31 - 1, 2), (-128 * 2**31, 1, -2**31 - 1, 2)):
            with self.assertRaises(ValueError):
                tuple(owner_runs(*args))

    def test_halo_gather_and_stale_negative_side_page(self):
        # Encode the page in each sample, so an equal-height seam cannot
        # conceal an incorrect owner for other channels.
        shape = ((-2, 4), (-2, 4))
        table = {(i,j): (7, [(i,j,k) for k in range(129**2)])
                 for i in range(-2, 2) for j in range(-2, 2)}
        for rect, expected in (((-127,-127,128,56), 6), ((-255,-255,128,56), 2),
                               ((1,1,1,1), 4), ((128,200,128,56), 2)):
            x, z, w, h = rect
            actual, lookups = gather(rect, shape, table, 7)
            reference = []
            for b in range(z-1, z+h+1):
                for a in range(x-1, x+w+1):
                    i, j = (min(t for t in range(-2,2) if 128*t <= c <= 128*(t+1))
                            for c in (a,b))
                    reference.append(table[i,j][1][129*(b-j*128)+a-i*128])
            self.assertEqual(actual, reference)
            self.assertEqual(lookups, expected)
        for bad in (None, (6, table[-1,-1][1]), (7, [])):
            with self.assertRaisesRegex(ValueError, "unavailable page"):
                gather((1,1,1,1), shape, {**table, (-1,-1): bad}, 7)


def cell_representatives(lists):
    """Cook one representative cell per distinct ordered polygon list."""
    if len(lists) != 64:
        raise ValueError("tile coverage")
    groups = {}
    return tuple(groups.setdefault(tuple(row), c) for c, row in enumerate(lists))


def scan_cells(lists, order, masks, reps, *, complete=True):
    """Page validation precedes the hot scan. Missing proof uses every occurrence."""
    # Model an immutable pin. The query iterator can request a page
    # replacement after certification, even between two equal lists.
    lists = tuple(tuple(row) for row in lists)
    if len(lists) != 64 or any(type(p) is not int or p < 0 for row in lists for p in row):
        raise ValueError("invalid polygon lists")
    certified = (complete is True and type(reps) is tuple and type(masks) is dict
                 and all(type(p) is int and type(m) is int for p, m in masks.items())
                 and cell_representatives(lists) == reps)
    if certified:
        rebuilt = {}
        for c, row in enumerate(lists):
            if len(row) != len(set(row)):
                certified = False
                break
            for p in row:
                rebuilt[p] = rebuilt.get(p, 0) | (1 << c)
        certified = certified and masks == rebuilt and all(type(r) is int for r in reps)
    prior = reads = logical = 0
    calls = []
    for c in order:
        if type(c) is not int or not 0 <= c < 64:
            raise ValueError("invalid cell")
        logical += len(lists[c])
        bit = 1 << reps[c] if certified else 0
        if prior & bit:
            continue
        for p in lists[c]:
            reads += 1
            if not certified or not prior & rebuilt[p]:
                calls.append(p)
        prior |= bit
    return calls, logical, reads


class TerrainNavigationTest(unittest.TestCase):
    def test_rebind_between_cells_keeps_the_original_proof_and_order(self):
        rows = [[7] for _ in range(64)]
        masks = {7: (1 << 64) - 1}
        reps = cell_representatives(rows)

        def walk():
            yield 63
            rows[0].append(9)
            masks[7] = 0
            yield 0

        self.assertEqual(scan_cells(rows, walk(), masks, reps), ([7], 2, 1))
        self.assertEqual(scan_cells(rows, [63, 0], masks, reps), ([7, 7, 9], 3, 3))
        rows = [[0], [0]] + [[] for _ in range(62)]
        reps = cell_representatives(rows)
        for proof, complete in (({0: 3.0}, True), ({False: 3}, True), ({0: 3}, "no")):
            self.assertEqual(scan_cells(rows, [1, 0], proof, reps, complete=complete), ([0, 0], 2, 2))
        for bad in (-1, True, 64, 1.0):
            with self.assertRaises(ValueError):
                scan_cells(rows, [bad], {0: 3}, reps)

    def compare(self, lists, order, *, complete=True, supplied=None):
        """One tile/layer/revision. Compare ordered candidates before geometry tests."""
        masks = {}
        for cell, row in enumerate(lists):
            for poly in row:
                masks[poly] = masks.get(poly, 0) | (1 << cell)
        certified = (complete and all(len(row) == len(set(row)) for row in lists)
                     and (supplied is None or supplied == masks))
        visits = [p for cell in order for p in lists[cell]]
        prior = 0
        calls = []
        for cell in order:
            for poly in lists[cell]:
                if not certified or not (prior & masks[poly]):
                    calls.append(poly)
            prior |= 1 << cell
        self.assertEqual(calls, list(dict.fromkeys(visits)) if certified else visits)
        return len(visits), len(calls)

    def test_sparse_terrain_incidence(self):
        nav, = DESIGN.parent.glob("m7-d18-*.md")
        text = nav.read_text(encoding="utf-8")
        # Diagonal strips, with all corner contacts, and one isolated cell.
        lists = [[p for p, hit in enumerate((abs(x-z) <= 1, abs(x+z-7) <= 1,
                                              (x, z) == (7, 7))) if hit]
                 for z in range(8) for x in range(8)]
        for order in (list(range(64)), list(reversed(range(64))), [63]):
            before, after = self.compare(lists, order)
            self.assertIn(f"`{before} → {after}`", text)
            self.assertEqual(self.compare(lists, order, complete=False), (before, before))
        rng = Random(804)
        for _ in range(200):
            cover = [rng.getrandbits(64) for _ in range(20)]
            rows = [[i for i, m in enumerate(cover) if m & (1 << c)] for c in range(64)]
            self.compare(rows, rng.sample(range(64), rng.randrange(65)), supplied=dict(enumerate(cover)))

    def test_inexact_mask_would_skip_only_candidate(self):
        # Geometric bounds mention cell 0 but its list omits this polygon.
        # A query starting there must still evaluate the copy in cell 63.
        lists = [[] for _ in range(62)] + [[7], [5, 7]]
        exact = {5: 1 << 63, 7: 3 << 62}
        self.assertEqual(self.compare(lists, [0, 62, 63], supplied=exact), (3, 2))
        for stale in ({**exact, 5: (1 << 63) | 1}, {**exact, 7: 1 << 62}):
            self.assertEqual(self.compare(lists, [0, 62, 63], supplied=stale), (3, 3))
        lists[-1].append(7)
        self.assertEqual(self.compare(lists, [0, 62, 63], supplied=exact), (4, 4))

    def test_sparse_query_skips_rectangle_corner(self):
        # A full rectangle intersects the two visited cells, but the joint
        # AABB minimum (0, 0) is absent from the actual query.
        cells = [1, 8]
        self.assertEqual((min(c % 8 for c in cells), min(c // 8 for c in cells)), (0, 0))
        self.assertNotIn(0, cells)
        self.assertEqual(self.compare([[1] for _ in range(64)], cells), (2, 1))

    def test_equal_spans_preserve_the_first_query_occurrence(self):
        # The first cell visited is rarely the representative, even though
        # both lists name the same polygons. Distinguish order from set identity.
        rng = Random(182)
        for n in (1, 4, 16, 64):
            groups = [tuple(range(i, i+8)) for i in range(n)]
            rows = groups * (64 // n)
            masks = {p: sum(1 << c for c, row in enumerate(rows) if p in row)
                     for p in range(n+7)}
            reps = cell_representatives(rows)
            for order in (range(64), reversed(range(64)), [63], [63,0,63,1],
                          *(rng.sample(range(64), k) for k in range(65))):
                order = tuple(order)
                expected = [p for c in order for p in rows[c]]
                calls, charged, reads = scan_cells(rows, order, masks, reps)
                self.assertEqual(calls, list(dict.fromkeys(expected)))
                self.assertEqual((charged, reads), (8*len(order), 8*len({rows[c] for c in order})))
                if len(order) == 64 and n == 4:
                    self.assertEqual((charged, reads, len(calls)), (512, 32, 11))
            changed = rows[:-1] + [rows[-1][::-1]]
            if n < 64:
                self.assertNotEqual(reps, cell_representatives(changed))
            for rows2, masks2, reps2, full in (
                    (rows, masks, reps, False), (rows, {**masks, 0: 0}, reps, True),
                    (rows, masks, (False,) + reps[1:], True),
                    (changed, masks, (63,) + reps[1:], True)):
                visits = [*rows2[63], *rows2[0]]
                self.assertEqual(scan_cells(rows2, [63,0], masks2, reps2, complete=full),
                                 (visits, 16, 16))


class MobileForestTest(unittest.TestCase):
    def test_independent_allocations(self):
        albedos = [(side**2 + (side // 2)**2) * 4 for side in (256, 256, 128)]
        normal = albedos[0] // 2
        base = [*albedos, normal, 16_896 * 8, 65_536, 196_608, 32_768, 49_152]
        self.assertIn(f"**{sum(base):,} B** | **{sum(map(pages, base))}**", TEXT)
        fixed = sum(map(pages, base))
        window = 2 * pages(128**2 * 4)
        astc, staged_astc = chain(576, 6, 16)
        rgba, staged_rgba = chain(192, 1, 4)
        self.assertIn(f"{staged_astc:,} / {staged_rgba:,} B", TEXT)
        for name, size in (("ASTC", astc), ("RGBA8", rgba)):
            self.assertIn(f"| {size:,} B | {pages(size)} |", TEXT)
            steady, swap = (fixed + copies * pages(size) for copies in (2, 3))
            peak = swap + window
            self.assertIn(f"| {name} | {steady} / {swap} | {steady + window} / {peak} "
                          f"| {COMFORT - peak} / {HARD - peak} |", TEXT)
            self.assertLessEqual(peak, COMFORT)
            self.assertGreater(peak + pages(size), COMFORT)  # delayed retirement
        # A single full-size fallback exceeds the hard limit even before sources.
        full, _ = chain(576, 1, 4)
        mixed = fixed + 2 * pages(astc) + pages(full)
        self.assertIn(f"`{full:,} B` or `{pages(full)}` pages", TEXT)
        self.assertIn(f"`{mixed}` pages before sources", TEXT)
        self.assertGreater(mixed, HARD)
        large = fixed + 3 * pages(astc) + 2 * pages(256**2 * 4)
        self.assertGreater(large, COMFORT)
        self.assertLessEqual(large, HARD)
        self.assertGreater(large + pages(astc), HARD)

    def test_mip_isolation(self):
        for side, block in ((576, 6), (192, 1)):
            widths = [(side >> i) // 8 for i in range(3)]
            self.assertIn("/".join(map(str, widths)), TEXT)
            for width in widths:
                self.assertEqual(width % block, 0)
                # At cell-local u=1/w and 1-1/w, the bilinear pair begins
                # at floor(width*u - 1/2). Interior taps are monotone.
                w = min(widths)
                for n in (1, w - 1):
                    first = (2 * width * n - w) // (2 * w)
                    self.assertGreaterEqual(first, 0)
                    self.assertLess(first + 1, width)
        self.assertNotEqual((576 >> 3) // 8 % 6, 0)

    def test_window_coverage_and_uploads(self):
        # Each axis partitions independently. Test all wrap phases and a partial tail.
        extent, span = 256, 128 - 2
        for phase in range(extent):
            written = []
            for start in range(0, extent, span):
                source = [(phase + start + i - 1) % extent for i in range(128)]
                for i in range(min(span, extent - start)):
                    x = (phase + start + i) % extent
                    self.assertEqual(source[i:i + 3], [(x - 1) % extent, x, (x + 1) % extent])
                    written.append(x)
            self.assertEqual(sorted(written), list(range(extent)))
        staged = ceil(extent / span)**2 * 128**2 * 8
        self.assertIn(f"`{staged:,} B` of transfers", TEXT)

    def test_scissored_window_packing(self):
        sparse = [(x, y, 1, 1) for y in range(-255, 1, 56) for x in (-129, -1)]
        full = [(x, y, 128, min(56, 1-y)) for y in range(-255, 1, 56) for x in (-129, -1)]
        column = [(x, y, 1, h) for x, y, _, h in full[::2]]
        for rects, before, after, batches in ((sparse, 5120, 1024, 1),
                                              (column, 7168, 7168, 2),
                                              (full, 565248, 565248, 10)):
            reference = list(refills(rects, False))
            trial = list(refills(rects, True))
            self.assertEqual(sum(reserve(n) for _, n in reference), before)
            self.assertEqual(sum(reserve(n) for _, n in trial), after)
            self.assertEqual(len(trial), batches)
            self.assertIn(f"{before:,} → {after:,} B", TEXT)
            self.assertEqual([r for group, _ in trial for r, _ in group], rects)
            # Independent source gather and shader loads. Keep stale pixels
            # outside the copy and check every halo sample, including seams.
            plane = [None] * (512*15)
            for group, n in trial:
                data = [(x, y) for (x0, y0, w, h), _ in group
                        for y in range(y0-1, y0+h+1) for x in range(x0-1, x0+w+1)]
                self.assertEqual(len(data), n)
                plane[:n] = data
                for (x0, y0, w, h), offset in group:
                    for u in range(w+2):
                        for v in range(h+2):
                            j = offset + (w+2)*v + u
                            self.assertLess(j, n)
                            self.assertEqual(plane[(j >> 9)*512 + j % 512], (x0+u-1, y0+v-1))

    def test_one_row_seams_and_pitch(self):
        for a in range(1, 129):
            for b in range(1, 129):
                rects = [(0, 0, a, 2), (128, 0, b, 2)]
                batches = list(refills(rects, True))
                self.assertEqual(len(batches), 1 if 4*(a+b+4) <= 512 else 2)
                self.assertLessEqual(sum(reserve(n) for _, n in batches),
                                     reserve(4*(a+2)) + reserve(4*(b+2)))
        for size in ((0, 1), (1, 0), (129, 1), (1, 57)):
            with self.assertRaises(ValueError):
                list(refills([(0, 0, *size)], True))


if __name__ == "__main__":
    unittest.main()
