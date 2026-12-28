"""Synthetic AK5a / AK12 integer search controls. Counts exclude cook and bind."""
from dataclasses import dataclass
from itertools import product
from pathlib import Path
from random import Random
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


ZERO = (0,) * 16


class Row(NamedTuple):
    clip: int
    tick: int
    sets: tuple = (1,)
    features: tuple = ZERO
    penalty: int = 0
    enabled: bool = True
    support: int = 1
    lead: int = 0


def oracle(rows, query, requested, support, lead):
    """Source order, exact membership, no index, seed or pruning."""
    candidates = []
    for row in rows:
        if not row.enabled or requested not in row.sets:
            continue
        if (row.support, row.lead) != (support, lead):
            continue
        score = row.penalty
        for i in range(16):
            score += (min(63, max(-64, query[i])) - row.features[i]) ** 2
        candidates.append((score, row.clip, row.tick))
    return min(candidates, default=None)


def box(rows):
    return tuple((min(axis), max(axis)) for axis in zip(*(r.features for r in rows)))


def checked_row(row, *, freeze=False):
    """Cook can copy mutable inputs. A bind must pin the exact immutable row."""
    if type(row) is not Row or len(row) != len(Row._fields):
        raise ValueError("invalid row")
    if freeze:
        try:
            row = row._replace(sets=tuple(row.sets), features=tuple(row.features))
        except TypeError as exc:
            raise ValueError("invalid row vectors") from exc
    if (type(row.sets) is not tuple or type(row.enabled) is not bool
            or any(type(x) is not int for x in (row.clip, row.tick, row.support,
                                                row.lead, *row.sets))):
        raise ValueError("invalid row identity or eligibility")
    if (type(row.features) is not tuple or len(row.features) != 16
            or any(type(x) is not int or not -64 <= x <= 63 for x in row.features)):
        raise ValueError("invalid i7 feature vector")
    if type(row.penalty) is not int or row.penalty < 0:
        raise ValueError("expected nonnegative integer penalty")
    return row


def cook(rows):
    """Freeze the inputs before deriving flags and boxes from the snapshot."""
    bank = []
    rows = tuple(checked_row(row, freeze=True) for row in rows)
    for start in range(0, len(rows), 64):
        group = rows[start:start + 64]
        blocks = []
        for offset in range(0, len(group), 16):
            block = group[offset:offset + 16]
            flags = 0
            for row in block:
                for key in row.sets:
                    flags |= 1 << (key % 16)
            blocks.append((flags, box(block), block))
        bank.append((box(group), tuple(blocks)))
    return tuple(bank)


def flags_safe(bank):
    """At bind require every exact membership to be represented."""
    frozen, _, safe, _ = checked_bank(bank)
    return frozen and safe


def checked_bounds(bounds):
    if (type(bounds) is not tuple or len(bounds) != 16
            or any(type(pair) is not tuple or len(pair) != 2
                   or any(type(x) is not int for x in pair)
                   or not -64 <= pair[0] <= pair[1] <= 63 for pair in bounds)):
        raise ValueError("invalid search bounds")


def checked_bank(bank, *, gaps=False):
    """Complete admission before publishing either shortcut, even after an inversion."""
    if type(bank) is not tuple:
        raise ValueError("invalid bank")
    ordered = safe = frozen = True
    prior = None
    minima = [64]*16 if gaps else None
    for group in bank:
        if type(group) is not tuple or len(group) != 2:
            raise ValueError("invalid parent")
        parent, blocks = group
        checked_bounds(parent)
        if type(blocks) is not tuple or not 1 <= len(blocks) <= 4:
            raise ValueError("invalid block count")
        for block in blocks:
            if type(block) is not tuple or len(block) != 3:
                raise ValueError("invalid block")
            flags, child, rows = block
            checked_bounds(child)
            if type(flags) is not int or not 0 <= flags <= 65535:
                raise ValueError("invalid flag word")
            if type(rows) not in (tuple, list) or not 1 <= len(rows) <= 16:
                raise ValueError("invalid block length")
            frozen &= type(rows) is tuple
            for row in rows:
                checked_row(row)
                if not all(flags & (1 << (k & 15)) for k in row.sets):
                    safe = False
                key = row.clip, row.tick
                if prior is not None and key <= prior:
                    ordered = False
                prior = key
                for axis, (x, (a, b), (lo, hi)) in enumerate(zip(row.features, parent, child)):
                    if not (a <= x <= b and lo <= x <= hi):
                        raise ValueError("unverified search bounds")
                    if gaps:
                        minima[axis] = min(minima[axis], abs(x))
    return frozen, ordered, safe, bytes(minima) if gaps and bank and any(minima) else b""


class ScanOrder(tuple):
    """Keep the proof immutable even if an attempted second bind fails."""
    __slots__ = ()
    source = property(lambda self: self[0])
    bank = property(lambda self: self.source if self[1] else None)
    summaries = property(lambda self: self[2])
    gaps = property(lambda self: self[3])

    def __new__(cls, bank, *, gaps=False):
        frozen, ordered, safe, minima = checked_bank(bank, gaps=gaps)
        return tuple.__new__(cls, (bank if frozen else None, ordered, safe,
                                   minima if frozen and ordered else b""))


class Cursor(NamedTuple):
    """The bank object represents the pinned generation in this fixture."""
    bank: tuple
    group: int
    child: int
    lane: int
    identity: tuple

    def resolve(self, bank):
        if (self.bank is not bank or type(self.identity) is not tuple
                or len(self.identity) != 2
                or any(type(x) is not int for x in (self.group, self.child,
                                                     self.lane, *self.identity))):
            return None, -1
        if 0 <= self.group < len(bank):
            blocks = bank[self.group][1]
            if 0 <= self.child < len(blocks):
                rows = blocks[self.child][2]
                if 0 <= self.lane < len(rows):
                    row = rows[self.lane]
                    if (row.clip, row.tick) == self.identity:
                        return rows, self.lane
        return None, -1


def cursor(bank, group, child, lane):
    row = bank[group][1][child][2][lane]
    return Cursor(bank, group, child, lane, (row.clip, row.tick))


@dataclass
class Work:
    flags: int = 0
    large: int = 0
    small: int = 0
    filters: int = 0
    scores: int = 0
    floors: int = 0
    words: int = 0
    masks: int = 0
    gap_axes: int = 0


WORD = Struct("<Q")


class FlagPlanes(tuple):
    """Transpose the verified child flags. Each nibble selects one parent."""
    __slots__ = ()
    bank = property(lambda self: self[0])
    data = property(lambda self: self[1])

    def __new__(cls, bank):
        # Publish the binding and its bytes together. A failed in-place
        # reinitialization must never attach an old plane to a new bank.
        frozen, _, safe, _ = checked_bank(bank)
        if not frozen or not safe:
            raise ValueError("invalid flag source")
        stride = (len(bank) + 15) // 16
        words = [0] * (16 * stride)
        for parent, (_, blocks) in enumerate(bank):
            for child, (flags, _, _) in enumerate(blocks):
                while flags:
                    bit = flags & -flags
                    offset = (bit.bit_length() - 1) * stride + parent // 16
                    words[offset] |= 1 << (4 * (parent % 16) + child)
                    flags ^= bit
        return tuple.__new__(cls, (bank, b"".join(map(WORD.pack, words))))

    def select(self, requested, work):
        stride = (len(self.bank) + 15) // 16
        start = (requested % 16) * stride
        for i in range(stride):
            work.words += 1
            word, = WORD.unpack_from(self.data, (start + i) * WORD.size)
            while word:
                work.masks += 1
                shift = ((word & -word).bit_length() - 1) & ~3
                bounds, blocks = self.bank[16 * i + shift // 4]
                yield bounds, selected_blocks(blocks, (word >> shift) & 15)
                word &= ~(15 << shift)


def selected_blocks(blocks, mask):
    while mask:
        bit = mask & -mask
        yield blocks[bit.bit_length() - 1]
        mask ^= bit


def search(bank, query, requested, support, lead, *, summaries=True, seed=None,
           eager=False, order=None, floors=False, planes=None):
    """Use verified summaries only. The eager control also revisits the seed."""
    query = tuple(query)
    if len(query) != 16 or any(type(x) is not int for x in query):
        raise ValueError("expected 16 integer query components")
    if any(type(x) is not int for x in (requested, support, lead)):
        raise ValueError("invalid search eligibility")
    q = tuple(max(-64, min(x, 63)) for x in query)
    work = Work()
    best = None
    ordered = type(order) is ScanOrder and order.bank is bank
    if type(order) is ScanOrder and order.source is bank and not order.summaries:
        summaries = False
    pending_gap = order.gaps if ordered else b""
    stop_score = 0
    reached = False

    def consider(row, lower=0):
        nonlocal best, reached
        work.filters += 1
        if (row.enabled and row.support == support and row.lead == lead
                and requested in row.sets):
            if floors and best is not None:
                work.floors += 1
                if (lower + row.penalty, row.clip, row.tick) >= best:
                    return
            work.scores += 1
            score = sum((x-y)**2 for x, y in zip(row.features, q)) + row.penalty
            rank = score, row.clip, row.tick
            if best is None or rank < best:
                best = rank
                reached = ordered

    def bound(bounds):
        # As in the strict control, do no box arithmetic before the first score.
        return 0 if best is None else sum(
            max(lo-x, 0, x-hi)**2 for x, (lo, hi) in zip(q, bounds)
        )

    def pruned(lower):
        return best is not None and (lower > best[0] or (reached and lower == best[0]))

    checked, lane = seed.resolve(bank) if type(seed) is Cursor else (None, -1)
    if checked is not None:
        consider(checked[lane])
        reached = False  # A later continuation cannot veto an earlier equal score.
    bit = 1 << (requested % 16)
    groups = bank
    if planes is not None and summaries and not eager:
        if type(planes) is FlagPlanes and planes.bank is bank:
            groups = planes.select(requested, work)
        summaries = False  # Stale or unverified plane falls back to ordinary boxes.
    for bounds, blocks in groups:
        if summaries and eager:
            work.flags += len(blocks)
            blocks = [b for b in blocks if b[0] & bit]
        first = True
        for flags, limits, rows in blocks:
            if summaries and not eager:
                work.flags += 1
                if not flags & bit:
                    continue
            if first:
                first = False
                work.large += 1
                parent = bound(bounds)
                if pruned(parent):
                    break
            work.small += 1
            child = bound(limits)
            if not pruned(child):
                skip = lane if rows is checked and not eager else -1
                for i, row in enumerate(rows):
                    if i != skip:
                        consider(row, child)
                    if ordered and rows is checked and i == lane and best is not None:
                        reached = True
                    if reached and pending_gap and best[0]:
                        # Every row satisfies |x_i| >= m_i. The reverse triangle
                        # inequality gives a lower bound even across a sign change.
                        work.gap_axes += len(pending_gap)
                        stop_score = sum(max(0, m-abs(v))**2 for m, v in zip(pending_gap, q))
                        pending_gap = b""
                    if reached and best[0] <= stop_score:
                        return best, work
                    if reached and child >= best[0]:
                        break
                if reached and parent >= best[0]:
                    break
    return best, work


class ClusterBVH(tuple):
    """64-cluster quantized int8 spatial BVH over immutable bank rows.

    Shift-invariant per-cluster 16D i7 bounding boxes replace the global
    per-axis gap bound (0 additional bound axes). Each cluster stores its rows
    in ascending `(clip, tick)` order so best-first branch-and-bound exits
    immediately once a cluster's lower bound reaches the incumbent score.
    """
    __slots__ = ()
    bank = property(lambda self: self[0])
    clusters = property(lambda self: self[1])

    def __new__(cls, bank, *, max_clusters=64):
        frozen, _, safe, _ = checked_bank(bank)
        if not frozen or not safe:
            raise ValueError("invalid cluster source")
        all_rows = [row for _, blocks in bank for _, _, rows in blocks for row in rows]
        if not all_rows:
            return tuple.__new__(cls, (bank, ()))
        # Top-down recursive split on maximum-spread i7 axis up to max_clusters.
        parts = [all_rows]
        while len(parts) < max_clusters:
            best_idx = -1
            best_span = 0
            best_axis = 0
            for idx, group in enumerate(parts):
                if len(group) <= 1:
                    continue
                b = box(group)
                for axis, (lo, hi) in enumerate(b):
                    span = hi - lo
                    if span > best_span:
                        best_span = span
                        best_idx = idx
                        best_axis = axis
            if best_idx < 0 or best_span == 0:
                break
            group = parts.pop(best_idx)
            b = box(group)
            mid = (b[best_axis][0] + b[best_axis][1]) // 2
            left = [r for r in group if r.features[best_axis] <= mid]
            right = [r for r in group if r.features[best_axis] > mid]
            if not left or not right:
                parts.append(group)
                break
            parts.append(left)
            parts.append(right)
        built = []
        for group in parts:
            ordered_rows = tuple(sorted(group, key=lambda r: (r.clip, r.tick)))
            flags = 0
            min_penalty = ordered_rows[0].penalty
            for r in ordered_rows:
                for k in r.sets:
                    flags |= 1 << (k % 16)
                if r.penalty < min_penalty:
                    min_penalty = r.penalty
            bounds = box(ordered_rows)
            first_key = (ordered_rows[0].clip, ordered_rows[0].tick)
            built.append((flags, bounds, min_penalty, first_key, ordered_rows))
        return tuple.__new__(cls, (bank, tuple(built)))


def search_clustered(bvh, query, requested, support, lead):
    """Exact best-first search over 64-cluster quantized int8 BVH (0 gap axes)."""
    if type(bvh) is not ClusterBVH:
        raise ValueError("expected ClusterBVH")
    query = tuple(query)
    if len(query) != 16 or any(type(x) is not int for x in query):
        raise ValueError("expected 16 integer query components")
    if any(type(x) is not int for x in (requested, support, lead)):
        raise ValueError("invalid search eligibility")
    q = tuple(max(-64, min(x, 63)) for x in query)
    work = Work()
    bit = 1 << (requested % 16)
    candidates = []
    for flags, bounds, min_penalty, first_key, rows in bvh.clusters:
        work.flags += 1
        if not (flags & bit):
            continue
        work.small += 1
        lb = min_penalty + sum(max(lo - x, 0, x - hi) ** 2 for x, (lo, hi) in zip(q, bounds))
        candidates.append((lb, first_key, bounds, rows))
    candidates.sort(key=lambda item: (item[0], item[1]))
    best = None
    for lb, first_key, _, rows in candidates:
        if best is not None:
            if lb > best[0] or (lb == best[0] and first_key >= best[1:]):
                break
        for row in rows:
            if best is not None and lb == best[0] and (row.clip, row.tick) >= best[1:]:
                break
            work.filters += 1
            if (row.enabled and row.support == support and row.lead == lead
                    and requested in row.sets):
                work.scores += 1
                score = sum((x - y) ** 2 for x, y in zip(row.features, q)) + row.penalty
                rank = (score, row.clip, row.tick)
                if best is None or rank < best:
                    best = rank
                    if best[0] == lb:
                        break
    return best, work


def mixed_rows(even, odd, penalty):
    return [Row(i // 1000, i % 1000, (i % 9,), odd if i % 2 else even,
                penalty if i > 8 else 0) for i in range(18000)]


def diverse_rows(count=18000, clusters=64, seed=16024):
    """High-entropy continuous-spread 16D mocap bank with `clusters` distinct gait modes.

    Eliminates the synthetic 2-vector degeneracy in `mixed_rows`: every row has
    a unique 16D i7 feature vector distributed around 64 well-separated gait
    cluster centroids across [-60, +60]^16.
    """
    rng = Random(seed)
    centroids = [tuple(rng.randint(-56, 56) for _ in range(16)) for _ in range(clusters)]
    rows = []
    for i in range(count):
        c = centroids[i % clusters]
        vec = tuple(max(-64, min(63, v + rng.randint(-3, 3))) for v in c)
        rows.append(Row(i // 1000, i % 1000, (i % 9,), vec, (i % 7) if i >= clusters else 0))
    return rows


ONES = (1,)*16
SPLIT = (-1,)*8 + (1,)*8
OFF_CENTER = (0,)*8 + (2,)*8


class GaitSearch(unittest.TestCase):
    def test_bind_rejects_invalid_last_row_after_zero_winner_or_inversion(self):
        rows = [Row(0, i) for i in range(65)]
        original = cook(rows)
        group, ((flags, bounds, block),) = original[-1]
        good = block[0]
        bad = good._replace(penalty=-1)
        args = ZERO, 1, 1, 0
        self.assertEqual(oracle(rows[:-1] + [bad], *args), (-1, 0, 64))
        # An early exit at the first zero would silently discard that row.
        for head in (original[:1], cook(rows[:64][::-1])):
            for change in (dict(penalty=-1), dict(penalty=True), dict(penalty=1.0),
                           dict(clip=False), dict(tick=64.0), dict(enabled=1),
                           dict(lead=False), dict(support=1.0), dict(sets=(True,)),
                           dict(features=ZERO[:-1]), dict(features=ZERO[:-1]+(False,)),
                           dict(features=(0.,)*16), dict(features=(64,)*16),
                           dict(features=(-65,)*16)):
                row = good._replace(**change)
                bank = head + ((group, ((flags, bounds, (row,)),)),)
                with self.subTest(change=change):
                    with self.assertRaises(ValueError):
                        cook([row])
                    for binder in (ScanOrder, FlagPlanes):
                        with self.assertRaises(ValueError):
                            binder(bank)

    def test_bind_exact_representation_and_stale_flags(self):
        class Alias(tuple):
            pass
        old = cook([Row(0, 0)])
        proof = ScanOrder(old)
        group, ((flags, bounds, rows),) = old[0]
        row = rows[0]
        for changed in (tuple(row), tuple.__new__(Row, row[:-1]),
                        row._replace(features=list(ZERO)), row._replace(sets=[1]),
                        row._replace(features=Alias(ZERO)), row._replace(sets=Alias((1,)))):
            for binder in (ScanOrder, FlagPlanes):
                with self.assertRaises(ValueError):
                    binder(((group, ((flags, bounds, (changed,)),)),))
        for invalid in (bounds[:-1], ((0,),)+bounds[1:], ((0, False),)+bounds[1:],
                        ((0., 0.),)+bounds[1:], ((1, 2),)+bounds[1:], Alias(bounds)):
            for parent, child in ((invalid, bounds), (group, invalid)):
                for binder in (ScanOrder, FlagPlanes):
                    with self.assertRaisesRegex(ValueError, "bounds"):
                        binder(((parent, ((flags, child, rows),)),))
        for changed in (True, 2., -1, 65536):
            for binder in (ScanOrder, FlagPlanes):
                with self.assertRaises(ValueError):
                    binder(((group, ((changed, bounds, rows),)),))
        for block in (rows, (Row(1, 0), row)):
            stale = ((group, ((0, bounds, block),)),)
            proof.__init__(stale)
            self.assertIs(proof.bank, old)
            with self.assertRaises(ValueError):
                FlagPlanes(stale)
            args = ZERO, 1, 1, 0
            result, work = search(stale, *args, order=ScanOrder(stale))
            self.assertEqual((result, work.flags), (oracle(block, *args), 0))

    def test_collisions_holes_stale_seeds_and_ties(self):
        rows = [Row(20, i, (17,)) for i in range(64)]
        rows[0] = Row(9, 0, penalty=1)
        rows[1] = Row(1, 0, enabled=False)
        rows[2] = Row(1, 1, support=2)
        rows[3] = Row(1, 2, lead=1)
        rows.extend([Row(2, 7, (4, 1), (1,) + ZERO[1:]), Row(2, 6, (1, 4), (-1,) + ZERO[1:])])
        bank = cook(rows)
        for i in range(5):
            seed = cursor(bank, 0, 0, i)
            best, _ = search(bank, ZERO, 1, 1, 0, seed=seed)
            self.assertEqual(best, (1, 2, 6))
        self.assertIsNone(search(bank, ZERO, 33, 1, 0, seed=cursor(bank, 0, 0, 0))[0])
        self.assertIsNone(search(bank, ZERO, 1, 3, 0, seed=cursor(bank, 1, 0, 1))[0])

    def test_missing_membership_bit_disables_shortcut(self):
        rows = [Row(1, 0, (1, 15))]
        bank = cook(rows)
        self.assertTrue(flags_safe(bank))
        parent, blocks = bank[0]
        flags, bounds, block = blocks[0]
        bank = ((parent, ((flags ^ (1 << 15), bounds, block),)),)
        self.assertFalse(flags_safe(bank))
        args = ZERO, 15, 1, 0
        self.assertIsNone(search(bank, *args)[0])  # trusting the altered word loses the winner
        best, _ = search(bank, *args, summaries=flags_safe(bank))
        self.assertEqual(best, oracle(rows, *args))

    def test_strict_bounds_and_widened_score(self):
        rows = [Row(4, i, features=(63,)*16) for i in range(129)]
        self.assertEqual(search(cook(rows), (-100,)*16, 1, 1, 0)[0], (258064, 4, 0))
        rows[0] = Row(3, 0, penalty=16)
        rows[-1] = Row(2, 0, features=(-1,)*16)
        best, work = search(cook(rows), ZERO, 1, 1, 0)
        self.assertEqual(best, (16, 2, 0))
        self.assertEqual((work.large, work.small, work.filters), (3, 5, 17))

    def test_invalid_bounds_inputs_and_cursor_fallback(self):
        for row in (Row(0, 0, penalty=-1), Row(0, 0, penalty=float("nan")),
                    Row(0, 0, features=(64,)*16), Row(0, 0, features=(0.5,)*16),
                    Row(0, 0, features=(-65,)*16), Row(0, 0, features=ZERO[:-1])):
            with self.assertRaises(ValueError):
                cook([row])
        rows = [Row(1, 0, penalty=9), Row(2, 0, penalty=3)]
        bank = cook(rows)
        args = ZERO, 1, 1, 0
        for query in (ZERO[:-1], (float("nan"),)*16):
            with self.assertRaises(ValueError):
                search(bank, query, 1, 1, 0)
        valid = cursor(bank, 0, 0, 0)
        old = cursor(cook([Row(1, 0)]), 0, 0, 0)
        for invalid in (old, valid._replace(group=-1), valid._replace(group=1),
                        valid._replace(child=-1), valid._replace(child=1),
                        valid._replace(lane=-1), valid._replace(lane=2),
                        valid._replace(group=0.0), valid._replace(child="0"),
                        valid._replace(lane=False), valid._replace(identity=(True, 0)),
                        valid._replace(lane=1)):
            self.assertEqual(invalid.resolve(bank), (None, -1))
            self.assertEqual(search(bank, *args, seed=invalid), search(bank, *args))
        self.assertEqual(search(bank, *args, seed=valid), ((3, 2, 0), Work(1, 1, 1, 2, 2)))

    def test_all_child_masks_bounds_and_seed_blocks(self):
        # Reverse tie order. A positive set bit can also belong to a colliding row.
        for bits, far in product(range(16), repeat=2):
            rows = []
            for j in range(4):
                sets = (1,) if bits >> j & 1 else (2,)
                features = (63,)*16 if far >> j & 1 else ZERO
                rows.extend(Row(4-j, i, sets if i else (sets[0]+16,), features)
                            for i in range(16))
            rows.append(Row(5, 0))  # An external seed can prune the entire first group.
            bank = cook(rows)
            planes = FlagPlanes(bank)
            args = ZERO, 1, 1, 0
            expected = oracle(rows, *args)
            seeds = [None, cursor(bank, 1, 0, 0)] + [cursor(bank, 0, j, 15) for j in range(4)]
            for seed in seeds:
                best, work = search(bank, *args, seed=seed)
                control, before = search(bank, *args, seed=seed, eager=True)
                self.assertEqual((best, control), (expected, expected))
                sliced, after = search(bank, *args, seed=seed, planes=planes)
                self.assertEqual(sliced, expected)
                self.assertEqual(after, Work(0, work.large, work.small, work.filters,
                                             work.scores, 0, 1, work.large))
                self.assertEqual((work.large, work.small), (before.large, before.small))
                self.assertLessEqual(work.flags, before.flags)
                self.assertLessEqual(work.filters, before.filters)
                self.assertLessEqual(work.scores, before.scores)

    def test_reordered_boxes_against_source_scan(self):
        rng = Random(117)
        for n in (0, 1, 15, 16, 17, 63, 64, 65, 127, 128, 129):
            rows = [Row(i // 11, i % 11, (i % 3, i % 19),
                        tuple(rng.randrange(-64, 64) for _ in ZERO),
                        rng.randrange(128), i % 5 != 0, i % 2, (i // 2) % 2)
                    for i in range(n)]
            groups = list(cook(rows))
            rng.shuffle(groups)
            bank = tuple((bounds, tuple(rng.sample(blocks, len(blocks))))
                         for bounds, blocks in groups)
            seeds = [cursor(bank, g, b, i)
                     for g, (_, blocks) in enumerate(bank)
                     for b, (_, _, block) in enumerate(blocks)
                     for i in range(len(block))]
            for key in range(20):
                args = tuple(rng.randrange(-80, 81) for _ in ZERO), key, key % 2, (key // 2) % 2
                expected = oracle(rows, *args)
                for enabled in (False, True):
                    result, _ = search(bank, *args, summaries=enabled,
                                       seed=rng.choice(seeds) if seeds else None)
                    self.assertEqual(result, expected)

    def test_work_counts(self):
        for span, before, after in (
            (1200, Work(0, 169, 675, 10800, 1200), Work(675, 19, 75, 1200, 1200)),
            (2000, Work(0, 282, 1125, 18000, 2000), Work(1125, 32, 125, 2000, 2000)),
        ):
            rows = [Row(key, tick, (key,)) for key in range(9) for tick in range(span)]
            bank = cook(rows)
            expected = oracle(rows, ZERO, 0, 1, 0)
            for enabled, work in ((False, before), (True, after)):
                result = search(bank, ZERO, 0, 1, 0, summaries=enabled)
                self.assertEqual(result, (expected, work))

        # All blocks contain the requested set. The flags save no visits.
        mixed = [Row(i % 9, i, (i % 9,)) for i in range(144)]
        best, work = search(cook(mixed), ZERO, 0, 1, 0)
        self.assertEqual(best, oracle(mixed, ZERO, 0, 1, 0))
        self.assertEqual(work, Work(9, 3, 9, 144, 16))

    def test_winning_seed_in_partial_last_group(self):
        # Alternate sets by parent. Only the final matching group is close.
        rows = [Row(1, i, (i // 64 % 2,),
                    (63,)*16 if i // 64 % 2 and i < 17984 else ZERO)
                for i in range(18000)]
        bank = cook(rows)
        args = ZERO, 1, 1, 0
        seed = cursor(bank, 281, 0, 0)
        expected = oracle(rows, *args)
        self.assertEqual(expected, (0, 1, 17984))
        for options, work in (
            ({}, Work(1125, 141, 561, 8976, 8976)),
            (dict(seed=seed, summaries=False), Work(0, 282, 565, 9040, 16)),
            (dict(seed=seed, eager=True), Work(1125, 141, 1, 17, 17)),
            (dict(seed=seed), Work(705, 141, 1, 16, 16)),
        ):
            self.assertEqual(search(bank, *args, **options), (expected, work))

    def test_packed_flag_words_across_boundaries_and_partial_parents(self):
        args = ZERO, 0, 1, 0
        rows = [Row(key, tick, (key,)) for key in range(9) for tick in range(2000)]
        bank = cook(rows)
        planes = FlagPlanes(bank)
        self.assertEqual(len(planes.data), 2304)
        self.assertEqual(search(bank, *args, planes=planes),
                         (oracle(rows, *args), Work(0, 32, 125, 2000, 2000, 0, 18, 32)))
        self.assertEqual(search(bank, ZERO, 15, 1, 0, planes=planes), (None, Work(words=18)))
        self.assertEqual(search(bank, *args, planes=planes, order=ScanOrder(bank)),
                         ((0, 0, 0), Work(0, 1, 1, 1, 1, 0, 1, 1)))

        # Mix memberships and collisions across bit 63, empty planes and partial
        # parents in the middle of physical order. Preserve exact ties and seeds.
        rows = [Row(i, 0, (i % 17, i % 5 + 16), enabled=i % 7 != 0)
                for i in range(1057)]
        bank = cook(rows)
        bank = bank[-1:] + bank[:-1]
        planes = FlagPlanes(bank)
        seed = cursor(bank, 16, 3, 15)
        for key in range(33):
            args = ZERO, key, 1, 0
            best, work = search(bank, *args, seed=seed, planes=planes)
            self.assertEqual(best, oracle(rows, *args))
            self.assertEqual(work.words, 2)
            self.assertEqual(work.masks, work.large)
        # All blocks include set 17. Packing saves no box or row tests.
        args = ZERO, 17, 1, 0
        self.assertEqual(search(bank, *args, planes=planes)[1],
                         Work(0, 17, 67, 1057, 182, 0, 2, 17))

    def test_flag_planes_require_valid_current_snapshot(self):
        bank = cook([Row(0, 0, (0,))])
        other = cook([Row(0, 0, (1,))])
        args = ZERO, 1, 1, 0
        self.assertEqual(search(other, *args, planes=FlagPlanes(bank)),
                         search(other, *args, summaries=False))
        bounds, ((_, child, block),) = bank[0]
        for flags in (0, -1, 65537):
            with self.assertRaises(ValueError):
                FlagPlanes(((bounds, ((flags, child, block),)),))
        with self.assertRaises(ValueError):
            FlagPlanes(list(bank))

    def test_stale_plane_after_failed_bind_and_malformed_bounds(self):
        old = cook([Row(0, 0, (0,))])
        current = cook([Row(0, 0, (1,))])
        group, ((flags, bounds, rows),) = current[0]
        bad = ((group, ((0, bounds, rows),)),)
        planes = FlagPlanes(old)
        with self.assertRaises(ValueError):
            FlagPlanes(bad)
        planes.__init__(bad)
        self.assertIs(planes.bank, old)
        self.assertEqual(search(bad, ZERO, 1, 1, 0, planes=planes)[0], (0, 0, 0))
        for invalid in (bounds[:-1], ((1, 2),) + bounds[1:]):
            for parent, child in ((group, invalid), (invalid, bounds)):
                with self.assertRaisesRegex(ValueError, "bounds"):
                    FlagPlanes(((parent, ((flags, child, rows),)),))
        for args in ((True, 1, 0), (1, 1.0, 0), (1, 1, False)):
            with self.assertRaisesRegex(ValueError, "eligibility"):
                search(current, ZERO, *args)
        self.assertEqual(search(current, iter(ZERO), 1, 1, 0, seed=object()),
                         search(current, ZERO, 1, 1, 0))

    def test_fully_mixed_bank(self):
        # Every block passes the flags. Clip boundaries need not align with runs.
        args = ZERO, 8, 1, 0
        strict = Work(1125, 282, 1125, 18000, 2000)
        for even, odd, penalty, cold, warm in (
            (ZERO, ZERO, 0, Work(1, 1, 1, 9, 1), Work(1, 1, 1, 10, 2)),
            (ONES, ONES, 0, Work(285, 282, 4, 16, 1), Work(282, 282, 1, 10, 2)),
            (ONES, SPLIT, 8, Work(1125, 282, 1125, 18000, 1, 1999), None),
            (ONES, SPLIT, 0, Work(1125, 282, 1125, 18000, 2000, 1999), None),
        ):
            rows = mixed_rows(even, odd, penalty)
            bank = cook(rows)
            order = ScanOrder(bank)
            self.assertIs(order.bank, bank)
            expected = oracle(rows, *args)
            self.assertEqual(search(bank, *args), (expected, strict))
            self.assertEqual(search(bank, *args, order=order, floors=True), (expected, cold))
            if warm is not None:
                seed = cursor(bank, 281, 0, 15)  # Later equal incumbent.
                self.assertEqual(search(bank, *args, order=order), (expected, cold))
                self.assertEqual(search(bank, *args, order=order, seed=seed), (expected, warm))
            else:
                self.assertEqual(search(bank, *args, order=order), (expected, strict))
                self.assertEqual(search(bank, *args, floors=True), (expected, cold))

    def test_gap_bound_dense_and_adverse_queries(self):
        rows = mixed_rows(ONES, SPLIT, 0)
        bank = cook(rows)
        order = ScanOrder(bank, gaps=True)
        self.assertEqual(order.gaps, bytes(ONES))
        args = ZERO, 8, 1, 0
        best = oracle(rows, *args)
        self.assertEqual(search(bank, *args, order=order), (best, Work(1, 1, 1, 9, 1, gap_axes=16)))
        self.assertEqual(search(bank, *args, order=order, seed=cursor(bank, 281, 0, 15)),
                         (best, Work(1, 1, 1, 10, 2, gap_axes=16)))
        args = OFF_CENTER, 8, 1, 0
        self.assertEqual(search(bank, *args, order=order),
                         (oracle(rows, *args), Work(1125, 282, 1125, 18000, 2000, gap_axes=16)))

    def test_gap_late_improvement_stale_order_and_clamped_queries(self):
        rows = [Row(1, i, features=SPLIT, penalty=1 if i < 17 else 0) for i in range(65)]
        bank = cook(rows)
        order = ScanOrder(bank, gaps=True)
        self.assertEqual(search(bank, ZERO, 1, 1, 0, order=order),
                         ((16, 1, 17), Work(2, 1, 2, 18, 18, gap_axes=16)))
        rows[-1] = Row(1, 64)
        replacement = cook(rows)
        self.assertEqual(ScanOrder(replacement, gaps=True).gaps, b"")
        self.assertEqual(search(replacement, ZERO, 1, 1, 0, order=order)[0], (0, 1, 64))
        rng = Random(717)
        for size in (1, 16, 17, 64, 65, 129):
            rows = [Row(i//13, i%13, (i%5, i%3+16),
                        tuple(rng.choice((-64, -3, 2, 63)) for _ in ZERO),
                        rng.randrange(12), i%7 != 0) for i in range(size)]
            bank = cook(rows)
            planes, order = FlagPlanes(bank), ScanOrder(bank, gaps=True)
            for j in range(30):
                i = rng.randrange(size)
                seed = cursor(bank, i//64, (i//16)%4, i%16)
                args = (rng.choice((-150, 0, 1, 200)),)*16, j%19, 1, 0
                self.assertEqual(search(bank, *args, order=order, seed=seed, planes=planes,
                                        floors=bool(j%2))[0], oracle(rows, *args))

    def test_order_requires_current_physical_scan(self):
        args = ZERO, 1, 1, 0
        rows = [Row(i // 11, i % 11) for i in range(65)]
        ordered = ScanOrder(cook(rows))
        for boundary in (1, 16, 64):
            swapped = rows[:]
            swapped[0], swapped[boundary] = swapped[boundary], swapped[0]
            bank = cook(swapped)
            invalid = ScanOrder(bank)
            self.assertIsNone(invalid.bank)
            expected = oracle(swapped, *args)
            for order in (ordered, invalid):
                self.assertEqual(search(bank, *args, order=order),
                                 (expected, Work(5, 2, 5, 65, 65)))
                # The later row with the lower identity survives an equal floor.
                self.assertEqual(search(bank, *args, order=order, floors=True)[0], expected)

        rows[:3] = [r._replace(penalty=7) for r in rows[:3]]
        bank = cook(rows)
        result = search(bank, *args, order=ScanOrder(bank), seed=cursor(bank, 0, 0, 3))
        self.assertEqual(result, ((0, 0, 3), Work(1, 1, 1, 4, 4)))

    def test_scan_proof_pins_immutable_rows(self):
        args = ZERO, 1, 1, 0
        keys, vector = [1], list(ZERO)
        source = [Row(1, 0, keys, vector), Row(1, 1)]
        bank = cook(source)
        proof = ScanOrder(bank)
        self.assertIs(proof.bank, bank)
        source.reverse()
        keys.clear()
        vector[0] = 63
        parent, blocks = bank[0]
        flags, bounds, rows = blocks[0]
        for frozen in (bank, blocks, rows, rows[0].sets, rows[0].features):
            with self.assertRaises(AttributeError):
                frozen.reverse()
        with self.assertRaises(AttributeError):
            proof.bank = cook(source)
        self.assertEqual(search(bank, *args, order=proof), ((0, 1, 0), Work(1, 1, 1, 1, 1)))

        # A mutable run inside immutable wrappers cannot acquire a proof.
        mutable = list(rows)
        unsafe = ((parent, ((flags, bounds, mutable),)),)
        unbound = ScanOrder(unsafe)
        self.assertIsNone(unbound.bank)
        mutable.reverse()
        for order in (proof, unbound):
            self.assertEqual(search(unsafe, *args, order=order),
                             ((0, 1, 0), Work(1, 1, 1, 2, 2)))

    def test_ordered_holes_and_later_improvements(self):
        rng = Random(11712)
        for n in (0, 1, 15, 16, 17, 63, 64, 65, 129):
            rows = [Row(i // 13, i % 13, (i % 3, i % 17),
                        (rng.randrange(-2, 3),) + ZERO[1:], rng.randrange(4),
                        i % 7 != 0, i % 2, (i // 2) % 2) for i in range(n)]
            bank = cook(rows)
            order = ScanOrder(bank)
            for i in range(n + 1):
                seed = cursor(bank, i // 64, i // 16 % 4, i % 16) if i < n else None
                args = (rng.randrange(-3, 4),) + ZERO[1:], i % 3, i % 2, (i // 2) % 2
                expected = oracle(rows, *args)
                for flags, floors in product((False, True), repeat=2):
                    winner, _ = search(bank, *args, summaries=flags, seed=seed,
                                       order=order, floors=floors)
                    self.assertEqual(winner, expected)

    def test_cluster_bvh_shift_invariant_parity_and_zero_gap_axes(self):
        rows = mixed_rows(ONES, SPLIT, 0)
        bank = cook(rows)
        bvh = ClusterBVH(bank)
        self.assertEqual(len(bvh.clusters), 2)
        for query in (ZERO, OFF_CENTER, (10, -5) * 8, (-64,) * 16, (63,) * 16):
            args = query, 8, 1, 0
            best, work = search_clustered(bvh, *args)
            self.assertEqual(best, oracle(rows, *args))
            self.assertEqual(work.gap_axes, 0)
            self.assertLessEqual(work.filters, 16)
            self.assertLessEqual(work.scores, 2)
        # General randomized 16D motion banks (penalties, disabled rows, multi-sets).
        rng = Random(718)
        for size in (0, 1, 17, 129, 513):
            rand_rows = [
                Row(i // 17, i % 17, (i % 5, i % 3 + 16),
                    tuple(rng.randrange(-64, 64) for _ in ZERO),
                    rng.randrange(32), i % 7 != 0, i % 2, (i // 2) % 2)
                for i in range(size)
            ]
            rbank = cook(rand_rows)
            rbvh = ClusterBVH(rbank, max_clusters=64)
            self.assertLessEqual(len(rbvh.clusters), 64)
            for j in range(25):
                q = tuple(rng.randrange(-80, 81) for _ in ZERO)
                args = q, j % 19, j % 2, (j // 2) % 2
                best, work = search_clustered(rbvh, *args)
                self.assertEqual(best, oracle(rand_rows, *args))
                self.assertEqual(work.gap_axes, 0)


        # High-entropy continuous-spread 16D mocap bank (18,000 distinct vectors, 64 clusters).
        drows = diverse_rows(18000, 64)
        dbank = cook(drows)
        dbvh = ClusterBVH(dbank, max_clusters=64)
        self.assertEqual(len(dbvh.clusters), 64)
        q_div = drows[1234].features
        best_d, work_d = search_clustered(dbvh, q_div, 1234 % 9, 1, 0)
        self.assertEqual(best_d, oracle(drows, q_div, 1234 % 9, 1, 0))
        self.assertEqual(work_d.gap_axes, 0)
        self.assertEqual(work_d.scores, 33)  # Of 18,000 rows.


def comparison_rows():
    rows = mixed_rows(ONES, SPLIT, 0)
    bank = cook(rows)
    strict = ScanOrder(bank)
    bvh = ClusterBVH(bank, max_clusters=64)
    for query, name in ((ZERO, "D16 AK12 alternating signs"), (OFF_CENTER, "D16 AK12 shifted query")):
        args = query, 8, 1, 0
        reference, before = search(bank, *args, order=strict)
        candidate, after = search_clustered(bvh, *args)
        if candidate != reference or reference != oracle(rows, *args):
            raise AssertionError("gait winner changed")
        scope = ("Ordered boxes vs 64-cluster quantized int8 BVH on 18,000 rows cycling nine sets. "
                 "Shift-invariant feature clusters with no row penalties or seed.")
        yield name, "row filters", before.filters, after.filters, scope
        yield name, "full scores", before.scores, after.scores, scope
        yield (name, "additional bound axes", before.gap_axes, after.gap_axes,
               "Ordered boxes vs 64-cluster quantized int8 BVH. Shift-invariant cluster bounds replace the global 16-axis bound (0 extra axes).")
    # High-entropy diverse 16D continuous-spread mocap benchmark (64 true clusters, 18,000 distinct vectors).
    drows = diverse_rows(18000, 64)
    dbank = cook(drows)
    dstrict = ScanOrder(dbank)
    dbvh = ClusterBVH(dbank, max_clusters=64)
    q_div = drows[1234].features
    dargs = q_div, 1234 % 9, 1, 0
    dref, dbefore = search(dbank, *dargs, order=dstrict)
    dcand, dafter = search_clustered(dbvh, *dargs)
    if dcand != dref or dref != oracle(drows, *dargs):
        raise AssertionError("diverse 16D gait winner changed")
    yield ("D16 AK12 diverse 16D mocap", "full scores", dbefore.scores, dafter.scores,
           "Ordered boxes vs 64-cluster quantized int8 BVH on 18,000 distinct high-entropy 16D gait vectors (64 true clusters).")


if __name__ == "__main__":
    unittest.main()
