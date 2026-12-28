"""D18/D26 reference fixtures for opening changes, cut admission and walkable additions."""
from dataclasses import dataclass
from itertools import product
import json
from pathlib import Path
import unittest


MOVE, OPTICAL, SOUND, WEATHER, SCENT, FIELD = (1 << bit for bit in range(6))
SMOKE = OPTICAL | FIELD
WALL = MOVE | SMOKE


def u64(n):
    return type(n) is int and 0 <= n < 1 << 64


@dataclass(frozen=True)
class Effect:
    mask: int = 0
    # Sample keys include the persistent realm. Absent samples are outside this effect.
    samples: tuple = ()

    def __post_init__(self):
        if type(self.mask) is not int or not 0 <= self.mask < 64 or (self.samples and not self.mask & FIELD):
            raise ValueError("field mask")
        if type(self.samples) is not tuple or any(
                type(row) is not tuple or len(row) != 2 or type(row[0]) is not tuple or len(row[0]) != 2
                or any(type(v) is not int for v in (*row[0], row[1])) for row in self.samples):
            raise ValueError("invalid cell")
        if len(dict(self.samples)) != len(self.samples):
            raise ValueError("duplicate cell")


def opening(current, pending, revisions, *, carry=True):
    """One folded source. A removal is an explicit empty effect."""
    if type(carry) is not bool or len(revisions) != 6 or not all(map(u64, revisions)):
        raise ValueError("revision vector")
    if pending is None or not carry:
        return current, pending, revisions, set()
    mask = current.mask | pending.mask
    dirty = set(dict(current.samples)) | set(dict(pending.samples))
    after = tuple(rev + ((mask >> i) & 1) for i, rev in enumerate(revisions))
    if max(after) >= 2**64:
        raise OverflowError("revision exhausted")
    return pending, None, after, dirty


def clear_corridor(effect, corridor):
    return sum(max(0, value) for cell, value in effect.samples if cell in corridor) < 128


class OpeningTests(unittest.TestCase):
    def test_each_cell_once_and_no_partial_revision_advance(self):
        cell = ((1, 1), 64)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            Effect(SMOKE, (cell, cell))
        cloud = Effect(SMOKE, (cell,))
        with self.assertRaisesRegex(ValueError, "revision"):
            opening(Effect(), cloud, (0,) * 5)
        revisions = (0,) * 5 + (2**64 - 1,)
        held = opening(Effect(), cloud, revisions, carry=False)
        self.assertEqual(held[:3], (Effect(), cloud, revisions))
        with self.assertRaises(OverflowError):
            opening(*held[:3])
        unused = (2**64 - 1,) + (0,) * 5
        self.assertEqual(opening(Effect(), cloud, unused)[2], (unused[0], 1, 0, 0, 0, 1))

    def test_stationary_sight_and_fold_timing(self):
        corridor = {(7, 1), (7, 2)}
        cloud = Effect(SMOKE, (((7, 1), 64), ((7, 2), 64)))
        current, pending, revisions, _ = opening(Effect(), cloud, (0,) * 6, carry=False)
        self.assertTrue(clear_corridor(current, corridor))
        self.assertEqual((pending, revisions), (cloud, (0,) * 6))
        cached = True
        for new, expected, vector in (
            (pending, False, (0, 1, 0, 0, 0, 1)),
            (None, False, (0, 1, 0, 0, 0, 1)),  # no dirty bits, cloud still present
            (Effect(SMOKE, (((8, 1), 127),)), True, (0, 2, 0, 0, 0, 2)),
            (Effect(), True, (0, 3, 0, 0, 0, 3)),
        ):
            current, pending, revisions, dirty = opening(current, new, revisions)
            if dirty & corridor:
                cached = clear_corridor(current, corridor)
            self.assertEqual((pending, revisions, cached), (None, vector, expected))
            self.assertEqual(cached, clear_corridor(current, corridor))
        self.assertEqual(dirty, {(8, 1)})

    def test_wall_replacement_preserves_withdrawals(self):
        self.assertEqual((SMOKE, WALL), (0x22, 0x23))
        for toggles in product((0, 1), repeat=3):
            extra = sum(flag * bit for flag, bit in zip(toggles, (SOUND, WEATHER, SCENT)))
            wall = Effect(WALL | extra, (((1, 3), 1),))
            scent = Effect(FIELD | SCENT, (((1, 5), 1),))
            _, _, first, _ = opening(Effect(), wall, (0,) * 6)
            _, _, second, dirty = opening(wall, scent, first)
            self.assertEqual(first, (1, 1, *toggles, 1))
            self.assertEqual(second, (2, 2, 2 * toggles[0], 2 * toggles[1], 1 + toggles[2], 2))
            self.assertEqual(dirty, {(1, 3), (1, 5)})


def reserve(costs, free, calendar, generation, deadline, start=0, *, slots=32):
    """Single layer. Calendar entries count builds already owed at each gameplay step."""
    if (type(slots) is not int or slots not in (16, 32)
            or not costs or not len(costs) <= len(free) <= slots
            or any(type(n) is not int or not 0 <= n < slots for n in free)
            or len(set(free)) != len(free)
            or not all(map(u64, (start, deadline, generation))) or start > deadline
            or any(type(k) is not tuple or len(k) != 2 or any(type(i) is not int for i in k) for k in costs)
            or not all(map(u64, calendar))
            or any(type(n) is not int or not 0 <= n <= 2 for n in calendar.values())
            or any(type(n) is not int or not 0 <= n <= 2048 for n in costs.values())):
        raise ValueError("unfunded cut")
    # A distant deadline does not require a date buffer for the entire horizon.
    dates = []
    for tick in range(start, deadline + 1):
        count = min(2 - calendar.get(tick, 0), len(costs) - len(dates))
        dates.extend([tick] * count)
        if len(dates) == len(costs):
            break
    else:
        raise ValueError("unfunded cut")
    jobs = [[x, z, costs[x, z], slot, due]
            for (x, z), slot, due in zip(sorted(costs), sorted(free), dates)]
    return dict(generation=generation, deadline=deadline, jobs=jobs,
                staged=[], blocked=True, spent=0)


def stage(group, tick, generation, reverse=False, *, run=1, worker_run=1):
    if (not all(map(u64, (run, worker_run, tick, generation, group["generation"])))
            or worker_run != run or generation != group["generation"]):
        raise ValueError("stale")
    due = [job for job in group["jobs"] if job[-1] == tick]
    done = len(group["staged"])
    if not due or group["jobs"][done:done + len(due)] != due:
        raise ValueError("out of order")
    # The one-layer fixture encodes a private tile result by slot, source and position.
    order = reversed(due) if reverse else due
    outputs = [[slot, generation, x, z] for x, z, _, slot, _ in order]
    group["staged"].extend(sorted(outputs))
    group["spent"] += sum(job[2] for job in due)
    group["blocked"] = len(group["staged"]) != len(group["jobs"])


class CutTests(unittest.TestCase):
    costs = {(x, z): 2048 for x, z in product(range(15 // 16, 17 // 16 + 1), repeat=2)}

    def test_profile_slots_clock_aliases_and_stale_callbacks(self):
        for slots in (16, 32):
            top = slots - 1
            group = reserve({(0, 0): 1}, [top], {}, 1, 1, start=1, slots=slots)
            for alias in (True, 1.0, -1, slots, 1 << 64):
                with self.assertRaises(ValueError):
                    reserve({(0, 0): 1}, [alias], {}, 1, 1, slots=slots)
            for alias in (True, 1.0, -1, 1 << 64):
                with self.assertRaises(ValueError):
                    reserve({(0, 0): 1}, [0], {alias: 1}, 1, 1)
                for tick, generation, worker in ((alias, 1, 1), (1, alias, 1), (1, 1, alias)):
                    with self.assertRaises(ValueError):
                        stage(group, tick, generation, worker_run=worker)
                    self.assertTrue(group["blocked"])
                    self.assertEqual(group["spent"], 0)
            stage(group, 1, 1)
            self.assertFalse(group["blocked"])

    def test_bounded_dates_no_duplicate_leases_or_negative_work(self):
        group = reserve(self.costs, range(4), {0: 1, 1: 2}, 71, 2**64 - 1)
        self.assertEqual([job[-1] for job in group["jobs"]], [0, 2, 2, 3])
        for costs, free, cal in ((self.costs, [1, 2, 3, 1], {}),
                                 (self.costs, range(4), {0: -1}),
                                 (self.costs, range(4), {1: 3}),
                                 ({(0, 0): -1}, [1], {})):
            with self.assertRaisesRegex(ValueError, "unfunded"):
                reserve(costs, free, cal, 71, 3)

    def test_corner_replay(self):
        self.assertEqual(len(self.costs), 4)
        for slots, kib in ((32, 2), (16, 3)):
            group = reserve(self.costs, range(slots - 4, slots), {}, 71, 1, slots=slots)
            self.assertTrue(group["blocked"])
            stage(group, 0, 71)
            self.assertTrue(group["blocked"])
            self.assertEqual((len(group["staged"]), group["spent"]), (2, 4096))
            self.assertLessEqual(len(group["staged"]) * kib, 6)
            restored = json.loads(json.dumps(group))
            with self.assertRaisesRegex(ValueError, "stale"):
                stage(restored, 1, 71, run=2, worker_run=1)
            with self.assertRaisesRegex(ValueError, "out of order"):
                stage(restored, 0, 71, run=2, worker_run=2)
            self.assertEqual(restored, group)
            stage(group, 1, 71)
            stage(restored, 1, 71, reverse=True, run=2, worker_run=2)
            self.assertEqual(restored, group)
            self.assertFalse(restored["blocked"])
            self.assertEqual((len(restored["staged"]), restored["spent"]), (4, 8192))

    def test_refuse_overflow_and_rebook_after_edit(self):
        costs = dict(self.costs)
        costs[0, 0] += 1
        for work, free, calendar in ((costs, 4, {}), (self.costs, 3, {}),
                                     (self.costs, 4, {1: 1})):
            with self.assertRaisesRegex(ValueError, "unfunded"):
                reserve(work, range(free), calendar, 71, 1)
        old = reserve(self.costs, range(4), {}, 71, 3)
        stage(old, 0, 71)
        union = {**self.costs, (1, 2): 73}
        new = reserve(union, range(4, 9), {}, 72, old["deadline"], start=1)
        with self.assertRaisesRegex(ValueError, "stale"):
            stage(new, 1, 71)
        for tick in (1, 2, 3):
            stage(new, tick, 72)
            self.assertEqual(new["blocked"], tick < 3)
        self.assertEqual(new["spent"], 8192 + 73)
        self.assertEqual([row[0] for row in new["staged"]], list(range(4, 9)))


PITCH = 2048  # half a metre on the signed 1/4096 m grid


def slab(width, height):
    for x, z in product(range(-width, 0), range(width)):
        a, b = x * PITCH, z * PITCH
        p, r = (a, height, b), (a + PITCH, height, b + PITCH)
        yield (x, z), (p, (a, height, b + PITCH), r), (p, r, (a + PITCH, height, b))


def rectangle(faces, width, height, revision):
    """Exact single-owner, single-policy square certificate, checked in collision order."""
    count = 0
    for (x, z), first, second in faces:
        if (x, z) != (count // width - width, count % width):
            raise ValueError("coverage")
        corners = ((0, 0), (0, 1), (1, 1), (0, 0), (1, 1), (1, 0))
        expected = tuple(((x + i) * PITCH, height, (z + j) * PITCH) for i, j in corners)
        if first + second != expected:
            raise ValueError("geometry")
        count += 1
    if count != width * width:
        raise ValueError("coverage")
    return revision, (-width * PITCH, 0, 0, width * PITCH, height)


def walk(certificate, revision, x0, x1, z, radius, height, ceiling, holes=()):
    """Axis-aligned swept box on a single flat added floor. Holes are closed XZ boxes."""
    if certificate is None or certificate[0] != revision or radius < 0 or height <= 0:
        return False
    x0, x1 = min(x0, x1), max(x0, x1)
    left, right, bottom, top, y = certificate[1]
    if not (left <= x0 - radius <= x1 + radius <= right
            and bottom <= z - radius <= z + radius <= top and y + height < ceiling):
        return False
    return not any(x1 + radius >= a and x0 - radius <= b and z + radius >= c and z - radius <= d
                   for a, b, c, d in holes)


class ReplacementTests(unittest.TestCase):
    def test_reverse_sweep_touches_both_endpoint_margins(self):
        floor = rectangle(slab(32, 0), 32, 0, 7)
        for a, b in ((-2000, -1000), (-16000, -1000)):
            for x0, x1 in ((a, b), (b, a)):
                args = (floor, 7, x0, x1, 12000, 900, 7200, 8000)
                self.assertTrue(walk(*args))
                for x in (a - 900, b + 900):
                    hole = (x, x, 11100, 11100)
                    self.assertFalse(walk(*args, holes=[hole]))

    def test_empty_base_support_and_loss(self):
        path = (-24000, -6000, 12000, 900, 7200)
        revision = (12, 9)  # source and collision generations
        self.assertFalse(walk(None, revision, *path, ceiling=6000))
        floor = rectangle(slab(32, -2048), 32, -2048, revision)
        self.assertTrue(walk(floor, revision, *path, ceiling=6000))
        for stale in ((12, 10), (13, 9)):
            self.assertFalse(walk(floor, stale, *path, ceiling=6000))
        self.assertFalse(walk(floor, revision, *path, ceiling=5000))
        hole = (-13000, -12000, 12800, 15000)  # misses both endpoints and the centerline
        self.assertFalse(walk(floor, revision, *path, ceiling=6000, holes=[hole]))
        self.assertTrue(walk(floor, revision, *path[:3], 700, 6800, ceiling=5000, holes=[hole]))

    def test_dense_floor_and_bad_certificate(self):
        cells = list(slab(32, 0))
        self.assertEqual(2 * len(cells), 2048)
        with self.assertRaises(ValueError):
            reserve({(0, 0): 2 * len(cells) + 1}, [0], {}, 71, 0)
        for size, count in ((2048, 12), (3072, 20)):
            self.assertEqual((size - 512) // 128, count)
            self.assertLess(count, len(cells))
        with self.assertRaisesRegex(ValueError, "coverage"):
            rectangle(cells[:41] + cells[42:], 32, 0, (12, 9))
        key, (a, b, c), second = cells[41]
        cells[41] = key, (a, (b[0], 1, b[2]), c), second
        with self.assertRaisesRegex(ValueError, "geometry"):
            rectangle(cells, 32, 0, (12, 9))

    def test_bound_to_design_limits(self):
        root = Path(__file__).resolve().parents[1] / "subsystems"
        nav = next(root.glob("*/m7-d18-*.md")).read_text(encoding="utf-8")
        fields = next(root.glob("*/m7-d26-*.md")).read_text(encoding="utf-8")
        for mask in (SMOKE, WALL):
            self.assertIn(f"`{mask:#04x}`", fields)
        self.assertIn("MAX_CUT_OPS = 2,048", nav)
        self.assertIn("initial cap 2 tiles/tick", nav)
        self.assertIn("`12` DA or `20` compact records of `128 B`", nav)


if __name__ == "__main__":
    unittest.main()
