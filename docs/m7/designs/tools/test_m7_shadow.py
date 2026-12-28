"""D14 WL4b address and allocation oracles. No device or image verdict."""

import csv
from decimal import Decimal
from itertools import product
from math import ceil, floor
from pathlib import Path
import struct
import unittest

if __package__:
    from .test_m7_memory import MIB, PAGE, subsystem, table
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_memory import MIB, PAGE, subsystem, table


CONTROL = {k: v for k, *v in table(subsystem(14), "Cascade pages")}
TRIAL = {k: v for k, *v in table(subsystem(14), "Trial static")}
DUAL = "ML dual sun"


def layout(tier, trial):
    static, dynamic = (TRIAL if trial else CONTROL)[tier][:2]
    sides, edge, count = CONTROL[tier][2:5]
    dims = lambda text: tuple(map(int, text.split("×")))
    return dims(static), dims(dynamic), tuple(map(int, sides.split("/"))), int(edge), int(count)


def leases(tier, trial):
    if tier == "DH":
        return [(16, 0, 16), (16, 16, 16), (0, 24, 8), (8, 24, 8),
                (0, 32, 8), (8, 32, 8), (16, 32, 8)]
    if tier == "DL":
        return [(16, 0, 16), (16, 16, 16)]
    if tier == "MH":
        return [(0, 10, 32)]
    if tier == DUAL:
        return [(0, 8 if trial else 3, 8)]
    return []


def square(x, y, side):
    return set(product(range(x, x + side), range(y, y + side)))


def grid(shape, edge):
    return [(x, y) for y in range(shape[1] // edge) for x in range(shape[0] // edge)]


def dynamic_origin(tier, trial, width, index):
    if tier == "DH" and index >= 384:
        j = index - 384
        return 24 + j % 8, 32 + j // 8
    if tier == DUAL and not trial and index >= 33:
        j = index - 33
        return 8 + j % 3, 3 + j // 3
    return index % width, index // width


def tap(t, lower, m, edge):
    """Return wrapped page and local coordinate along one axis."""
    t = max(0, min(t, m * edge - 1))
    return (lower % m + t // edge) % m, t % edge


def mh_reassign(previous, wanted, pinned, complete):
    """Serialized MH reuse. Caller invalidates any interrupted write."""
    owner, generation, valid = previous
    winner = next((x for x in ("boss", "secondary", "focus") if x in wanted), None)
    if valid and owner == winner:
        return previous
    if pinned:
        raise RuntimeError("live reader")
    return winner, generation + 1, complete


def sparse_spots(free, edge, receivers):
    """Inclusive bounds padded by three filter texels, all views unioned."""
    touched = set()
    for light, x0, y0, x1, y1 in receivers:
        def pages(a, b):
            return range(max(0, a - 3) // edge, min(8 * edge - 1, b + 3) // edge + 1)
        touched.update((light, x, y) for x, y in product(pages(x0, x1), pages(y0, y1)))
    if len(touched) > len(free):
        raise ValueError("simultaneous spot pages")
    return dict(zip(sorted(touched), sorted(free)))


class Shadows(unittest.TestCase):
    def test_physical_pairs(self):
        with (Path(__file__).parent / "metal/apple_m5.csv").open(encoding="utf-8") as file:
            trace = {row["id"]: row for row in csv.DictReader(file)}
        self.assertEqual(set(CONTROL), {"DH", "DL", "MH", "ML", DUAL})
        self.assertEqual(set(TRIAL), set(CONTROL))
        for tier in CONTROL:
            control, trial, limit = TRIAL[tier][2:5]
            limit = int(limit)
            self.assertEqual(limit * PAGE, Decimal(CONTROL[tier][-1]) * MIB)
            for compact in (False, True):
                static, dynamic = layout(tier, compact)[:2]
                # Desktop-high must fall back even with the smaller static texture.
                self.assertEqual(max(*static, *dynamic) > 4096, tier == "DH")
                self.assertLessEqual(max(*static, *dynamic), 5120)
                charges = []
                for kind, shape, original in zip(("static", "dynamic"), (static, dynamic),
                                                  layout(tier, False)[:2]):
                    key = tier[:2].lower() + "_" + kind
                    if shape != original:
                        key += "_compact"
                    elif tier.startswith("ML"):
                        key = "ml_shadow"
                    row = trace[key]
                    self.assertEqual(tuple(row[k] for k in (
                        "type", "format", "depth", "array_length", "mips", "samples",
                        "usage", "storage", "success")), ("2D", "Depth16Unorm", "1",
                        "1", "1", "1", "ShaderRead|RenderTarget", "Private", "1"))
                    self.assertEqual((int(row["width"]), int(row["height"])), shape)
                    self.assertEqual(int(row["logical_bytes"]), shape[0] * shape[1] * 2)
                    charges.append(int(row["allocated_bytes"]))
                a, b = charges
                if compact:
                    self.assertEqual(f"{a//PAGE} + {b//PAGE} = {(a+b)//PAGE}", trial)
                    self.assertLessEqual(a + b, limit * PAGE)
                    self.assertGreater(2 * (a + b), limit * PAGE)
                else:
                    self.assertEqual(a + b, int(control) * PAGE)
                    self.assertGreater(a + b, limit * PAGE)

    def test_rectangles_and_seed_coordinates(self):
        for tier, compact in product(CONTROL, (False, True)):
            static, dynamic, sides, edge, count = layout(tier, compact)
            src = grid(static, edge)
            all_dst = grid(dynamic, edge)
            pinned = set()
            for x, y, side in leases(tier, compact):
                region = square(x, y, side)
                self.assertTrue(region.issubset(all_dst))
                self.assertTrue(region.isdisjoint(pinned))
                pinned.update(region)
                # Including the half-texel support at both extremes.
                for radius in (1, 2, 2.75):
                    guard = ceil(radius + .5)
                    extent = edge * side
                    self.assertLess(2 * guard, extent)
                    self.assertGreaterEqual(floor(guard - radius - .5), 0)
                    self.assertLess(ceil(extent - guard + radius - .5), extent)
            dst = [p for p in all_dst if p not in pinned]
            self.assertEqual([s % edge for s in sides], [0] * 4)
            self.assertEqual(count, sum((s // edge)**2 for s in sides))
            self.assertGreaterEqual(len(src), count)
            free = set(dst[count:])
            self.assertEqual(len(free), int(TRIAL[tier][-1].split(" → ")[compact]))
            if tier == "MH" and compact:
                self.assertEqual(free, {(x, 9) for x in range(26, 32)})
                self.assertFalse(any(square(x, y, 2) <= free for x, y in free))
            width = static[0] // edge
            for i in range(count):
                sx, sy = src[i]
                dx, dy = dynamic_origin(tier, compact, width, i)
                self.assertEqual((dx, dy), dst[i])
                self.assertEqual((sx, sy) != (dx, dy),
                                 (tier == "DH" and i >= 384) or
                                 (tier == DUAL and not compact and i >= 33))
                # Translation on a half-open rectangle is bounded by its corners.
                for u, v in product((0, edge - 1), repeat=2):
                    x, y = dx * edge + u, dy * edge + v
                    a, b = x + (sx - dx) * edge, y + (sy - dy) * edge
                    self.assertTrue(0 <= x < dynamic[0] and 0 <= y < dynamic[1])
                    self.assertTrue(0 <= a < static[0] and 0 <= b < static[1])
                    self.assertEqual((a // edge, b // edge, a % edge, b % edge),
                                     (sx, sy, u, v))
            if count > 254:
                self.assertNotEqual(dst[254], dst[0])

    def test_signed_taps_and_scroll(self):
        # Both axes are independent. Sweep every residue, texel and edge guard.
        for tier in CONTROL:
            _, _, sides, edge, count = layout(tier, False)
            base = 0
            for side in filter(None, sides):
                m = side // edge
                for lower in range(-m, m):
                    for t in range(-3, side + 3):
                        p, u = tap(t, lower, m, edge)
                        clamped = min(max(t, 0), side - 1)
                        self.assertEqual(p * edge + u, (lower * edge + clamped) % side)
                for dx, dy in product((-m-1, -m, -1, 0, 1, m-1, m, m+1), repeat=2):
                    old = square(-2, 3, m)
                    new = square(dx - 2, dy + 3, m)
                    slot = lambda x, y: base + (y % m) * m + x % m
                    self.assertEqual({slot(*p) for p in new}, set(range(base, base + m*m)))
                    self.assertEqual(len(new - old),
                                     m*m - max(0, m-abs(dx))*max(0, m-abs(dy)))
                    # A page occupied before the scroll can now have a new owner.
                    self.assertEqual({slot(*p) for p in new - old},
                                     {slot(*p) for p in old - new})
                base += m*m
            self.assertEqual(base, count)
        self.assertNotEqual((-2) % 5, (-2) & 4)

    def test_desktop_spot_pressure(self):
        for tier, spots, owners in (("DH", 4, 8), ("DL", 2, 2)):
            rects = leases(tier, True)
            available = []
            for x, y, s in rects[:-1]:  # Hold GI2 throughout.
                if s == 16:
                    sub = [square(x+u, y+v, 8) for u, v in product((0, 8), repeat=2)]
                    self.assertEqual(set.union(*sub), square(x, y, s))
                    available.extend(sub)
                else:
                    available.append(square(x, y, s))
            self.assertEqual(len(available), owners + spots)
            self.assertEqual(sum(map(len, available[:spots])), 256 if tier == "DH" else 128)
            # Under full focus pressure all rectangles are pinned. A 1-page
            # quality trial fits, but even one inherited spot cannot.
            spare = int(TRIAL[tier][-1].split(" → ")[1])
            self.assertTrue(spots <= spare < 8 * 8)
            _, dynamic, _, edge, count = layout(tier, True)
            reserved = set.union(*(square(*r) for r in rects))
            free = [p for p in grid(dynamic, edge) if p not in reserved][count:]
            # Three pages per light. Duplicated views do not duplicate pages.
            narrow = [(i, 4, 4, edge*3 - 4, edge - 4) for i in range(spots)]
            mapping = sparse_spots(free, edge, narrow * 2)
            self.assertEqual(len(set(mapping.values())), spots * 3)
            self.assertEqual(set(mapping), set(product(range(spots), range(3), [0])))
            # A one-texel change puts a filter tap inside the next page.
            extra = [(0, 4, edge - 3, 4, edge - 3)]
            if tier == "DH":
                with self.assertRaises(ValueError):
                    sparse_spots(free, edge, narrow + extra)
            else:
                self.assertIn((0, 0, 1), sparse_spots(free, edge, narrow + extra))
            with self.assertRaises(ValueError):
                sparse_spots(free, edge, [(0, 0, 0, edge*8 - 1, edge*8 - 1)])

    def test_mh_priority_and_reuse(self):
        lights = {"secondary", "focus"}
        state = mh_reassign(("focus", 2, True), lights, False, True)
        self.assertEqual(state, ("secondary", 3, True))
        with self.assertRaises(RuntimeError):
            mh_reassign(state, lights | {"boss"}, True, True)
        interrupted = mh_reassign(state, lights | {"boss"}, False, False)
        self.assertEqual(interrupted, ("boss", 4, False))
        boss = mh_reassign(interrupted, lights | {"boss"}, False, True)
        self.assertEqual(boss, ("boss", 5, True))
        recovered = mh_reassign(boss, lights, False, True)
        self.assertEqual(recovered, ("secondary", 6, True))
        self.assertNotEqual(state, recovered)

    def test_d16_codes_and_moving_roof(self):
        for code in range(65536):
            value, = struct.unpack("<f", struct.pack("<f", code / 65535))
            self.assertEqual(round(value * 65535), code)
        # Reverse-Z. In both states self is closest on the world map.
        receiver, roof, own = 20000, 30000, 40000
        self.assertEqual(max(0, own), max(roof, own))
        self.assertNotEqual(receiver >= 0, receiver >= roof)
        # Actor changes page, roof moves to the opposite page, actor exits.
        static = [0, 0, 0]
        world = [0, 0, 0]
        old_roof = old_actor = set()
        for roofs, actors in (({0}, {0}), ({2}, {1}), ({2}, set()), (set(), set())):
            dirty = old_roof | roofs
            for i in dirty:
                static[i] = roof if i in roofs else 0
            for i in dirty | old_actor | actors:
                world[i] = max(static[i], own if i in actors else 0)
            self.assertEqual(static, [roof * (i in roofs) for i in range(3)])
            self.assertEqual(world, [max(roof * (i in roofs), own * (i in actors))
                                     for i in range(3)])
            old_roof, old_actor = roofs, actors


if __name__ == "__main__":
    unittest.main()
