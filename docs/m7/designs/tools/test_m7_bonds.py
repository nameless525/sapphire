"""D23 SO1. Compare authorized hot tie thresholds, preserving directional identity."""
from fractions import Fraction
from pathlib import Path
from random import Random
from typing import NamedTuple
import sys
import unittest

if __package__:
    from .test_m7_social_masks import ORIGIN_SPAN, common_origin, restore_ties, stage_ties
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_social_masks import ORIGIN_SPAN, common_origin, restore_ties, stage_ties


Q = 1 << 16
FACTORS = (Q, 49152, 36864)  # Existing three-instant SO1 fixture, no extrapolation.
U64_MAX = (1 << 64) - 1
U128_MAX = (1 << 128) - 1
# 48-bit Barrett shift requires explicit u128 widening (ARM64 umulh / x86-64 mul r64):
# for |bound| <= 2^31 and f >= 1, n * m can exceed u64 (up to 2^79 << 2^128).
BARRETT_SHIFT = 48
BARRETT_RECIP = {f: ((1 << BARRETT_SHIFT) + f - 1) // f for f in FACTORS if f not in (0, Q)}

# Canonical 384 B Log-Shift Barrett LUT (SFDB_DECAY_LUT_V2):
#   F_SUB[32] (u32, 128 B) + M_SUB_48[32] (u64, 256 B) = 384 B ROM.
# Covers dt from 1 s to 100+ years without a sign flip. M_SUB_48 is the reciprocal of
# F_SUB, so it is exact only while halvings == 0. A halved factor is rounded, and its
# threshold cut needs one division by that rounded factor.
SFDB_F_SUB = tuple(int(round(Q * (2.0 ** (-sub / 32.0)))) for sub in range(32))
SFDB_M_SUB_48 = tuple(((1 << BARRETT_SHIFT) + f - 1) // f for f in SFDB_F_SUB)
SFDB_DECAY_LUT_V2_BYTES = len(SFDB_F_SUB) * 4 + len(SFDB_M_SUB_48) * 8  # 384 B exact


def log_shift_decompose(dt, rate_q24):
    """Decompose (dt, rate_q24) via widened integer math into (halvings, sub_index)."""
    if type(dt) is not int or dt < 0 or type(rate_q24) is not int or rate_q24 < 0:
        raise ValueError("invalid log-shift parameters")
    steps = (dt * rate_q24) >> 24  # u128 widening in native code: zero u32 overflow over 100+ yr
    halvings = min(steps >> 5, 17)
    sub = steps & 31
    return halvings, sub


def log_shift_factor(dt, rate_q24):
    """F_SUB[sub] / 2^halvings, rounded to nearest even as in D23 and the Rust kernel."""
    halvings, sub = log_shift_decompose(dt, rate_q24)
    if halvings >= 17:
        return 0
    f, half = SFDB_F_SUB[sub], (1 << halvings) >> 1
    f_eff, rem = f >> halvings, f & ((1 << halvings) - 1)
    if halvings and (rem > half or (rem == half and f_eff & 1)):
        f_eff += 1
    return f_eff


def log_shift_decay(x, dt, rate_q24):
    """Sign-safe Log-Shift half-life decay for arbitrary dt (0 s to 100+ yr)."""
    if not -32768 <= x <= 32767:
        raise ValueError("i16 axis out of range")
    return decay(x, log_shift_factor(dt, rate_q24))


def log_shift_threshold_cut(thresh, dt, rate_q24):
    """Smallest |x| with |decay(x)| >= thresh, by one exact division. i32::MAX if none."""
    if type(thresh) is not int or not 0 <= thresh <= 0xFFFF:
        raise ValueError("invalid threshold")
    f_eff = log_shift_factor(dt, rate_q24)
    if not thresh or not f_eff:
        return 0 if not thresh else (1 << 31) - 1
    cut = cutoff(boundary(thresh), f_eff)
    return cut if cut <= 32768 else (1 << 31) - 1


def log_shift_barrett_cutoff(bound, sub):
    """Exact signed ceiling ceil(bound / F_SUB[sub]) via M_SUB_48. Only for halvings == 0."""
    f = SFDB_F_SUB[sub]
    m = SFDB_M_SUB_48[sub]
    if f == Q:
        return -((-bound) >> 16)
    assert 0 <= m <= U64_MAX
    n = -bound
    if n >= 0:
        assert 0 <= n <= U64_MAX
        prod = n * m
        assert 0 <= prod <= U128_MAX
        return -(prod >> BARRETT_SHIFT)
    num = bound + f - 1
    assert 0 <= num <= U64_MAX
    prod = num * m
    assert 0 <= prod <= U128_MAX
    return prod >> BARRETT_SHIFT


def barrett_cutoff(bound, f):
    """Exact signed ceiling ceil(bound / f) via u128-widened Barrett mulhi LUT.

    Explicitly models native u128 widening ((n as u128 * m as u128) >> 48)
    (ARM64 umulh / x86-64 mul r64) and asserts operand/product bounds so
    64-bit overflow is impossible and Python arbitrary-precision int never hides UB.
    """
    m = BARRETT_RECIP[f]
    assert 0 <= m <= U64_MAX
    n = -bound
    if n >= 0:
        assert 0 <= n <= U64_MAX
        prod = n * m  # widened u128 product (ARM64 umulh / x86-64 mul r64)
        assert 0 <= prod <= U128_MAX
        return -(prod >> BARRETT_SHIFT)
    num = bound + f - 1
    assert 0 <= num <= U64_MAX
    prod = num * m
    assert 0 <= prod <= U128_MAX
    return prod >> BARRETT_SHIFT


def pr4_barrett_avx2_8lane(values, recip_u48):
    """Exact 8-lane 48-bit Barrett model (widened u128 product >> 48 across even + odd lanes).

    Replaces the buggy 32-bit Barrett shift ((v * r) >> 32), which suffered +1
    off-by-1 errors starting at v = 147,455 (f = 49,152) and v = 221,183 (f = 36,864).
    """
    if len(values) != 8:
        raise ValueError("expected 8 u32 lanes")
    out = [0] * 8
    m = recip_u48 & U64_MAX
    for lane in range(0, 8, 2):
        # Even lane (0, 2, 4, 6)
        v_even = values[lane] & 0xFFFFFFFF
        prod_even = v_even * m
        assert 0 <= prod_even <= U128_MAX
        out[lane] = prod_even >> BARRETT_SHIFT
        # Odd lane (1, 3, 5, 7)
        v_odd = values[lane + 1] & 0xFFFFFFFF
        prod_odd = v_odd * m
        assert 0 <= prod_odd <= U128_MAX
        out[lane + 1] = prod_odd >> BARRETT_SHIFT
    return tuple(out)


def factor(now, origin):
    if any(type(t) is not int or not 0 <= t < 1 << 64 for t in (now, origin)):
        raise ValueError("timestamp")
    if now - origin > ORIGIN_SPAN:
        return 0  # This fixture schema has lapsed after one origin window.
    if not 0 <= now - origin < len(FACTORS):
        raise ValueError("outside fixture")
    return FACTORS[now - origin]


def decay(x, f):
    """Widen before taking magnitude. Round magnitude, then restore sign."""
    if f == 0 or f == Q:
        return 0 if f == 0 else x
    whole, rem = divmod(abs(x) * f, Q)
    whole += rem > Q // 2 or (rem == Q // 2 and whole & 1)
    return -whole if x < 0 else whole


def boundary(k):
    return ((2 * k - 1) << 15) + (k & 1)


def cutoff(bound, f):
    # Signed ceiling, including negative half ties and cuts outside i16.
    return -((-bound) // f)


def permitted(image, backing, now, visible, axis, k):
    """Validate the entire owner, then consume its own pinned audience mask.

    The last field is true for a lane outside the shared decay lane, which is the most
    frequent origin of this range and is chosen again on every call.
    """
    rows = restore_ties(image, backing)
    if (type(visible) is not int or not 0 <= visible < 1 << len(rows)
            or type(k) is not int or not -32768 <= k <= 32767
            or type(axis) is not int or not 0 <= axis < 12):
        raise ValueError("query")
    # Validate the pinned range even when a lane is masked for this observer.
    for _, origin, _ in rows:
        factor(now, origin)
    common = common_origin(rows)
    shared_factor = factor(now, common)
    for i, (key, origin, axes) in enumerate(rows):
        if visible & (1 << i):
            single = origin != common
            f = factor(now, origin) if single else shared_factor
            yield key, axes[axis], f, single


def query(image, backing, now, visible, axis, k, *, grouped):
    """One pinned owner. No memo survives this call."""
    out = []
    products = divisions = 0
    cut = None
    seen = False
    bound = None
    for key, x, f, escape in permitted(image, backing, now, visible, axis, k):
        if f in (0, Q):
            passed = (0 if not f else x) >= k
        elif not grouped:
            products += 1
            passed = decay(x, f) >= k
        elif escape or not seen:
            # First authorized common lane and every exception use a product.
            if bound is None:
                bound = boundary(k)
            seen |= not escape
            products += 1
            passed = x * f >= bound
        else:
            if cut is None:
                divisions += 1
                cut = cutoff(bound, f)
            passed = x >= cut
        out.append((key, passed))
    return tuple(out), products, divisions


class SweepCost(NamedTuple):
    products: int
    divisions: int
    slot_probes: int


def sweep(requests, now, *, shared=False):
    """Frozen SO1 fixture. Each request carries a separately authorized mask.

    The two arithmetic slots live only for this call. No partial output on
    admission failure. Counters are for differential testing only.
    """
    slots = [None, None] if shared else ()
    products = divisions = probes = 0

    def lookup(f, k):
        nonlocal divisions, probes
        for i, entry in enumerate(slots):
            probes += 1
            if entry is None:
                divisions += 1
                cut = cutoff(boundary(k), f)
                slots[i] = (f, k, cut)
                return cut
            if entry[:2] == (f, k):
                return entry[2]
        return None  # Full. Keep both entries and use direct decay.

    results = []
    for image, backing, visible, axis, k in requests:
        out = []
        seen = False
        common_cut = None
        dense = None
        for key, x, f, escape in permitted(image, backing, now, visible, axis, k):
            if shared and dense is None:
                # At least three visible lanes. Clear the lowest bit twice.
                rest = visible & (visible - 1)
                dense = bool(rest & (rest - 1))
            cut = None
            if dense and f not in (0, Q):
                if escape:
                    cut = lookup(f, k)
                else:
                    if not seen:
                        common_cut = lookup(f, k)
                        seen = True
                    cut = common_cut
            if cut is None:
                products += f not in (0, Q)
                passed = decay(x, f) >= k
            else:
                passed = x >= cut
            out.append((key, passed))
        results.append(tuple(out))
    return tuple(results), SweepCost(products, divisions, probes)


def sweep_barrett(requests, now):
    """Promoted shared sweep + precomputed Barrett reciprocal LUT (0 divs, 0 products).

    BARRETT_RECIP holds the exact reciprocal of each of the three fixture factors, so
    barrett_cutoff requires 0 divisions. An arbitrary halved factor has no table entry
    and uses log_shift_threshold_cut. Here both dense and sparse requests
    resolve every lane via direct threshold comparison x >= cut with 0 axis
    products and 0 signed cutoff divisions. Exact parity against direct decay().
    """
    slots = [None, None]
    products = divisions = probes = 0

    def lookup(f, k):
        nonlocal probes
        for i, entry in enumerate(slots):
            probes += 1
            if entry is None:
                cut = barrett_cutoff(boundary(k), f)
                slots[i] = (f, k, cut)
                return cut
            if entry[:2] == (f, k):
                return entry[2]
        return barrett_cutoff(boundary(k), f)

    results = []
    for image, backing, visible, axis, k in requests:
        out = []
        seen = False
        common_cut = None
        for key, x, f, escape in permitted(image, backing, now, visible, axis, k):
            if f in (0, Q):
                passed = (0 if not f else x) >= k
            elif escape:
                passed = x >= lookup(f, k)
            else:
                if not seen:
                    common_cut = lookup(f, k)
                    seen = True
                passed = x >= common_cut
            out.append((key, passed))
        results.append(tuple(out))
    return tuple(results), SweepCost(products, divisions, probes)


def pinned(rows):
    exact = {key: (origin, axes) for key, origin, axes in rows}
    image = stage_ties(rows, exact)
    pins = {key: exact[key] for key, _, _, escape in image[1] if escape}
    assert restore_ties(image, pins) == rows
    return image, pins


def compare(rows, now, visible, axis=0, k=8):
    args = *pinned(rows), now, visible, axis, k
    reference = query(*args, grouped=False)
    trial = query(*args, grouped=True)
    assert reference[0] == trial[0]
    return reference, trial


def owner(source, count, mixed):
    # Full directed owners with ordinary, boundary and extreme signed values.
    values = (-32768, -13, 0, 9, 10, 13, 14, 32767)
    return tuple(((source, 1000 + lane, 7), int(mixed and lane == 1),
                  (values[lane % len(values)],) + (0,) * 11)
                 for lane in range(count))


def outlier(source, late=ORIGIN_SPAN + 1):
    """Five ties at `late`, except lane 1, which kept origin 0 and needs an exact record."""
    return tuple((key, 0 if lane == 1 else late, axes)
                 for lane, (key, _, axes) in enumerate(owner(source, 5, False)))


def comparison_rows():
    for name, owners, width, mixed, visible in (
            ("ML shared", 28, 32, False, (1 << 32) - 1),
            ("DA mixed", 160, 64, True, (1 << 64) - 1),
            ("DA sparse", 160, 64, True, 3)):
        requests = tuple((*pinned(owner(source, width, mixed)), visible, 0, 8)
                         for source in range(1, owners + 1))
        direct, base_cost = sweep(requests, 2, shared=False)
        trial, opt_cost = sweep_barrett(requests, 2)
        assert trial == direct
        note = (f"Resident sweep of {owners} owners × {width} ties. "
                + ("One exception each. " if mixed else "No exceptions. ")
                + ("Only two visible per owner. " if visible == 3 else "All visible. ")
                + "One axis ≥ 8. Shared sweep + Barrett reciprocal LUT (0 divs, 0 products). Exact parity.")
        yield "D23 " + name, "axis products", base_cost.products, opt_cost.products, note
        if name != "DA sparse":
            yield "D23 " + name, "signed cutoff divisions", base_cost.divisions, opt_cost.divisions, note


class Bonds(unittest.TestCase):
    def check_sweep(self, requests, now=2):
        direct, baseline = sweep(requests, now)
        trial, cost = sweep(requests, now, shared=True)
        self.assertEqual(trial, direct)
        self.assertEqual((baseline.divisions, baseline.slot_probes), (0, 0))
        return trial, baseline.products, cost

    def test_frozen_sweep_costs_and_saturation(self):
        for count, width, mixed, mask, products, expected in (
                (28, 32, False, (1 << 32) - 1, 896, (0, 1, 28)),
                (160, 64, True, (1 << 64) - 1, 10240, (0, 2, 480)),
                (160, 64, True, 3, 320, (320, 0, 0))):
            requests = tuple((*pinned(owner(s, width, mixed)), mask, 0, 8)
                             for s in range(1, count + 1))
            self.assertEqual(self.check_sweep(requests)[1:], (products, expected))
        # Both slots filled by the first owner. A full-table common miss
        # probes only once per owner, even if the rest of the range is dense.
        requests = tuple((*pinned(owner(s, 64, s == 1)), (1 << 64) - 1, 0, s)
                         for s in range(1, 161))
        self.assertEqual(self.check_sweep(requests)[1:], (10240, (10176, 2, 321)))

    def test_sweep_signed_ties_full_keys_and_fresh_slots(self):
        def request(source, origin, k):
            rows = tuple(((source, i + 10, 7), origin, (x,) + (0,) * 11)
                         for i, x in enumerate((-2, -6, -8)))
            return *pinned(rows), 7, 0, k

        a, b = request(1, 1, -2), request(2, 1, -1)
        c, d = request(3, 1, -4), request(4, 0, -4)
        for requests, expected in (((a, b), ((True, False, False), (False, False, False))),
                                   ((c, d), ((True, True, False), (True, True, True)))):
            trial, products, cost = self.check_sweep(requests)
            self.assertEqual((products, cost), (6, (0, 2, 3)))
            self.assertEqual(tuple(tuple(ok for _, ok in row) for row in trial), expected)
        self.assertEqual(self.check_sweep((a, b), now=1)[1:], (0, (0, 0, 0)))

    def test_sweep_masks_pins_and_per_owner_order(self):
        a = (*pinned(owner(1, 5, True)), 0b11101, 0, 8)
        b = (*pinned(owner(2, 5, True)), 0b11010, 0, 8)
        hidden = (*pinned(owner(3, 5, True)), 0, 0, 9)
        trial, products, cost = self.check_sweep((a, b, hidden))
        self.assertEqual((products, cost), (7, (0, 2, 4)))
        self.assertEqual(trial, ((((1, 1000, 7), False), ((1, 1002, 7), False),
                                  ((1, 1003, 7), False), ((1, 1004, 7), False)),
                                 (((2, 1001, 7), False), ((2, 1003, 7), False),
                                  ((2, 1004, 7), False)), ()))
        for bad in ((b[0], b[1], True, 0, 8), (b[0], b[1], 7, 0, True), (b[0], b[1], 0, 12, 8)):
            self.assertRaises(ValueError, sweep, (a, b, bad), 2, shared=True)
        self.assertEqual(self.check_sweep((a,))[2], (0, 1, 1))
        # Even a hidden tie outside the window of a later owner requires its own pin.
        a, b, hidden = ((*pinned(outlier(s)), mask, 0, 8) for s, mask in ((1, 29), (2, 26), (3, 0)))
        self.assertEqual([len(request[1]) for request in (a, b, hidden)], [1, 1, 1])
        self.check_sweep((a, b, hidden), now=ORIGIN_SPAN + 3)
        for pins in ({}, b[1]):
            with self.assertRaisesRegex(ValueError, "decay backing"):
                sweep((a, b, (hidden[0], pins, 0, 0, 8)), ORIGIN_SPAN + 3, shared=True)

    def test_sweep_differential_across_mixed_origins_and_axes(self):
        rng = Random(2302)
        for k in (-32768, -1, 0, 32767):
            requests = []
            expected = []
            for source in range(1, 33):
                axis, mask = rng.randrange(12), rng.getrandbits(16)
                rows = tuple(((source, 1000+j, 7), rng.randrange(3),
                              tuple(rng.randrange(-32768, 32768) for _ in range(12)))
                             for j in range(16))
                requests.append((*pinned(rows), mask, axis, k))
                expected.append(tuple((key, round(Fraction(axes[axis] * FACTORS[2-t], Q)) >= k)
                                      for j, (key, t, axes) in enumerate(rows) if mask >> j & 1))
            self.assertEqual(self.check_sweep(tuple(requests))[0], tuple(expected))

    def test_every_signed_base_and_both_sides_of_rounded_result(self):
        for f in (49152, 36864):
            for x in range(-32768, 32768):
                rounded = round(Fraction(x * f, Q))
                if decay(x, f) != rounded:
                    self.fail((x, f, rounded))
                for k in (rounded, rounded + 1):
                    b = boundary(k)
                    if (x >= cutoff(b, f)) != (rounded >= k) or (x * f >= b) != (rounded >= k):
                        self.fail((x, f, k))

    def test_tiny_factors_extremes_and_signed_midpoints(self):
        for f in (0, 1, Q // 2, Q - 1, Q):
            for x in (-32768, -32767, -5, -3, -1, 0, 1, 3, 5, 32767):
                value = round(Fraction(x * f, Q))
                self.assertEqual(decay(x, f), value)
                for k in (-32768, -32767, -2, -1, 0, 1, 2, 32767):
                    self.assertEqual(x * f >= boundary(k), value >= k)
                    if f:
                        self.assertEqual(x >= cutoff(boundary(k), f), value >= k)

    def test_directed_order_private_lanes_and_mixed_origins(self):
        rng = Random(2301)
        for n in (1, 2, 32, 64):
            for axis in range(12):
                rows = tuple(((3, j+4, 9), rng.randrange(3),
                              tuple(rng.randrange(-32768, 32768) for _ in range(12)))
                             for j in range(n))
                for mask in (0, (1 << n) - 1, rng.getrandbits(n)):
                    k = rng.randrange(-32768, 32768)
                    _, trial = compare(rows, 2, mask, axis, k)
                    expected = tuple((key, round(Fraction(axes[axis] * FACTORS[2-t], Q)) >= k)
                                     for j, (key, t, axes) in enumerate(rows) if mask >> j & 1)
                    self.assertEqual(trial[0], expected)

    def test_calendar_pause_change_resume_and_rollback(self):
        # Exercise seconds beyond a narrow clock wrap. Each U advances the
        # global numerator by Q, regardless of local realm or actor rate.
        start = (1 << 32) - 1
        rows = tuple((key, start, (13,) + axes[1:]) for key, _, axes in owner(1, 3, False))
        stamp = start, 0
        for flow, ticks, elapsed, eligible in ((1, 24, 0, True), (0, 2, 0, True),
                                               (6, 6, 1, True), (30, 2, 2, False)):
            jump, rem = divmod(stamp[1] + ticks * flow * Q * Q, 60 * Q * Q)
            stamp = stamp[0] + jump, rem
            self.assertEqual(stamp[0], start + elapsed)
            expected = tuple((key, eligible) for key, _, _ in rows)
            self.assertEqual(compare(rows, stamp[0], 7)[1][0], expected)
            if flow == 6:
                saved = stamp, stage_ties(rows, {})
        stamp, image = saved
        resumed = restore_ties(image, {})
        self.assertEqual(compare(resumed, stamp[0]+1, 7)[1][0], expected)
        self.assertTrue(compare(rows, stamp[0], 7)[1][0][0][1])
        self.assertEqual(decay(decay(13, FACTORS[1]), FACTORS[1]), 8)
        self.assertEqual(decay(13, FACTORS[2]), 7)

    def test_relocation_rebinds_ordinal_and_audience_before_reuse(self):
        # Same off9 under different anchors. Both slots are occupied.
        old = tuple(range(1, 1025))
        moved = list(old)
        moved[7], moved[519] = moved[519], moved[7]
        axes = (13,) + (0,) * 11
        rows = (((1, old[7], 17), 1, axes), ((1, old[519], 17), 0, axes))
        witness = old[7]

        def resolve(ids):
            ordered = tuple(sorted(rows, key=lambda row: ids.index(row[0][1])))
            visible = sum(1 << i for i, (key, _, _) in enumerate(ordered)
                          if key[1] == witness)
            return ordered, visible, compare(ordered, 2, visible)[1][0]

        before = resolve(old)
        after = resolve(moved)
        self.assertEqual((before[1], after[1]), (1, 2))
        self.assertEqual(before[2], ((rows[0][0], True),))
        self.assertEqual(after[2], before[2])
        self.assertEqual(compare(after[0], 2, before[1])[1][0], ((rows[1][0], False),))
        self.assertEqual(resolve(old), before)

    def test_edit_regroups_and_stale_pin_fails(self):
        late = ORIGIN_SPAN + 1
        rows = tuple((key, late if lane == 1 else 0, axes)
                     for lane, (key, _, axes) in enumerate(owner(1, 3, False)))
        self.assertEqual((pinned(rows)[0][0], list(pinned(rows)[1])), (0, [rows[1][0]]))
        old = rows[0]
        # An accepted edit one second later moves the epoch. Lane 2 now needs the record.
        new = (1, old[0][1], old[0][2]+1), late + 1, (decay(old[2][0], 0)+1,) + old[2][1:]
        edited = new, *rows[1:]
        pin = {rows[2][0]: rows[2][1:]}
        image = stage_ties(edited, pin)
        self.assertEqual(image[0], late)
        self.assertEqual(restore_ties(image, pin), edited)
        compare(edited, late + 2, 7)
        for key in ((1, 1002, 7+256), (1002, 1, 7), (1, 1514, 7)):
            self.assertRaises(ValueError, query, image, {key: rows[2][1:]},
                              late + 2, 7, 0, 8, grouped=True)
        for now in (-1, 0, late, late + 4, 1 << 64, True):
            self.assertRaises(ValueError, query, image, pin, now, 7, 0, 8, grouped=True)

    def test_counts(self):
        self.assertEqual([row[2:4] for row in comparison_rows()],
                         [(896, 0), (0, 0), (10240, 0), (0, 0), (320, 0)])

    def test_barrett_exhaustive_parity(self):
        for f in (49152, 36864):
            for k in range(-32768, 32768):
                b = boundary(k)
                expected = cutoff(b, f)
                self.assertEqual(barrett_cutoff(b, f), expected)
        # Verify 8-lane 48-bit Barrett directly against exact v // f (non-tautological!),
        # including the exact v = 147,455 / v = 221,183 values where 32-bit Barrett was off-by-1.
        for f in (49152, 36864):
            m = BARRETT_RECIP[f]
            lanes = (1077, 147455, 221183, 500000, 1048575, 16777215, 1000000000, 2147483647)
            got = pr4_barrett_avx2_8lane(lanes, m)
            self.assertEqual(got, tuple(v // f for v in lanes))
            # Verify odd lanes are never dropped/zeroed and match exact quotient.
            self.assertTrue(all(got[i] == lanes[i] // f for i in (1, 3, 5, 7)))
        for count, width, mixed, mask in (
                (28, 32, False, (1 << 32) - 1),
                (160, 64, True, (1 << 64) - 1),
                (160, 64, True, 3)):
            requests = tuple((*pinned(owner(s, width, mixed)), mask, 0, 8)
                             for s in range(1, count + 1))
            direct, _ = sweep(requests, 2, shared=False)
            trial, cost = sweep_barrett(requests, 2)
            self.assertEqual(trial, direct)
            self.assertEqual((cost.products, cost.divisions), (0, 0))

    def test_log_shift_barrett_384b_sign_safety_and_40_year_horizon(self):
        # Exact 384 B ROM table (32 * u32 + 32 * u64).
        self.assertEqual(SFDB_DECAY_LUT_V2_BYTES, 384)
        self.assertEqual(SFDB_F_SUB[0], Q)
        self.assertTrue(all(32768 < f <= Q for f in SFDB_F_SUB))
        # Sign-flip regression for f > 32767 (legacy signed mulhi_s16 inverted sign on f=49152).
        for f in (32768, 36864, 49152, 65535, Q):
            for x in (-32768, -1000, -1, 0, 1, 1000, 32767):
                d = decay(x, f)
                if x > 0:
                    self.assertGreaterEqual(d, 0)
                elif x < 0:
                    self.assertLessEqual(d, 0)
                else:
                    self.assertEqual(d, 0)
        # M_SUB_48 matches the exact cut for the 32 factors without a halving.
        for sub in range(32):
            f = SFDB_F_SUB[sub]
            for k in (-32768, -16384, -3, -2, -1, 0, 1, 2, 3, 16384, 32767):
                b = boundary(k)
                self.assertEqual(log_shift_barrett_cutoff(b, sub), cutoff(b, f))
        # One halving rounds the factor. The unhalved reciprocal, scaled by 2, is then wrong.
        self.assertEqual((SFDB_F_SUB[2], log_shift_factor(34, 1 << 24)), (62757, 31378))
        self.assertEqual(-((-2 * boundary(215) * SFDB_M_SUB_48[2]) >> BARRETT_SHIFT), 448)
        self.assertEqual(log_shift_threshold_cut(215, 34, 1 << 24), 449)
        # Cross-language vector: 44 steps give factor 25,268 and 206. Truncation gave 205.
        self.assertEqual((log_shift_factor(44, 1 << 24), log_shift_decay(533, 44, 1 << 24)), (25268, 206))
        for halvings in range(18):
            for sub in range(32):
                steps = 32 * halvings + sub
                f = log_shift_factor(steps, 1 << 24)
                self.assertEqual(f, 0 if halvings == 17 else round(Fraction(SFDB_F_SUB[sub], 1 << halvings)))
                for thresh in (0, 1, 2, 3, 8, 135, 136, 1000, 16384, 32767, 32768):
                    cut = log_shift_threshold_cut(thresh, steps, 1 << 24)
                    if cut <= 32768:
                        self.assertGreaterEqual(abs(decay(cut, f)), thresh)
                        self.assertTrue(cut == 0 or abs(decay(cut - 1, f)) < thresh)
                    else:
                        self.assertEqual(cut, (1 << 31) - 1)
                        self.assertLess(abs(decay(-32768, f)), thresh)
        # 40-year horizon (1,261,440,000 s) & 100-year horizon: zero u32 overflow, zero 18.13h cliff.
        year_sec = 365 * 86400
        # Half-life = 1 year => rate_q24 = round(32 * 2^24 / year_sec) = 17
        rate_1yr = round(32 * (1 << 24) / year_sec)
        self.assertEqual(log_shift_decay(10000, 0, rate_1yr), 10000)
        # At 18.13 hours (65,280 s), 1-year half-life bond barely decays (legacy linear LUT zeroed it!).
        at_18h = log_shift_decay(10000, 65280, rate_1yr)
        self.assertGreater(at_18h, 9900)
        # At 1 year, bond decays to ~50% (preserving sign for negative bonds too!).
        at_1yr_pos = log_shift_decay(10000, year_sec, rate_1yr)
        at_1yr_neg = log_shift_decay(-10000, year_sec, rate_1yr)
        self.assertTrue(4850 <= at_1yr_pos <= 5150)
        self.assertEqual(at_1yr_neg, -at_1yr_pos)
        # Exact 1 half-life (steps == 32) yields exact 5000 / -5000.
        self.assertEqual(log_shift_decay(10000, 32, 1 << 24), 5000)
        self.assertEqual(log_shift_decay(-10000, 32, 1 << 24), -5000)
        # At 40 years and 100 years, u128 widening handles dt cleanly without overflow or sign flip.
        self.assertEqual(log_shift_decay(32767, 40 * year_sec, rate_1yr), 0)
        self.assertEqual(log_shift_decay(-32768, 100 * year_sec, rate_1yr), 0)

    def test_hidden_pair_revisions_and_backing_have_exact_identity(self):
        now = ORIGIN_SPAN + 3
        rows = outlier(1)[:3]
        key, origin, axes = rows[1]
        pins = {key: (origin, axes)}
        epoch, hot = stage_ties(rows, pins)
        # A second revision for one target is history, not another lane.
        for bad in ((1, 1000, 8), (2, 1001, 7), (False, 1001, 7),
                    (1, 0xffffffff, 7), (1, 1001, 7.0), (1, 1001, 1 << 64)):
            with self.assertRaises(ValueError):
                stage_ties((rows[0], (bad, 0, axes)), {})
        for bad in ({(True, key[1], key[2]): (origin, axes)},
                    {key: (True, axes)}, {key: (origin, (axes[0], False) + axes[2:])}):
            with self.assertRaises(ValueError):
                query((epoch, hot), bad, now, 0, 0, 8, grouped=True)
        for bad in (hot+hot[:1], (hot[0], (key, axes, 0, 1), hot[2]), hot[:1]*65):
            with self.assertRaises(ValueError):
                query((epoch, bad), pins, now, 0, 0, 8, grouped=False)
        self.assertEqual(query((epoch, hot), pins, now, 0, 0, 8, grouped=True), ((), 0, 0))

    def test_invalid_range_even_when_hidden(self):
        rows = owner(1, 3, True)
        pin = {rows[1][0]: rows[1][1:]}
        image = stage_ties(rows, pin)
        self.assertRaises(ValueError, query, image, pin, 0, 1, 0, 8, grouped=True)
        for mask, axis, k in ((8, 0, 8), (True, 0, 8), (1, -1, 8), (1, 12, 8), (1, 0, 32768)):
            self.assertRaises(ValueError, query, image, pin, 2, mask, axis, k, grouped=True)
        for axes in ((3,), (True,) * 12, (-32769,) * 12, (32768,) * 12):
            self.assertRaises(ValueError, compare, ((rows[0][0], 0, axes),), 2, 0)


if __name__ == "__main__":
    unittest.main()
