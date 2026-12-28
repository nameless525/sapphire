"""Independent arithmetic checks for the M7 visibility, world and nav contracts."""

from fractions import Fraction
from itertools import product
from math import ceil, cos, sin
from pathlib import Path
import re
import unittest


def read_design(number):
    base = Path(__file__).resolve().parents[1] / "subsystems"
    path, = base.glob(f"*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8")


def dimensions(cell):
    return tuple(map(int, cell.split("×")))


def mip_chain(size):
    return [size >> level for level in range(size.bit_length())]


def astc_bytes(size):
    return sum(16 * ceil(side / 6) ** 2 for side in mip_chain(size))


class AtlasTest(unittest.TestCase):
    def test_mobile_depth_reductions(self):
        path = next(s for s in read_design(14).splitlines() if "MH raster path" in s)
        base, *levels = map(dimensions, re.findall(r"\d+×\d+", path))
        self.assertEqual(len(levels), 4)
        for source, target in zip([base] + levels, levels):
            for src, dst in zip(source, target):
                self.assertEqual(dst, src // 2)
                # Every sample must belong to exactly one footprint, including
                # the final row when a 185-row mip reduces to 92 rows.
                emitted = []
                for parent in range(dst):
                    end = src if parent + 1 == dst else 2 * (parent + 1)
                    emitted.extend((child, parent) for child in range(2 * parent, end))
                self.assertEqual(emitted, [(i, min(i >> 1, dst - 1)) for i in range(src)])
        payload = sum(w * h * 2 for w, h in levels)
        self.assertAlmostEqual(payload / 2**20, float(re.search(r"([\d.]+) MiB", path)[1]), places=3)

    def test_fog_storage_and_alias_extents(self):
        design = read_design(15)
        # Canonical FM-04 shipping sparse 64x36x33 RGBA16F residual (594.0 KiB, zero T0 alias).
        canonical = next(s for s in design.splitlines() if "64×36×33" in s and "608,256 B" in s)
        cx, cy, cz = dimensions(re.search(r"(\d+×\d+×\d+)", canonical)[1])
        self.assertEqual((cx, cy, cz), (64, 36, 33))
        self.assertEqual(cx * cy * cz * 8, 608_256)
        self.assertEqual(cx * cy * cz * 8, 594 * 1024)
        self.assertIn("594.0 KiB = 0.580 MiB", canonical)
        # Retired legacy dense 48-slice (5 B/froxel) comparator retained in D15 for precision control.
        history = next(s for s in design.splitlines() if "5 B/froxel" in s and "optical depth" in s)
        layout = next(s for s in design.splitlines() if "Every tier provides" in s)
        atlas = re.search(r"Tile `(\d+×\d+)`.*?`(\d+×\d+)` DH or `(\d+×\d+)` Deck", history)
        cols, rows = dimensions(atlas[1])
        grids = [dimensions(s) for s in re.findall(r"\d+×\d+×48", layout)]
        self.assertEqual(len(grids), 2)
        for i, (x, y, z) in enumerate(grids):
            self.assertEqual(cols * rows, z + ceil(z / 4))
            self.assertEqual(dimensions(atlas[2 + i]), (cols * x, rows * y))
            self.assertEqual(4 * cols * rows, z * 5)
            self.assertEqual((4 * cols * x) % 256, 0)
            # Integrated prefixes use a different 7x7 atlas, aliasing half-res T0.
            for width, height in (((2560, 1440), (1920, 1080)), ((1280, 800),))[i]:
                self.assertLessEqual(7 * x, width // 2)
                self.assertLessEqual(7 * y, height // 2)
        x, y, _ = grids[0]
        self.assertEqual(x * y * (2 + 8) + 4096, 94 * 1024)
        self.assertEqual(x * y * (3 + 6) + 4096 + 9 * 1024, 94 * 1024)

    def test_all_shadow_leases_and_cascades(self):
        """Place full focus rectangles before remapping the toroidal cascades."""
        layouts = {
            "DH": (56, [2048, 2048, 1024, 1024, 1024, 1024, 1024]),
            "DL": (14, [1024, 1024]),
            "MH": (3.34375, [1024]),  # GI2 or boss, never both
            "ML": (2, []),
            "ML dual sun": (2, [512]),
        }
        for line in read_design(14).splitlines():
            cells = [cell.strip() for cell in line.strip("|").split("|")]
            if len(cells) != 8 or cells[0] not in layouts:
                continue
            tier, static, dynamic, cascades, edge, count, extra, cap = cells
            ceiling, leases = layouts.pop(tier)
            self.assertEqual(float(cap), ceiling)
            page = int(edge)
            cascade_sides = list(map(int, cascades.split("/")))
            self.assertTrue(all(n % page == 0 for n in cascade_sides))
            needed = sum((n // page) ** 2 for n in cascade_sides)
            self.assertEqual(needed, int(count))
            reserved = sum(map(int, re.findall(r"(\d+) (?:focus|flexible|GI2)", extra)))
            self.assertLessEqual(sum((n // page) ** 2 for n in leases), reserved)
            total = 0
            for atlas, extras in ((static, 0), (dynamic, reserved)):
                w, h = dimensions(atlas)
                total += ceil(w * h * 2 / 16384) * 16384
                self.assertLessEqual(needed + extras, (w // page) * (h // page))
            self.assertLessEqual(total, ceiling * 2**20)
            x = y = height = 0
            for side in leases:
                self.assertEqual(side % page, 0)
                if x + side > w:
                    x, y, height = 0, y + height, 0
                self.assertLessEqual(x + side, w)
                self.assertLessEqual(y + side, h)
                x += side
                height = max(height, side)
        self.assertFalse(layouts, "missing tier layout")

    def test_logical_mip_extents(self):
        design = read_design(14)
        values = re.search(r"ASTC 6×6 use `([\d²/]+)`.*?copying a `(\d+)²", design)
        high = [int(side.rstrip("²")) for side in values[1].split("/")]
        tail = mip_chain(int(values[2]))
        for size in high:
            self.assertEqual(size % 6, 0)
            self.assertEqual(mip_chain(size)[-len(tail):], tail)
        for old in (258, 516, 1026):
            other = mip_chain(old)[-len(tail):]
            self.assertEqual([ceil(v / 6) for v in other], [ceil(v / 6) for v in tail])
            self.assertNotEqual(other, tail)

    def test_j4_opt_in_split_after_tier_cap(self):
        # The M6 texture selector stops at the first <=128 side, or sooner
        # if the next independently creatable ASTC top would be incomplete.
        def legacy_above(side):
            for level, extent in enumerate(mip_chain(side)):
                if extent <= 128 or side % (6 << (level + 1)):
                    return level

        policy = re.search(r"cooked `([\d²/]+)` choose `above=([\d/]+)`", read_design(14))
        sides = [int(s.rstrip("²")) for s in policy[1].split("/")]
        counts = list(map(int, policy[2].split("/")))
        self.assertEqual(len(sides), len(counts))
        splits = dict(zip(sides, counts))
        self.assertEqual(sorted(splits), [132, 264, 528, 1056])
        for cap in (132, 256, 512, 1024, 1056):
            capped = next(extent for extent in mip_chain(1056) if extent <= cap)
            above = splits[capped]
            self.assertEqual(capped % (6 << above), 0)
            self.assertEqual(mip_chain(capped)[above:], mip_chain(132))
            self.assertEqual(capped >> legacy_above(capped), 66)
            self.assertEqual(set(range(legacy_above(capped))) - set(range(above)), {above})
            self.assertEqual(astc_bytes(capped >> above) - astc_bytes(66), 7744)

    def test_ml_payloads(self):
        crowd, forest = read_design(14), read_design(15)
        single = astc_bytes(240)
        phases = int(re.search(r"full-chain phases.*?`([\d,]+) B", crowd)[1].replace(",", ""))
        self.assertEqual(4 * single, phases)
        rounded = lambda n: ceil(n / 16384)
        base = rounded(256**2 * 6) + rounded(32 * 240 * 8) + rounded(3 * 300 * 64)
        self.assertEqual(45 - base - rounded(phases), 4)
        # Dirty window can begin at an arbitrary sub-page offset on either axis.
        span = max((offset + 255) // 16 + 1 for offset in range(16))
        self.assertLessEqual(span**2 * 3, 16**2 * 4)
        splats = (256**2 * (6 + 4) + 128**2 * 4) * 5 // 4
        swap = splats + 3 * astc_bytes(576) + 135168 + 65536 + 196608 + 81920
        capacity = re.search(r"`([\d,]+) B` \(`[\d.]+ MiB`\) 3-species swap", forest)[1]
        self.assertEqual(swap, int(capacity.replace(",", "")))
        self.assertLess(swap, 160 * 16384)

    def test_swarm_fences_and_clip_guards(self):
        design = read_design(38)
        vat, bmt = re.search(r"`(\d+×\d+)` VAT and `(\d+×\d+)` BMT", design).groups()
        banks = 0
        for extent, size in ((vat, 4), (bmt, 8)):
            width, rows = dimensions(extent)
            self.assertEqual(width * size % 256, 0)
            # The last row is a guard, never a new clip or a drawable sample.
            self.assertGreater(rows - 1, 0)
            banks += width * rows * size
        stride = int(re.search(r"`(\d+) B` `SwarmInstanceGpu32`", design)[1])
        ring = 84 * 1024 - banks
        per_frame = ring // (3 * stride)
        self.assertEqual(per_frame, 512)
        self.assertLessEqual(300, per_frame)
        self.assertGreater(2 * 300, per_frame)


class WaveAndNavTest(unittest.TestCase):
    def test_last_logical_overlay_ignores_old_backing(self):
        capacities = re.search(r"`(\d+)` DA/`(\d+)` compact active sparse slots", read_design(18))
        requests = [(8, 2, 51), (3, 2, 52)]  # tile, layer, stable obstacle
        step, deadline = 40, 42
        for cap in map(int, capacities.groups()):
            last = cap - 1
            old = (last, 17)
            checkpoint = {i: (17, None) for i in range(cap)}
            checkpoint[last] = (17, step - 1)

            def attempt(state, order, backing, pinned):
                # Reconstruct logical availability at the opening epoch.
                free = sorted(i for i, (_, retired) in state.items()
                              if retired is not None and retired < step)
                writable = [i for i, entry in enumerate(backing) if entry not in pinned]
                if len(writable) < min(len(free), len(requests)):
                    return None  # no step entry, including no committed denial
                result = []
                for request in sorted(order):
                    grant = None
                    if free:
                        slot = free.pop(0)
                        grant = (slot, state[slot][0] + 1)
                        backing[writable.pop(0)] = grant
                        state[slot] = (grant[1], None)
                    result.append((step, deadline, request, grant))
                return result

            expected = [(step, deadline, requests[1], (last, 18)),
                        (step, deadline, requests[0], None)]
            state = checkpoint.copy()
            backing = [old]
            self.assertIsNone(attempt(state, requests, backing, {old}))
            self.assertEqual(state, checkpoint)
            backing.append(None)
            self.assertEqual(attempt(state, reversed(requests), backing, {old}), expected)
            self.assertEqual(backing, [old, (last, 18)])
            # Roll back and retry after draining instead of copying.
            replay = checkpoint.copy()
            self.assertEqual(attempt(replay, requests, [old], set()), expected)
            self.assertEqual(replay, state)
            # Retirement in the current step cannot be pulled forward by spare bytes.
            full = checkpoint.copy()
            full[last] = (17, step)
            denied = attempt(full, requests, [None, None], set())
            self.assertTrue(all(row[-1] is None for row in denied))

    def test_route_bank_bounds_and_rollback(self):
        stage = next(s for s in read_design(24).splitlines() if "dirty_ch_edge_bitset" in s)
        limit = int(re.search(r"`([\d,]+)` CH bits", stage)[1].replace(",", ""))
        payload = (limit + 7) // 8
        padding = -payload % 64
        self.assertIn(f"`{payload:,} B`", stage)
        self.assertIn(f"`{padding} B`", stage)
        bank = 56 * 1024
        offset = 4096 * (8 + 2 + 2) + 512
        self.assertEqual(offset + payload + padding + 2048 + 128 + 1344, bank)
        for number in (14, 18):
            row = next(s for s in read_design(number).splitlines() if "dirty_ch_edge_bitset" in s)
            bits, size, pad = re.search(r"`([\d,]+)` CH bits, `([\d,]+) B` \+ `(\d+) B`", row).groups()
            self.assertEqual(tuple(int(n.replace(",", "")) for n in (bits, size, pad)),
                             (limit, payload, padding))

        # Each bank owns its own certificate. Use a guard pattern everywhere else.
        arena = bytearray([0xA5]) * (2 * bank)
        reverse = [(32767, 32768), (32768, 33087), (32767, 33088)]

        def rebuild(which, changed):
            bits = bytearray(payload)
            for arc in changed:
                for edge in reverse[arc]:
                    if not 0 <= edge < limit:
                        raise ValueError(edge)
                    bits[edge // 8] |= 1 << (edge % 8)
            start = which * bank + offset
            arena[start:start + payload] = bits

        rebuild(0, [0, 1])
        rebuild(1, [0])
        self.assertEqual([arena[offset + i] for i in (4095, 4096, 4135, 4136)], [128, 1, 128, 0xA5])
        self.assertEqual(arena[bank + offset + 4135], 0)
        checkpoint = bytes(arena)
        with self.assertRaisesRegex(ValueError, "33088"):
            rebuild(0, [2])
        self.assertEqual(arena, checkpoint)
        rebuild(0, [1])
        self.assertEqual(arena[offset + 4095:offset + 4097], bytes([0, 1]))
        rebuild(1, [1])
        rebuild(0, [0, 1])
        rebuild(1, [0])
        self.assertEqual(arena, checkpoint)

    def test_waterline_inversion_and_chord(self):
        design = read_design(15)
        fixture = re.search(r"d\(q\)=(\d+\.\d+) cos\((\d+\.\d+) q \+ (\d+)\)", design)
        amplitude, k, phase = map(float, fixture.groups())
        slope = amplitude * k
        self.assertLess(slope, 1)
        q = 0
        for i in range(60):
            q = -amplitude * cos(k * q + phase)
            if i == 2:
                early = q
        h = lambda p: amplitude * sin(k * p + phase)
        self.assertAlmostEqual(1000 * (h(early) - h(q)), 2.604, places=3)
        # At equal vertical and horizontal amplitudes the Hessian bound
        # includes the graph-space amplification 1 / (1 - slope).
        bound_mm = lambda step: 1000 * 2 * step**2 * amplitude * k**2 / (8 * (1 - slope))
        self.assertGreater(bound_mm(0.10), 2)
        self.assertLess(bound_mm(0.05) + 1, 2)
        self.assertAlmostEqual(bound_mm(0.05), 0.753, places=3)

    def test_snapped_seam_is_order_and_origin_invariant(self):
        design = read_design(18)
        units = int(re.search(r"1/([0-9]+) m` integer grid", design)[1])
        width = 16 * units
        self.assertEqual(width, 2**16)
        # Signed intersections, both tie parities, near-maximum coordinates.
        for left, right, d0, d1 in product(
            (0, 1, 3, width - 1, width), (0, 1, 2, width), (1, 2, width**2), (1, 3, width**2)
        ):
            ref = round(Fraction(left * d1 + right * d0, d0 + d1))
            for offset in (-width, 0, width):
                for a, b, u, v in ((left, right, d0, d1), (right, left, d1, d0)):
                    num = (a + offset) * v + (b + offset) * u
                    den = u + v
                    quotient, rem = divmod(num, den)
                    rounded = quotient + (2 * rem > den or (2 * rem == den and quotient % 2))
                    self.assertEqual(rounded - offset, ref)
                    self.assertLess(abs(2 * num), 2**53)


if __name__ == "__main__":
    unittest.main()
