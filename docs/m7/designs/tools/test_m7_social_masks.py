"""D21, D23 and D31. Derived ROM built from validated versions only.

Counters cover the stated logical reads/tests. No CPU or allocation credit.
A new root owns its own tables, even at equal sizes. Never persist a result
as authority for a subsequent decision.
"""
from bisect import bisect_left, bisect_right
from collections import Counter
from fractions import Fraction
from itertools import combinations
from random import Random
from typing import NamedTuple
import unittest


def set_bits(mask):
    while mask:
        yield (mask & -mask).bit_length() - 1
        mask &= mask - 1


def check_word(value, width):
    if type(value) is not int or not 0 <= value < 1 << width:
        raise ValueError("invalid mask")


class BoundMasks(NamedTuple):
    """The immutable row tuple represents the pinned generation."""
    rows: tuple
    masks: tuple


def action_columns(rows):
    if type(rows) is not tuple or len(rows) != 16:
        raise ValueError("action count")
    columns = [0] * 32
    for action, row in enumerate(rows):
        check_word(row, 32)
        for channel in set_bits(row):
            columns[channel] |= 1 << action
    return BoundMasks(rows, tuple(columns))


def action_changes(rows, columns, changed, forced):
    check_word(changed, 32)
    check_word(forced, 16)
    if forced == 65535 or not changed:
        return forced, 0
    # A fourth set bit is enough to select the original fixed-width loop.
    rest = changed
    for _ in range(3):
        rest &= rest - 1
    if rest or columns is None or columns.rows is not rows:
        return forced | sum(1 << i for i, row in enumerate(rows) if changed & row), 64
    charge = 0
    for channel in set_bits(changed):
        forced |= columns.masks[channel]
        charge += 2
    return forced, charge


def conjunction_page(predicates):
    """At most 64 pure (required, forbidden) conjunctions on 64 world tags."""
    if (type(predicates) is not tuple or not 1 <= len(predicates) <= 64
            or any(type(pair) is not tuple for pair in predicates)):
        raise ValueError("invalid page")
    used = 0
    for need, ban in predicates:
        check_word(need, 64)
        check_word(ban, 64)
        used |= need | ban
    # The two masks at each column mark the rows disqualified by 0 and 1.
    pairs = []
    for bit in set_bits(used):
        pairs.append(tuple(sum(1 << i for i, pair in enumerate(predicates) if pair[p] & (1 << bit))
                           for p in (0, 1)))
    return BoundMasks(predicates, (used, tuple(pairs)))


def page_refresh(rows, page, tags, dirty, previous):
    """Pure bits before dynamic filtering. Dirty set comes from the existing index."""
    check_word(tags, 64)
    check_word(dirty, len(rows))
    if page is not None and page.rows is not rows:
        # Neither the derived columns nor clean bits from the old page
        # establish eligibility after a replacement, even at the same size.
        page, previous, dirty = None, 0, (1 << len(rows)) - 1
    check_word(previous, len(rows))
    if not dirty:
        return previous, 0
    if page is not None and dirty == (1 << len(rows)) - 1:
        used, pairs = page.masks
        misses = 0
        for bit, masks in zip(set_bits(used), pairs):
            misses |= masks[(tags >> bit) & 1]
        return dirty & ~misses, 8 * (1 + len(pairs))
    charge = 0
    for i in set_bits(dirty):
        need, ban = rows[i]
        previous &= ~(1 << i)
        if tags & need == need and not tags & ban:
            previous |= 1 << i
        charge += 16
    return previous, charge


class DependencyTests(unittest.TestCase):
    def test_old_columns_do_not_survive_same_size_replacement(self):
        old = (0,) * 16
        new = (1,) + old[1:]
        self.assertEqual(action_changes(new, action_columns(old), 1, 0), (1, 64))
        self.assertRaises(ValueError, action_columns, list(old))
        page = conjunction_page(((0, 0), (1, 0)))
        for dirty in (0, 1, 2, 3):
            self.assertEqual(page_refresh(((1, 0), (0, 0)), page, 0, dirty, 1), (2, 32))
        self.assertRaises(ValueError, conjunction_page, ([1, 0],))

    def test_all_sparse_actors_and_dense_fallback(self):
        rng = Random(21031)
        rows = (0, 1 << 31, 0xffffffff) + tuple(rng.getrandbits(32) for _ in range(13))
        columns = action_columns(rows)
        self.assertEqual(2 * len(columns.masks), 64)
        for width in range(4):
            for bits in combinations(range(32), width):
                changed = sum(1 << n for n in bits)
                forced = rng.randrange(65535)
                normal = sum(1 << i for i, mask in enumerate(rows) if mask & changed)
                self.assertEqual(action_changes(rows, columns, changed, forced),
                                 (forced | normal, 2 * width))
        for changed in (15, 0xffffffff, 0x81000420):
            self.assertEqual(action_changes(rows, columns, changed, 0),
                             action_changes(rows, None, changed, 0))
        self.assertEqual(action_changes(rows, columns, 1, 65535), (65535, 0))
        self.assertRaises(ValueError, action_columns, (1 << 32,) + rows[1:])
        self.assertRaises(ValueError, action_changes, rows, columns, -1, 0)

    def test_page_rebuild_negative_edges_cooldowns_and_unchanged_winner(self):
        # One common bit, six variable bits and the very last tag. Last
        # row contradicts itself. Same shape after a content replacement.
        rows = tuple((1 << 63 | i << 1, 1) for i in range(63)) + ((1, 1),)
        for current in (rows, rows[::-1], rows[:17], ((0, 0),)):
            page = conjunction_page(current)
            active = old = 0
            full = (1 << len(current)) - 1
            for t, tags in enumerate([0, 1 << 63, 1 << 63, 1 << 63 | 2, 0, 1 << 63]
                                     + [(n & 127) | (n >> 7) << 63 for n in range(256)]):
                changed = tags ^ old
                dirty = full if t in (0, 5) else sum(
                    1 << i for i, (yes, no) in enumerate(current) if changed & (yes | no))
                active, cost = page_refresh(current, page, tags, dirty, active)
                expected = [i for i, (yes, no) in enumerate(current)
                            if yes & tags == yes and no & tags == 0 and i % 3 <= t]
                self.assertEqual([i for i in set_bits(active) if i % 3 <= t], expected)
                if t == 2:
                    self.assertEqual(cost, 0)
                old = tags
            if len(current) == 64:
                self.assertEqual(8 + 16 * len(page.masks[1]), 136)
                direct, base = page_refresh(current, None, old, full, 0)
                rebuilt, reads = page_refresh(current, page, old, full, 0)
                self.assertEqual((direct, base, reads), (rebuilt, 1024, 72))

    def test_dense_tag_page_and_single_invalidation(self):
        rows = tuple((1 << i, 0) for i in range(64))
        page = conjunction_page(rows)
        self.assertEqual(8 + 16 * len(page.masks[1]), 1032)
        self.assertEqual(page_refresh(rows, page, 1, 1, 0), (1, 16))
        self.assertEqual(page_refresh(rows, page, 1, (1 << 64) - 1, 0), (1, 520))
        self.assertRaises(ValueError, conjunction_page, rows + rows[:1])
        self.assertRaises(ValueError, conjunction_page, ((0, -1),))
        self.assertRaises(ValueError, page_refresh, rows[:1], None, 1, 2, 0)


class TieIndex(NamedTuple):
    order: tuple
    groups: tuple
    bounds: tuple


def tie_index(codes, bounds):
    """Build the SO1 inverse codebook, ranking by total interval width then code."""
    if (len(codes) != 64 or len(bounds) != 12 or any(len(axis) != 8 for axis in bounds)
            or any(len(row) != 12 for row in codes)):
        raise ValueError("shape")
    bounds = tuple(tuple(tuple(pair) for pair in axis) for axis in bounds)
    for axis in bounds:
        for lo, hi in axis:
            if type(lo) is not int or type(hi) is not int or not -32768 <= lo <= hi <= 32767:
                raise ValueError("interval")
    widths = []
    for code, row in enumerate(codes):
        width = 0
        for axis, selector in enumerate(row):
            check_word(selector, 3)
            lo, hi = bounds[axis][selector]
            width += hi - lo
        widths.append((width, code))
    order = tuple(code for _, code in sorted(widths))
    groups = [[0] * 8 for _ in range(12)]
    for rank, code in enumerate(order):
        for axis, selector in enumerate(codes[code]):
            groups[axis][selector] |= 1 << rank
    return TieIndex(order, tuple(map(tuple, groups)), bounds)


def closest(index, values):
    if len(values) != 12 or any(type(v) is not int or not -32768 <= v <= 32767 for v in values):
        raise ValueError("axis")
    order, groups, bounds = index
    candidates = (1 << 64) - 1
    tests = reads = 0
    for i, value in enumerate(values):
        possible = 0
        for selector, (lo, hi) in enumerate(bounds[i]):
            tests += 1
            if lo <= value <= hi:
                possible |= groups[i][selector]
                reads += 1
        candidates &= possible
        if not candidates:
            return None, tests, reads
    return order[(candidates & -candidates).bit_length() - 1], tests, reads


def direct_tie(codes, bounds, values, order=None):
    tests = 0
    matches = []
    for code in range(len(codes)) if order is None else order:
        row = codes[code]
        width = 0
        for axis, selector in enumerate(row):
            lo, hi = bounds[axis][selector]
            tests += 1
            if not lo <= values[axis] <= hi:
                break
            width += hi - lo
        else:
            if order is not None:
                return code, tests
            matches.append((width, code))
    return (min(matches)[1] if matches else None), tests


def check_pair(key):
    if (type(key) is not tuple or len(key) != 3
            or any(type(n) is not int or not 0 < n < 0xffffffff for n in key[:2])):
        raise ValueError("durable pair")
    check_word(key[2], 64)


def check_axes(axes):
    if (type(axes) is not tuple or len(axes) != 12
            or any(type(x) is not int or not -32768 <= x <= 32767 for x in axes)):
        raise ValueError("axis")


def check_pins(backing):
    # One owner's pinned projection. Validate before Python numeric equality
    # can alias a malformed key or value to an admitted integer.
    if type(backing) is not dict or len(backing) > 64:
        raise ValueError("decay backing")
    for key, row in backing.items():
        check_pair(key)
        if type(row) is not tuple or len(row) != 2:
            raise ValueError("decay backing")
        check_word(row[0], 64)
        check_axes(row[1])


ORIGIN_SPAN = (1 << 24) - 1  # HotSfdbOrigin24: whole seconds after the owner epoch, 194.18 days.


def owner_epoch(origins):
    """The origin whose window [E, E + span] holds the most ties, earliest on equal counts."""
    ordered = sorted(origins)
    return min(ordered, key=lambda e: (bisect_left(ordered, e) - bisect_right(ordered, e + ORIGIN_SPAN), e))


def common_origin(rows):
    """Most frequent origin, earliest on ties. A transient choice of one decay sweep, never saved."""
    counts = Counter(origin for _, origin, _ in rows)
    return min(counts, key=lambda t: (-counts[t], t))


def stage_ties(rows, backing):
    """One nonempty owner range. Keys include durable pair and full revision.

    The image is (epoch, lanes). A lane is (key, axes, u24 delta, escape). A tie outside
    the window has delta 0 and takes its origin from pinned exact backing.
    """
    if type(rows) is not tuple or not 1 <= len(rows) <= 64:
        raise ValueError("owner extent")
    check_pins(backing)
    targets = set()
    for key, origin, axes in rows:
        check_pair(key)
        check_word(origin, 64)
        check_axes(axes)
        if key[0] != rows[0][0][0] or key[1] in targets:
            raise ValueError("mixed source or duplicate current pair")
        targets.add(key[1])
    epoch = owner_epoch(origin for _, origin, _ in rows)
    hot = []
    for key, origin, axes in rows:
        escape = not 0 <= origin - epoch <= ORIGIN_SPAN
        if escape and backing.get(key) != (origin, axes):
            raise ValueError("decay backing")
        hot.append((key, axes, 0 if escape else origin - epoch, escape))
    return epoch, tuple(hot)


def restore_ties(image, backing):
    epoch, hot = image
    check_word(epoch, 64)
    if type(hot) is not tuple or not 1 <= len(hot) <= 64:
        raise ValueError("owner extent")
    check_pins(backing)
    rows = []
    for key, axes, delta, escape in hot:
        check_pair(key)
        check_word(delta, 24)
        if type(escape) is not bool:
            raise ValueError("decay flag")
        origin = epoch + delta
        if escape:
            if key not in backing or backing[key][1] != axes:
                raise ValueError("decay backing")
            origin = backing[key][0]
        rows.append((key, origin, axes))
    rows = tuple(rows)
    if stage_ties(rows, backing) != image:
        raise ValueError("decay layout")
    return rows


class HotTies:
    """Owner ranges that share one pool of exact escapes. An edit is accepted whole or deferred."""

    def __init__(self, capacity):
        self.capacity, self.images, self.escapes = capacity, {}, {}

    def rows(self, owner):
        return restore_ties(self.images[owner], self.escapes.get(owner, {}))

    def publish(self, owner, rows):
        exact = {key: (origin, axes) for key, origin, axes in rows}
        image = stage_ties(rows, exact)
        pins = {key: exact[key] for key, _, _, escape in image[1] if escape}
        others = sum(len(p) for o, p in self.escapes.items() if o != owner)
        if others + len(pins) > self.capacity:
            return False  # Defer. Nothing was written.
        self.images[owner], self.escapes[owner] = image, pins
        return True

    def edit(self, owner, lane, now, axes):
        rows = list(self.rows(owner))
        (source, target, revision), _, _ = rows[lane]
        rows[lane] = (source, target, revision + 1), now, axes
        return self.publish(owner, tuple(rows))


def escape_trace(owners, width, days=1000, intervals=(1, 7, 30, 60), seed=2306):
    """Peak simultaneous escapes of a synthetic edit trace, checked once a day.

    Equal shares of each owner's ties are edited after exponential gaps with these mean
    day counts. This is a model input. It is not measured play.
    """
    rng, day = Random(seed), 86_400
    ranges = [[[rng.randrange(day), 0, intervals[lane * len(intervals) // width]]
               for lane in range(width)] for _ in range(owners)]
    for ties in ranges:
        for tie in ties:
            tie[1] = tie[0] + rng.expovariate(1 / tie[2]) * day
    peak = 0
    for now in range(day, days * day + 1, day):
        total = 0
        for ties in ranges:
            for tie in ties:
                while tie[1] <= now:
                    tie[0] = int(tie[1])
                    tie[1] += rng.expovariate(1 / tie[2]) * day
            origins = [tie[0] for tie in ties]
            if max(origins) - min(origins) > ORIGIN_SPAN:
                epoch = owner_epoch(origins)
                total += sum(not epoch <= t <= epoch + ORIGIN_SPAN for t in origins)
        peak = max(peak, total)
    return peak


class HotOrigins(unittest.TestCase):
    def ties(self, *origins, source=1):
        return tuple(((source, 100 + i, 7), t, (i,) + (0,) * 11) for i, t in enumerate(origins))

    def test_window_edges_and_plane_bytes(self):
        base = 1 << 40
        for step, escape in ((0, False), (ORIGIN_SPAN, False), (ORIGIN_SPAN + 1, True)):
            rows = self.ties(base, base, base + step)
            exact = {key: (origin, axes) for key, origin, axes in rows}
            epoch, hot = stage_ties(rows, exact)
            self.assertEqual((epoch, hot[2][2:]), (base, (0 if escape else step, escape)))
            self.assertEqual(restore_ties((epoch, hot), exact), rows)
            if escape:
                self.assertRaises(ValueError, stage_ties, rows, {})
                self.assertRaises(ValueError, restore_ties, (epoch, hot), {})
        # A tie edited before the window opens escapes as well.
        rows = self.ties(base - 1, base + ORIGIN_SPAN, base + ORIGIN_SPAN)
        exact = {rows[0][0]: rows[0][1:]}
        self.assertEqual([lane[3] for lane in stage_ties(rows, exact)[1]], [True, False, False])
        self.assertEqual([3 * n for n in (896, 1856, 10240)], [2688, 5568, 30720])
        self.assertEqual((ORIGIN_SPAN * 100 + 43200) // 86400, 19418)

    def test_epoch_is_the_fullest_window_and_the_earliest_on_equal_counts(self):
        far = ORIGIN_SPAN + 1
        self.assertEqual(owner_epoch((0, 5, far, far + 5)), 0)       # 0 and 5 against far and far + 5.
        self.assertEqual(owner_epoch((0, 5, far, far + 5, far + 6)), far)
        self.assertEqual(owner_epoch((0, 5, far, far + 1)), 5)       # Three ties fit from 5.
        # The most frequent origin does not decide.
        self.assertEqual(owner_epoch((0, 0, far, far + 1, far + 2)), far)
        self.assertEqual(common_origin(self.ties(0, 0, far, far + 1, far + 2)), 0)
        rng = Random(2305)
        for _ in range(300):
            origins = [rng.randrange(3 * far) for _ in range(rng.randint(1, 12))]
            counts = {e: sum(e <= t <= e + ORIGIN_SPAN for t in origins) for e in origins}
            self.assertEqual(owner_epoch(origins), min(e for e in counts if counts[e] == max(counts.values())))

    def test_damaged_planes_and_flags_are_refused(self):
        rows = self.ties(10, 12, 10 + 2 * ORIGIN_SPAN)
        exact = {rows[2][0]: rows[2][1:]}
        epoch, hot = stage_ties(rows, exact)
        (key, axes, delta, _), gone = hot[1], hot[2]
        for lane in ((key, axes, delta, True), (key, axes, -1, False), (key, axes, 1 << 24, False),
                     (key, axes, delta, 0), (key, axes, True, False)):
            self.assertRaises(ValueError, restore_ties, (epoch, (hot[0], lane, gone)), exact)
        self.assertRaises(ValueError, restore_ties, (epoch, (*hot[:2], (*gone[:2], 1, True))), exact)
        # The record must name this pair, this full revision and these axes.
        (source, target, revision), (origin, axes) = rows[2][0], rows[2][1:]
        for bad in ({}, {(source, target, revision + 256): (origin, axes)}, {rows[2][0]: (origin, (3,) * 12)},
                    {(source, target + 1, revision): (origin, axes)}):
            self.assertRaises(ValueError, restore_ties, (epoch, hot), bad)
            self.assertRaises(ValueError, stage_ties, rows, bad)
        # The same origins under another epoch are not the canonical image.
        shifted = tuple((*lane[:2], lane[2] + (not lane[3]), lane[3]) for lane in hot)
        self.assertRaisesRegex(ValueError, "decay layout", restore_ties, (epoch - 1, shifted), exact)

    def test_full_escape_pool_defers_the_edit(self):
        pool, late = HotTies(1), 2 * ORIGIN_SPAN
        for source in (1, 2):
            self.assertTrue(pool.publish(source, self.ties(0, 0, 0, source=source)))
        self.assertTrue(pool.edit(1, 0, late, (9,) * 12))
        self.assertEqual(pool.rows(1)[0], ((1, 100, 8), late, (9,) * 12))
        before = pool.rows(2), dict(pool.images), dict(pool.escapes)
        self.assertFalse(pool.edit(2, 0, late, (9,) * 12))
        self.assertEqual((pool.rows(2), pool.images, pool.escapes), before)
        # Two more edits move the epoch. The tie that stays behind takes the one record.
        self.assertTrue(pool.edit(1, 1, late, (9,) * 12))
        self.assertEqual(list(pool.escapes[1]), [(1, 102, 7)])
        self.assertTrue(pool.edit(1, 2, late, (9,) * 12))
        self.assertTrue(pool.edit(2, 0, late, (9,) * 12))

    def test_thousand_day_trace_fits_the_escape_pools(self):
        peaks = {}
        for tier, owners, width, records in (("ML", 28, 32, 64), ("MH", 58, 32, 64), ("DA", 160, 64, 192)):
            peaks[tier] = escape_trace(owners, width)
            self.assertLessEqual(peaks[tier], records, tier)
        print("peak tie escapes in the synthetic 1,000-day trace:", peaks)


class ColdTies(unittest.TestCase):
    def test_hydration_preserves_independent_decay_origins(self):
        # One admissible schema for elapsed steps 0..2, nearest-even.
        def decay(axes, elapsed):
            factor = Fraction((65536, 49152, 36864)[elapsed], 65536)
            return tuple(round(v * factor) for v in axes)

        a = ((1, 2, 7), 0, (13,) + (0,) * 11)
        b = ((1, 3, 8), 1, (-13,) + (0,) * 11)
        c = ((1, 4, 9), 1, (2,) + (0,) * 11)
        cold = a, b, c
        # Mixed origins inside one window need no exact record.
        image = stage_ties(cold, {})
        self.assertEqual((image[0], [lane[2:] for lane in image[1]]), (0, [(0, False), (1, False), (1, False)]))
        # The same interval split by a read, save and reactivation.
        for now in (1, 1, 2):
            restored = restore_ties(image, {})
            self.assertEqual(restored, cold)
            self.assertEqual([decay(axes, now - t) for _, t, axes in restored],
                             [decay(axes, now - t) for _, t, axes in cold])
            image = stage_ties(restored, {})
        exact = decay(restored[0][2], 2 - restored[0][1])
        split = decay(decay(a[2], 1), 1)
        relabeled = decay(a[2], 2 - common_origin(restored))
        codes = [(i,) + (0,) * 11 for i in range(3)] + [(3,) + (0,) * 11] * 61
        bounds = [[(x, x) for x in (7, 8, 10, 11, 12, 13, 14, 15)]] + [[(0, 0)] * 8] * 11
        index = tie_index(codes, bounds)
        for axes, code, eligible in ((exact, 0, False), (split, 1, True), (relabeled, 2, True)):
            self.assertEqual(closest(index, axes)[0], code)
            self.assertEqual(direct_tie(codes, bounds, axes)[0], code)
            self.assertEqual(axes[0] >= 8, eligible)

    def test_bound_edits_require_a_new_order_even_with_the_same_selectors(self):
        codes = [(0,) * 12] * 63 + [(1,) * 12]
        intervals = [[-1, 1], [-2, 2]] + [[7, 7]] * 6
        bounds = [intervals] * 12
        old = tie_index(codes, bounds)
        intervals[0][:] = (-3, 3)
        fresh = tie_index(codes, bounds)
        self.assertEqual(closest(old, [0] * 12)[0], 0)
        self.assertEqual(closest(fresh, [0] * 12)[0], 63)
        self.assertEqual(direct_tie(codes, bounds, [0] * 12)[0], 63)

    def test_all_overlapping_and_early_miss(self):
        # Exact fit exists only in the far-code half. Its narrower interval
        # beats a valid short code. The last two codes tie on width.
        codes = [(0,) * 12] * 62 + [(1,) * 12] * 2
        bounds = [[(-32768, 32767), (-1, 1)] + [(j, j) for j in range(2, 8)]] * 12
        index = tie_index(codes, bounds)
        for value, winner in ((0, 62), (-1, 62), (1, 62), (-32768, 0), (32767, 0)):
            values = [value] * 12
            self.assertEqual(direct_tie(codes, bounds, values), (winner, 768 if winner == 62 else 746))
            self.assertEqual(closest(index, values),
                             (winner, 96, 24 if winner == 62 else 12))
            self.assertEqual(direct_tie(codes, bounds, values, index.order),
                             (winner, 12 if winner == 62 else 14))
        bounds = [[(-1, 0)] * 8] * 12
        index = tie_index(codes, bounds)
        self.assertEqual(direct_tie(codes, bounds, [1] * 12), (None, 64))
        self.assertEqual(closest(index, [1] * 12), (None, 8, 0))
        self.assertEqual(closest(index, [0] * 12), (0, 96, 96))

    def test_late_miss_against_sorted_first_match(self):
        # The first 63, narrower, boxes miss on their last axis.
        codes = [[(i >> (j % 6)) & 1 for j in range(11)] + [0 if i < 63 else 1]
                 for i in range(64)]
        bounds = [[(-1, 0), (0, 1)] + [(7, 7)] * 6] * 11 + [[(1, 1), (-1, 1)] + [(7, 7)] * 6]
        index = tie_index(codes, bounds)
        for order in (None, index.order):
            self.assertEqual(direct_tie(codes, bounds, [0] * 12, order), (63, 768))
        self.assertEqual(closest(index, [0] * 12), (63, 96, 23))

    def test_random_overlaps_gaps_and_bad_rom(self):
        rng = Random(2301)
        for _ in range(40):
            codes = [[rng.randrange(8) for _ in range(12)] for _ in range(64)]
            bounds = [[(-rng.randrange(16), rng.randrange(16)) for _ in range(8)] for _ in range(12)]
            index = tie_index(codes, bounds)
            for radius in range(1, 17):
                values = [rng.randrange(-radius, radius) for _ in range(12)]
                self.assertEqual(closest(index, values)[0], direct_tie(codes, bounds, values)[0])
        self.assertRaises(ValueError, closest, index, [32768] * 12)
        codes[-1][-1] = 8
        self.assertRaises(ValueError, tie_index, codes, bounds)
        codes[-1][-1] = 7
        bounds[-1][-1] = (1, 0)
        self.assertRaises(ValueError, tie_index, codes, bounds)


if __name__ == "__main__":
    unittest.main()
