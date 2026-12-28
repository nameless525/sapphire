"""Synthetic AK13 reach and I3 timing vectors. Integer mm, no engine timing."""
from collections import Counter
from functools import lru_cache
from itertools import combinations, product
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from . import m7_motion as motion, test_m7_loads as loads
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_motion as motion
    import test_m7_loads as loads


def axes(length):
    return [tuple(sign * length if i == axis else 0 for i in range(3))
            for axis in range(3) for sign in (-1, 1)]


@lru_cache(maxsize=32)
def poses(a, b, travel, shoulders=None):
    # Enumerate discrete shoulder positions and two independently rotated links.
    if shoulders is None:
        shoulders = [(0, 0, 0)] + axes(travel)
    # Exhaustive and filtered scans share this cached pose order.
    return tuple(tuple(map(sum, zip(s, u, v)))
                 for s, u, v in product(shoulders, axes(a), axes(b)))


def box_allows(box, goal, inner, outer):
    # Closest point and farthest corner need not be legal poses.
    near = far = 0
    for (lo, hi), x in zip(box, goal):
        near += max(lo - x, x - hi, 0)**2
        far += max(x - lo, hi - x)**2
    return near <= outer and far >= inner


def vector(values, size=3):
    if (not isinstance(values, (tuple, list)) or len(values) != size
            or any(type(x) is not int for x in values)):
        raise ValueError(f"expected {size} integer millimetre values")
    return tuple(values)


def choose(rig, entries, certified, *, shoulders=None, box=None, blocker=None,
           reject_inside=True, work=None):
    # Validate the whole fixture before an early winner or a bound can hide bad data.
    rig = vector(rig)
    if min(rig) < 0:
        raise ValueError("negative link length or travel")
    entries = [(vector(goal), blocked) for goal, blocked in entries]
    if any(type(blocked) is not bool for _, blocked in entries):
        raise ValueError("expected Boolean clearance result")
    if shoulders is not None:
        shoulders = tuple(vector(s) for s in shoulders)
    if box is not None:
        box = tuple(vector(interval, 2) for interval in box)
        if len(box) != 3:
            raise ValueError("expected three shoulder intervals")
    if blocker is not None:
        # The open sphere itself is a hard constraint in this frozen scan.
        # It never comes from the opaque, pose-dependent clearance result.
        cx, cy, cz, radius = vector(blocker, 4)
        if radius < 0:
            raise ValueError("negative blocker radius")
        forbidden = radius**2
    a, b, travel = rig
    if work is None:
        work = Counter()
    if certified:
        # In this fixture the complete legal shoulder set is enumerable at bind.
        legal = shoulders if shoulders is not None else [(0, 0, 0)] + axes(travel)
        certified = all(sum(x*x for x in s) <= travel**2 for s in legal)
        if box is not None and any(
                not lo <= x <= hi for s in legal for (lo, hi), x in zip(box, s)):
            box = None
    if certified:
        work['bounds'] += 1
        if blocker is not None and reject_inside:
            work['erosions'] += 1
            interior = max(0, radius - 2)**2
        lo = max(0, abs(a - b) - travel - 2)**2
        hi = (a + b + travel + 2)**2
        if box is not None:
            inner = max(0, abs(a - b) - 2)**2
            outer = (a + b + 2)**2
    previous = object()
    fits = 0
    for rank, (goal, blocked) in enumerate(entries):
        if certified:
            # Rig, shoulder set, frame and hard sphere are fixed for this call.
            # Share necessary geometry tests only, never a fitted pose's verdict.
            if goal != previous:
                possible = True
                if blocker is not None and reject_inside:
                    work['containment'] += 1
                    gx, gy, gz = goal
                    possible = (gx-cx)**2 + (gy-cy)**2 + (gz-cz)**2 >= interior
                if possible:
                    work['radial'] += 1
                    possible = lo <= sum(x*x for x in goal) <= hi
                if possible and box is not None:
                    work['box'] += 1
                    possible = box_allows(box, goal, inner, outer)
                previous = goal
            if not possible:
                continue
        fits += 1
        for pose, (x, y, z) in enumerate(poses(*rig, shoulders)):
            if (x-goal[0])**2 + (y-goal[1])**2 + (z-goal[2])**2 > 4:
                continue
            if blocker is not None:
                work['point_checks'] += 1
                if (x-cx)**2 + (y-cy)**2 + (z-cz)**2 < forbidden:
                    continue
            if not blocked:
                return (rank, pose), fits
    return None, fits


class Reach(unittest.TestCase):
    def test_cached_mantle_poses_cannot_be_changed_before_a_second_scan(self):
        rig = (330, 220, 20)
        entries = [((550, 0, 0), False)]
        expected = ((0, 7), 1)
        self.assertEqual(choose(rig, entries, True), expected)
        borrowed = poses(*rig, None)
        with self.assertRaises(TypeError):
            borrowed[7] = (0, 0, 0)
        with self.assertRaises(AttributeError):
            borrowed.clear()
        for certified in (False, True):
            self.assertEqual(choose(rig, iter(entries), certified), expected)

    def compare(self, rig, entries, **options):
        exhaustive, before = choose(rig, entries, False, shoulders=options.get('shoulders'),
                                    blocker=options.get('blocker'))
        selected, after = choose(rig, entries, True, **options)
        self.assertEqual(exhaustive, selected)
        return before, after

    def test_malformed_vectors_fail_before_search(self):
        rig, hit = (330, 220, 20), ((550, 0, 0), False)
        for certified in (False, True):
            for goal in ((550, 0, 0, 1000), (550, 0), None, (True, 0, 0),
                         (550, float('nan'), 0), (550, 0, float('inf'))):
                for entries in ([(goal, False)], [hit, (goal, False)]):
                    work = Counter()
                    with self.assertRaises(ValueError):
                        choose(rig, entries, certified, work=work)
                    self.assertFalse(work)
            with self.assertRaises(ValueError):
                choose((330, 220, -1), [hit], certified)
            with self.assertRaises(ValueError):
                choose(rig, [hit], certified, shoulders=((0, 0),))
            with self.assertRaises(ValueError):
                choose(rig, [hit], certified, box=((0, float('inf')),)*3)
            for invalid in ((0, 0, 0, -1), (1, 0, 3), (0, True, 0, 3)):
                with self.assertRaises(ValueError):
                    choose(rig, [hit], certified, blocker=invalid)
            with self.assertRaises(ValueError):
                choose(rig, [hit, (hit[0], None)], certified, blocker=(*hit[0], 8))

    def test_equality_is_reachable_and_requires_shoulder_motion(self):
        for radius in (88, 572):
            for goal in axes(radius):
                self.assertEqual(self.compare((330, 220, 20), [(goal, False)]), (1, 1))
                self.assertIsNotNone(choose((330, 220, 20), [(goal, False)], True)[0])
        for radius in (87, 573):
            self.assertEqual(self.compare((330, 220, 20), [((radius, 0, 0), False)]), (1, 0))

    def test_three_dimensional_targets_and_variable_rigs(self):
        rng = Random(118)
        for rig in ((300, 300, 0), (200, 330, 40), (380, 315, 90)):
            for _ in range(100):
                cases = [(tuple(rng.randint(-600, 600) for _ in range(3)), False)
                         for _ in range(6)]
                p = rng.choice(poses(*rig))
                cases.insert(rng.randrange(7), (tuple(x+rng.randint(-1, 1) for x in p), False))
                self.compare(rig, cases)

    def test_ranked_work_and_controls(self):
        totals = [(0, 0)] * 3
        work = [Counter() for _ in totals]
        for n in range(64):
            rig = (330, 220, 10 + n % 20)
            goal = axes(550 + rig[2])[n % 6]
            hit, blocked = (goal, False), (goal, True)
            misses = [(axes(d)[n % 6], False) for d in (0, 1, 2, 3, 600, 620, 640, 660)]
            lists = [misses + [blocked, blocked, hit, hit], [hit]*12, [blocked]*12]
            for i, entries in enumerate(lists):
                counts = self.compare(rig, entries, work=work[i])
                totals[i] = tuple(map(sum, zip(totals[i], counts)))
        self.assertEqual(totals, [(704, 192), (64, 64), (768, 768)])
        self.assertEqual(work, [Counter(bounds=64, radial=n) for n in (576, 64, 64)])

    def test_short_axis_rejects_both_folded_and_far_targets(self):
        rig = (330, 220, 30)
        shoulders = ((0, 0, 0), (-30, 0, 0), (30, 0, 0),
                     (0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1))
        box = ((-30, 30), (-1, 1), (-1, 1))
        work, blocked_work = Counter(), Counter()
        for n in range(64):
            distances = [*range(90, 95), *range(554, 560), 551]
            entries = [(axes(d)[2 + n % 4], False) for d in distances]
            expected, fits = choose(rig, entries, False, shoulders=shoulders)
            self.assertEqual((expected[0], fits), (11, 12))
            self.assertEqual(choose(rig, entries, True, shoulders=shoulders), (expected, 12))
            self.assertEqual(choose(rig, entries, True, shoulders=shoulders, box=box,
                                    work=work), (expected, 1))
            # All twelve distinct targets are reachable but fail clearance.
            goals = axes(110) + axes(550)
            start = n % len(goals)
            blocked = [(g, True) for g in goals[start:] + goals[:start]]
            self.assertEqual(self.compare(rig, blocked, shoulders=shoulders, box=box,
                                          work=blocked_work), (12, 12))
        self.assertEqual(work, Counter(bounds=64, radial=768, box=768))
        self.assertEqual(blocked_work, work)

    def test_deep_and_shallow_blockers(self):
        # Twelve distinct reachable wrists 5 mm from a common obstruction.
        # All miss clearance at both radii. Only the deeper case is provable
        # before evaluating individual poses.
        rig = (330, 220, 5)
        shoulders = tuple(p for x, y in product((-3, 3), (-4, 4))
                          for p in ((x, y, 0), (0, x, y), (y, 0, x)))
        box = ((-4, 4),)*3
        for radius in (8, 6):
            before, after = Counter(), Counter()
            for n in range(64):
                center = axes(550)[n % 6]
                entries = [(tuple(map(sum, zip(center, s))), False) for s in shoulders]
                options = dict(shoulders=shoulders, box=box, blocker=(*center, radius))
                self.assertEqual(choose(rig, entries, False, **options), (None, 12))
                self.assertEqual(choose(rig, entries, True, reject_inside=False,
                                        work=before, **options), (None, 12))
                self.assertEqual(choose(rig, entries, True, work=after, **options),
                                 (None, 0 if radius == 8 else 12))
            self.assertEqual(before, Counter(bounds=64, radial=768, box=768,
                                             point_checks=768))
            expected = Counter(bounds=64) if radius == 8 else before.copy()
            expected.update(erosions=64, containment=768)
            self.assertEqual(after, expected)

    def test_blocker_tangency_and_changed_snapshot(self):
        # At +7 the legal shoulder reaches a wrist exactly on the boundary.
        rig = (330, 220, 7)
        goal = (555, 0, 0)
        entries = [((554, 0, 0), False), (goal, True), (goal, False)]
        for blocker, rank, fits in (((550, 0, 0, 8), None, 0),
                                    ((550, 0, 0, 7), 2, 2),
                                    ((540, 0, 0, 7), 2, 3)):
            work = Counter()
            ref, _ = choose(rig, entries, False, blocker=blocker)
            self.assertEqual(None if ref is None else ref[0], rank)
            self.assertEqual(choose(rig, entries, True, blocker=blocker, work=work),
                             (ref, fits))
            self.assertEqual(work['containment'], 2)
        for radius in (0, 1, 2):
            self.assertEqual(self.compare(rig, [(goal, False)], blocker=(*goal, radius)),
                             (1, 1))
        # The first in-tolerance pose is blocked. Another pose for the same
        # entry clears the sphere, so retaining only the first pose is unsafe.
        work = Counter()
        entry = ((550, 0, 0), False)
        selected, _ = choose((330, 220, 2), [entry]*2, True, blocker=(*entry[0], 2),
                             work=work)
        self.assertEqual((selected[0], work['point_checks']), (0, 2))

    def test_offset_box_equality_and_stale_bounds(self):
        shoulders = ((20, 0, 0), (60, 0, 0))
        box = ((20, 60), (0, 0), (0, 0))
        for x, fits in ((128, 1), (127, 0), (-532, 1), (-533, 0)):
            entries = [((x, 0, 0), False)]
            result = self.compare((330, 220, 60), entries, shoulders=shoulders, box=box)
            self.assertEqual(result, (1, fits))
        # A tighter stale box or sphere would drop the winning shoulder at +60.
        entries = [((612, 0, 0), False)]
        for travel in (20, 60):
            work = Counter()
            stale = ((20, 59), (0, 0), (0, 0))
            self.assertEqual(self.compare((330, 220, travel), entries, shoulders=shoulders,
                                          box=stale, work=work), (1, 1))
            self.assertEqual((work['radial'], work['box']), (int(travel == 60), 0))

    def test_random_displaced_shoulders_and_repeated_goals(self):
        rng = Random(119)
        for _ in range(100):
            shoulders = tuple(tuple(rng.randint(-30, 30) for _ in range(3)) for _ in range(5))
            box = tuple((min(axis), max(axis)) for axis in zip(*shoulders))
            rig = (rng.randrange(100, 400), rng.randrange(100, 400), 52)
            p = rng.choice(poses(*rig, shoulders))
            goal = tuple(x + rng.randint(-1, 1) for x in p)
            entries = [(tuple(rng.randint(-500, 500) for _ in range(3)), False)
                       for _ in range(6)]
            entries.extend([(goal, True), (goal, False)])
            self.compare(rig, entries, shoulders=shoulders, box=box)


CONTROL = (965, 978, 990)
EARLY = (962, 976, 990)


def corner(starts, ramp=6, entering=(loads.FULL, 0)):
    """One R → L → R → L fixture. The entering state is a prerequisite."""
    if entering != (loads.FULL, 0):
        return None
    lead, trail = 'R', 'L'
    weights = dict(zip('RL', entering))
    holds = {'R': 0}
    held, shared = {}, []
    up, down = iter(()), iter(())
    for t in range(962, 1002):
        if t in starts:
            if weights[trail]:  # The tick reaching zero belongs to the retiring row.
                return None
            lead, trail = trail, lead
            holds[lead] = holds[trail] + 1
            up = iter(loads.fixed(0, loads.FULL, ramp)[1:])
            down = iter(loads.fixed(loads.FULL, 0, ramp)[1:])
        if weights[lead] == loads.FULL:
            weights[trail] = next(down, 0)
        weights[lead] = next(up, loads.FULL)
        if max(weights.values()) != loads.FULL:
            return None
        if min(weights.values()) == loads.FULL:
            shared.append(t)
        for hand, weight in weights.items():
            if weight:
                held[f'{hand}@{t}'] = holds[hand]
    if weights != {'L': loads.FULL, 'R': 0} or len(shared) != 3:
        return None
    return held, tuple(shared)


def annotations(windows):
    return {f'{side}@{tick}': i for i, (side, start, end) in enumerate(windows)
            for tick in range(start, end + 1)}


class Transfer(unittest.TestCase):
    def test_two_faces_on_a_turning_platform(self):
        # Exact planar translations and quarter turns. Sampled equality alone
        # cannot prove continuous agreement, but one mismatch disproves it.
        def compose(parent, child):
            p, r = parent
            x, q = child
            return p + r*x, r*q

        def local(parent, child):
            p, r = parent
            x, q = child
            return (x-p)/r, q/r

        carrier = [(0, 1), (80+10j, 1j), (160+20j, -1)]
        faces = [(120, 1), (120+40j, 1j)]
        for face in faces:
            actual = [compose(t, face) for t in carrier]
            self.assertEqual([local(t, f) for t, f in zip(carrier, actual)], [face]*3)
            # Each palm has its own fixed local point on its assigned face.
            palm = (30, 1)
            by_face = [compose(f, palm) for f in actual]
            shared = [compose(t, compose(face, palm)) for t in carrier]
            self.assertEqual(shared, by_face)
            actual[1] = (actual[1][0]+3, actual[1][1])
            relative = [local(t, f) for t, f in zip(carrier, actual)]
            self.assertEqual(relative[::2], [face, face])
            self.assertNotEqual(relative[1], face)
            self.assertEqual(abs(compose(actual[1], palm)[0] - shared[1][0]), 3)

    def test_outside_turn_needs_longer_overlap(self):
        required = annotations([('R', 962, 965), ('L', 965, 978),
                                ('R', 978, 990), ('L', 990, 998)])
        self.assertEqual(len(required), 40)
        self.assertEqual(set(required), set(motion.CORNER_IDS))
        gaps = {}
        for starts in combinations(range(962, 991), 3):
            trace = corner(starts)
            a, b, c = starts
            feasible = trace is not None and required.items() <= trace[0].items()
            self.assertEqual(feasible, a <= 965 and b <= 978 and b-a >= 12 and c-b >= 12)
            if feasible:
                held, shared = trace
                self.assertEqual(shared, (a+5, b+5, c+5))
                self.assertEqual(len(held), 73)
                gaps[starts] = (sum(f'R@{t}' not in held for t in range(a, b)),
                                sum(f'L@{t}' not in held for t in range(b, c)))
                self.assertEqual(gaps[starts], (b-a-11, c-b-11))
        self.assertEqual(len(gaps), 34)
        self.assertEqual(gaps[CONTROL], (2, 1))
        self.assertEqual({s: g for s, g in gaps.items() if min(g) >= 3}, {EARLY: (3, 3)})
        self.assertEqual(max(min(g) for s, g in gaps.items() if s[0] == 965), 1)

    def test_outside_turn_prerequisites(self):
        # If a previous L → R transfer uses these same ramps, R must
        # start by 950 for the outgoing L to have retired by 961.
        up = loads.fixed(0, loads.FULL, 6)
        down = loads.fixed(loads.FULL, 0, 6)
        for first in (950, 951, 953, 957):
            elapsed = 962 - first
            entering = up[min(elapsed, 6)], down[max(0, elapsed-6)]
            self.assertEqual(corner(EARLY, entering=entering) is not None, first == 950)
        # Keeping R's historical 953 onset makes L positive on 962 and 963.
        self.assertEqual([down[t-958] for t in range(962, 965)], [2*loads.STEP, loads.STEP, 0])
        self.assertIsNone(corner((962, 973, 990)))  # R still retiring at 973.
        self.assertFalse(any(corner(s, ramp=9) for s in combinations(range(962, 991), 3)))

    def test_unmodified_m6_palms_fail_both_proposed_windows(self):
        # D8 diagnostic at 185b06b4. Classify both palms over 962–1001
        # before applying either mask. No pose was retimed for this check.
        misses = annotations([('L', 962, 971), ('R', 975, 976), ('R', 992, 996)])
        over = annotations([('L', 972, 974), ('L', 978, 988), ('R', 967, 974),
                            ('R', 987, 991), ('R', 997, 1000)])
        legacy = set(motion.CORNER_IDS) | {'L@999', 'L@1000', 'L@1001'}
        self.assertEqual((len(legacy.intersection(misses)), len(legacy.intersection(over))), (7, 8))
        for starts, counts in ((CONTROL, (13, 31)), (EARLY, (16, 27))):
            held = corner(starts)[0].keys()
            self.assertTrue(legacy <= held)
            self.assertEqual(len(held - legacy), 30)
            self.assertEqual((len(held & misses.keys()), len(held & over.keys())), counts)

    def test_outside_turn_requires_new_evidence(self):
        control, _ = corner(CONTROL)
        held, _ = corner(EARLY)
        expected = annotations([('R', 962, 972), ('L', 962, 986),
                                ('R', 976, 1000), ('L', 990, 1001)])
        self.assertEqual(held, expected)
        self.assertEqual(held.keys() - control.keys(),
                         {'L@962', 'L@963', 'L@964', 'R@976', 'R@977'})
        self.assertEqual(control.keys() - held.keys(),
                         {'R@973', 'R@974', 'R@975', 'L@987', 'L@988'})
        # Synthetic identities stand in for independently frozen face bindings.
        def samples(schedule):
            return {key: dict(motion.HAND, support=f'face#{i}') for key, i in schedule.items()}

        plan, rows = motion.example()
        case, row = plan[motion.CORNER], rows[motion.CORNER]
        for stage in motion.STAGES:
            case[stage] = {key: f'face#{i}' for key, i in expected.items()}
            row[stage] = samples(held)
        self.assertFalse(motion.check(plan, rows)[1])
        for stage in motion.STAGES:
            row[stage] = samples(control)  # Same count, different hand-ticks.
            with self.assertRaisesRegex(ValueError, 'L@962'):
                motion.check(plan, rows)
            row[stage] = samples(held)
            row[stage]['L@962']['support'] = 'wrong face'
            self.assertTrue(motion.check(plan, rows)[1])
            row[stage] = samples(held)
        row['missed_probes'] = 1
        self.assertTrue(motion.check(plan, rows)[1])
        row['missed_probes'] = 0
        del row['legacy_mm']['L@965']  # Original missed ray remains mandatory.
        with self.assertRaisesRegex(ValueError, 'L@965'):
            motion.check(plan, rows)


if __name__ == "__main__":
    unittest.main()
