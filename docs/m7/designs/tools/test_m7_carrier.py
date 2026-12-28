"""D1/D3/D8/D10 planar transport on the same exact crossings as D2 markers and D11 audio."""
from cmath import rect, phase
from dataclasses import dataclass
from fractions import Fraction
from math import cos, radians, sin
from pathlib import Path
import unittest


STEP = Fraction(60_000, 3600 * 60)
ONE = 10**18
D = 256 * ONE
DYADIC_BASE = 125 * (1 << 17)  # 16,384,000 exact (< 2^24; divides 1000, 256, and 1000*256)
DYADIC_UNIT_MILLI_Q8 = DYADIC_BASE // (1000 * 256)  # 64 exact sub-units per (1‰ * 1/256)
BUS = (13, 2, 7)  # support, generation, revision
# Two actors, patch, cloth point and opposing witnesses in one local frame.
LOCAL = (0j, 2+1j, 5+0j, 1-2j, 5+0j, 5+0.003j)


@dataclass(frozen=True)
class Frame:
    origin: complex
    rotation: complex

    def place(self, point):
        return self.origin + self.rotation * point

    def local(self, point):
        return (point - self.origin) / self.rotation


def bus(t):
    return Frame(float(STEP * t), rect(1, radians(15 * t / 60)))


def cut(previous, current):
    def relative(frame, root):
        return Frame(frame.local(root.origin), root.rotation / frame.rotation)

    a, b = relative(*previous), relative(*current)
    return abs(b.origin - a.origin) > 0.5 or abs(phase(b.rotation / a.rotation)) > radians(90)


class DyadicClockQ40_24:
    """Canonical FM-02 DyadicClockQ40_24: u64 (40-bit tick | 24-bit sub-base 125*2^17 = 16,384,000)."""

    def __init__(self, tick=0, frac=0):
        if not (0 <= tick < (1 << 40)) or not (0 <= frac < DYADIC_BASE):
            raise ValueError("invalid dyadic clock state")
        self.packed = (tick << 24) | frac

    @property
    def tick(self):
        return self.packed >> 24

    @property
    def frac(self):
        return self.packed & 0xFFFFFF

    def step(self, q, milli_rate=1000, credit=4):
        if (type(q) is not int or not 0 <= q <= 512
                or type(milli_rate) is not int or not 0 <= milli_rate <= 2000
                or type(credit) is not int or not 0 <= credit <= 4):
            raise ValueError("invalid dyadic step parameters")
        old_tick, old_frac = self.tick, self.frac
        delta_sub = milli_rate * q * DYADIC_UNIT_MILLI_Q8
        if delta_sub == 0:
            return []
        total_frac = old_frac + delta_sub
        crossed = 0
        while total_frac >= DYADIC_BASE:
            total_frac -= DYADIC_BASE
            crossed += 1
        if crossed > credit:
            raise OverflowError("owner crossing capacity")
        new_tick = old_tick + crossed
        if new_tick >= (1 << 40):
            raise OverflowError("dyadic 40-bit tick horizon")
        crossings = [
            (old_tick + i, Fraction(i * DYADIC_BASE - old_frac, delta_sub))
            for i in range(1, crossed + 1)
        ]
        self.packed = (new_tick << 24) | total_frac
        return crossings


class Placement:
    def __init__(self, subticks=0):
        self.now = subticks
        self.legacy = self.low = 0
        self.key = BUS
        self.path = lambda u: bus(0)
        self.binding = 1
        self.visible_from = 0
        self.pending = False
        self.solves = []
        self.loads = []
        self.unfit = []

    def release(self, q, path, keys=(BUS, BUS), fractured=False, held=False, loads=(), factor=ONE,
                carry=True, credit=4, cuts=()):
        """Consume one receipt within the pump's remaining owner-tick credit."""
        if (any(type(b) is not bool for b in (held, fractured, carry)) or
                type(q) is not int or not 0 <= q <= 512 or
                type(factor) is not int or not 0 <= factor <= 10**27 or
                type(credit) is not int or not 0 <= credit <= 4):
            raise ValueError("invalid clock or owner credit")
        start = self.now
        opening = 256 * self.legacy + self.low
        increment = 1000 * factor * q if carry else 0
        delta, remainder = divmod(opening + increment, D)
        end = start + delta
        if not 0 <= start <= end < 2**64:
            raise OverflowError("owner subtick horizon")
        if end // 1000 - start // 1000 > credit:
            raise OverflowError("owner crossing capacity")
        cuts = tuple(cuts)
        previous = -1
        for at, pair in cuts:
            if type(at) not in (int, Fraction) or not 0 <= at <= 1 or at < previous:
                raise ValueError("invalid carrier cut")
            previous = at
        if not carry:
            # No motion or fresh binding. Explicit cuts still invalidate stale output.
            fixed = self.path(1)
            self.path = lambda u: fixed
            self.visible_from = 0
            self.pending |= fractured or bool(cuts)
            return

        def valid(pair):
            return (path is not None and len(pair) == 2 and pair[0] == pair[1] and
                    all(type(key) is tuple and len(key) == 3 and
                        all(type(v) is int and 0 <= v < 2**64 for v in key) for key in pair))

        common = valid(keys)
        pending = self.pending or fractured or not common or keys[0] != self.key
        if held:
            fixed = self.path(1)
            path = lambda u: fixed
        key, binding = self.key, self.binding
        cursor = visible_from = 0
        solves, unfit, accepted = [], [], []
        by_tick = {}
        for k in range(start // 1000 + 1, end // 1000 + 1):
            distance = (1000 * k - start) * D
            if distance >= 2**128:
                raise OverflowError
            u = Fraction(distance - opening, increment)
            while cursor < len(cuts) and cuts[cursor][0] <= u:
                keys = cuts[cursor][1]
                common, pending = valid(keys), True
                cursor += 1
            if not common or (held and pending):
                unfit.append(k)
                continue  # A frozen placement cannot authorize a new plant.
            if pending:
                if binding == (1 << 64) - 1:
                    raise OverflowError("carrier binding exhausted")
                binding += 1
                visible_from = u
            solves.append((k, u, path(u), pending))
            by_tick[k] = binding, []
            key, pending = keys[0], False
        if cursor < len(cuts):
            # A cut after the last crossing survives even if the same key returns.
            pending = True
        if pending:
            fixed = self.path(1)
            path = lambda u: fixed
        elif not solves or solves[-1][1] != 1:
            path(1)  # Validate display tail before any mutation or load consumption.
        # Keep one-shot loads available for retry until every path sample succeeds.
        if solves and not held:
            for item in loads:
                if len(item) not in (2, 3):
                    continue
                tick, value = item[:2]
                # Legacy fixture pairs originate at the initial binding only.
                # Reassigning them on drain would revive stale pre-cut loads.
                source = 1 if len(item) == 2 else item[2]
                if (type(tick) is int and type(source) is int
                        and tick in by_tick and source == by_tick[tick][0]):
                    by_tick[tick][1].append(value)
            for _, values in by_tick.values():
                accepted.extend(values)
        # A failed later sample must never commit an earlier crossing.
        self.legacy, self.low = divmod(remainder, 256)
        self.now, self.path, self.pending, self.key = end, path, pending, key
        self.binding, self.visible_from = binding, visible_from
        self.solves.extend(solves)
        self.unfit.extend(unfit)
        self.loads.extend(accepted)

    def display(self, u):
        if type(u) not in (int, Fraction, float) or not 0 <= u <= 1:
            raise ValueError("outside confirmed carrier path")
        if self.pending or u < self.visible_from:
            return None
        frame = self.path(u)
        return tuple(map(frame.place, LOCAL)), frame.rotation * 1j


class Fluid:
    """D10 cut guard and inertial Verlet term for one planted strand."""
    def __init__(self):
        self.stage = Placement()
        self.views = [1, 1]
        self.endpoints = (0j, 0.125+0j)
        previous, current = bus(-4), bus(0)
        self.history = (previous.local(previous.place(0.05-0.01j)),
                        current.local(current.place(0.06-0.01j)))
        self.volume, self.loss = 7, 0
        self.puddle, self.mask = 3, (8, 4, 2)

    def release(self, i, *, camera=None, detached=False, shift=0, max_jump_m=0.5):
        if camera is not None:
            self.views[camera] = None
        before, missed = len(self.stage.solves), len(self.stage.unfit)
        self.stage.release(64, lambda u: bus(i + u), keys=() if detached else (BUS, BUS))
        if len(self.stage.unfit) != missed:
            # The invalidated owner still owes cleanup even without a new pose.
            self.loss += self.volume
            self.volume = 0
        for _, _, frame, invalid in self.stage.solves[before:]:
            if not self.volume:
                continue
            observed = (frame.place(0), frame.place(0.125 + shift))
            local = tuple(map(frame.local, observed))
            if invalid or any(abs(x-y) > max_jump_m for x, y in zip(local, self.endpoints)):
                self.loss += self.volume
                self.volume = 0
                continue
            self.endpoints = local
            prior, current = self.history
            self.history = current, current + (current - prior)


class FluidTests(unittest.TestCase):
    def test_camera_edit_and_redraw_do_not_cut_planted_fluid(self):
        control, edited = Fluid(), Fluid()
        for i in range(4):
            control.release(i)
            edited.release(i, camera=0 if i == 1 else None)
            for _ in range(2):
                self.assertEqual(edited.stage.display(1), control.stage.display(1))
            self.assertEqual(edited.history, control.history)
            self.assertAlmostEqual(edited.history[1], (0.07 if i == 3 else 0.06) - 0.01j)
            self.assertEqual((edited.volume, edited.loss, edited.puddle, edited.mask),
                             (7, 0, 3, (8, 4, 2)))
        self.assertEqual(edited.views, [None, 1])
        self.assertAlmostEqual(bus(4).origin, 10/9)
        self.assertAlmostEqual(edited.endpoints[1], 0.125)
        prior, current = edited.history
        self.assertAlmostEqual(current - prior, 0.01)
        self.assertAlmostEqual(bus(4).place(current) - bus(4).place(prior),
                               bus(4).rotation * 0.01)
        self.assertGreater(abs(bus(4).place(current) - bus(0).place(prior)), 1)

    def test_relative_jump_or_transient_detachment_retires_once(self):
        for shift, detached in ((0.5001, False), (0, True), (0.5001, True)):
            fluid = Fluid()
            for i in range(8):
                fluid.release(i, detached=detached and i == 1, shift=shift)
                if detached and i in (1, 2):
                    self.assertIsNone(fluid.stage.display(1))
                self.assertEqual((fluid.volume, fluid.loss), (7, 0) if i < 3 else (0, 7))
                self.assertEqual((fluid.puddle, fluid.mask), (3, (8, 4, 2)))

    def test_missing_at_crossing_retires_without_waiting_for_rebind(self):
        fluid = Fluid()
        original = fluid.history
        for i in range(12):
            fluid.release(i, detached=2 <= i <= 7)
            self.assertEqual((fluid.volume, fluid.loss), (7, 0) if i < 3 else (0, 7))
            self.assertEqual(fluid.history, original)
        self.assertEqual(fluid.stage.unfit, [1, 2])
        self.assertEqual(fluid.stage.solves, [(3, 1, bus(12), True)])


class CarrierTests(unittest.TestCase):
    def test_explicit_cut_suppresses_frozen_display_without_advancing(self):
        for cut in (dict(fractured=True), dict(cuts=((0, ()), (0, (BUS, BUS))))):
            stage = Placement()
            stage.release(256, None, carry=False, **cut)
            self.assertEqual((stage.now, stage.binding), (0, 1))
            self.assertIsNone(stage.display(1))
            stage.release(256, bus)
            self.assertEqual(stage.binding, 2)
            self.assertTrue(stage.solves[0][-1])
            for at in (float("nan"), -1, 2):
                self.assertRaises(ValueError, stage.display, at)

    def test_delayed_load_cannot_acquire_a_new_generation_on_drain(self):
        stage = Placement()
        stage.release(256, bus, fractured=True)
        stage.release(256, bus, loads=((2, 11), (2, 12, 1), (2, 13, 2.0),
                                      (2.0, 14, 2), (2, 15, 2, 1), (2, 16, 2)))
        self.assertEqual((stage.binding, stage.loads), (2, [16]))
        stage.release(256, bus, keys=(BUS, (13, 2.0, 7)))
        self.assertEqual(stage.unfit, [3])
        self.assertIsNone(stage.display(1))

    def test_cuts_match_exact_crossings_and_load_generation(self):
        # The second crossing is detached. A cut back to the same numeric key
        # does not grant the pre-cut load or make an earlier pose displayable.
        stage = Placement()
        stage.release(512, bus, factor=2*ONE,
                      cuts=((Fraction(1, 2), ()), (Fraction(3, 4), (BUS, BUS))),
                      loads=((3, 40, 2), (1, 10), (3, 30, 1), (2, 20), (4, 50, 2)))
        self.assertEqual(stage.unfit, [2])
        self.assertEqual([(k, reset) for k, _, _, reset in stage.solves],
                         [(1, False), (3, True), (4, False)])
        self.assertEqual(stage.loads, [10, 40, 50])
        self.assertIsNone(stage.display(Fraction(1, 2)))
        self.assertIsNotNone(stage.display(Fraction(3, 4)))
        self.assertEqual(stage.binding, 2)

    def test_tail_cuts_survive_float_alias_and_empty_receipt(self):
        stage = Placement()
        stage.release(1, bus, factor=1)
        stage.release(256, bus, cuts=((1, ()), (1, (BUS, BUS))))
        (_, u, _, reset), = stage.solves
        self.assertEqual((u, float(u), reset), (1-Fraction(1, D), 1.0, False))
        self.assertIsNone(stage.display(1))
        stage.release(0, bus)
        self.assertIsNone(stage.display(1))
        stage.release(256, bus, loads=((2, 7), (2, 8, 2)))
        self.assertTrue(stage.solves[-1][-1])
        self.assertEqual((stage.binding, stage.loads), (2, [8]))

    def test_tail_validation_and_cut_failure_leave_retry_intact(self):
        def missing_tail(u):
            if u == 1:
                raise ValueError("missing tail")
            return bus(u)

        for q in (0, 512):
            stage = Placement(250)
            before = vars(stage).copy()
            loads = iter(((1, 7),))
            with self.assertRaisesRegex(ValueError, "tail"):
                stage.release(q, missing_tail, loads=loads)
            self.assertEqual(vars(stage), before)
            stage.release(512, bus, loads=loads)
            self.assertEqual(stage.loads, [7])
        stage = Placement()
        for cuts in (((1, ()), (0, ())), ((0.5, ()),), ((2, ()),)):
            with self.assertRaises(ValueError):
                stage.release(256, bus, cuts=cuts)
        stage.binding = (1 << 64)-1
        with self.assertRaises(OverflowError):
            stage.release(512, bus, cuts=((1, (BUS, BUS)),))
        self.assertEqual((stage.now, stage.solves), (0, []))

    def test_horizon_and_pump_exhaustion_leave_opening_state_unchanged(self):
        def forbidden(u):
            self.fail("capacity must be checked before sampling")

        for stage, q, options in (
                (Placement(2**64 - 1000), 256, {}),
                (Placement(), 512, dict(factor=10**27)),
                (Placement(999), 1, dict(credit=0)),
                (Placement(), 512, dict(credit=1))):
            before = vars(stage).copy()
            with self.assertRaises(OverflowError):
                stage.release(q, forbidden, **options)
            self.assertEqual(vars(stage), before)
            self.assertFalse(stage.solves or stage.loads or stage.unfit)
        for q, factor in ((-1, ONE), (513, ONE), (True, ONE), (0, -1), (1, 10**27 + 1)):
            with self.assertRaises(ValueError):
                Placement().release(q, forbidden, factor=factor)

    def test_four_crossings_retry_and_one_pass_load_stream(self):
        stage = Placement()
        def cut_path(u):
            if u > Fraction(1, 2):
                raise ValueError("missing path suffix")
            return bus(u)

        before = stage.display(1)
        loads = iter([(4, 9), (1, 3), (4, 5), (3, 8)])
        with self.assertRaisesRegex(ValueError, "suffix"):
            stage.release(512, cut_path, factor=2*ONE, loads=loads)
        self.assertEqual(stage.display(1), before)
        self.assertEqual((stage.now, stage.legacy, stage.low), (0, 0, 0))
        self.assertFalse(stage.solves or stage.loads)
        stage.release(512, bus, factor=2*ONE, loads=loads)
        self.assertEqual([int(800*u) for _, u, _, _ in stage.solves], [200, 400, 600, 800])
        self.assertEqual(stage.loads, [3, 8, 9, 5])

    def test_no_carry_preserves_low_byte_and_stationary_display(self):
        stage = Placement()
        stage.release(1, bus, factor=1)
        stage.release(512, None, carry=False, loads=[(1, 3)], credit=0)
        self.assertEqual((stage.now, stage.legacy, stage.low), (0, 3, 232))
        self.assertEqual(stage.display(0), stage.display(1))
        self.assertEqual(stage.display(1)[0][0], bus(1).origin)
        stage.release(256, lambda u: bus(1 + u), credit=1)
        self.assertEqual(stage.loads, [])
        self.assertEqual(int(stage.solves[0][1] * 800), 799)

    def test_marker_and_bus_sample_the_same_crossing(self):
        for factor, q, c, expected, sample, rounded in (
                (ONE // 5, 61, 20, Fraction(60, 61), 786, 800),
                (ONE, 81, 3, Fraction(13, 81), 128, 129)):
            stage = Placement()
            for i in range(c + 1):
                start = stage.now
                stage.release(q, lambda u, i=i: bus(i + u), factor=factor)
            (tick, u, frame, reset), = stage.solves
            self.assertEqual((tick, u, frame, reset), (1, expected, bus(c + expected), False))
            self.assertEqual(divmod(800 * (c + u), 800)[0], c)
            self.assertEqual(int(800 * u), sample)
            shortcut = Fraction(1000 - start, stage.now - start)
            self.assertEqual(int(800 * shortcut), rounded)
            if q == 81:
                miss = abs(bus(c + shortcut).origin - frame.origin) * 1000
                self.assertAlmostEqual(miss, 0.249605, places=6)
                self.assertGreater(miss, 0.15)

    def test_all_positive_rates_from_zero(self):
        different = 0
        for q in range(1, 513):
            stage = Placement()
            c = 255 // q
            for _ in range(c + 1):
                start = stage.now
                stage.release(q, bus)
            tick, u, _, _ = stage.solves[0]
            self.assertEqual((tick, c + u), (1, Fraction(256, q)))
            shortcut = Fraction(1000 - start, stage.now - start)
            different += int(800 * u) != int(800 * shortcut)
        self.assertEqual(different, 207)

    def test_subdivide_before_audio_rounding_after_rate_change(self):
        stage = Placement()
        stage.release(81, bus)
        stage.release(512, lambda u: bus(1 + u))
        (_, a, _, _), (_, b, _, _) = stage.solves
        self.assertEqual((a, b), (Fraction(175, 512), Fraction(431, 512)))
        marker = a + (b - a) * Fraction(2, 3)
        self.assertEqual(marker, Fraction(1037, 1536))
        self.assertEqual(int(800 * marker), 540)
        self.assertEqual((int(800 * a) + 2 * int(800 * b)) // 3, 539)

    def test_shared_marker_offsets_match_rational_clock_for_large_denominators(self):
        # All legal Q8 rates including a hold. Keep the opening remainder and
        # phase across changes. Marker products can exceed u128 even for one tick.
        stage = Placement(999)
        wide = False
        for q in range(513):
            factor = 2 * ONE - q
            start = stage.now
            opening = 256 * stage.legacy + stage.low
            first = len(stage.solves)
            stage.release(q, bus, factor=factor)
            increment = 1000 * factor * q
            a, left = Fraction(0), 0
            right = (1000 - start % 1000) * D - opening
            for _, b, frame, _ in stage.solves[first:]:
                self.assertEqual(Fraction(right, increment), b)
                self.assertEqual(frame, bus(b))
                for n, d in ((0, 1), (1, 2), (2, 3), (2**64 - 2, 2**64 - 1), (1, 1)):
                    product = 800 * (left * d + (right - left) * n)
                    wide |= product >= 2**128
                    self.assertEqual(product // (increment * d),
                                     int(800 * (a + (b - a) * Fraction(n, d))))
                a, left, right = b, right, right + 1000 * D
            self.assertGreater(right, increment)
        self.assertTrue(wide)

    def test_low_byte_and_overflow_near_clock_horizon(self):
        end = (2**64 - 1) // 1000 * 1000
        self.assertGreater(end * D, 2**128)
        stage = Placement(end - 1000)
        # A very small positive step, a hold, then one full step.
        stage.release(1, bus, factor=1)
        stage.release(0, bus)
        self.assertEqual((stage.legacy, stage.low), (3, 232))
        stage.release(256, bus)
        (tick, u, _, _), = stage.solves
        self.assertEqual(tick * 1000, end)
        self.assertEqual(u, 1 - Fraction(1, D))
        self.assertEqual((int(800 * u), int(800 * float(u))), (799, 800))

    def test_quarter_rate_plant_every_receipt_and_redraw(self):
        stage = Placement()
        for i in range(4):
            stage.release(64, lambda u, i=i: bus(i + u))
            for u in (0, 0.5, 1, 1):
                points, normal = stage.display(u)
                theta = radians((i + u) / 4)
                origin = (i + u) * 5 / 18
                rotation = complex(cos(theta), sin(theta))
                for actual, local in zip(points, LOCAL):
                    self.assertLess(abs(actual - (origin + local * rotation)), 1e-12)
                self.assertAlmostEqual(points[5] - points[4], normal * 0.003)
                self.assertEqual(points[4], points[2])
            self.assertEqual(len(stage.solves), int(i == 3))
            self.assertEqual(stage.loads, [])
        self.assertAlmostEqual(bus(3).origin * 1000, 833.3333333)
        self.assertAlmostEqual(bus(4).origin * 1000, 1111.1111111)
        chord = (bus(0).place(5) + bus(4).place(5)) / 2
        miss_mm = abs(chord - bus(2).place(5)) * 1000
        self.assertAlmostEqual(miss_mm, 0.190385, places=6)
        self.assertGreater(miss_mm, 0.15)

    def test_fast_crossings_follow_actual_path_and_keep_display_tail(self):
        # Out and back in one receipt. Endpoint interpolation sees no motion.
        def path(u):
            return bus(2 * min(u, 1 - u))

        for start, expected in ((0, (0.5, 1)), (250, (0.375, 0.875))):
            stage = Placement(start)
            stage.release(512, path, loads=((2, 3),))
            self.assertEqual(stage.solves, [(k, u, path(u), False)
                                            for k, u in enumerate(expected, 1)])
            self.assertEqual(stage.display(1)[0], LOCAL)
            self.assertEqual(stage.loads, [3])

    def test_relative_cut_and_strict_thresholds(self):
        old = bus(0), bus(0)
        for t in (4, 400):
            self.assertFalse(cut(old, (bus(t), bus(t))))
        for dx, angle, expected in ((0.5, 90, False), (0.5001, 0, True), (0, 91, True)):
            self.assertEqual(cut(old, (bus(0), Frame(dx, rect(1, radians(angle))))), expected)
        # The rider stays world-fixed while a moving support slides past it.
        self.assertTrue(cut(old, (bus(4), bus(0))))

    def test_invalid_between_ticks_cannot_reappear_before_rebind(self):
        for invalid in (dict(fractured=True), dict(keys=(BUS, (14, 2, 7))),
                        dict(keys=((13, 3, 7),) * 2), dict(keys=((13, 2, 8),) * 2),
                        dict(path=None)):
            stage = Placement()
            stage.release(64, **{"path": bus, **invalid})
            stage.release(64, lambda u: bus(1 + u))
            self.assertIsNone(stage.display(1))
            self.assertEqual(stage.solves, [])
            stage.release(128, lambda u: bus(2 + u))
            self.assertEqual(stage.solves, [(1, 1, bus(3), True)])
            self.assertIsNotNone(stage.display(1))

    def test_incompatible_carriers_fail_at_crossing_without_banking_loads(self):
        stage = Placement()
        other = (14, 2, 7)
        stage.release(256, bus, keys=(BUS, other), fractured=True, loads=((1, 2),))
        self.assertEqual(stage.unfit, [1])
        self.assertIsNone(stage.display(1))
        self.assertEqual(stage.loads, [])
        stage.release(512, lambda u: bus(1 + u), keys=(other, other))
        self.assertEqual(stage.solves, [(2, 0.5, bus(1.5), True), (3, 1, bus(2), False)])
        self.assertEqual(stage.loads, [])

    def test_owner_pause_and_connected_physical_hold(self):
        stage = Placement()
        stage.release(0, bus)  # Clock alone paused.
        fixed = stage.display(1)
        self.assertNotEqual(fixed[0], LOCAL)
        stage.release(0, lambda u: bus(1 + u), held=True)
        stage.release(256, lambda u: bus(2 + u), held=True, loads=((1, 8),))
        self.assertEqual(stage.display(1), fixed)
        self.assertEqual(stage.solves, [(1, 1, bus(1), False)])
        stage.release(256, lambda u: bus(1 + u), loads=((2, 5),))
        self.assertEqual(stage.display(1)[0][0], bus(2).origin)
        self.assertEqual(stage.loads, [5])

    def test_changed_support_cannot_rebind_frozen_pose(self):
        stage = Placement()
        stage.release(256, bus, held=True, fractured=True)
        stage.release(256, bus, held=True)
        self.assertEqual((stage.unfit, stage.solves), ([1, 2], []))
        self.assertIsNone(stage.display(1))
        stage.release(256, bus)
        self.assertEqual(stage.solves, [(3, 1, bus(1), True)])

    def test_dyadic_clock_125x2_17_exact_divisors_and_horizon(self):
        # Canonical B = 125 * 2^17 = 16,384,000 (< 2^24) is exact for 1‰, Q8, and 1‰ * Q8.
        self.assertEqual(DYADIC_BASE, 16_384_000)
        self.assertLess(DYADIC_BASE, 1 << 24)
        self.assertEqual(divmod(DYADIC_BASE, 1000), (16_384, 0))
        self.assertEqual(divmod(DYADIC_BASE, 256), (64_000, 0))
        self.assertEqual(divmod(DYADIC_BASE, 1000 * 256), (64, 0))
        # Retired 15 * 2^20 lacked factor 5^3 = 125 and could not represent 1‰ exactly.
        self.assertNotEqual((15 * (1 << 20)) % 1000, 0)
        # 40-bit integer tick field gives >580-year continuous horizon at 60 Hz.
        years = (1 << 40) / (60 * 86400 * 365.25)
        self.assertGreater(years, 580.0)
        self.assertLess(years, 582.0)
        # 1‰ at Q8=256 (1.0x) crosses exactly once after 1,000 steps with 0 remainder.
        clk = DyadicClockQ40_24()
        crossings = []
        for _ in range(1000):
            crossings.extend(clk.step(256, milli_rate=1))
        self.assertEqual(crossings, [(1, Fraction(1, 1))])
        self.assertEqual((clk.tick, clk.frac), (1, 0))
        # 1‰ at Q8=1 (1/256x) crosses exactly once after 256,000 steps with 0 remainder.
        clk_min = DyadicClockQ40_24()
        for _ in range(255_999):
            self.assertEqual(clk_min.step(1, milli_rate=1), [])
        self.assertEqual(clk_min.step(1, milli_rate=1), [(1, Fraction(1, 1))])
        self.assertEqual((clk_min.tick, clk_min.frac), (1, 0))
        # Overflow guard at 40-bit horizon leaves state unchanged.
        edge = DyadicClockQ40_24(tick=(1 << 40) - 1, frac=0)
        with self.assertRaises(OverflowError):
            edge.step(256, milli_rate=1000)
        self.assertEqual((edge.tick, edge.frac), ((1 << 40) - 1, 0))
        # Verify architecture and D11 specs carry the canonical DyadicClockQ40_24 contract.
        designs_root = Path(__file__).resolve().parents[1]
        for rel in ("m7-architecture.md", "subsystems/01-character-and-physics/m7-d11-audio-camera-lod-tooling.md"):
            doc = (designs_root / rel).read_text(encoding="utf-8")
            self.assertIn("DyadicClockQ40_24", doc)
            self.assertIn("125 × 2^17 = 16,384,000", doc)

    def test_dyadic_clock_matches_rational_crossings_across_all_q8_and_milli_rates(self):
        # Exact parity with D = 256 * 10^18 rational Placement across all Q8 rates 1..512.
        for q in range(1, 513):
            clk = DyadicClockQ40_24()
            stage = Placement()
            c = 255 // q
            got = []
            for _ in range(c + 1):
                got.extend(clk.step(q, milli_rate=1000))
                stage.release(q, bus)
            self.assertEqual(got, [(k, u) for k, u, _, _ in stage.solves])
            dtick, du = got[0]
            self.assertEqual((dtick, c + du), (1, Fraction(256, q)))
        # Exact parity for 200‰ (q=61 -> 60/61), 1000‰ (q=81 -> 13/81), and rate-change subdivision.
        for milli, factor, q, c, expected in (
            (200, ONE // 5, 61, 20, Fraction(60, 61)),
            (1000, ONE, 81, 3, Fraction(13, 81)),
        ):
            clk = DyadicClockQ40_24()
            stage = Placement()
            got = []
            for i in range(c + 1):
                got.extend(clk.step(q, milli_rate=milli))
                stage.release(q, lambda u, i=i: bus(i + u), factor=factor)
            self.assertEqual(got, [(1, expected)])
            self.assertEqual(got[0][1], stage.solves[0][1])
        # Rate change: q=81 then q=512 produces exact (175/512, 431/512).
        clk = DyadicClockQ40_24()
        self.assertEqual(clk.step(81), [])
        self.assertEqual(clk.step(512), [(1, Fraction(175, 512)), (2, Fraction(431, 512))])


if __name__ == "__main__":
    unittest.main()
