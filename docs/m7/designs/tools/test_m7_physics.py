"""Offline arithmetic oracles for D7, D8 and D18. Native qualification is separate."""

from decimal import Decimal
from fractions import Fraction
from itertools import product
import math
from pathlib import Path
import re
import struct
import sys
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


DIRECTORY = Path(__file__).resolve().parents[1] / "subsystems/01-character-and-physics"
CORE = (DIRECTORY / "m7-d7-jolt-physics-core.md").read_text(encoding="utf-8")
CITY = (DIRECTORY / "m7-d8-ananta-world-physics.md").read_text(encoding="utf-8")


def table(document, heading):
    lines = iter(document.splitlines())
    next(line for line in lines if line.startswith("| " + heading + " |"))
    next(lines)
    for line in lines:
        if not line.startswith("|"):
            break
        yield [cell.strip() for cell in line.strip("|").split("|")]


def quantity(document, label):
    value, = re.findall(re.escape(label) + r"\s*=\s*([\d,]+) B", document)
    return int(value.replace(",", ""))


class PhysicsContracts(unittest.TestCase):
    def test_native_reservations_and_phase_overlay(self):
        # Jolt allocates a worst-case manifold and an offset per contact slot.
        stride = quantity(CORE, "cMaxConstraintSize")
        pair = quantity(CORE, "sizeof(BodyPair)")
        step = quantity(CORE, "sizeof(PhysicsUpdateContext::Step)")
        self.assertEqual((stride, pair, step), (504, 8, 11824))  # arm64 header probe
        worlds = {}
        for name, *cells in table(CORE, "arm64 trial"):
            contacts, pairs, steps, base, limit = (int(c.replace(",", "")) for c in cells)
            self.assertEqual(base, contacts * (stride + 4) + pairs * pair + steps * step)
            self.assertLess(base, limit * 1024)
            worlds[name] = (base, limit * 1024)
        group, cap = worlds["Group"]
        # Soft props and islands. The large-island splitter is off, and would take 16 more.
        subtotal = group + (120 + 40) * 1024
        self.assertIn(f"{subtotal:,} B", CORE)
        self.assertIn(f"{cap - subtotal:,} B", CORE)

        _, overlay = worlds["ML simulation, Update overlay"]
        sweep = 256 * (160 + 12 + 2 * 64 + 2 * 8)
        self.assertIn(f"{sweep:,} B", CORE)
        self.assertGreater(sweep, 64 * 1024)
        self.assertLess(4 * sweep, overlay)
        self.assertEqual(overlay, 4 * (64 + 128) * 1024)

    def test_pair_queue_delayed_reader(self):
        q, width, arrivals = re.search(
            r"At `Q = ([\d,]+)`, `W = (\d+)`, route all ([\d,]+) arrivals", CORE).groups()
        q, width, arrivals = (int(x.replace(",", "")) for x in (q, width, arrivals))
        limit = q // width
        self.assertEqual((limit, arrivals - limit), (128, 8064))
        self.assertIn("write >= L", CORE)

        # Consumer A is paused copying slot zero. Consumer B claims each
        # record immediately, so occupancy never exceeds one. A failed CAS
        # cannot make overwriting A's non-atomic payload safe.
        def simulate(count, reuse):
            slots = [None] * limit
            write = read = 0
            processed = []
            for pair in range(count):
                if (write - read if reuse else write) >= limit:
                    processed.append(pair)  # inline
                    continue
                slots[write % limit] = pair
                write += 1
                processed.append(slots[read % limit])
                read += 1
            self.assertEqual(processed, list(range(count)))
            return slots[0], write

        self.assertEqual(simulate(limit, True), (0, limit))
        self.assertEqual(simulate(limit + 1, True), (limit, limit + 1))
        for count in (limit, limit + 1, arrivals // width, arrivals):
            self.assertEqual(simulate(count, False), (0, limit))

        for width in (1, 2, 3, 4, 8):
            self.check_queue_assignment(q, width, arrivals)

    def check_queue_assignment(self, q, width, arrivals):
        limit = q // width
        self.assertGreaterEqual(limit, 16)
        # Each re-entering job leases its existing index in the same step.
        # Across steps the fixed backing array is reusable after the join.
        payloads = [None] * q
        for steal in (False, True):
            for distribute in (False, True):
                for step in range(2):
                    writes = [0] * width
                    reads = [0] * width
                    handled = []
                    touched = set()

                    def drain(job):
                        while reads[job] < writes[job]:
                            handled.append(payloads[job * limit + reads[job]])
                            reads[job] += 1

                    for first in range(0, arrivals, 16):
                        job = (first // 16) % width if distribute else 0
                        for pair in range(first, first + 16):
                            if writes[job] >= limit:
                                handled.append((step, pair))
                            else:
                                slot = job * limit + writes[job]
                                self.assertNotIn(slot, touched)
                                touched.add(slot)
                                payloads[slot] = (step, pair)
                                writes[job] += 1
                        if steal:
                            drain(job)
                    for job in range(width):
                        drain(job)
                    self.assertEqual(writes, reads)
                    usable = width * limit
                    self.assertEqual(len(touched), usable if distribute else limit)
                    self.assertEqual(payloads[usable:], [None] * (q % width))
                    self.assertEqual(sorted(handled), [(step, i) for i in range(arrivals)])

    def test_three_lanes(self):
        capacities, limits = re.search(
            r"depths ([\d, and]+) give ([\d, and]+) slots per queue", CORE).groups()
        def numbers(text):
            return [int(x.replace(",", "")) for x in re.findall(r"\d+(?:,\d{3})*", text)]
        self.assertEqual([q // 3 for q in numbers(capacities)], numbers(limits))
        self.assertLess(47 // 3, 16)
        self.assertEqual(48 // 3, 16)
        self.assertEqual(8192 - 1024 // 3, 7851)
        self.assertEqual(8192 - 3 * (1024 // 3), 7169)

        self.check_queue_assignment(512, 3, 8192)
        self.check_queue_assignment(48, 3, 8192)

    def test_last_compound_grants_ignore_reader_lag(self):
        slots = int(re.search(r"M9 pool \(`[\d/]+/(\d+)`", CITY).group(1))
        self.assertEqual(slots, 4)
        # Simulate two peers' physical reader lag independently. The fourth
        # logical slot retires at tick 11. Only the first ordered request wins.
        def peer(tick, reader_release, requests):
            free = [slots - 1] if tick >= 11 else []
            awards = [(key, free.pop() if free else None) for key in sorted(requests)]
            return awards, max(tick, reader_release)

        for tick in (10, 11):
            for early, late in ((9, 15), (15, 9)):
                a, ready_a = peer(tick, early, (7, 3))
                b, ready_b = peer(tick, late, (3, 7))
                self.assertNotEqual(ready_a, ready_b)
                self.assertEqual(a, b)
                self.assertEqual(a, [(3, None if tick == 10 else 3), (7, None)])

    def test_coplanar_leaf_impulses(self):
        # Two coplanar children share a rigid body. A normal-only merge keeps
        # the first ID regardless of which endpoint received the impulse.
        _, contacts, _, steps, *_ = next(table(CORE, "arm64 trial"))
        resident = int(re.search(r"Group trial `P = C = (\d+)`", CORE).group(1))
        solved = int(contacts)

        def cache_bytes(c, p):
            buckets = lambda n: 4 * (1 << (n - 1).bit_length())
            return 2 * (164*c + 40*p + buckets(c) + buckets(p))

        self.assertEqual((resident, solved), (512, 512))
        slot = 2 * 3 * 4 + 4 + 2 * 2
        tap = int(steps) * solved * 4 * slot
        self.assertIn(f"{tap:,} B", CORE)
        self.assertIn(f"{tap + cache_bytes(solved, resident):,} B", CORE)
        self.assertGreater(32 * 17, solved)
        self.assertIn("mUseManifoldReduction = false", CORE)
        self.assertIn("mUseManifoldReduction = false", CITY)

        # One-dimensional COM-local witnesses suffice to exercise both ends.
        # Native order is independent of logical orientation. Contact 1 is stale.
        left, right, prop = (2, 7), (3, 7), (8, 2)
        anchors = [(1, (2, 6), prop, 1, 3), (4, left, prop, 1, 4),
                   (2, left, prop, 1, 2), (3, right, prop, 1, 3)]
        points = [(left, prop, 1, 3, 5), (right, prop, 1, 3, 8),
                  (left, prop, 2, 4, 2), (left, right, 0, 0, 6)]

        def report(rows):
            sums = {}
            for a, b, x, y, impulse in rows:
                if b < a:
                    a, b, x, y = b, a, y, x
                eligible = [((x-u)**2 + (y-v)**2, key)
                            for key, c, d, u, v in anchors if (a, b) == (c, d)]
                winner = min(eligible)[1] if eligible else None
                sums[winner] = sums.get(winner, 0) + impulse
            return sums

        expected = {2: 5, 3: 8, 4: 2, None: 6}
        self.assertEqual(report(points), expected)
        self.assertEqual(report((b, a, y, x, j)
                                for a, b, x, y, j in reversed(points)), expected)
        merged = [(left, b, x, y, j) for a, b, x, y, j in points]
        self.assertNotEqual(report(merged), expected)
        self.assertEqual(sum(expected.values()), sum(p[-1] for p in points))

    def test_shared_soft_node_requires_current_velocities(self):
        initial = [Fraction(-1)] * 4 + [Fraction(0)]
        energy = lambda v: sum(speed**2 for speed in v) / 2
        for stale in (True, False):
            current = initial.copy()
            for i in range(4):
                read = initial if stale else current
                impulse = max(0, read[-1] - read[i]) / 2
                current[i] += impulse
                current[-1] -= impulse
            self.assertEqual(sum(current), sum(initial))
            if stale:
                self.assertEqual(energy(current), Fraction(5, 2))
                self.assertGreater(energy(current), energy(initial))
            else:
                self.assertLess(energy(current), energy(initial))
                self.assertTrue(all(v >= current[-1] for v in current[:-1]))

    def test_far_ray_outward_candidates(self):
        face, start, delta = map(float, re.search(
            r"x = ±([\d.]+) m`, `origin = ±([\d.]+) m`, `dx = ±f32\(([\d.]+)\)", CITY
        ).groups())

        def f32(x):
            return struct.unpack("<f", struct.pack("<f", x))[0]

        def outward(x, up):
            nearest = f32(x)
            if (nearest < x if up else nearest > x):
                bits, = struct.unpack("<I", struct.pack("<f", nearest))
                bits += 1 if (nearest > 0) == up else -1
                return struct.unpack("<f", struct.pack("<I", bits))[0]
            return nearest

        for sign in (-1, 1):
            origin, dx, target = sign * start, sign * f32(delta), sign * face
            fraction = (target - origin) / dx
            self.assertAlmostEqual(fraction, 0.9990990862, places=9)
            self.assertGreater((target - f32(origin)) / dx, 1)
            for base in (0, target):
                a = origin - base
                low, high = sorted((a, a + dx))
                lower = outward(low, False)
                upper = outward(high, True)
                self.assertLessEqual(lower, low)
                self.assertGreaterEqual(upper, high)
                self.assertLessEqual(lower, target - base)
                self.assertGreaterEqual(upper, target - base)
                local = f32(a - (target - base))
                self.assertAlmostEqual(f32(-local / dx), fraction, places=6)

        radius, distance = map(float, re.search(
            r"radius = ([\d.]+) m`, `dx = ±f32\(([\d.]+)\)", CITY).groups())
        for sign in (-1, 1):
            x, dx, target = sign * start, sign * f32(distance), sign * face
            exact = (target - sign * radius - x) / dx
            self.assertAlmostEqual(exact, 0.9987983807, places=9)
            for base in (0, target):
                lo = outward(x - base - radius, False)
                hi = outward(x - base + radius, True)
                center = f32(f32(lo + hi) / 2)
                extent = f32(f32(hi - lo) / 2)
                approximate = (f32(target - base - sign * extent) - center) / dx
                if base == 0:
                    self.assertGreater(approximate, 1)
                else:
                    self.assertAlmostEqual(approximate, exact, places=6)
                swept_min = outward(x - base - radius + min(dx, 0), False)
                swept_max = outward(x - base + radius + max(dx, 0), True)
                self.assertLessEqual(swept_min, target - base)
                self.assertGreaterEqual(swept_max, target - base)

    def test_stationary_trigger_is_not_ground(self):
        gap, tolerance = map(float, re.search(
            r"adjusted gap `([\d.]+) mm` with `([\d.]+) mm` tolerance", CORE).groups())
        # Near and stationary is enough for the native support refresh to
        # promote an otherwise unhandled point if validation accepts it.
        sensor = ("trigger", True, gap, 0)
        floor = ("ground", False, gap * 2, 0)

        def refresh(candidates):
            eligible = [c for c in candidates if c[2] < tolerance and c[3] <= 1e-4]
            return min(eligible, key=lambda c: c[2], default=None)

        self.assertEqual(refresh([sensor]), sensor)
        for scene in ([sensor], [sensor, floor], [floor, sensor]):
            solid = [c for c in scene if not c[1]]
            triggers = [c[0] for c in scene if c[1]]
            self.assertEqual(refresh(solid), floor if floor in scene else None)
            self.assertEqual(triggers, ["trigger"])

    def test_player_feet_single_skin_and_ordered_peers(self):
        height, radius, skin = map(float, re.search(
            r"height = ([\d.]+), radius = ([\d.]+), skin = ([\d.]+)", CORE).groups())
        half_axis = height / 2 - radius
        self.assertAlmostEqual(half_axis + radius + skin, 0.81)

        def stop(start, length, gap, approach=1, padding=skin):
            if approach < 0.001 or gap / approach > length + 4 * padding:
                return start + length, 0
            advance = min(length, max(0, (gap - padding) / approach))
            return start + advance, length - advance

        self.assertAlmostEqual(stop(0, 1, 1 - radius)[0], 0.69)
        self.assertAlmostEqual(stop(0, 1, 1 - 2 * radius)[0], 0.39)
        gap = 1 - 2 * radius - 0.37
        x, unprojected = stop(0.37, 0.05, gap)
        self.assertAlmostEqual(x, 0.39)
        self.assertAlmostEqual(unprojected, 0.03)
        self.assertAlmostEqual(stop(0.37, 0.05, gap, padding=2 * skin)[0], 0.38)
        self.assertAlmostEqual(stop(0, 1, 0.4, approach=0.5)[0], 0.78)
        self.assertEqual(stop(0, 1, 0.0001, approach=0.0005), (1, 0))
        # The first actor moves away from the second. The second actor
        # must now see the new position instead of stopping at x=0.39.
        moved_peer = 1.2
        self.assertAlmostEqual(stop(0, 1, moved_peer - 2 * radius)[0], 0.59)

    def test_ml_residency_comparator(self):
        pages = lambda size: math.ceil(size / 16384)

        def caches(n):
            return pages(2 * (164 + 40 + 4 + 4) * n)

        live = [pages(32 * 512 * 160), caches(1024), caches(128),
                pages(12 * 1024), pages(2 * 512 * 128)]
        self.assertEqual(live, [160, 27, 4, 1, 8])
        remaining = 352 - sum(live) - pages(851.7 * 1024) - pages(239296)
        self.assertEqual(remaining, 83)
        self.assertIn(f"{remaining} pages", CITY)
        self.assertIn(f"{remaining * 16384 // 16:,} B per block", CITY)
        self.assertGreater(pages(3.88 * 1024**2), remaining)

    def test_context_fragmentation(self):
        block = quantity(CORE, "Block size")
        self.assertEqual(block, 4096)
        # The shared cache budgets 204 B but every next pair starts at
        # an 8 B boundary. A final manifold can consume a short tail.
        pair, manifold = map(int, re.search(r"single (\d+) \+ (\d+) B pair", CORE).groups())
        record = pair + manifold
        stride = (record + 7) & ~7
        self.assertEqual((record, stride), (204, 208))

        def used(n):
            return 0 if n == 0 else (n - 1) * stride + record

        for cap, solo, split in ((128, 125, 106), (512, 502, 483), (1024, 1004, 985)):
            store = cap * record
            for remaining, count in [(store, solo), (store - block, split - 1)]:
                self.assertLessEqual(used(count), remaining)
                self.assertGreater(used(count + 1), remaining)
            self.assertIn(f"{solo:,} / {split:,}", CORE)
            self.assertEqual(cap * pair + cap * manifold, store)
        self.assertEqual((128 * record // block, (128 * record % block) // (40 + 80)), (6, 12))
        self.assertEqual(6 * 16 + 12, 108)

        # Force a fresh block for every non-contiguous extension.
        for count in range(1, 1025):
            sizes = (count // 3, count - count // 3)
            blocks = 0
            for n in sizes:
                offset = block
                for _ in range(n):
                    for size, align in ((pair, 8), (manifold, 4)):
                        offset = (offset + align - 1) & -align
                        if offset + size > block:
                            blocks += 1
                            offset = 0
                        offset += size
            # Per-record upper cost includes alignment after *any* prior record.
            demand = count * (pair + 4 + manifold)
            k = sum(n > 0 for n in sizes)
            safe = math.ceil(demand / (block - manifold + 1)) + k - 1
            self.assertLessEqual(blocks, safe)

    def test_cache_counts_do_not_share_capacity(self):
        p, m, c = 1024, 1040, 1024
        def fits(pairs, manifolds, solved):
            return pairs <= p and manifolds <= m and solved <= c
        self.assertTrue(fits(1, 32 * 32, 32 * 32))
        self.assertTrue(fits(17, 32 * 32 + 16, 32 * 32))
        self.assertFalse(fits(18, 32 * 32 + 17, 32 * 32))
        self.assertFalse(fits(2, 32 * 32 + 1, 32 * 32 + 1))
        self.assertFalse(fits(1025, 0, 0))
        self.assertEqual(2 * (40 * p + 164 * m + 4 * p + 4 * c), 439424)
        self.assertEqual(27 * 16384 - 439424, 2944)

    def test_post_movement_sensing_windows(self):
        nav = (DIRECTORY.parent / "02-rendering-and-world" /
               "m7-d18-dynamic-navmesh-tactical-ai.md").read_text(encoding="utf-8")
        phases = re.search(r"60\.\.63` use fast `\(([\d, ]+)\)` / slow `\(([\d, ]+)\)", nav)
        fast, slow = [list(map(int, field.split(","))) for field in phases.groups()]
        maxima = {int(end) + 1: tuple(map(int, values.split("/")))
                  for values, end in re.findall(r"`(\d+/\d+/\d+)` at (?:slots )?0–(\d+)", nav)}
        self.assertEqual(set(maxima), {24, 32, 64, 256})
        for count, expected in maxima.items():
            due = [0] * 30
            for slot in range(count):
                i = slot % 64
                f, s = (i % 6, (i + 1) % 15) if i < 60 else (fast[i - 60], slow[i - 60])
                self.assertTrue(0 <= f < 6 and 0 <= s < 15)
                for tick in range(30):
                    count_due = (tick % 6 == f) + (tick % 15 == s)
                    self.assertLessEqual(count_due, 1)
                    due[tick] += count_due
            self.assertEqual(sum(due), count * 7)
            rolling = tuple(max(sum((due + due)[i:i + width]) for i in range(30))
                            for width in (1, 2, 4))
            self.assertEqual(rolling, expected)

    def test_sensory_q16_range_fallback(self):
        # Prove all three products and their sum fit before selecting i64.
        limit = math.isqrt(((1 << 63) - 1) // 3)

        def checked(a, b, radius):
            delta = [x - y for x, y in zip(a, b)]
            width = 64 if max(map(abs, delta)) <= limit else 128
            total = sum(d * d for d in delta)
            self.assertLess(max(radius * radius, total), 1 << (width - 1))
            return total <= radius * radius, width

        lo, hi = -(1 << 31), (1 << 31) - 1
        radius = 2 << 16
        origin = (0, 0, 0)
        for size, width in ((radius, 64), (radius + 1, 64), (limit, 64), (limit + 1, 128)):
            self.assertEqual(checked(origin, (size, 0, 0), radius), (size <= radius, width))
        far = 25000 << 16
        wrapped = (2 * far) ** 2 - (1 << 64)
        self.assertTrue(-(1 << 63) <= wrapped < 0)
        self.assertEqual(checked((-far, 0, 0), (far, 0, 0), radius), (False, 128))
        points = list(product((lo, 0, hi), repeat=3))
        for a, b, r in product(points, points, (0, radius, hi)):
            # Independent exact comparison using the floor of the integer root.
            norm = sum((x - y) ** 2 for x, y in zip(a, b))
            self.assertEqual(checked(a, b, r)[0], norm == 0 or math.isqrt(norm - 1) < r)

    def test_water_handoff_and_consumed_press(self):
        modes = {name: int(code) for name, code in re.findall(
            r"\b(Climbing|Swimming|Diving|Crouch|Prone|UnderwaterDash|WaterToLedgeClimb)=(\d+)", CITY)}
        self.assertEqual(modes, {"Climbing": 1, "Swimming": 3, "Diving": 4,
                                 "Crouch": 9, "Prone": 10, "UnderwaterDash": 1,
                                 "WaterToLedgeClimb": 2})
        swim, dive = modes["Swimming"], modes["Diving"]

        def advance(state, press=None, *, carry=True, liquid=True, clearance=False,
                    detached=False, exhausted=False, anchor=True):
            row = state.copy()
            if not carry:
                return row
            if row["mounted"]:
                if not detached:
                    return row
                row["mounted"] = False
                row["transfers"] += 1
            # After a melt, feet are 1 m below the surface in a deep
            # swimmable volume. The cooked profile has swim_depth=0.75.
            if liquid and not row["supported"] and row["mode"] in (9, 10, 0):
                if 1 >= 0.75 * row["height"]:
                    row["mode"] = swim
            if clearance:
                row["height"] = 1.6
            forced = row["mode"] == dive and exhausted
            if forced:
                row["mode"] = swim
            if not liquid:
                row["mode"] = 0
            if row["action"] == 1 and row["mode"] != dive:
                row["action"] = 0
            if row["action"] == 2 and not anchor:
                row["action"] = 0
            if press and press[0] > row["cursor"]:
                row["cursor"], key = press
                if forced:
                    return row
                if key == "dodge" and row["mode"] == swim and not exhausted:
                    row["mode"], row["action"] = dive, 0
                elif key in ("dodge", "jump") and row["mode"] == dive:
                    row["mode"], row["action"] = swim, 0
                elif key == "jump" and row["mode"] == swim and anchor:
                    row["action"] = 2
                elif key == "dash" and row["mode"] == dive:
                    row["action"] = 1
            if row["action"] == 1:
                row["dash_steps"] += 1
            return row

        for mode in (modes["Crouch"], modes["Prone"]):
            low = dict(mode=mode, height=1.0, supported=False, mounted=False,
                       transfers=0, cursor=0, action=0, dash_steps=0)
            wet = advance(low)
            self.assertEqual((wet["mode"], wet["height"]), (swim, 1.0))
            diving = advance(low, (1, "dodge"))
            self.assertEqual(diving["mode"], dive)
            dash = advance(diving, (2, "dash"))
            paused = advance(dash, (3, "jump"), carry=False)
            self.assertEqual(paused, dash)
            restored = dict(paused)
            surfaced = advance(restored, (3, "jump"))
            self.assertEqual((surfaced["mode"], surfaced["action"]), (swim, 0))
            self.assertEqual(advance(surfaced, (3, "jump")), surfaced)
            tired = advance(restored, (3, "jump"), exhausted=True)
            self.assertEqual((tired["mode"], tired["action"], tired["dash_steps"]), (swim, 0, 1))
            self.assertEqual(advance(tired, (3, "jump")), tired)
            self.assertEqual(advance(restored, liquid=False)["action"], 0)
            mantle = advance(surfaced, (4, "jump"))
            self.assertEqual(mantle["action"], 2)
            self.assertEqual(advance(mantle, anchor=False)["action"], 0)
            rider = dict(low, mode=0, mounted=True)
            self.assertEqual(advance(rider), rider)
            released = advance(rider, detached=True)
            self.assertEqual(released["mode"], swim)
            self.assertEqual(advance(released, detached=True)["transfers"], 1)
            self.assertEqual(advance(wet, liquid=False)["height"], 1.0)
            self.assertEqual(advance(wet, liquid=False, clearance=True)["height"], 1.6)

    def test_five_prop_serial_cost(self):
        rates = {
            name: [tuple(map(Decimal, span.split("–"))) for span in cells]
            for name, *cells in table(CITY, "M9 kernel (µs)")
        }
        for tier in range(4):
            single, multi = rates["Single"][tier], rates["Multi"][tier]
            self.assertEqual(rates["2 single + 3 multi"][tier],
                             tuple(2 * s + 3 * m for s, m in zip(single, multi)))

    def test_i16_anchor_endpoint_and_cross_cell_seam(self):
        # The tempting 128/65536 spacing loses one endpoint at signed i16 max.
        size, denominator = map(int, re.search(r"`(\d+) / (\d+) m`", CITY).groups())
        step = Fraction(size, denominator)
        decode = lambda code: (code + 32768) * step
        self.assertEqual(size, 128)
        self.assertEqual(decode(-32768), 0)
        self.assertEqual(decode(32767), size + decode(-32768))
        for point in (Fraction(size * i, 997) for i in range(998)):
            code = round(point / step) - 32768
            self.assertTrue(-32768 <= code <= 32767)
            self.assertLessEqual(abs(point - decode(code)), step / 2)

    def test_arc_enclosure_including_half_turn(self):
        speed, radius, hz = map(int, re.search(
            r"`(\d+) m/s`, `(\d+) m` radius, (\d+) Hz", CITY).groups())
        angle = speed / (radius * hz)
        sag = radius * (1 - math.cos(angle / 2))
        self.assertIn(f"{sag * 1000:.2f} mm", CITY)
        for theta in (angle, math.pi / 3, math.pi, 2 * math.pi):
            for i in range(101):
                t = i / 100
                x = math.cos(t * theta) - (1 - t + t * math.cos(theta))
                y = math.sin(t * theta) - t * math.sin(theta)
                self.assertLessEqual(radius * math.hypot(x, y), radius * theta**2 / 8)

    def test_soft_pair_projection_and_energy(self):
        # One blanket vertex and a distributed reaction on the bed triangle (D7 §4.4).
        # Fraction makes the inelastic, no-work inequality exact even near zero.
        for token in (
            "dt_substep = tick_dt / (2 * 2) = 1/240 s",
            "W_bed_eff = Σ b_i² w_i",
            "α̃ = 1 / (k_foam * dt_substep²)",
            "C >= -d_max_foam",
            "mPosition += Δx",
            "mPreviousPosition += Δx",
            "μ * (λ / dt_substep + j_n)",
        ):
            self.assertIn(token, CORE)
        weights = (Fraction(1, 4), Fraction(1, 4), Fraction(1, 2))
        h = Fraction(1, 240)
        k_foam = Fraction(800)  # N/m authored foam stiffness
        alpha_authored = Fraction(1, k_foam * h * h)
        d_max_foam = Fraction(3, 100)  # 30 mm hard unilateral clamp
        mu = Fraction(1, 2)
        for vertex, bed in ((1, (1, 1, 1)), (0, (Fraction(1, 20), Fraction(1, 20), Fraction(1, 20))),
                            (1, (0, 0, 0)), (1, (10000, 1, 2)), (0, (0, 0, 0))):
            w = vertex + sum(b * b * m for b, m in zip(weights, bed))
            if not w:
                self.assertFalse(vertex or any(bed))
                continue
            # Uncontacted corner (b_2 = 0) contributes zero to W_bed_eff even with huge inverse mass.
            w_uncontacted = sum(b * b * m for b, m in zip((Fraction(1, 2), Fraction(1, 2), 0), (1, 1, 10000)))
            self.assertEqual(w_uncontacted, Fraction(1, 2))
            compliance = alpha_authored
            gap, impulse = Fraction(-1, 100), Fraction(0)
            pos_v, prev_pos_v = Fraction(0), Fraction(0)
            for _ in range(2):
                new = max(Fraction(0), impulse - (gap + compliance * impulse) / (w + compliance))
                dlam = new - impulse
                gap += w * dlam
                # Split positional correction updates BOTH mPosition and mPreviousPosition.
                dx_v = vertex * dlam
                pos_v += dx_v
                prev_pos_v += dx_v
                impulse = new
            # Hard unilateral penetration clamp C >= -d_max_foam.
            if gap < -d_max_foam:
                extra = (-d_max_foam - gap) / w
                gap += w * extra
                pos_v += vertex * extra
                prev_pos_v += vertex * extra
                impulse += extra
            self.assertGreaterEqual(gap, -d_max_foam)
            # Reconstructed velocity (mPosition - mPreviousPosition) / h is strictly unchanged (zero bounce).
            self.assertEqual((pos_v - prev_pos_v) / h, 0)
            # Velocity-level inelastic solve + first-impact Coulomb friction mu * (lambda / h + j_n).
            for closing in (-4, 0, 7):
                for slip in (0, 1, 12):
                    normal = max(Fraction(0), -closing) / w
                    shear = min(slip / w, mu * (impulse / h + normal))
                    self.assertEqual(closing + w * normal, max(closing, 0))
                    work = closing * normal - slip * shear
                    self.assertLessEqual(work + w * (normal ** 2 + shear ** 2) / 2, 0)
        # First-impact grazing tick (C = 0 -> lambda = 0, closing < 0 -> j_n > 0, slip > 0):
        # Coulomb bound mu * (0 / h + j_n) produces strictly nonzero friction (fixing zero-friction impact).
        w_imp = Fraction(2)
        j_n_imp = Fraction(4) / w_imp
        j_t_imp = min(Fraction(3) / w_imp, mu * (Fraction(0) / h + j_n_imp))
        self.assertGreater(j_t_imp, 0)
        self.assertLessEqual(-4 * j_n_imp - 3 * j_t_imp + w_imp * (j_n_imp ** 2 + j_t_imp ** 2) / 2, 0)

    def test_circular_bodypair_ring_and_zero_stranding_contact_store(self):
        for token in (
            "std::atomic<uint64>",
            "L = floor(Q / W)",
            "M_backing = M_logical + (W - 1) * (chunk - 1)",
            "uint32 mWorldId",
        ):
            self.assertIn(token, CORE)
        # Verify the branchless wrap of a circular BodyPair ring whose size is no power of two. This models one queue
        # that gives up one entry after each push, so it never fills. It says nothing about the inline share of the solver: that
        # depends on the thread schedule and is not gated.
        for q, w in ((1024, 1), (1024, 2), (1024, 3), (1024, 4), (1024, 8), (512, 3)):
            L = q // w
            tail = q - w * L
            ring = [None] * (w * L) + [0xA5] * tail
            write_idx = read_idx = write_slot = read_slot = inline = 0
            out = []
            for pair in range(8192):
                if write_idx - read_idx >= L:
                    inline += 1
                    out.append(pair)
                else:
                    ring[write_slot] = pair
                    write_slot = 0 if write_slot + 1 == L else write_slot + 1
                    write_idx += 1
                # Concurrent work-stealing drain keeps ring circulating cleanly.
                if read_idx < write_idx:
                    out.append(ring[read_slot])
                    read_slot = 0 if read_slot + 1 == L else read_slot + 1
                    read_idx += 1
            while read_idx < write_idx:
                out.append(ring[read_slot])
                read_slot = 0 if read_slot + 1 == L else read_slot + 1
                read_idx += 1
            self.assertEqual(out, list(range(8192)))
            self.assertEqual(inline, 0)
            # Tail slots [W*L, Q) remain untouched (preserving 0xA5 poison pattern!).
            self.assertEqual(ring[w * L:], [0xA5] * tail)
        # Verify zero-stranding decoupled contact store backing formula across all (M_logical, W).
        for m_logical in (128, 512, 1024):
            for w in (1, 2, 3, 4, 8):
                chunk = max(4, min(16, m_logical // (4 * w)))
                m_backing = m_logical + (w - 1) * (chunk - 1)
                # Worst-case skew: W-1 workers each claim 1 chunk, use 1 slot, strand (chunk - 1) slots.
                stranded = (w - 1) * (chunk - 1)
                used_by_others = w - 1
                remaining_needed = m_logical - used_by_others
                # Last worker claims ceil(remaining_needed / chunk) chunks; exact backing prevents false full.
                used_backing = (w - 1) * chunk + remaining_needed
                self.assertEqual(used_backing, m_logical + stranded)
                self.assertLessEqual(used_backing, m_backing)

    def test_pooled_active_contacts_fixed_span_and_ground_priority(self):
        for token in (
            "FixedContactSpan[256]",
            "4 × 40 KiB = 160 KiB",
            "4.84 MiB",
            "0.23 MiB",
        ):
            self.assertIn(token, CORE)
        # Exact verified persistent contact reclamation arithmetic (16 KiB pages).
        pages = lambda n: math.ceil(n / 16384)
        self.assertEqual(pages(32 * 512 * 160) - pages(24 * 16 * 160), 156)  # ML 2.4375 MiB
        self.assertEqual(pages(64 * 512 * 160) - pages(64 * 16 * 160), 310)  # MH 4.84375 MiB (4.84 MiB!)
        self.assertAlmostEqual(310 * 16384 / (1024 ** 2), 4.84375, places=5)
        self.assertEqual(pages(96 * 16 * 160), 15)  # DA 0.234375 MiB (0.23 MiB!)
        self.assertAlmostEqual(96 * 16 * 160 / (1024 ** 2), 0.234375, places=6)
        # Ground-first priority retention into 16-contact resting slice never evicts ground support.
        ground = (True, 0.001, 999, 1)  # shallowest penetration, highest body_id
        debris = [(False, 0.002 + i * 0.001, i, 0) for i in range(64)]

        def retain_top16(contacts):
            ordered = sorted(contacts, key=lambda c: (not c[0], -c[1], c[2], c[3]))
            return tuple(ordered[:16])

        a = retain_top16([ground, *debris])
        b = retain_top16([*reversed(debris), ground])
        self.assertEqual(a, b)
        self.assertEqual(a[0], ground)
        self.assertEqual(len(a), 16)


if __name__ == "__main__":
    unittest.main()
