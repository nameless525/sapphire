"""D38 AK17 and D43 footfall models. No IK, device timing or mixer qualification."""

import random
import unittest
from fractions import Fraction
from struct import Struct
from typing import NamedTuple
from unittest.mock import patch


class Gait(NamedTuple):
    period: int
    bindings: tuple
    rows: tuple


def scalar(period, tracks, start, end):
    """Find each marker's first unwrapped local occurrence independently."""
    if end < start:
        raise ValueError("backward travel needs a forward-playing gait")
    events = []
    checks = 0
    for limb, offset, markers in tracks:
        for phase, load in markers:
            loop = (start + offset - phase) // period + 1
            first = loop * period + phase - offset
            checks += 1
            if first <= end:
                for tick in range(first, end + 1, period):
                    events.append((tick, limb, load, phase, loop))
                    loop += 1
    return sorted(events), checks


def cook(period, tracks, *, carry=True):
    if type(period) is not int or not 1 <= period <= 65535:
        raise ValueError("use scalar for wider grids or reject invalid topology")
    # The importer may refill both the limb row and its marker buffer.
    # Consume each track before advancing the outer iterator.
    pinned = {}
    for leg, offset, edges in tracks:
        if type(leg) is not int:
            raise ValueError("invalid leg identity")
        if leg in pinned:
            raise ValueError("duplicate leg")
        if len(pinned) == 12:
            raise ValueError("invalid topology")
        if type(offset) is not int:
            raise ValueError("offset off integer grid")
        markers = []
        for phase, load in edges:
            if (type(phase) is not int or not 0 <= phase < period
                    or type(load) not in (int, bool) or load not in (0, 1)
                    or len(markers) == period):
                raise ValueError("bad marker")
            markers.append((phase, load))
        markers.sort()
        pinned[leg] = offset, markers
    if len(pinned) < 2:
        raise ValueError("invalid topology")
    groups = {}
    bindings = []
    for slot, leg in enumerate(sorted(pinned)):
        offset, markers = pinned[leg]
        bindings.append((leg, *divmod(offset, period)) if carry else (leg, None, offset))
        for i, (phase, load) in enumerate(markers):
            if phase == markers[i-1][0] or load == markers[i-1][1]:
                raise ValueError("ambiguous or unpaired edge")
            masks = groups.setdefault((phase - offset) % period, [0, 0])
            masks[load] |= 1 << slot
    rows = tuple((phase, *groups[phase]) for phase in sorted(groups))
    return Gait(period, tuple(bindings), rows)


def seek(rows, phase):
    lo, hi, comparisons = 0, len(rows), 0
    while lo < hi:
        comparisons += 1
        mid = (lo + hi) // 2
        if rows[mid][0] <= phase:
            lo = mid + 1
        else:
            hi = mid
    return lo, comparisons


def indexed_run(gait, start, ends, visit=None):
    """Return each span's changes, or lend one simultaneous row at a time to visit."""
    period, bindings, rows = gait
    row_count = len(rows)
    consecutive = row_count == period
    index = None
    for end in ends:
        if type(start) is not int or type(end) is not int:
            raise ValueError("span off integer grid")
        if end < start:
            raise ValueError("backward travel needs a forward-playing gait")
        if start == end or not rows:
            yield [], (0, 0)
            start = end
            continue
        comparisons = 0
        if index is None:
            cycle, phase = divmod(start, period)
            if consecutive:
                # Unique sorted residues fill the grid, so every gap is one tick.
                index = phase + 1
            else:
                index, comparisons = seek(rows, phase)
            if index == row_count:
                index = 0
                phase -= period
                cycle += 1
            distance = rows[index][0] - phase
        # The next row is always strictly ahead, even across a wrap. Compare
        # distances before adding, so looking past the final tick can't overflow.
        tick = start
        events = []
        checks = 1
        while distance <= end - tick:
            tick += distance
            residue, unload, load = rows[index]
            changed = unload | load
            while changed:
                bit = changed & -changed
                limb, turns, offset = bindings[bit.bit_length() - 1]
                if turns is None:
                    loop, marker = divmod(tick + offset, period)
                elif not turns and not offset:
                    loop, marker = cycle, residue
                else:
                    loop = cycle + turns
                    marker = residue + offset
                    if marker >= period:
                        loop += 1
                        marker -= period
                events.append((tick, limb, bool(load & bit), marker, loop))
                changed ^= bit
            if visit is not None:
                visit(tick, unload, load, events)
                events.clear()
            index += 1
            if index == row_count:
                index = 0
                cycle += 1
            if not consecutive:
                distance = rows[index][0] - residue
                if index == 0:
                    distance += period
            checks += 1
        distance -= end - tick
        start = end
        yield events, (comparisons, checks)


def indexed(gait, start, end):
    """Independent search for a single span."""
    return next(indexed_run(gait, start, (end,)))


def stage_plants(gait, start, spans, verify):
    """One committed owner. Spans give phase end and D11 offsets A, B over N."""
    # Pin and check the entire clock before any support callback runs. Equal
    # quantized samples can still represent reversed exact times.
    spans = tuple(tuple(span) for span in spans)
    previous, last_b, last_n = start, 0, 1
    for end, a, b, n in spans:
        if (any(type(x) is not int for x in (previous, end, a, b, n))
                or n <= 0 or not 0 <= a <= b <= n or end < previous
                or (end > previous and a == b) or a * last_n < last_b * n):
            raise ValueError("invalid owner interval")
        previous, last_b, last_n = end, b, n
    plants = []
    mappings = 0

    def visit(tick, unload, load, changes):
        nonlocal mappings
        # Check the complete support change, including lifts, before staging.
        # The caller must not be able to drop, reorder or add changes
        # between the support check and staging the corresponding plants.
        verify(tick, unload, load, tuple(changes))
        if not load:
            return
        numerator = origin + delta * (tick - start)
        sample = 800 * numerator // denominator
        mappings += 1
        for _, leg, loaded, marker, loop in changes:
            if loaded:
                plants.append((sample, ordinal, leg, marker, loop, numerator, denominator))

    # Pull each span synchronously so its exact clock is live during visit.
    run = indexed_run(gait, start, (end for end, _, _, _ in spans), visit)
    for ordinal, (end, a, b, n) in enumerate(spans):
        width = end - start
        origin, delta, denominator = a * width, b - a, n * width
        next(run)
        start = end
    return plants, mappings


def transfer(held, after, reachable, suspended=False):
    """Single incoming state at a splice with unchanged support generations."""
    if after & ~reachable or (not after and not suspended):
        raise ValueError("missing support")
    return held & ~after, after & ~held


def release(schedule, replay=False):
    """One committed actor and cue. Model six available voices with short tails."""
    queue, cooldowns, decisions = [], {}, []
    cursor = 0
    # A right-edge landing, no actor tick, another landing, then one deferred.
    controls = ((800,), (), (0,), (800,))
    for width in schedule:
        for control in range(cursor, cursor + width):
            for offset in controls[control]:
                queue.extend((800 * control + offset, control, limb) for limb in range(12))
            free = 6
            pending = []
            for sample, occurrence, limb in sorted(queue):
                if sample >= 800 * (control + 1):
                    pending.append((sample, occurrence, limb))
                    continue
                if cooldowns.get(limb, 0) > sample:
                    result = "cooldown"
                elif free == 0:
                    result = "voice"
                else:
                    result = "play"
                    free -= 1
                    cooldowns[limb] = sample + 3840
                decisions.append((sample, occurrence, limb, result))
            queue = pending
            cursor += 1
            if replay:
                # Reconstruct a prior checkpoint silently. The device is fresh,
                # but the committed frontier and outstanding right edge survive.
                rebuilt, queue, cooldowns = release([1] * cursor)
                if rebuilt != decisions:
                    raise AssertionError("replay changed a committed decision")
    return decisions, queue, cooldowns


class CreatureGaits(unittest.TestCase):
    def test_compact_search_does_not_define_stance(self):
        searched = {2 * pair + side for pair in (0, 2, 3, 5) for side in (0, 1)}
        secondary = {2, 3, 8, 9}
        self.assertEqual((len(searched), 2 * len(searched | secondary) + 8), (8, 32))
        self.assertEqual(searched ^ secondary, set(range(12)))
        # Two contacts with identical search projection disagree on a clip leg.
        for leg in secondary:
            wanted = (1 << 12) - 1
            candidate = wanted ^ (1 << leg)
            search_mask = sum(1 << i for i in searched)
            self.assertEqual(wanted & search_mask, candidate & search_mask)
            self.assertNotEqual(wanted, candidate)

    def test_boundary_work_and_exact_ties(self):
        tracks = [(100 + i, i % 2 * 32, [(0, True), (32, False)]) for i in range(12)]
        gait = cook(64, tracks)
        self.assertEqual(Struct("<HH").size + Struct("<HHH").size * len(gait.rows), 16)
        checks = comparisons = ends = changes = 0
        run = indexed_run(gait, 0, range(1, 65))
        run_search = run_walk = 0
        for tick in range(64):
            expected, probes = scalar(64, tracks, tick, tick + 1)
            actual, (search, walk) = indexed(gait, tick, tick + 1)
            self.assertEqual(actual, expected)
            adjacent, (entry, walk_steps) = next(run)
            self.assertEqual(adjacent, expected)
            run_search += entry
            run_walk += walk_steps
            checks += probes
            comparisons += search
            ends += walk
            changes += len(actual)
        self.assertEqual((checks, comparisons, ends, changes), (1536, 96, 66, 24))
        self.assertEqual(comparisons + ends, 162)
        self.assertEqual((run_search, run_walk), (2, 66))

    def test_wrap_multi_stride_and_partitions(self):
        rng = random.Random(122)
        for _ in range(400):
            period = rng.randint(4, 128)
            tracks = []
            for leg in rng.sample(range(60, 1000), rng.randint(2, 12)):
                times = sorted(rng.sample(range(period), rng.choice([0, 2, 4])))
                reverse = rng.randrange(2)
                markers = [(p, bool((i + reverse) % 2)) for i, p in enumerate(times)]
                tracks.append((leg, rng.randint(-2 * period, 2 * period), markers))
            gait = cook(period, tracks)
            start = rng.choice([-period, 0, 2**55]) + rng.randrange(period)
            end = start + rng.randint(0, 4 * period)
            cut = rng.randint(start, end)
            expected, _ = scalar(period, tracks, start, end)
            self.assertEqual(indexed(gait, start, end)[0], expected)
            self.assertEqual(indexed(gait, start, cut)[0] + indexed(gait, cut, end)[0], expected)
            result = list(indexed_run(gait, start, [start, cut, cut, end]))
            self.assertEqual([events for events, _ in result],
                             [[], scalar(period, tracks, start, cut)[0],
                              [], scalar(period, tracks, cut, end)[0]])
            clocks = ((start, 0, 1, 7), (cut, 1, 2, 7), (cut, 2, 4, 7), (end, 4, 7, 7))
            seen = []
            staged, mappings = stage_plants(gait, start, clocks,
                                            lambda t, u, l, changes: seen.extend(changes))
            self.assertEqual(seen, expected)
            self.assertEqual(mappings, len({t for t, _, load, _, _ in expected if load}))
            reference = []
            for t, leg, load, marker, loop in expected:
                if load:
                    at = ((1 + Fraction(t - start, cut - start)) / 7 if t <= cut else
                          (4 + 3 * Fraction(t - cut, end - cut)) / 7)
                    reference.append((800 * at // 1, 1 if t <= cut else 3, leg, marker, loop, at))
            self.assertEqual([(s, i, leg, m, k, Fraction(n, d))
                              for s, i, leg, m, k, n, d in staged], reference)

    def test_cycle_carry_matches_per_change_division(self):
        for period, start, count, size in ((2, -2, 3202, 2), (2, 2**60, 64, 12),
                                           (65535, -(2**63), 3 * 65535, 4)):
            offsets = {i: (i - size // 2) * (2**54 + 1) for i in range(size)}
            tracks = [(i, offset, [(0, True), (period - 1, False)])
                      for i, offset in offsets.items()]
            with patch(f"{__name__}.divmod", wraps=divmod, create=True) as divisions:
                gait = cook(period, tracks)
                self.assertEqual(divisions.call_count, size)
                mid = start + count // 2
                run = indexed_run(gait, start, (start, mid, mid, start + count))
                actual = [event for events, _ in run for event in events]
                self.assertEqual(divisions.call_count, size + 1)
            self.assertEqual(actual, scalar(period, tracks, start, start + count)[0])
            self.assertEqual(len(actual), 2 * size * (count // period))
            direct = cook(period, tracks, carry=False)
            self.assertEqual(indexed(direct, start, start + count)[0], actual)
            for tick, leg, _, marker, loop in actual:
                self.assertEqual((loop, marker), divmod(tick + offsets[leg], period))

    def test_dense_contacts_keep_distinct_loops_at_equal_samples(self):
        # Two forward spans cover one owner interval at different rates.
        tracks = [(leg, 0, [(0, True), (1, False)]) for leg in (10, 20)]
        spans = indexed_run(cook(2, tracks), -2, [0, 3200])
        plants = []
        for p, q, a, b in ((-2, 0, 0, 1), (0, 3200, 1, 3)):
            events, (search, checks) = next(spans)
            self.assertEqual(events, scalar(2, tracks, p, q)[0])
            self.assertEqual((search, checks), (0, q - p + 1))
            for tick, leg, load, marker, loop in events:
                if load:
                    at = (a + (b - a) * Fraction(tick - p, q - p)) / 3
                    plants.append((800 * at // 1, leg, marker, loop))
        # The first landing is 800/3 samples in, then one every 1/3 sample.
        self.assertEqual(plants, [((800 + loop) // 3, leg, 0, loop)
                                  for loop in range(1601) for leg in (10, 20)])
        self.assertEqual(plants[-2:], [(800, leg, 0, 1600) for leg in (10, 20)])
        self.assertEqual(len(events), 6400)
        del events, spans

        rows = changes = peak = 0

        def verify(tick, unload, load, events):
            nonlocal rows, changes, peak
            self.assertEqual(tick, -1 + rows)
            self.assertEqual((unload, load), (3, 0) if tick % 2 else (0, 3))
            self.assertEqual(events, tuple(scalar(2, tracks, tick - 1, tick)[0]))
            rows += 1
            changes += len(events)
            peak = max(peak, len(events))

        clocks = ((0, 0, 1, 3), (3200, 1, 3, 3))
        staged, mappings = stage_plants(cook(2, tracks), -2, clocks, verify)
        self.assertEqual((rows, changes, peak, mappings), (3202, 6404, 2, 1601))
        self.assertEqual([(s, leg, m, loop) for s, _, leg, m, loop, _, _ in staged], plants)
        for _, ordinal, _, _, loop, num, den in staged:
            self.assertEqual(ordinal, int(loop > 0))
            self.assertEqual(Fraction(num, den), Fraction(800 + loop, 2400))

    def test_simultaneous_transfers_and_single_plant_control(self):
        start = 2**60
        tracks = [(100 + i, i - 6, [(0, True), (1, False)]) for i in reversed(range(12))]
        gait = cook(2, tracks)
        held = 0x555
        peak = 0

        def verify(tick, unload, load, events):
            nonlocal held, peak
            self.assertEqual((unload, load), transfer(held, held ^ 0xfff, 0xfff))
            held = load
            self.assertEqual(events, tuple(scalar(2, tracks, tick - 1, tick)[0]))
            peak = max(peak, len(events))

        clocks = ((start, 0, 1, 5), (start + 64, 1, 5, 5))
        staged, mappings = stage_plants(gait, start, iter(clocks), verify)
        self.assertEqual((peak, len(staged), mappings), (12, 384, 64))
        expected, _ = scalar(2, tracks, start, start + 64)
        self.assertEqual(len(expected), 768)
        self.assertEqual([(s, i, leg, m, k) for s, i, leg, m, k, _, _ in staged],
                         [(160 + 10 * (t - start), 1, leg, m, k)
                          for t, leg, load, m, k in expected if load])

        # Without a simultaneous onset the number of mappings cannot improve.
        sparse = cook(2, [(10, 0, [(0, True), (1, False)]), (20, 0, [])])
        one = ((2, 0, 10**20 - 1, 10**20),)
        staged, mappings = stage_plants(sparse, 0, one, lambda *row: None)
        self.assertEqual((len(staged), mappings, staged[0][0]), (1, 1, 799))
        for bad in ((2, 0, 0, 0), (2, 0, 1, 0), (2, 0, 1.0, 1)):
            with self.assertRaises(ValueError):
                stage_plants(sparse, 0, (bad,), verify)

        def reject_last(tick, unload, load, events):
            if tick == start + 64:
                raise ValueError("lost support")

        with self.assertRaisesRegex(ValueError, "lost support"):
            stage_plants(gait, start, clocks, reject_last)

    def test_owner_clock_preflight_before_support(self):
        gait = cook(2, [(10, 0, [(0, True), (1, False)]), (20, 0, [])])
        n = 10**20
        for clocks in (
                ((2, 0, 1, 1), (4, 0, 1, 2)),         # 800 then 400
                ((2, 0, 0, 1),),                      # advance in zero time
                ((2, 0, 1, 3), (4, 2, 2, 6)),         # late zero duration
                ((2, 0, 1, 3), (1, 2, 6, 6)),         # late phase reversal
                ((2, 0, 1, 3), (4, 2, 6, 0)),         # late invalid clock
                ((2, 0, n - 1, n), (4, n - 2, n, n)), # overlap below float precision
        ):
            with self.assertRaisesRegex(ValueError, "invalid owner interval"):
                stage_plants(gait, 0, iter(clocks), lambda *row: self.fail("early support"))

        # An offset start, equivalent fractions, a stationary instant and a
        # short positive interval with a right-edge plant are all valid.
        clocks = ((2, 1, 2, 4), (2, 1, 1, 2), (4, n // 2, n - 1, n), (6, n - 1, n, n))
        plants, count = stage_plants(gait, 0, clocks, lambda *row: None)
        self.assertEqual(count, 3)
        self.assertEqual([(s, i) for s, i, *_ in plants], [(400, 0), (799, 2), (800, 3)])

    def test_seek_rebind_and_reverse_travel(self):
        # A restart takes its own bound table even at the same start phase.
        for offset, start in ((0, -2), (1, 0), (0, -2), (1, 2**60)):
            tracks = [(10, offset, [(0, True), (4, False)]), (20, 0, [])]
            gait = cook(8, tracks)
            run = indexed_run(gait, start, [start + 2, start + 10])
            for p, q in ((start, start + 2), (start + 2, start + 10)):
                events, (search, _) = next(run)
                self.assertEqual(events, scalar(8, tracks, p, q)[0])
                self.assertEqual(search > 0, p == start)
        with self.assertRaises(ValueError):
            indexed(gait, 2, 1)
        with self.assertRaises(ValueError):
            scalar(8, tracks, 2, 1)

    def test_sparse_short_run_and_unrepresentable_grid(self):
        tracks = [(10, 0, [(0, True), (4, False)]), (20, 0, [])]
        expected, probes = scalar(8, tracks, 0, 1)
        actual, counts = indexed(cook(8, tracks), 0, 1)
        self.assertEqual((actual, probes, sum(counts)), (expected, 2, 3))
        # With even one residue absent the gap across it must still be walked.
        almost = [(10, 0, [(0, True), (1, False)]), (20, 0, [])]
        actual, counts = indexed(cook(3, almost), 1, 3)
        self.assertEqual(actual, scalar(3, almost, 1, 3)[0])
        self.assertGreater(counts[0], 0)
        held = [(10, 0, []), (20, 0, [])]
        self.assertEqual(list(indexed_run(cook(8, held), 0, [8, 16])),
                         [([], (0, 0)), ([], (0, 0))])
        with self.assertRaises(ValueError):
            cook(8, [(10, Fraction(1, 2), tracks[0][2]), tracks[1]])
        with self.assertRaises(ValueError):
            indexed(cook(8, tracks), 0, Fraction(1, 2))
        # The longest gap here is 65,534 ticks after wrapping at residue 1.
        wide = [(10, 0, [(0, True), (1, False)]), (20, 0, [])]
        spans = indexed_run(cook(65535, wide), 1, [65534, 65535])
        self.assertEqual([events for events, _ in spans], [[], [(65535, 10, True, 0, 1)]])
        with self.assertRaises(ValueError):
            cook(65536, tracks)
        self.assertEqual(scalar(65536, tracks, 65535, 65536)[0],
                         [(65536, 10, True, 0, 1)])

    def test_unchanged_endpoint_mask_can_hide_all_events(self):
        tracks = [(i, 0, [(0, True), (1, False)]) for i in range(12)]
        actual, _ = indexed(cook(2, tracks), 0, 4)
        self.assertEqual(len(actual), 48)
        self.assertEqual([e[4] for e in actual if e[1] == 11 and e[2]], [1, 2])
        # At slow or fast rates retain the exact local fraction until final floor.
        at = Fraction(1, 3)
        self.assertEqual(800 * (at + (1 - at) / 2) // 1, 533)
        self.assertEqual((800 * at // 1) + (800 * (1 - at) / 2 // 1), 532)

    def test_invalid_bindings_and_transfers(self):
        for edges in ([(1, True)], [(1, True), (1, False)], [(1, True), (2, True)],
                      [(0, False), (4, True)]):
            with self.assertRaises(ValueError):
                cook(4, [(10, 0, edges), (20, 0, [])])
        with self.assertRaises(ValueError):
            cook(4, [(10, 0, []), (10, 0, [])])
        self.assertEqual(transfer(1, 1, 1), (0, 0))  # held
        self.assertEqual(transfer(1, 2, 2), (1, 2))  # atomic exchange
        self.assertEqual(transfer(0, 0, 0, True), (0, 0))  # cancelled flare
        self.assertEqual(transfer(1, 0, 0, True), (1, 0))
        for after in (0, 2):
            with self.assertRaises(ValueError):
                transfer(1, after, 1)

    def test_verified_changes_are_immutable_and_staged_once(self):
        for invalid in (True, 1.0, "1"):
            with self.assertRaisesRegex(ValueError, "identity"):
                cook(2, [(invalid, 0, []), (2, 0, [])])
            with self.assertRaisesRegex(ValueError, "marker"):
                cook(2, [(1, 0, [(0, True), (invalid, False)]), (2, 0, [])])
        gait = cook(2, ((leg, 0, [(1, False), (0, True)]) for leg in (9, 4)))
        def verify(tick, unload, load, changes):
            with self.assertRaises(AttributeError):
                changes.clear()
        plants, count = stage_plants(gait, -1, ((2, 0, 1, 1),), verify)
        self.assertEqual(count, 2)
        self.assertEqual([(leg, loop) for _, _, leg, _, loop, *_ in plants],
                         [(4, 0), (9, 0), (4, 1), (9, 1)])

    def test_cook_pins_limb_order_and_source(self):
        tracks = [(20, 0, []), (10, 0, [(0, True), (4, False)])]
        gait = cook(8, tracks)
        self.assertEqual(gait, cook(8, list(reversed(tracks))))
        self.assertEqual(indexed(gait, 3, 4)[0], [(4, 10, False, 4, 0)])
        run = indexed_run(gait, 3, [4, 8])
        self.assertEqual(next(run)[0], scalar(8, tracks, 3, 4)[0])
        tracks[1][2].clear()
        tracks[1] = (30, 5, [])
        self.assertEqual(next(run)[0], [(8, 10, True, 0, 1)])
        with self.assertRaises(TypeError):
            gait.bindings[0] = (20, 0)
        with self.assertRaises(TypeError):
            gait.rows[0] = (0, 0, 2)

    def test_streaming_import_preserves_opposing_stances_and_audio_onsets(self):
        source = ((20, 0, ((0, False), (2, True))), (10, 0, ((0, True), (2, False))))

        def tracks():
            row, borrowed = [], []
            for leg, offset, edges in source:
                borrowed[:] = edges
                row[:] = leg, offset, borrowed
                yield row
            borrowed.clear()

        for carry in (False, True):
            gait = cook(4, tracks(), carry=carry)
            self.assertEqual(gait.rows, ((0, 2, 1), (2, 1, 2)))
            self.assertEqual(indexed(gait, -1, 3)[0], scalar(4, source, -1, 3)[0])
            changes = []
            plants, count = stage_plants(gait, -1, ((3, 0, 1, 1),),
                                          lambda t, off, on, _: changes.append((t, off, on)))
            self.assertEqual(changes, list(gait.rows))
            self.assertEqual(count, 2)
            self.assertEqual([(p[0], p[2]) for p in plants], [(200, 10), (600, 20)])

    def test_suspension_must_cover_intervening_gap_over_seam(self):
        # The observed endpoints both have two loaded legs. The gap is [6,10).
        tracks = [(leg, 0, [(2, True), (6, False)]) for leg in (7, 105)]
        changes, _ = indexed(cook(8, tracks), 4, 12)
        self.assertEqual(changes, scalar(8, tracks, 4, 12)[0])
        bits = {7: 1, 105: 2}
        for first, last in ((6, 10), (6, 9), (7, 10)):
            held = 3
            missing = []
            for tick in range(5, 13):
                after = held
                for t, leg, load, _, _ in changes:
                    if t == tick:
                        after = after | bits[leg] if load else after & ~bits[leg]
                self.assertEqual(after, 0 if 6 <= tick < 10 else 3)
                try:
                    transfer(held, after, 3, first <= tick < last)
                except ValueError:
                    missing.append(tick)
                held = after
            self.assertEqual(missing, sorted(set(range(6, 10)) - set(range(first, last))))

    def test_right_edge_no_owner_tick_rebuild_and_denial(self):
        expected = release([4])
        decisions, pending, cooldowns = expected
        self.assertEqual(decisions, [(800, 0, i, "play" if i < 6 else "voice")
                                     for i in range(12)] +
                         [(1600, 2, i, "cooldown" if i < 6 else "play")
                          for i in range(12)])
        self.assertEqual(pending, [(3200, 3, i) for i in range(12)])
        self.assertEqual(cooldowns, {i: 4640 if i < 6 else 5440 for i in range(12)})
        for schedule in ([1, 1, 1, 1], [2, 2], [0, 4, 0]):
            self.assertEqual(release(schedule, replay=True), expected)


if __name__ == "__main__":
    unittest.main()
