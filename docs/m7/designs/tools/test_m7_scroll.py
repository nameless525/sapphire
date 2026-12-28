"""D39 GI1 physical layouts, row boundaries, validity, lifetime and stale controls."""
from collections import Counter
from copy import deepcopy
import csv
from itertools import product
from math import prod
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from . import m7_scroll as gi
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_scroll as gi


def complete_box(valid, c):
    """Original growth rule, including rechecking the entire accepted interior."""
    lo, hi = list(gi.ANCHOR), [9, 4, 9]

    def full():
        return all(valid[gi.slot(c, x, y, z)]
                   for z in range(lo[2], hi[2]) for x in range(lo[0], hi[0])
                   for y in range(lo[1], hi[1]))

    if not full():
        return None
    changed = True
    while changed:
        changed = False
        for axis in (2, 0, 1):
            for edge, step, limit in ((lo, -1, 0), (hi, 1, gi.DIMS[axis])):
                if edge[axis] == limit:
                    continue
                edge[axis] += step
                if full():
                    changed = True
                else:
                    edge[axis] -= step
    return tuple(lo), tuple(hi)


def weights(layout):
    """Enumerate every valid footprint phase. Use asymmetric dyadic weights."""
    def weight(bits):
        return prod(q if bit else 16-q for bit, q in zip(bits, (3, 7, 11)))

    physical = (0, 1, 2) if layout in ("native", "packed") else (1, 0, 2)
    counts = Counter()
    for c, x, y, z in gi.LOCAL:
        def mapped(bits):
            a, b, d = bits
            return gi.address(layout, c, (x+a) % 16, (y+b) % 6, (z+d) % 16)

        split = (False, y == 5, False)
        if layout == "packed":
            split = (x == 15, y == 5, z % 4 == 3)
        if layout == "padded":
            split = (x % 8 == 7, y == 5, z % 8 == 7)
        counts[2**sum(split)] += 1
        expected = {mapped(b): weight(b) for b in product((0, 1), repeat=3)}
        actual = Counter()
        for center in product(*(range(2) if s else (0,) for s in split)):
            # At a split axis select one center. Only unsplit physical axes filter.
            base = mapped(center)
            for step in product(*((0,) if s else range(2) for s in split)):
                key = tuple((u+step[j]) % n for u, j, n in zip(base, physical, gi.SHAPES[layout]))
                actual[key] += weight(tuple(a+b for a, b in zip(center, step)))
        assert actual == expected and sum(actual.values()) == 4096
    return counts


class Layouts(unittest.TestCase):
    def test_shared_probe_quota_and_both_destinations_checked_before_writing(self):
        # Each plane fits by itself. Disjoint slots still exceed the common
        # replacement budget, even though total bytes fit.
        first = [(i, 7) for i in range(gi.BUDGET)]
        for second in ([(gi.BUDGET, 2)], [(True, 4)], [(-1, 9)], [(1, -1)], [(1, 2), (1, 3)]):
            device = [[0] * gi.COUNT for _ in range(2)]
            with self.assertRaises(ValueError):
                gi.upload("trans", device, (first, second))
            self.assertFalse(any(device[0]) or any(device[1]))
        plane = [0] * gi.COUNT
        for device in ((plane, plane), (plane, plane[:-1])):
            with self.assertRaisesRegex(ValueError, "backing"):
                gi.upload("trans", device, (first, first))
            self.assertFalse(any(plane))
        gi.upload("trans", (plane, plane.copy()), (first, first))
        self.assertEqual(sum(plane), 7*gi.BUDGET)

    def test_measured_shapes_and_interpolation(self):
        path = Path(__file__).with_name("metal") / "apple_m5.csv"
        with path.open(encoding="utf-8") as f:
            records = {row["id"]: row for row in csv.DictReader(f)}
        shapes = dict(gi.SHAPES, dh_y=(32, 36, 32), dh_z=(32, 32, 36), dh_slab=(32, 12, 96))
        for layout, shape in shapes.items():
            for suffix, fmt in [("rgb", "RGB9E5Float"), ("dir", "RGBA8Snorm")]:
                row = records[f"gi1_{layout}_{suffix}"]
                self.assertEqual((row["type"], row["format"], row["success"]), ("3D", fmt, "1"))
                self.assertEqual(tuple(int(row[k]) for k in ("width", "height", "depth")), shape)
                size = {"dh_y": 278528, "dh_z": 163840, "dh_slab": 196608}.get(layout, 16384)
                self.assertEqual((int(row["logical_bytes"]), int(row["allocated_bytes"])),
                                 (prod(shape)*4, size))
        for layout, indices in gi.MAP.items():
            self.assertEqual(len(set(indices)), gi.COUNT)
            counts = {"packed": {1: 1800, 2: 1080, 4: 184, 8: 8},
                      "padded": {1: 1960, 2: 952, 4: 152, 8: 8}}
            self.assertEqual(weights(layout), counts.get(layout, {1: 2560, 2: 512}))

    def test_guard_hole_and_one_plane_patch(self):
        valid = [True]*gi.COUNT
        valid[gi.slot(0, 8, 3, 8)] = False
        self.assertIsNone(gi.core(valid, 0))
        self.assertEqual(gi.volume(gi.core(valid, 1)), 1536)
        device = [[0]*3072, [0]*3072]
        # Adjacent flat texels across a physical row edge need separate copies.
        runs = gi.upload("trans", device, ([], [(gi.slot(1, 0, 5, 0), 3), (6, 4)]))
        self.assertEqual((runs, sum(device[0]), sum(device[1]), device[1][11:13]), (2, 0, 7, [3, 4]))


class Validity(unittest.TestCase):
    def test_last_device_epoch_never_reuses_a_lost_pair(self):
        model = gi.Scroll()
        model.epoch = (1 << 64) - 1
        model.frame((1, 2, 3), abort="after")
        self.assertFalse(model.oracle)
        self.assertEqual(model.age, [None] * gi.COUNT)
        with self.assertRaisesRegex(ValueError, "generation"):
            model.frame((1, 2, 3))
        for bad in (True, 2, -1):
            with self.assertRaises(ValueError):
                gi.core([True] * gi.COUNT, bad)

    def test_face_growth_matches_complete_box(self):
        class Mask(list):
            visits = 0

            def __getitem__(self, key):
                self.visits += 1
                return super().__getitem__(key)

        rng = Random(39)
        for c in (0, 1):
            for holes in [0, 1, 2, 3, 8, 16, 48, 100, 256, 1536]:
                for _ in range(8):
                    mask = Mask([True] * gi.COUNT)
                    for index in rng.sample(range(1536), holes):
                        mask[c*1536 + index] = False
                    expected = complete_box(mask, c)
                    before, mask.visits = mask.visits, 0
                    self.assertEqual(gi.core(mask, c), expected)
                    self.assertLessEqual(mask.visits, before)
                    if not holes:
                        self.assertEqual((before, mask.visits), (17180, 1536))

    def test_camera_snapshot_and_exact_floor(self):
        xyz = (2**55 - 1, -5e-324, -2**55 - 1)
        self.assertEqual(gi.origins(iter(xyz)), [(2**53 - 8, -3, -2**53 - 8),
                                                 (2**51 - 8, -3, -2**51 - 8)])
        a, b = gi.Scroll(), gi.Scroll()
        for bad in ((1, 2), (1, 2, 3, 4), (0, float("nan"), 0), (0, True, 0)):
            with self.assertRaises(ValueError):
                a.frame(bad)
            self.assertEqual(vars(a), vars(b))
        self.assertEqual(a.frame(iter(xyz)), b.frame(xyz))
        self.assertEqual(vars(a), vars(b))

    def test_warm_and_cold(self):
        for shift, pending, nbytes, packed, trans in [
            ((4, 0, 0), 0, 768, 192, 32), ((0, 0, 4), 0, 768, 12, 32),
            ((4, 0, 4), 0, 1488, 192, 62), ((0, 4, 0), 64, 1536, 40, 384),
            ((800, -90, 655), 2880, 1536, 84, 104),
        ]:
            row = gi.Scroll().frame(shift)
            self.assertEqual(tuple(row[k] for k in ("pending", "bytes", "packed", "trans")),
                             (pending, nbytes, packed, trans))
        cold = gi.Scroll()
        cold.invalidate()
        for t in range(16):
            row = cold.frame((0, 0, 0))
            self.assertEqual((row["pending"], row["bytes"]), (2880-192*t, 1536))
        self.assertEqual((row["fine"], row["coarse"]), (1536, 1536))
        self.assertEqual(cold.frame((0, 0, 0))["bytes"], 0)

    def test_transaction_and_frozen_bounce(self):
        for layout in gi.SHAPES:
            a, b = gi.Scroll(layout), gi.Scroll(layout)
            before = deepcopy(vars(a))
            a.frame((4, 0, 0), abort="before")
            self.assertEqual(vars(a), before)
            for t in range(22):
                if t == 4:
                    a.frame((5, 0, 0), light=20, abort="after")
                    b.invalidate()
                    self.assertFalse(any(v is not None for v in a.age))
                    self.assertEqual(a.epoch, 2)
                p = (-t*5, 4, 6*t) if t < 5 else (0, 0, 0)
                left = a.frame(p, light=t//4, bounce=True)
                right = b.frame(p, light=t//4, bounce=True, suppress=False)
                self.assertEqual(a.oracle, b.oracle)
                self.assertLessEqual(left["bytes"], right["bytes"])
            self.assertEqual(len(a.oracle), 3072)

    def test_expiry_sensitivity(self):
        for axes, pending, fine, coarse, nbytes, commands in [
            ("x", 1152, 780, 300, 1104.3, 45.71), ("y", 1974, 216, 336, 1303.8, 245.29),
        ]:
            rows = gi.flight(axes)
            self.assertEqual(max(r["age"] for r in rows), 15)
            self.assertEqual(max(r["pending"] for r in rows), pending)
            self.assertEqual((min(r["fine"] for r in rows), min(r["coarse"] for r in rows)),
                             (fine, coarse))
            self.assertEqual(sum(r["bytes"] for r in rows)/160, nbytes)
            self.assertEqual(round(sum(r["trans"] for r in rows)/160, 2), commands)
        self.assertGreater(max(r["age"] for r in gi.flight("x", frames=32, deadline=False)), 15)

    def test_expired_recomputed_but_no_stale_bounce(self):
        a, b = gi.Scroll(), gi.Scroll()
        for t in range(20):
            x = a.frame((0, 0, 0))
            y = b.frame((0, 0, 0), recertify=False)
            self.assertEqual(a.oracle, b.oracle)
            self.assertEqual(x["bytes"], 0)
            self.assertEqual(y["bytes"], 1536 if t >= 15 else 0)
        self.assertEqual(a.frame((0, 0, 0), light=1, bounce=True)["bytes"], 1536)


if __name__ == "__main__":
    unittest.main()
