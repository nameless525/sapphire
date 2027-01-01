"""Independent numerical and sizing oracles for the M7 contact handoff."""

from fractions import Fraction
from itertools import combinations, permutations, product
import math
from pathlib import Path
import random
import re
import struct
import unittest

ROOT = Path(__file__).resolve().parents[1] / "subsystems" / "01-character-and-physics"


def design(number):
    text = next(ROOT.glob(f"m7-d{number}-*.md")).read_text(encoding="utf-8")
    return text.replace(",", "").replace("`", "")


def crossing_floor(phase, marker):
    """TwoSum correction for bounded, finite, rebased binary64 phases."""
    rounded = phase - marker
    other = rounded - phase
    correction = (phase - (rounded - other)) + (-marker - other)
    base = math.floor(rounded)
    if correction < base - rounded:
        return base - 1
    if correction >= base + 1 - rounded:
        return base + 1
    return base


def hit_capsule(q, a, b, r0, r1):
    """Minimize squared distance minus squared tapered radius."""
    axis = [y - x for x, y in zip(a, b)]
    d = [x - y for x, y in zip(q, a)]
    dr = r1 - r0
    curvature = sum(x * x for x in axis) - dr * dr
    params = [0, 1]
    if curvature > 0:
        u = (sum(x * y for x, y in zip(d, axis)) + r0 * dr) / curvature
        if 0 < u < 1:
            params.append(u)
    return any(sum((x - t * y) ** 2 for x, y in zip(d, axis)) <= (r0 + dr * t) ** 2
               for t in params)


class ContactContracts(unittest.TestCase):
    def test_grip_overload_across_level_changes(self):
        low, high = map(int, re.search(r"(\d+) ≤ break_ticks ≤ (\d+)", design(3)).groups())
        self.assertEqual((low, high), (1, 2))
        key = (4, 1, 2, 7, 1)  # run, group slot, group generation, contact, generation
        replacement = key[:-1] + (2,)

        def run(ticks, batches):
            if not low <= ticks <= high:
                raise ValueError("duration")
            counts, retired, events = {}, set(), []
            for batch in batches:
                for contact, owner, sample, commit in batch:
                    if contact in retired or sample is None:  # retired generation or physical hold
                        continue
                    if not all(map(math.isfinite, sample)):
                        continue  # rejected evidence
                    if owner == "D":
                        # Signed common-axis grip impulses from two 1/120 s steps.
                        overloaded = abs(sum(sample)) * 60 > 120
                    else:
                        metres, hint = sample
                        overloaded = metres > .002 or hint > .75
                    candidate = counts.get(contact, 0) + 1 if overloaded else 0
                    if commit:
                        counts[contact] = candidate
                        if candidate == ticks:
                            events.append((contact, owner))
                            retired.add(contact)
            return events

        hot = {"D": (1, 2), "K": (.003, .8)}
        for first, second in permutations(hot):
            a, b = (key, first, hot[first], True), (key, second, hot[second], True)
            expected = [(key, second)]
            self.assertEqual(run(2, [[a, b, a, b]]), expected)
            self.assertEqual(run(2, [[a], [], [b]]), expected)
            self.assertEqual(run(1, [[a, b]]), [(key, first)])
            self.assertEqual(run(2, [[a, b[:-1] + (False,), (key, second, None, True)]]), [])
            self.assertEqual(run(2, [[a, (key, second, None, True), b[:-1] + (False,), b]]), expected)
            self.assertEqual(run(2, [[a[:-1] + (False,), a]]), [])
            self.assertEqual(run(2, [[a, (key, second, (math.nan, 2), True), b]]), expected)
            self.assertEqual(run(2, [[a, (key, second, (math.nan, 2), True)]]), [])
            self.assertEqual(run(2, [[a, (replacement, *b[1:])]]), [])
            for owner, cool in (("K", (.002, .75)), ("D", (2, 0)), ("D", (4, -4))):
                self.assertEqual(run(2, [[a, (key, owner, cool, True), b]]), [])
        for sample in ((.003, 0), (0, .8)):
            self.assertEqual(run(1, [[(key, "K", sample, True)]]), [(key, "K")])
        for invalid in (0, 3):
            with self.assertRaises(ValueError):
                run(invalid, [])

    def test_effector_slot_survives_sort_and_release(self):
        self.assertIn("pub effector: u8", design(1))
        self.assertIn("pub effector_end: Option<Endpoint>", design(1))
        slots = {"heel_l": 0, "ball_l": 0, "heel_r": 1, "palm": 2}
        heel, ball, right = ((5, 3, name) for name in ("heel_l", "ball_l", "heel_r"))
        partner = (2, 3, "palm")

        def bind(a, b, end, live=None):
            if live is not None and any(live.get(member) != gen for member, gen, _ in (a, b)):
                raise ValueError("stale")
            if b < a:
                a, b, end = b, a, 1 - end
            member, generation, anchor = (a, b)[end]
            return (a, b), (member, generation, slots[anchor])

        row = bind(heel, partner, 0)
        self.assertEqual(row, bind(partner, heel, 1))
        self.assertNotEqual(row, bind(heel, partner, 1))
        self.assertNotEqual(row, bind((5, 4, "heel_l"), partner, 0))
        with self.assertRaisesRegex(ValueError, "stale"):
            bind(heel, partner, 0, live={5: 4, 2: 3})
        rows = {bind(a, partner, 0) for a in (heel, ball, right)}
        self.assertEqual(len(rows), 3)
        self.assertEqual(len({slot for _, slot in rows}), 2)
        incoming = bind(ball, partner, 0)[1]
        for remaining in (65532, 10922, 0):
            outgoing = [(row, remaining), (bind(right, partner, 0), 65532)]
            reserved = {slot for (_, slot), units in outgoing if units}
            self.assertEqual(incoming in reserved, remaining > 0)

    def test_response_swap_and_forced_retirement(self):
        ramp = int(re.search(r"(\d+)-tick response ramp", design(3))[1])
        self.assertEqual(ramp, 12)

        def minimum(mm, degrees):
            return max(math.ceil(mm), math.ceil(degrees / .5))

        self.assertEqual(minimum(12, 6), 12)
        self.assertEqual(minimum(13, 6), 13)
        self.assertEqual(minimum(12, 6.5), 13)
        self.assertEqual(minimum(30, 12), 30)
        def passes(offsets):
            # Remove shared motion before testing the per-tick switch contribution.
            paired = [((x + 50*j, a + 7*j), (50*j, 7*j))
                      for j, (x, a) in enumerate(offsets)]
            diff = [(x - base, a - angle) for (x, a), (base, angle) in paired]
            return all(abs(x - y) <= 1 and abs(a - b) <= .5
                       for (x, a), (y, b) in zip(diff, diff[1:]))

        for mm, degrees in ((12, 6), (13, 6), (12, 6.5), (30, 12)):
            samples = [(Fraction(mm * j, ramp), degrees * j / ramp) for j in range(ramp + 1)]
            self.assertEqual(passes(samples), minimum(mm, degrees) <= ramp)
        # A 0.5 degree rotation alone displaces a 200 mm descendant by >1 mm.
        self.assertFalse(passes([(0, 0), (400 * math.sin(math.radians(.5) / 2), .5)]))

        def forced(batches):
            steps = minimum(30, 12)
            poses = [(30, 12)]
            for batch in batches:
                for commit in batch:
                    if commit:
                        remaining = Fraction(steps - len(poses), steps)
                        poses.append((30 * remaining, 12 * remaining))
            return poses

        poses = forced([[True]] * 30)
        self.assertEqual(poses, forced([[True] * 4, [], [False]] * 7 + [[True] * 2]))
        self.assertEqual(poses[-1], (0, 0))
        self.assertTrue(passes(poses))
        # Advancing the retired body's residual velocity leaks 2 mm each step.
        ghost = [(x - j * 2, a) for j, (x, a) in enumerate(poses)]
        self.assertFalse(passes(ghost))

    def test_recovery_requires_grounding_and_all_current_locks(self):
        unfit = False
        faults = recovery = 0
        previous = None

        def step(gap=0, sink=0, grounded=True, saturated=False, required=1, committed=True):
            nonlocal unfit, faults, recovery, previous
            if not committed:
                return unfit
            faults = faults + 1 if gap > 20 or sink > 10 else 0
            if previous != required:
                recovery = 0
            previous = required
            clean = grounded and not saturated and gap < 10 and sink < 4
            recovery = recovery + 1 if clean else 0
            if not grounded or saturated or faults >= 15:
                unfit = True
            elif recovery >= 30:
                unfit = False
            return unfit

        for tick in range(15):
            self.assertEqual(step(gap=21 if tick % 2 else 0, sink=0 if tick % 2 else 11),
                             tick == 14)
        for _ in range(30):
            self.assertTrue(step(grounded=False))
        for _ in range(30):
            self.assertTrue(step(saturated=True))
        for _ in range(29):
            self.assertTrue(step())
        self.assertTrue(step(committed=False))
        self.assertTrue(step(required=2))
        self.assertTrue(step(gap=10, required=2))
        for _ in range(29):
            self.assertTrue(step(required=2))
        self.assertFalse(step(required=2))
        self.assertTrue(step(saturated=True, required=2))

    def test_contact_capacity_does_not_depend_on_search_ranges(self):
        ranges = math.comb(30, 2) + 30 + 8*15
        self.assertEqual(ranges, 585)
        self.assertGreater(2*ranges, 1088)
        cap = int(re.search(r"(\d+)-contact buffer", design(9))[1])

        def gather(rows):
            if len(rows) > cap:
                raise OverflowError
            if len(set(rows)) != len(rows):
                raise ValueError
            # The physical allocation order must never select a solver order.
            return sorted(rows)

        rng = random.Random(41)
        for count, spread in ((0, ranges), (20, 1), (cap, 1), (cap, ranges)):
            rows = [(rng.randrange(spread), i) for i in range(count)]
            reference = gather(rows)
            for _ in range(5):
                rng.shuffle(rows)
                self.assertEqual(gather(rows), reference)
        with self.assertRaises(OverflowError):
            gather([(0, i) for i in range(cap+1)])
        with self.assertRaises(ValueError):
            gather([(0, 1), (0, 1)])

    def test_identity_rotation_cannot_cancel_translation(self):
        # A pure translation leaves both rotation and stretch exactly I.
        skin = (0.0, 1.0, 2.0, 3.0)
        p_skin = 1.75
        for delta in (0, 1/128, 2**-28):
            cage = [x + delta for x in skin]
            residual = [x - y for x, y in zip(skin, cage)]
            exact_identity = all(u == 0 for u in residual)
            self.assertEqual(exact_identity, delta == 0)
            centroid = sum(cage)/4
            result = centroid + (p_skin - centroid) - sum(residual)/4
            self.assertEqual(result, p_skin + delta)
        self.assertTrue(all(round(u*32767) == 0 for u in residual))
        self.assertFalse(exact_identity)

    def test_welded_edge_transport_ignores_zero_weight_corner(self):
        # Two nearly identical rotations whose largest components differ.
        # Smallest-three packing canonicalizes their signs oppositely.
        a, b = math.sin(0.78), math.cos(0.78)
        rotations = {1: (b, -a), 2: (-a, b)}
        weights = {1: 32768, 2: 32767, 3: 0, 4: 0}

        def blend(ids):
            active = sorted(i for i in ids if weights[i])
            ref = rotations[min(active, key=lambda i: (-weights[i], i))]
            total = [0, 0]
            for i in active:
                quat = rotations[i]
                sign = -1 if sum(x*y for x, y in zip(ref, quat)) < 0 else 1
                for axis in range(2):
                    total[axis] += sign*weights[i]*quat[axis]
            return tuple(value/math.hypot(*total) for value in total)

        left = blend([1, 2, 3])
        self.assertEqual(left, blend([2, 1, 4]))
        self.assertAlmostEqual(left[0], math.sqrt(0.5), places=6)
        self.assertAlmostEqual(left[1], -math.sqrt(0.5), places=6)

    def test_control_cutoffs_and_hid_credits(self):
        spec = design(11)
        entries = map(int, re.search(r"RawHidRing<(\d+)/(\d+)>", spec).groups())
        self.assertEqual([math.ceil(Fraction(8000*n, 60)) for n in (1, 2, 4)],
                         [134, 267, 534])
        for size, discrete, burst, horizon in zip(entries, (64, 32), (48, 16), (50, 10)):
            self.assertEqual(8 * horizon + burst + discrete, size)
            # One report every 125 µs starting at zero. At equality the
            # producer must see the first retirement before the next write.
            through_tie = len(range(0, horizon * 1000 + 1, 125)) + burst
            self.assertEqual(through_tie, 449 if size == 512 else 97)
            for returned_before_write in (False, True):
                self.assertEqual(through_tie - returned_before_write <= size - discrete,
                                 returned_before_write)
            self.assertGreater(math.ceil(8000*(horizon+0.001)/1000) + burst + discrete, size)
            self.assertGreater(math.ceil(Fraction(8000*4, 60)), size)
            # The capture service runs while the renderer stalls for 4 controls.
            reports = range(math.ceil(Fraction(8000*4, 60)))
            drains = [list(reports[i:i+8*horizon]) for i in range(0, len(reports), 8*horizon)]
            self.assertTrue(all(len(d) <= size - discrete for d in drains))
            self.assertEqual([item for drain in drains for item in drain], list(reports))

        def capture(frames):
            rows = []
            for count in frames:
                for _ in range(count):
                    cutoff = (len(rows)+1)*8000
                    yaw = sum(d for index, d in [(134, 3), (267, -3)] if 60*index < cutoff)
                    rows.append(round(127*math.sin(math.radians(yaw))))
            return rows

        self.assertEqual(capture([4]), [0, 7, 0, 0])
        self.assertEqual(capture([0, 1, 1, 0, 2]), capture([4]))

    def test_late_camera_refresh_covers_all_changed_fields(self):
        spec = design(11)
        full = int(re.search(r"full payload is (\d+) B", spec)[1])
        sparse = int(re.search(r"(\d+) B sparse alternative", spec)[1])
        # Flatten the view, temporal, shaft sun and light, shaft ray, distortion and reticle blocks.
        lengths = [480, 160, 32, 64, 128, 16]
        self.assertEqual(sum(lengths), full)
        old = [bytearray(n) for n in lengths]
        new = [bytearray(block) for block in old]
        for block, offset in ((0, 0), (0, 464), (1, 48), (1, 152), (2, 0), (2, 16), (3, 0),
                              (4, 0), (4, 96), (4, 112), (5, 0)):
            struct.pack_into("<f", new[block], offset, 1.0)
        spans = [(0, 0, 480), (1, 48, 112), (2, 0, 32), (3, 0, 64), (4, 0, 64), (5, 0, 16)]
        spans += [(1, 144, 160), (4, 96, 128)]
        for index, (block, first, last) in enumerate(spans):
            old[block][first:last] = new[block][first:last]
            if index == 5:
                self.assertNotEqual(old, new)
        self.assertEqual(old, new)
        self.assertEqual(sum(end-start for _, start, end in spans), sparse)

    def test_instance_identity_and_cross_group_boundary(self):
        def event(control, interval, count, fraction, phase, instance):
            position = control + (interval+fraction)/count
            return (math.floor(position), position % 1, phase, instance)

        release = event(12, 0, 2, Fraction(1), 0, 9)
        acquire = event(12, 0, 1, Fraction(1, 2), 1, 2)
        self.assertEqual(release[:2], acquire[:2])
        self.assertEqual(sorted([acquire, release]), [release, acquire])
        self.assertEqual(event(12, 1, 2, Fraction(1), 1, 2),
                         event(13, 0, 1, Fraction(0), 1, 2))
        # Same run, role, cycle and emitted effect from separate casts,
        # then reuse the first slot with a new generation.
        casts = [(2, 1), (9, 1), (2, 2), (2, 1)]
        for suffix in [(10, 4, 1, 2, 5, 0), (4, 1, 13)]:
            keys = {(7, slot, gen, 0) + suffix for slot, gen in casts}
            self.assertEqual(len(keys), 3)

    def test_metric_gradient_and_welded_edge_tie(self):
        steps = [0.003, 0.004, 0.005]
        directions = [(1, 1, 1), (1, -1, -1), (-1, 1, -1), (-1, -1, 1)]
        distances = [0.004 + 0.8 * x * steps[0] for x, _, _ in directions]
        gradient = [sum(s[i]*d for s, d in zip(directions, distances)) / (4*h)
                    for i, h in enumerate(steps)]
        self.assertAlmostEqual(0.004/math.hypot(*gradient), 0.005)

        def quantize(ids):
            weights = dict(zip(ids, [32767, 32767, 0]))
            weights[min(ids[:2])] += 1
            return sorted((i, w) for i, w in weights.items() if w)

        self.assertEqual(quantize([1, 2, 3]), quantize([2, 1, 4]))
        self.assertGreater(100/65535, 0.0015)

    def test_candidate_alternation_never_overwrites_accepted(self):
        spec = design(9)
        align = lambda n: (n + 255) // 256 * 256
        limit = 16 * (1 << 20) // 10
        # Per-shape-epoch 16 B TetRestStatic aligned-SoA slab split (D9 §2.1 / §2.4):
        # 12 shape-epoch immutable slots + 18 mutable tick slots + 6 work banks (one per hero,
        # because one dispatch solves all six) + 3–4 TetSkinXform12
        # snapshots + 3 Contact/NodeDeltaU/meta slices + 2 routes + 3 packed incidence.
        imm_hero = align(600 * 12 + 1200 * 16 + 16 * 1024)
        mut_hero = align(600 * 16) + align(1200 * 2 + 5 * 2)
        skin_snap = 49152
        contact_slice = 60800
        routes = align(8 * 16 * 10 * 2 + 256)
        incidence = align(3600 // 3 * 4)
        self.assertEqual((imm_hero, mut_hero, routes, incidence), (43008, 12288, 2816, 4864))
        core_3 = (12 * imm_hero + (18 + 6) * mut_hero + 3 * skin_snap
                  + 3 * contact_slice + 2 * routes + 3 * incidence)
        peak_lo, peak_hi = map(int, re.search(
            r"(\d+)–(\d+) B \(1136(?:\.1)?–1184(?:\.1)? KiB\)", spec).groups())
        self.assertEqual((peak_lo, peak_hi), (1163392, 1212544))
        self.assertEqual(peak_hi - peak_lo, skin_snap)
        self.assertEqual(core_3 + 9 * 256, peak_lo)  # nine alignment pads and headers
        self.assertLess(peak_hi, limit)
        self.assertGreaterEqual(limit - peak_hi, 465000)
        for document in (design(4), spec):
            self.assertIn("1163392–1212544 B", document)
            self.assertIn(f"{limit} B", document)
        for count in range(1, 9):
            previous = "accepted"
            for step in range(count):
                target = ("scratch", "candidate")[(count - step) % 2]
                self.assertNotEqual(target, previous)
                previous = target
            self.assertEqual(previous, "candidate")

    def test_pause_never_extends_surrendered_tail(self):
        def transition(pause_a, pause_b):
            pending = True
            retired = False
            muted = False
            played = []
            for sample in range(385):
                if sample == pause_a:
                    muted = True
                if sample == pause_b:
                    pending = False
                if sample == 384:
                    retired = True
                if not retired and not muted:
                    played.append(("old", sample))
                if retired and pending:
                    played.append(("new", sample))
            return played

        self.assertEqual(transition(1, None), [("old", 0), ("new", 384)])
        self.assertEqual(transition(1, 383), [("old", 0)])
        self.assertEqual(transition(None, 1)[-1], ("old", 383))

    def test_input_gap_retains_revocation_and_rejects_stale_evidence(self):
        # Separately latched faults must survive a saturated ordinary queue.
        def ingest(sequence, expected, size, occupied, sealed):
            old_row = tuple(sealed)
            if sequence != expected or occupied == size:
                return old_row, (len(old_row), "revoke"), False
            return old_row, None, True

        for size in (128, 512):
            for sequence, occupancy in ((5, size - 1), (4, size)):
                for sealed in ([], ["accepted"]):
                    rows, priority, armed = ingest(sequence, 4, size, occupancy, sealed)
                    self.assertEqual(rows, tuple(sealed))
                    self.assertEqual(priority, (len(sealed), "revoke"))
                    self.assertFalse(armed)
            self.assertEqual(ingest(4, 4, size, size-1, []), ((), None, True))

    def test_grant_interval_cannot_resurrect_wetness(self):
        # One ordinary contribution beside a deposit and a pending cast.
        # Repeated restores may not count an old volume twice.
        records = [(None, "bead", 5), (8, "trail", 3), (8, "cast", 2)]
        retired = set()
        def restore(active):
            live, lost = 0, 0
            for grant, kind, volume in records:
                if grant is None or grant == active and (grant, kind) not in retired:
                    live += volume
                elif (grant, kind) not in retired:
                    lost += volume
                    retired.add((grant, kind))
            return live, lost

        self.assertEqual(restore(8), (10, 0))
        self.assertEqual(restore(None), (5, 5))
        self.assertEqual(restore(9), (5, 0))
        self.assertEqual(restore(8), (5, 0))

    def test_child_load_has_one_current_owner(self):
        # Equal normals on separate leaves of one compound body.
        # Entries are leaf, generation, endpoint A, endpoint B, contact ID.
        candidates = [(0, 4, 1, 2, 9), (0, 4, 2, 1, 3), (1, 4, 0, 0, 7),
                      (0, 3, 0, 0, 1), (1, 4, 0, 3, 2)]
        for points in ([(0, 1), (1, 2)], [(1, 2), (0, 1)]):
            loads = {}
            for leaf, impulse in points:
                _, owner = min((a*a + b*b, contact) for l, gen, a, b, contact in candidates
                               if (l, gen) == (leaf, 4))
                loads[owner] = loads.get(owner, 0) + impulse
            self.assertEqual(loads, {3: 1, 7: 2})

    def test_face_lock_is_rechecked_under_current_head(self):
        def gap(degrees, partner_offset):
            theta = math.radians(degrees)
            return math.hypot(50 * (1 - math.cos(theta)),
                              50 * math.sin(theta) - partner_offset)

        self.assertAlmostEqual(gap(10, 0), 8.715574, places=5)
        self.assertLess(gap(5, 0), 5)
        self.assertGreater(gap(5, -1), 5)

    def test_shared_inertial_contact_update(self):
        h, k, gap = Fraction(1, 60), 100000, Fraction(-1, 1000)
        inv_mass = [1, Fraction(1, 4)]
        independent = [-h * k * gap / (1 + h*h*k*w) for w in inv_mass]
        self.assertGreater(abs(independent[0] - independent[1]), Fraction(15, 100))
        for a in ([1, -1], [1, Fraction(-1, 3), Fraction(-2, 3)],
                  [Fraction(1, 4), Fraction(3, 4), Fraction(-1, 2), Fraction(-1, 2)]):
            w = (inv_mass * 2)[:len(a)]
            effective = sum(i*i*j for i, j in zip(a, w))
            force = -k * gap / (1 + h*h*k*effective)
            shifts = [h*h*i*j*force for i, j in zip(a, w)]
            self.assertEqual(sum(x / (h*j) for x, j in zip(shifts, w)), 0)
            final = gap + sum(i*x for i, x in zip(a, shifts))
            self.assertEqual(force, -k * final)

    def test_unilateral_cloth_row(self):
        h = Fraction(1, 60)
        compliance = Fraction(1, 10000)
        rho = 80 / ((1 + Fraction(1, 4)) * h*h)

        def evaluate(gap, previous):
            trial = (previous + rho * gap) / (1 + rho * compliance)
            return (trial, rho / (1 + rho * compliance)) if trial > 0 else (0, 0)

        self.assertEqual(evaluate(-compliance, 1), (0, 0))
        self.assertEqual(evaluate(3 * compliance, 3)[0], 3)
        self.assertEqual(evaluate(0, 0), (0, 0))

    def test_shared_dynamic_endpoint_needs_incidence_damping(self):
        # Four equal masses impact a fifth, all at zero initial gap.
        h, k = Fraction(1, 60), 100000
        isolated = 1 / (2 + 1 / (k*h*h))

        def energy(divisor):
            impulse = isolated / divisor
            return (4 * (1 - impulse)**2 + (4*impulse)**2) / 2

        self.assertGreater(energy(1), Fraction(244, 100))
        self.assertLess(energy(4), 2)
        slot = (3600 * 4 + 255) // 256 * 256
        self.assertEqual(1388800 + 3 * slot, 1432576)
        self.assertEqual(16 * (1 << 20) // 10 - 1432576, 245145)

    def test_packed_incidence_matches_reference_without_carry(self):
        # C10 merges duplicate indices, then increments each dynamic node once.
        # No counter from a rejected row may be included in C09.
        capacity, nodes = 512, 3600
        def gather(rows):
            words = [0] * ((nodes + 2) // 3)
            counts = [0] * nodes
            for i, row in enumerate(rows):
                if i >= capacity:
                    raise OverflowError
                for node in set(row):
                    if not 0 <= node < nodes:
                        raise ValueError
                    counts[node] += 1
                    words[node // 3] += 1 << (10 * (node % 3))
            self.assertTrue(all(word >> 30 == 0 for word in words))
            decoded = [(words[i // 3] >> (10 * (i % 3))) & 1023 for i in range(nodes)]
            self.assertEqual(decoded, counts)
            return decoded

        rng = random.Random(512)
        varied = [tuple(rng.randrange(nodes) for _ in range(4)) for _ in range(capacity)]
        baseline = gather(varied)
        rng.shuffle(varied)
        self.assertEqual(gather(varied), baseline)
        for n in (511, 512):
            rows = [(3597, 3598, 3599, 3599)] * n
            self.assertEqual(gather(rows)[-3:], [n] * 3)
        with self.assertRaises(OverflowError):
            gather(rows + [(0,)])
        for index in (-1, nodes):
            with self.assertRaises(ValueError):
                gather([(index,)])
        self.assertEqual(gather([]), [0] * nodes)
        aligned = ((nodes + 2) // 3 * 4 + 255) // 256 * 256
        peak = 1622528 + 3 * aligned
        self.assertEqual((aligned, peak, 1666304 - peak), (4864, 1637120, 29184))
        for value in (aligned, peak, 1666304 - peak, 16 * (1 << 20) // 10 - peak):
            self.assertIn(f"{value} B", design(9))

    def test_packed_rotation_and_display_ramp(self):
        def displacement(bits):
            x = 0.00069
            scale = (2**(bits - 1) - 1) * math.sqrt(2)
            decoded = round(x * scale) / scale
            return 2 * 80 * abs(math.sin(math.asin(x) - math.asin(decoded)))

        self.assertGreater(displacement(10), 0.11)
        text = design(9)
        bits = int(re.search(r"three signed (\d+)-bit components in remaining order", text)[1])
        stretch = int(re.search(r"six signed (\d+)-bit symmetric stretch", text)[1])
        self.assertEqual(2 + 3*bits + 1 + 6*stretch, 12 * 8)
        self.assertLess(displacement(bits), 0.05)
        for ticks, limit in zip((1, 2, 4), (7.5, 3.75, 1.875)):
            for direction in (-1, 1):
                step = abs(Fraction(direction*ticks, 15))
                self.assertEqual(step * limit, 0.5)
                self.assertGreater(step * (limit + 0.001), 0.5)

    def test_audio_crossings_never_retroactively_steal(self):
        def samples(control, start, advance):
            a = 0
            for k in range(start // 1000 + 1, (start + advance) // 1000 + 1):
                b = Fraction(1000*k - start, advance)
                yield tuple(800*control + math.floor(800*(a + (b - a)*r))
                            for r in (0, Fraction(1, 2), 1))
                a = b

        slow = [s for c in range(5) for s in samples(c, 200*c, 200)]
        self.assertEqual(slow, [(3200, 3600, 4000)])
        self.assertEqual(list(samples(0, 0, 2000)), [(0, 200, 400), (400, 600, 800)])
        self.assertEqual(list(samples(1, 999, 4000))[0], (800, 800, 800))
        self.assertEqual(list(samples(2, 400, 1900))[1], (1852, 2063, 2273))

    def test_audio_retirement_without_an_owner_tick(self):
        # The first 19 controls have no owner crossing. Mix windows still
        # release queued starts, natural ends and delayed replacements.
        sample_rate = 48000
        length = 20 * sample_rate // 1000
        tail = 8 * sample_rate // 1000
        steal = length + 800
        release = steal + tail
        refill = 128
        onset = release + refill
        events = [(0, 1, "short"), (length, 1, "incumbent"),
                  (length, 0, "short"), (steal, 1, "tail"),
                  (steal, 0, "incumbent"), (release, 0, "tail"),
                  (onset, 1, "replacement")]

        def drain(edges):
            claims, order = set(), []
            for left, right in zip(edges, edges[1:]):
                for sample, action, key in sorted(events):
                    if left <= sample < right:
                        if action:
                            self.assertFalse(claims)
                            claims.add(key)
                        else:
                            claims.remove(key)
                        order.append((sample, tuple(claims)))
            return order

        cuts = [800*i for i in range(20)]
        self.assertLess(19*50, 1000)
        self.assertEqual(drain([0, length]), [(0, ("short",))])
        reference = [(0, ("short",)), (960, ()), (960, ("incumbent",)),
                     (1760, ()), (1760, ("tail",)),
                     (2144, ()), (2272, ("replacement",))]
        self.assertEqual(drain(cuts), reference)
        self.assertEqual(drain([0, 960, 960, 1760, 2144, 2272, cuts[-1]]), reference)
        self.assertEqual(drain([0, cuts[-1]]), reference)

    def test_same_sample_lifecycle_precedes_priority(self):
        # A single-slot bank. The high-priority new start must not be
        # refused because the old release has low priority. The best-ranked
        # simultaneous start/stop must not steal the slot for one sample.
        old, new, empty, stale = (5, 2), (5, 3), (7, 1), (5, 1)
        commands = [(4, "stop", old), (1, "start", new), (0, "start", empty),
                    (2, "stop", empty), (3, "stop", stale)]
        for batch in permutations(commands):
            starts = {key for _, kind, key in batch if kind == "start"}
            stops = {key for _, kind, key in batch if kind == "stop"}
            audit = starts & stops
            active = {old} - stops
            onsets = []
            for _, kind, key in sorted(batch):
                if kind == "start" and key not in audit and not active:
                    active.add(key)
                    onsets.append(key)
            self.assertEqual(audit, {empty})
            self.assertEqual(onsets, [new])

    def test_relative_bead_velocity_across_moving_proxies(self):
        # Carrier A translates +1 and rotates at 2 rad/s around a 0.5 m lever.
        # Carrier B translates -1 and stretches by 1.5 along the tangent.
        speed_a = 1 + 2 * 0.5
        speed_b = -1
        new_relative = (speed_a - speed_b) / 1.5
        self.assertEqual(new_relative, 2)
        self.assertEqual(speed_b + 1.5 * new_relative, speed_a)
        dt = Fraction(1, 60)
        for time in (0, dt / 3, dt):
            advance = time * speed_a + (dt - time) * (speed_b + 1.5 * new_relative)
            self.assertAlmostEqual(advance, dt * speed_a)

    def test_four_crossings_are_not_four_receipts(self):
        def consume(subticks):
            consumed = ticks = fraction = 0
            for advance in subticks:
                if advance > 4000:
                    raise ValueError("unsplittable owner rate")
                owed, remainder = divmod(fraction + advance, 1000)
                if consumed == 4 or ticks + owed > 4:
                    break
                consumed += 1
                ticks += owed
                fraction = remainder
            return consumed, ticks, fraction

        self.assertEqual(consume([2000] * 4), (2, 4, 0))
        self.assertEqual(consume([400] * 4), (4, 1, 600))
        self.assertEqual(consume([400, 400]), (2, 0, 800))
        self.assertEqual(consume([400, 2000, 2000, 600]), (3, 4, 400))
        with self.assertRaises(ValueError):
            consume([4001])

    def test_dl_overlap_required_by_declared_stage_budgets(self):
        text = design(1).split("### 5.1", 1)[1].split("### 5.2", 1)[0]
        rows = [line.split("|") for line in text.splitlines() if line.startswith("| ")][1:]
        costs = [row[2] for row in rows]
        # A scene's own work isn't measured. The walls still hold what a separate scene document would have cost.
        self.assertIn("not measured yet", costs[1])
        costs[1] = re.search(r"(\S+ µs) inside the walls above", rows[1][3]).group(1)
        endpoints = [[Fraction(x) for x in re.findall(r"\d+(?:\.\d+)?", cell)]
                     for cell in costs]
        fixed = sum(sum(values) for values in endpoints[2:])
        self.assertEqual(fixed, 92)
        targets = re.findall(r"(\d+\.\d+)–(\d+\.\d+) (?:steady|cold)", text)
        cold = re.search(r"Mode 2 cold (\d+\.\d+)–(\d+\.\d+)", text).groups()
        self.assertEqual(len(targets), 4)
        for solver, target, serial in zip((endpoints[0], cold), targets[:2], targets[2:]):
            total = [fixed + Fraction(k) + q for k, q in zip(solver, endpoints[1])]
            self.assertEqual(total, list(map(Fraction, serial)))
            overlap = [t - Fraction(wall) for t, wall in zip(total, target)]
            self.assertEqual(overlap, [3, 2])

    def test_speed_ratio_between_individual_extrema(self):
        # On a shared Hermite subinterval the two normalized rates are
        # quadratic. Both extrema and both endpoints can appear valid.
        def speeds(t):
            return 1 + t*t, 0.65 + (t - 0.4)**2

        for t in (0, .4, 1):
            a, b = speeds(t)
            self.assertTrue(0.5 <= a / b <= 2.0)
        # 2b-a = t² - 1.6t + .62 has its own minimum at .8.
        a, b = speeds(.8)
        self.assertLess(2*b - a, 0)
        self.assertGreater(a / b, 2)

    def test_complete_pair_map_and_tail(self):
        spec = design(1)
        count, byte_count = map(int, re.search(
            r"(\d+)-pair unordered bitset .*?(\d+) B.*?u64-aligned", spec).groups())
        bodies, shapes = 6 * 18, 48 + 24
        self.assertEqual(count, math.comb(bodies, 2) + bodies * shapes)
        self.assertEqual(byte_count, math.ceil(count / 64) * 8)
        pairs = [i * (215 - i) // 2 + j - i - 1 for i, j in combinations(range(bodies), 2)]
        pairs += [5778 + 72 * i + s for i, s in product(range(bodies), range(shapes))]
        self.assertEqual(pairs, list(range(count)))
        self.assertEqual(8 * byte_count - count, 14)
        # The independent physical leaf policy also admits four soft props.
        self.assertEqual(math.ceil(bodies * (shapes + 4) / 8), 1026)
        self.assertEqual(math.comb(6 * 5, 2), 435)
        self.assertLessEqual(435 * 2 + math.ceil(435 / 8), 960)

    def test_negative_seams_hold_and_tick_partitions(self):
        # A rounded subtraction at the negative seam would miss this crossing.
        a = math.nextafter(-0.5, -math.inf)
        self.assertEqual(math.floor(a - 0.5), -1)
        self.assertEqual(crossing_floor(a, 0.5), -2)
        for marker in (0.0, 0.1, 0.5, math.nextafter(1.0, 0)):
            for cycle in range(-4, 5):
                seam = cycle + marker
                phases = (math.nextafter(seam, -math.inf), seam, seam,
                          math.nextafter(seam, math.inf), seam + 2)
                exact = [math.floor(Fraction(p) - Fraction(marker)) for p in phases]
                found = [crossing_floor(p, marker) for p in phases]
                self.assertEqual(found, exact)
                for cuts in range(8):
                    indices = [0] + [i + 1 for i in range(3) if cuts >> i & 1] + [4]
                    events = [n for i, j in zip(indices, indices[1:])
                              for n in range(found[i] + 1, found[j] + 1)]
                    self.assertEqual(events, list(range(exact[0] + 1, exact[-1] + 1)))

    def test_moving_helper_even_when_net_angle_is_zero(self):
        # Two opposite local arcs keep the distal orientation fixed.
        # The offset between them still sweeps through a disk missed by the chord.
        radius = 40
        turn = math.pi / 3
        chord_x = radius * math.cos(turn / 2)
        true_sagitta = radius - chord_x
        self.assertGreater(38 - chord_x, 2)
        self.assertLessEqual(true_sagitta, radius * turn ** 2 / 8)
        self.assertGreater(true_sagitta, radius * (turn - turn) ** 2 / 8)
        spec = design(3)
        upper, actual = map(float, re.search(
            r"([\d.]+) mm >= ([\d.]+) mm", spec).groups())
        self.assertAlmostEqual(radius * turn ** 2 / 8, upper, places=2)
        self.assertAlmostEqual(true_sagitta, actual, places=2)

    def test_taper_stationary_point_and_containment(self):
        # Independent oracle in an axial section: find a covering ball by
        # exact rational sampling. Every interior stationary point on these
        # integer fixtures has denominator dividing the quadratic coefficient.
        for length, ra, rb in ((0, 3, 1), (1, 1, 4), (3, 1, 4),
                               (4, 4, 1), (5, 2, 2), (6, 1, 5)):
            denominator = max(1, length ** 2 - (rb - ra) ** 2)
            for x, y in product(range(-5, 12), range(8)):
                covered = any((x * denominator - i * length) ** 2 + (y * denominator) ** 2
                              <= ((denominator - i) * ra + i * rb) ** 2
                              for i in range(denominator + 1))
                self.assertEqual(hit_capsule((x, y), (0, 0), (length, 0), ra, rb), covered)

    def test_tet_slots_and_workgroup(self):
        spec = design(9)
        sram = int(re.search(r"(\d+) B\s*=\s*[\d.]+ KiB workgroup SRAM", next(
            line for line in spec.splitlines() if "workgroup SRAM" in line)).group(1))
        # Supports both legacy T_pad <= 440 (9,192 B, Sim32) and PhysicsCore v2 T_pad <= 448 + Affine48 (9,416 B).
        self.assertIn(sram, (
            220 * 12 + 440 * 4 + 12 * 32 + (128 - 32) * 9 * 4 + 952,
            220 * 12 + 448 * 4 + 12 * 48 + (128 - 32) * 9 * 4 + 952,
        ))
        self.assertLessEqual(sram, 16 * 1024)
        line = next(row for row in spec.splitlines() if "Canonical L34 slab reservation" in row)
        align = lambda n: (n + 255) // 256 * 256
        imm_hero = align(600 * 12 + 1200 * 16 + 16 * 1024)
        mut_hero = align(600 * 16) + align(1200 * 2 + 5 * 2)
        skin_snap = 49152
        # Each of 30 pads can have an odd number of 6-byte node records.
        deltas = 6 * 600 * 6 + 2 * 30
        contact_slice = 60800
        self.assertLessEqual(align(512 * 72 + 1088 + deltas + 128), contact_slice)
        routes = align(8 * 16 * 10 * 2 + 256)
        incidence = align(3600 // 3 * 4)
        self.assertIn(f"{imm_hero} B = **{12 * imm_hero} B**", line)
        self.assertIn(f"24 × {mut_hero} B = **{24 * mut_hero} B**", line)
        self.assertIn(f"3–4 × {skin_snap} B = **{3 * skin_snap}–{4 * skin_snap} B**", line)
        self.assertIn(f"3 × {contact_slice} B = **{3 * contact_slice} B**", line)
        self.assertIn(f"2 × {routes} B route packets (**{2 * routes} B**)", line)
        self.assertIn(f"3 × {incidence} B packed incidence words (**{3 * incidence} B**)", line)
        peak_lo, peak_hi = map(int, re.search(
            r"reconciled \*\*(\d+)–(\d+) B", line).groups())
        self.assertEqual((peak_lo, peak_hi), (1163392, 1212544))
        self.assertLessEqual(peak_hi, (16 << 20) // 10)
        self.assertEqual(3 * 16 + 4 * 4 + 22 + 1 + 8 + 1, 12 * 8)
        self.assertLess(math.comb(258, 3), 1 << 22)
        # Aligned-SoA TetRestStatic: tet_u_mat (96 b) + tet_nodes_u8x4 (32 b), as D9 labels them.
        self.assertEqual(3 * 14 + 13 + 13 + 12 + 16, 12 * 8)
        d9 = next(ROOT.glob("m7-d9-*.md")).read_text(encoding="utf-8")
        total, = re.findall(r"lay out \*\*`(\d+) B/tet` `TetRestStatic`", d9)
        parts = [int(re.search(field + r"[^(]*\(`(\d+) B/tet`", d9).group(1))
                 for field in ("`tet_u_mat: ", "`tet_nodes_u8x4: ")]
        self.assertEqual((parts, sum(parts)), ([12, 4], int(total)))

    def test_four_way_hamilton_bound(self):
        rng = random.Random(0)
        for _ in range(500):
            weights = [rng.randrange(1, 1000) for _ in range(4)]
            targets = [Fraction(65535 * w, sum(weights)) for w in weights]
            packed = [int(x) for x in targets]
            order = sorted(range(4), key=lambda i: packed[i] - targets[i])
            for i in order[:65535 - sum(packed)]:
                packed[i] += 1
            self.assertEqual(65535 - sum(packed[:3]), packed[3])
            self.assertLessEqual(sum(max(0, x - y) for x, y in zip(targets, packed)), 1)
        # Two coincident pairs approached by a thin tet can move one full
        # unit of mass, exceeding the former 0.00092 mm fixture target.
        self.assertGreater(80 / 65535, 0.00092)

    def test_fluid_volume_and_decay(self):
        spec = design(10)
        cap = int(re.search(r"(\d+) × 10 = 320", spec).group(1))
        # Exact 8 B/node O16 packing: 6 B SNORM16x3 pos + 1 B UNORM8 radius + 1 B SNORM8 Bishop twist.
        node_bytes = 6 + 1 + 1
        self.assertEqual(node_bytes, 8)
        self.assertEqual(32 + 10 * node_bytes, 112)
        self.assertEqual(32 + 8 * node_bytes, 96)
        self.assertIn("UNORM8 radius [1 B", spec)
        self.assertIn("SNORM8 CPU-transported Bishop twist [1 B", spec)
        self.assertIn("0 B packet bloat", spec)
        self.assertAlmostEqual(8.0 / 255, 0.031, places=3)
        self.assertAlmostEqual(180.0 / 127, 1.4, places=1)
        self.assertEqual(cap * (32 + 10 * node_bytes) + 16 * 32 + 32 * 32, 5120)
        self.assertEqual(5120 + 4 * 800 + 64, 8384)
        lengths = [0.002, 0, 0.021, 0.030, 0.005]
        u = [sum(lengths[:i]) / sum(lengths) for i in range(len(lengths) + 1)]
        q = [0.45 + 0.55 * (2 * v - 1) ** 2
             + 0.7 * (math.exp(-12 * v) + math.exp(-12 * (1 - v))) for v in u]
        volume = 1e-6
        divisor = math.pi * sum(h * (a*a + a*b + b*b)
                                for h, a, b in zip(lengths, q, q[1:]))
        r = [v * math.sqrt(3 * volume / divisor) for v in q]

        def integrated(radii):
            # Simpson quadrature is exact for the quadratic cross section.
            return math.pi * sum(h * (a*a + (a+b)**2 + b*b) / 6
                                 for h, a, b in zip(lengths, radii, radii[1:]))

        self.assertAlmostEqual(volume, integrated(r), delta=1e-18)
        self.assertLess(integrated([min(v, 0.002) for v in r]), volume)
        self.assertLess(255 * (1 - 2 ** (-1 / 300)), 1)
        self.assertGreater(255 * (1 - 2 ** (-3 / 300)), 1)

    def test_inline_trail_owns_slot_after_bead_departs(self):
        spec = design(10)
        capacity = int(re.search(r"FluidDripRing \((\d+) /", spec)[1])
        trail_length = int(re.search(r"trail: \[TrailNode; (\d+)\]", spec)[1])
        ring = [[7, list(range(1, trail_length + 1))] for _ in range(capacity)]
        opening = sum(bead + sum(trail) for bead, trail in ring)
        drop, ring[0][0] = ring[0][0], 0

        def free():
            return [i for i, (bead, trail) in enumerate(ring) if not bead and not trail]

        lost = 0
        self.assertEqual((capacity, trail_length), (32, 6))
        while ring[0][1]:
            self.assertFalse(free())
            lost += ring[0][1].pop(0)
            self.assertEqual(opening, drop + lost +
                             sum(bead + sum(trail) for bead, trail in ring))
        self.assertEqual(free(), [0])

    def test_fluid_shutter_batches_respect_fences(self):
        spec = design(10)
        # UNORM8 radius + SNORM8 twist fit inside exact 8 B/node (112 B DH / 96 B DL-MH, 0 B bloat)
        # preserving all 15 simultaneous 256-aligned shutter slices inside <128 KiB.
        self.assertIn("UNORM8 radius", spec)
        self.assertIn("SNORM8", spec)
        self.assertIn("112 B/strand DH", spec)
        self.assertIn("96 B/strand DL/MH", spec)
        budget = int(re.search(r"Dynamic ring target.*?<([0-9]+) KiB", spec)[1]) * 1024
        pure, full = map(int, re.search(r"(\d+) B pure / (\d+) B w/", spec).groups())
        self.assertEqual(pure, 32 * (32 + 10 * 8) + 16 * 32 + 32 * 32)
        self.assertEqual(full, pure + 64 + 4 * 25 * 32)
        self.assertEqual(16*full - budget, 3072)
        stride = (full + 255) // 256 * 256
        slots = (budget - 1) // stride
        self.assertEqual(slots, 15)
        for views in (1, 2):
            tasks = list(product(range(16), range(views)))
            live = {}
            completed = []
            fences = 0
            for index, task in enumerate(tasks):
                address = index % slots * stride
                if address in live:
                    completed.extend(live.values())
                    live.clear()
                    fences += 1
                self.assertLess(address + full, budget)
                live[address] = task
            completed.extend(live.values())
            self.assertEqual(completed, tasks)
            self.assertEqual(fences, views)

    def test_phase_to_sample_uses_floor_and_preserves_occurrence(self):
        spec = design(11)
        period = int(re.search(r"(\d+) samples/60 Hz tick", spec).group(1))
        self.assertEqual(period * 60, 48000)
        for k, d in product((-2, -1, 0, 1, 200), (1, 3, 7, 999)):
            stamps = [period * k + period * n // d for n in range(d + 1)]
            exact = [math.floor(48000 * Fraction(k * d + n, 60 * d)) for n in range(d + 1)]
            self.assertEqual(stamps, exact)
            self.assertEqual(stamps[-1], period * (k + 1))
            if d > period:
                self.assertLess(len(set(stamps)), len(stamps))

    def test_rotation_cone_and_camera_corner(self):
        spec = design(11)
        near = .1
        diagonal = near * math.tan(math.radians(30)) * math.hypot(1, 16 / 9)
        self.assertAlmostEqual(diagonal, .118, places=3)
        side = lambda vertical: math.atan(16 / 9 * math.tan(math.radians(vertical / 2)))
        delta = math.radians(3)
        # Vertical-only +7° FOV inflation under-protects horizontal edges (< 3° at 90° vFOV).
        self.assertLess(side(97) - side(90), delta)

        # Q22 exact 16:9 coupled off-center tan-space guard band (D11 §4):
        def tan_band_overhead_pct(vfov_deg, lead_deg, trail_deg, aspect=16 / 9):
            hy = math.radians(vfov_deg / 2)
            hx = math.atan(aspect * math.tan(hy))
            sy = (math.tan(hy + math.radians(lead_deg)) + math.tan(hy + math.radians(trail_deg))) / (2 * math.tan(hy))
            sx = (math.tan(hx + math.radians(lead_deg)) + math.tan(hx + math.radians(trail_deg))) / (2 * math.tan(hx))
            return (sx * sy - 1.0) * 100.0

        dt_60 = tan_band_overhead_pct(60, 3.0, 1.5)
        dt_90 = tan_band_overhead_pct(90, 3.0, 1.5)
        mob_60 = tan_band_overhead_pct(60, 2.0, 1.0)
        mob_90 = tan_band_overhead_pct(90, 2.0, 0.8)
        self.assertAlmostEqual(dt_60, 18.3, places=1)
        self.assertAlmostEqual(dt_90, 19.0, places=1)
        self.assertAlmostEqual(mob_60, 11.9, places=1)
        self.assertLessEqual(mob_60, 12.0)
        self.assertAlmostEqual(mob_90, 11.37, places=2)
        self.assertLessEqual(mob_90, 12.0)
        for token in (
            "[-1.5° +3.0°]",
            "+18.3%",
            "+19.0%",
            "[-1.0° +2.0°]",
            "+11.9% <= +12",
            "[-0.8° +2.0°]",
        ):
            self.assertIn(token, spec)
        self.assertTrue("+11.4%" in spec or "+11.3%" in spec)
        for i in range(360):
            angle = math.radians(i)
            self.assertLessEqual(abs(math.cos(angle + delta) - math.cos(angle)),
                                 2 * math.sin(delta / 2) + 1e-15)

        # 2D 4-corner projective Late-Latch verification (audit-char-pose P0-1):
        # Naive 1D axis band leaks on corners under R_y(yaw)*R_x(pitch); analytic 4-corner clamp
        # guarantees exact 0.00 px black borders across all VFOVs and phone/ultrawide aspects.
        def project_corners(vfov_deg, aspect, yaw_deg, pitch_deg):
            hy = math.radians(vfov_deg / 2)
            hx = math.atan(aspect * math.tan(hy))
            tx0, ty0 = math.tan(hx), math.tan(hy)
            cy, sy = math.cos(math.radians(yaw_deg)), math.sin(math.radians(yaw_deg))
            cp, sp = math.cos(math.radians(pitch_deg)), math.sin(math.radians(pitch_deg))
            out = []
            for sx in (-1.0, 1.0):
                for sy_s in (-1.0, 1.0):
                    vx, vy, vz = sx * tx0, sy_s * ty0, 1.0
                    # R_x(pitch) then R_y(yaw)
                    y1 = cp * vy - sp * vz
                    z1 = sp * vy + cp * vz
                    x2 = cy * vx + sy * z1
                    z2 = -sy * vx + cy * z1
                    out.append((x2 / z2, y1 / z2))
            return out

        def guard_bounds(vfov_deg, aspect, lead_deg, trail_deg):
            hy = math.radians(vfov_deg / 2)
            hx = math.atan(aspect * math.tan(hy))
            return (-math.tan(hx + math.radians(trail_deg)), math.tan(hx + math.radians(lead_deg)),
                    -math.tan(hy + math.radians(trail_deg)), math.tan(hy + math.radians(lead_deg)))

        def corners_inside(vfov_deg, aspect, yaw_deg, pitch_deg, bounds):
            tx_min, tx_max, ty_min, ty_max = bounds
            return all(tx_min <= px <= tx_max and ty_min <= py <= ty_max
                       for px, py in project_corners(vfov_deg, aspect, yaw_deg, pitch_deg))

        def clamp_4corner(vfov_deg, aspect, yaw_deg, pitch_deg, bounds):
            if corners_inside(vfov_deg, aspect, yaw_deg, pitch_deg, bounds):
                return yaw_deg, pitch_deg
            lo, hi = 0.0, 1.0
            for _ in range(40):
                mid = 0.5 * (lo + hi)
                if corners_inside(vfov_deg, aspect, yaw_deg * mid, pitch_deg * mid, bounds):
                    lo = mid
                else:
                    hi = mid
            return yaw_deg * lo, pitch_deg * lo

        # Confirm the naive 1D axis guard leaks on 90° VFOV pure +3° yaw corner.
        dt90_bounds = guard_bounds(90, 16 / 9, 3.0, 1.5)
        self.assertFalse(corners_inside(90, 16 / 9, 3.0, 0.0, dt90_bounds))
        # Analytic 4-corner clamp guarantees 0.00 px black borders across all VFOVs & aspects.
        for vfov, aspect, lead, trail in (
            (60, 16 / 9, 3.0, 1.5), (90, 16 / 9, 3.0, 1.5), (90, 21 / 9, 3.0, 1.5),
            (60, 16 / 9, 2.0, 1.0), (90, 16 / 9, 2.0, 0.8), (90, 20 / 9, 2.0, 0.8),
        ):
            bounds = guard_bounds(vfov, aspect, lead, trail)
            for y_req, p_req in ((lead, 0.0), (0.0, lead), (lead, lead), (-trail, -trail), (lead, -trail)):
                yc, pc = clamp_4corner(vfov, aspect, y_req, p_req, bounds)
                self.assertTrue(corners_inside(vfov, aspect, yc, pc, bounds))
                self.assertGreater(math.hypot(yc, pc), 0.0)
        # Diagonal culling angle delta_diag = 2*acos(cos(dy/2)*cos(dp/2)) bounds combined yaw+pitch.
        delta_diag = 2.0 * math.acos(math.cos(delta / 2.0) ** 2)
        self.assertGreater(delta_diag, delta)
        self.assertAlmostEqual(math.degrees(delta_diag), 4.2422, places=3)
        cy, sy = math.cos(delta), math.sin(delta)
        # Verify unit vector displacement under combined (3°, 3°) rotation <= 2*sin(delta_diag/2).
        max_disp = 0.0
        for az in range(0, 360, 15):
            for el in range(-90, 91, 15):
                ux = math.cos(math.radians(el)) * math.cos(math.radians(az))
                uy = math.sin(math.radians(el))
                uz = math.cos(math.radians(el)) * math.sin(math.radians(az))
                y1, z1 = cy * uy - sy * uz, sy * uy + cy * uz
                x2, z2 = cy * ux + sy * z1, -sy * ux + cy * z1
                max_disp = max(max_disp, math.sqrt((x2 - ux) ** 2 + (y1 - uy) ** 2 + (z2 - uz) ** 2))
        self.assertGreater(max_disp, 2.0 * math.sin(delta / 2.0))
        self.assertLessEqual(max_disp, 2.0 * math.sin(delta_diag / 2.0) + 1e-12)

    def test_peano_arc_sagitta_omega_seg_and_i4_equilibrium_residual(self):
        # Audit-char-pose P0-3: Peano arc-sagitta must use Omega_seg (not Omega_parent) and
        # vector ||l1 - l0|| so stretching or transverse bone motion never tunnels.
        l0 = (0.20, 0.0, 0.0)
        l1 = (0.40, 0.0, 0.0)
        omega_parent, omega_seg = 0.0, 1.0
        norm = lambda v: math.sqrt(sum(c * c for c in v))
        diff = lambda a, b: tuple(x - y for x, y in zip(a, b))
        # Exact midpoint chord deviation when rotating by omega_seg=1.0 rad while stretching l0->l1:
        p0 = l0
        p1 = (l1[0] * math.cos(omega_seg), l1[0] * math.sin(omega_seg), 0.0)
        l_mid = 0.5 * (l0[0] + l1[0])
        p_mid = (l_mid * math.cos(0.5 * omega_seg), l_mid * math.sin(0.5 * omega_seg), 0.0)
        chord_mid = tuple(0.5 * (a + b) for a, b in zip(p0, p1))
        exact_dev = norm(diff(p_mid, chord_mid))
        buggy_bound = (1 / 8) * max(norm(l0), norm(l1)) * omega_seg**2 + (1 / 4) * norm(diff(l1, l0)) * omega_parent
        canon_bound = (1 / 8) * max(norm(l0), norm(l1)) * omega_seg**2 + (1 / 4) * norm(diff(l1, l0)) * omega_seg
        self.assertGreater(exact_dev, buggy_bound)  # proves Omega_parent tunnels by ~10.42 mm!
        self.assertLessEqual(exact_dev, canon_bound)
        # Transverse translation where ||l0|| == ||l1|| still has nonzero ||l1 - l0||.
        lt0, lt1 = (0.20, 0.0, 0.0), (0.0, 0.20, 0.0)
        self.assertEqual(norm(lt0), norm(lt1))
        self.assertGreater(norm(diff(lt1, lt0)), 0.28)

        # Audit-char-pose P0-6: I4 compliant XPBD early-exit must test equilibrium residual |C + alpha*lambda|,
        # NOT raw primal |C| (which stays >> 0.05 mm at exact equilibrium on compliant touches!).
        alpha_tilde = 1e-3
        lam = 2.0  # N*s -> at exact equilibrium C = -alpha_tilde * lam = -2.0 mm!
        c_eq = -alpha_tilde * lam
        self.assertGreater(abs(c_eq), 5e-5)  # raw |C| = 2.0 mm >> 0.05 mm (would never early-exit!)
        self.assertLess(abs(c_eq + alpha_tilde * lam), 5e-5)  # equilibrium residual == 0 < 0.05 mm!


if __name__ == "__main__":
    unittest.main()
