"""CPU address, staging and boundary oracles for D14/D15. No GPU fit implied."""

import csv
import itertools
import math
from pathlib import Path
import struct
import unittest


def read(number):
    path, = Path(__file__).resolve().parents[1].glob(f"subsystems/*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8")


WL, BI = read(14), read(15)


def f32(value):
    return struct.unpack("<f", struct.pack("<f", value))[0]


def taps(origin, edge, extent, uv, minimum):
    """Bilinear pair after mapping the guarded interval to normalized coordinates."""
    guard = f32(1 / minimum)
    u = min(max(f32(uv), guard), f32(1 - guard))
    sample = f32(f32(origin + f32(edge * u)) / extent)
    first = math.floor(sample * extent - 0.5)
    return first, first + 1


def crowd_cell(phase, x, y, rectangular):
    if not (0 <= phase < 4 and 0 <= x < 8 and 0 <= y < 8):
        raise ValueError("invalid cell")
    if rectangular:
        index = phase * 64 + y * 8 + x
        return index % 24, index // 24
    return x + (phase % 2) * 8, y + (phase // 2) * 8


class AtlasTests(unittest.TestCase):
    def check_axis(self, origin, edge, extent, minimum, block):
        self.assertEqual((origin % block, edge % block), (0, 0))
        self.assertTrue(0 <= origin < origin + edge <= extent)
        # Mapping is monotone in each axis. Corners bound both adjacent taps.
        for u in (-1, 0, 1 / minimum, .5, 1 - 1 / minimum, 1, 2):
            a, b = taps(origin, edge, extent, u, minimum)
            self.assertTrue(origin <= a < b < origin + edge)

    def test_four_phases_all_views(self):
        for cols, rows, edge, block, count in (
            (24, 11, 30, 6, 1), (24, 11, 10, 1, 1),
            (16, 16, 30, 6, 1), (16, 16, 10, 1, 1),
            (16, 16, 96, 6, 3), (16, 16, 32, 1, 3),
        ):
            used = set()
            for phase, y, x in itertools.product(range(4), range(8), range(8)):
                col, row = crowd_cell(phase, x, y, cols == 24)
                used.add(row * cols + col)
                if cols == 24:
                    self.assertEqual(row * cols + col, phase * 64 + y * 8 + x)
                else:
                    self.assertEqual((row // 8 * 2 + col // 8, col % 8, row % 8), (phase, x, y))
                for level in range(count):
                    side = edge >> level
                    for axis, size in ((col, cols), (row, rows)):
                        self.check_axis(axis * side, side, size * side, edge >> (count - 1), block)
            self.assertEqual(used, set(range(256)))
            payload = cols * rows * sum(((edge >> l) // block)**2 for l in range(count))
            payload *= 16 if block == 6 else 4
            self.assertIn(f"| {payload:,} |", WL)
        for invalid in ((0, 8, 0), (4, 0, 0), (1, 0, -1), (0, 0, 8)):
            with self.assertRaises(ValueError):
                crowd_cell(*invalid, True)

    def test_foreign_blocks_and_unguarded_taps(self):
        # A block crossing the first cell edge contaminates both cells even
        # when every runtime tap is inside its own cell.
        for side, mip in ((240, 1), (1008, 1), (576, 3)):
            edge = (side >> mip) // 8
            self.assertEqual((edge - 1) // 6, edge // 6)
        self.assertEqual(taps(30, 30, 720, 0, math.inf), (29, 30))
        self.assertEqual(taps(30, 30, 720, 1, math.inf), (59, 60))

    def test_forest_bands_against_sequential_cook(self):
        for base, block, stride in ((72, 6, 16), (24, 1, 4)):
            width, height = base * 8, base * 21 // 2
            # Cook in stream order. Start a new row at the physical right edge.
            cooked, cursor_y = {}, 0
            for level in range(3):
                edge, cursor_x = base >> level, 0
                for view in range(64):
                    cooked[view, level] = cursor_x, cursor_y
                    cursor_x += edge
                    if cursor_x == width:
                        cursor_x = 0
                        cursor_y += edge
                self.assertEqual(cursor_x, 0)
            self.assertEqual(cursor_y, height)
            # Sample each trilinear endpoint independently, including mip 2.
            for view, lod in itertools.product(range(64), (-2, 0, .25, 1, 1.75, 2, 7)):
                clamped = max(0, min(2, lod))
                for level in {math.floor(clamped), min(2, math.floor(clamped) + 1)}:
                    edge, cols = base >> level, 8 << level
                    x = edge * (view % cols)
                    y = (0, 8, 10)[level] * base + edge * (view // cols)
                    self.assertEqual((x, y), cooked[view, level])
                    self.check_axis(x, edge, width, base // 4, block)
                    self.check_axis(y, edge, height, base // 4, block)
            row = (width // block) * stride
            self.assertEqual(row % 256, 0)
            self.assertIn(f"`{width}×{height}`", BI)
            self.assertIn(f"`{row * (height // block):,} B`", BI)

    def test_bmt_strip(self):
        # Corresponding bytes in a 32-wide frame matrix and the packed strip.
        for frame, bone in itertools.product(range(240), range(32)):
            x, y = 32 * (frame % 16) + bone, frame // 16
            self.assertEqual(y * 512 + x, frame * 32 + bone)
            self.assertTrue(0 <= x < 512 and 0 <= y < 15)
        self.assertIn(f"`{512 * 15 * 8:,} B`", WL)


class AdmissionTests(unittest.TestCase):
    """Read the survey independently to catch stale page and pitch comparisons."""

    @classmethod
    def setUpClass(cls):
        with Path(__file__).with_name("metal").joinpath("apple_m5.csv").open(encoding="utf-8") as source:
            cls.rows = {row["id"]: row for row in csv.DictReader(source)}

    def pages(self, name):
        row = self.rows[name]
        self.assertEqual(row["success"], "1", name)
        return math.ceil(int(row["allocated_bytes"]) / 16_384)

    def staged(self, name):
        row = self.rows[name]
        block, stride = {"ASTC_6x6_sRGB": (6, 16), "RGBA8Unorm_sRGB": (1, 4)}[row["format"]]
        w, h = int(row["width"]), int(row["height"])
        total = 0
        for _ in range(int(row["mips"])):
            pitch = math.ceil(math.ceil(w / block) * stride / 256) * 256
            total += pitch * math.ceil(h / block)
            w, h = max(1, w // 2), max(1, h // 2)
        return total * int(row["array_length"])

    def test_wl_controls_and_replacement(self):
        common = sum(map(self.pages, ("wl8_color", "wl8_height", "wl1_bmt_strip")))
        self.assertEqual(common, 30)
        for names in (
            ("astc", "trial"), ("base", "trial_base"), ("square", "trial_square"),
            ("rect", "trial_rect"), ("mh",), ("mh_base",), ("mh_square",),
            ("mh_rect",), ("mh_three", "mh_trial_three"),
        ):
            actors, cap = (900, 160) if names[0].startswith("mh") else (300, 45)
            fixed = common + math.ceil(actors * 3 * 64 / 16_384)
            keys = ["wl1b_" + name for name in names]
            def column(values):
                return " / ".join(dict.fromkeys(f"{v:,}" for v in values))
            tight = column(int(self.rows[key]["logical_bytes"]) for key in keys)
            staged = column(map(self.staged, keys))
            pages = list(map(self.pages, keys))
            totals = column(fixed + amount for amount in pages)
            self.assertIn(f"| {tight} | {staged} | {column(pages)} | {totals} of {cap} |", WL)
            self.assertGreater(fixed + 2 * min(pages), cap)

    def test_bi_live_generations(self):
        fixed = sum(self.pages("bi4_" + name) for name in ("l0", "l1", "l2", "normal"))
        fixed += sum(math.ceil(n / 16_384) for n in (135168, 65536, 196608, 32768, 49152))
        self.assertEqual(fixed, 91)
        for suffix in ("", "_narrow", "_strip"):
            window = self.pages("bi4_ids" + suffix) + self.pages("bi4_weights" + suffix)
            controls = ("astc", "trial", "astc_three", "trial_three")
            variants = ("pack", "trial_pack") if suffix else controls
            for variant in variants:
                sheet = self.pages("bi3_" + variant)
                live = [fixed + window + n * sheet for n in (2, 3, 4)]
                self.assertIn(f"| {window} | {sheet} | " + " | ".join(map(str, live)) + " |", BI)
                self.assertGreater(live[-1], 136)
                self.assertEqual(live[-1] > 160, not suffix)
                self.assertGreater(live[1] + self.pages("bi3_rgba8") - sheet, 160)
        # A delayed fifth packed RGBA8 generation leaves exactly zero hard margin.
        self.assertEqual(fixed + 2 * self.pages("bi4_ids_strip") + 5 * self.pages("bi3_trial_pack"), 160)


class ClusterTests(unittest.TestCase):
    @staticmethod
    def reconstruct(anchor, template):
        x, z, y, _, _ = struct.unpack("<HHHBB", anchor)
        if len(template) != 32:
            raise ValueError("invalid draw constants")
        records = [anchor]
        for dx, dz, dy, yaw, scale in struct.iter_unpack("<hhhBB", template[:24]):
            records.append(struct.pack("<HHHBB", x + dx, z + dz, y + dy, yaw, scale))
        return records

    def test_reconstruction_and_hull_indices(self):
        anchor = struct.pack("<HHHBB", 32768, 32768, 32768, 1, 2)
        followers = [(0, 65535, 32767, 0, 255), (0, 0, 0, 42, 43), (65535, 65535, 65535, 255, 0)]
        template = b"".join(struct.pack("<hhhBB", x - 32768, z - 32768, y - 32768, yaw, scale)
                            for x, z, y, yaw, scale in followers).ljust(32, b"\0")
        records = self.reconstruct(anchor, template)
        self.assertEqual(records, [anchor] + [struct.pack("<HHHBB", *f) for f in followers])
        for bad_anchor in (bytes(8), b"\xff" * 8):
            with self.assertRaises(struct.error):
                self.reconstruct(bad_anchor, template)
        indices = [6*t + k for t in range(4) for j in range(1, 5) for k in (0, j, j+1)]
        self.assertEqual(len(indices) * 2, 96)
        for t in range(4):
            self.assertEqual([divmod(i, 6) for i in indices[12*t:12*t+12]],
                             [(t, k) for k in (0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 5)])

    def test_split_boundaries(self):
        single, groups = 4096, 11476
        self.assertEqual(single + groups * 4, 50_000)
        self.assertIn(f"uses {single + groups:,} records", BI)
        for pinned in (False, True):
            def records(splits):
                return single + groups - (0 if pinned else splits) + 4 * splits
            last = (135168 // 8 - records(0)) // (4 if pinned else 3)
            self.assertIn(f"{last} {'pinned' if pinned else 'retired'}-anchor splits", BI)
            self.assertLessEqual(records(last) * 8, 135168)
            self.assertGreater(records(last + 1) * 8, 135168)
            self.assertGreater((records(last) + 2) * 8, 135168)  # two other fading records


class TerrainTests(unittest.TestCase):
    def test_refill_against_global_source(self):
        # Reuse one pair in submission order. Poison trailing rows by leaving
        # their old contents in place when the final copy is shorter.
        plane = [None] * (512 * 15)
        written, staged, refills = set(), 0, 0
        for y0, x0 in itertools.product(range(-253, 3, 56), (-131, -3)):
            height = min(56, 3 - y0)
            data = [(x, y) for y in range(y0 - 1, y0 + height + 1)
                    for x in range(x0 - 1, x0 + 129)]
            rows = math.ceil(len(data) / 512)
            self.assertLessEqual(rows, 15)
            plane[:512 * rows] = data + [None] * (512 * rows - len(data))
            staged += rows * 2048 * 2
            refills += 1
            # Check every texel, including the entire outer halo and row seams.
            for v, u in itertools.product(range(height + 2), range(130)):
                j = 130 * v + u
                x, y = x0 + u - 1, y0 + v - 1
                self.assertEqual(plane[(j >> 9) * 512 + (j & 511)], (x, y))
                if 1 <= u <= 128 and 1 <= v <= height:
                    target = (x % 256, y % 256)
                    self.assertNotIn(target, written)
                    written.add(target)
            if height < 56:
                self.assertEqual(rows, 9)
                self.assertIsNotNone(plane[rows * 512])
        self.assertEqual((len(written), refills), (256**2, 10))
        self.assertIn(f"{staged:,} B", BI)
        self.assertIn(f"`{staged + 193536:,} B`", BI)

    def test_pitched_controls(self):
        for width in (128, 64):
            total = 0
            for y, x in itertools.product(range(0, 256, 126), range(0, 256, width - 2)):
                row_bytes = 4 * min(width, 258 - x)
                total += math.ceil(row_bytes / 256) * 256 * min(128, 258 - y) * 2
            self.assertEqual(total, 670_720)
            self.assertIn(f"`{total:,} B`", BI)

    def test_wl8_window_edge_and_reassigned_slot(self):
        # Two stacked floors are both within the height tolerance. Slot order
        # changes at the world seam and one surface is absent past the window.
        start = -1
        owners = {(-1, 0): ("deck", 9), (-1, 1): ("ground", 9),
                  (0, 0): ("ground", 9), (0, 1): ("deck", 9),
                  (15, 0): ("deck", 8)}
        values = {(-1, 0): 0.25, (-1, 1): 1, (0, 0): 1, (0, 1): 0.75, (15, 0): 1}

        def tap(x, slot):
            if not start <= x < start + 256:
                return 0
            key = (x // 16, slot)
            if key not in owners:
                return 0
            if owners[key] != ("deck", 9):
                raise ValueError("requires direct replay")
            return values[key]

        self.assertEqual((tap(-1, 0) + tap(0, 1)) / 2, 0.5)
        self.assertEqual((tap(-2, 1) + tap(-1, 0)) / 2, 0.125)
        self.assertEqual(tap(255, 0), 0)
        self.assertEqual(tap(16, 1), 0)
        for x in (0, 254):
            with self.assertRaises(ValueError):
                tap(x, 0)

    def test_wl8_grid_and_lookup_page(self):
        # 17x17 triples are tightly packed into one RGBA page. Force channel
        # crossings, the last valid tile and the zero/255 sentinel boundaries.
        records = [(k % 256, 255 - k % 256, (k * 17) % 256) for k in range(17**2)]
        data = bytes(itertools.chain.from_iterable(records)).ljust(1024, b'\x00')
        self.assertEqual(len(data), 16 * 16 * 4)
        for ty, tx, slot in itertools.product(range(17), range(17), range(3)):
            k = 3 * (17 * ty + tx) + slot
            x, y, channel = k // 4 % 16, k // 64, k % 4
            self.assertEqual(data[(16 * y + x) * 4 + channel], records[ty * 17 + tx][slot])
        for start in range(-32, 0):
            tiles = {sample // 16 - start // 16 for sample in range(start, start + 256)}
            self.assertEqual(tiles, set(range(17 if start % 16 else 16)))
            self.assertGreater(len(tiles)**2, 255)  # even one dense layer fails
        self.assertEqual({(p % 16, p // 16) for p in range(1, 256)},
                         set(itertools.product(range(16), repeat=2)) - {(0, 0)})


if __name__ == "__main__":
    unittest.main()
