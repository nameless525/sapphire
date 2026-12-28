"""AK18 synthetic controls on classified displays. No release or device evidence."""
from collections import Counter, defaultdict
from fractions import Fraction
from itertools import combinations, permutations, product
from pathlib import Path
from random import Random
import sys
from typing import NamedTuple, Optional
import unittest

if __package__:
    from . import m7_campaign, m7_life
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_campaign
    import m7_life


class Act(NamedTuple):
    time: int
    actor: int
    kind: int
    span: int       # unique continuous observation for this actor
    family: int


def recurrence(acts, work):
    """Return predecessor, streak and reuse delay for each already deduplicated act."""
    previous, last_use = {}, {}
    rows = []
    for i, act in enumerate(acts):
        key = act.actor, act.kind, act.span
        j, prior_family = previous.get(key, (None, None))
        t = last_use.get((key, act.family))
        work["lookups"] += 2
        streak = 1
        if j is not None and prior_family == act.family:
            streak += rows[j][1]
        rows.append((j, streak, None if t is None else act.time - t))
        previous[key] = i, act.family
        last_use[key, act.family] = act.time
    return rows


def scan_acts(acts, work):
    acts = tuple(acts)
    rows = []
    for i, act in enumerate(acts):
        prior = []
        for j in range(i):
            work["visits"] += 1
            if acts[j][1:4] == act[1:4]:
                prior.append(j)
        streak, delay = 1, None
        for j in reversed(prior):
            if acts[j].family == act.family:
                delay = act.time - acts[j].time
                break
        for j in reversed(prior):
            if acts[j].family != act.family:
                break
            streak += 1
        rows.append((prior[-1] if prior else None, streak, delay))
    return rows


# The fixture's source phases are exact hundredths of an unwrapped turn.
# Each frame spans a positive duration at constant observed rates.
class Loop(NamedTuple):
    kind: int
    family: int
    instance: int
    start: int
    end: int
    step: Optional[int] = None  # positive successor, zero confirmed break or duplicate


class Frame(NamedTuple):
    duration: int
    visible: dict
    authored: frozenset = frozenset()  # exact sorted pairs of visible peers of a kind
    cut: bool = False


def checked(frame, *, previous=None, snapshot=False):
    """Validate classifications before counting. Only immutable loops can be shared."""
    if (type(frame) is not Frame or type(frame.duration) is not int or frame.duration <= 0
            or type(frame.cut) is not bool or type(frame.visible) is not dict
            or type(frame.authored) not in (set, frozenset)):
        raise ValueError("invalid display interval")
    visible = frame.visible.copy() if snapshot else frame.visible
    for actor, loop in visible.items():
        if (type(actor) is not int or type(loop) is not Loop or type(loop.kind) is not int
                or type(loop.family) is not int or type(loop.instance) is not int
                or type(loop.start) is not int or type(loop.end) is not int
                or loop.step is not None and (type(loop.step) is not int or not 0 <= loop.step < 100)):
            raise ValueError("invalid actor or loop")
        if loop.step or loop.start == loop.end:
            prior = previous.get(actor) if previous and not frame.cut else None
            adjacent = (prior and prior[:3] == loop[:3] and prior.start == prior.end
                        and loop.start == loop.end)
            if loop.step and (not adjacent or prior.end + loop.step != loop.start):
                raise ValueError("invalid displayed successor")
            if adjacent and prior.end != loop.start and loop.step is None:
                raise ValueError("unclassified change between held poses")
    for pair in frame.authored:
        if (type(pair) is not tuple or len(pair) != 2 or
                any(type(p) is not int or p not in visible for p in pair) or
                pair[0] >= pair[1] or visible[pair[0]].kind != visible[pair[1]].kind):
            raise ValueError("invalid authored pair")
    if snapshot:
        return Frame(frame.duration, visible, frozenset(frame.authored), frame.cut)
    return frame


def classified(frames, *, snapshot=False):
    """Keep the previous display intact even when a producer reuses its buffers."""
    previous = None
    snapshot = snapshot or type(frames) not in (list, tuple)
    for item in frames:
        frame = checked(item, previous=previous, snapshot=snapshot)
        previous = frame.visible
        yield frame


def replay(frames):
    """Replay requires storage. Freeze scratch buffers before requesting another item."""
    if type(frames) in (list, tuple):
        for _ in classified(frames):
            pass
        return frames
    return tuple(classified(frames))


def mannerisms(frames):
    """Any common family during an overlap counts once per encounter and activity."""
    entries = {}
    since = {}
    for i, frame in enumerate(classified(frames)):
        since = {p: i if frame.cut else since.get(p, i) for p in frame.visible}
        for a, b in combinations(sorted(frame.visible), 2):
            x, y = frame.visible[a], frame.visible[b]
            if x.kind == y.kind:
                key = (a, b, max(since[a], since[b]), x.kind)
                entries[key] = entries.get(key, False) or x.family == y.family
    return entries


def matching_pairs(visible, work, grouped):
    """Share only the linear phase test. All members differ by constant whole turns."""
    if grouped:
        by_motion = defaultdict(list)
        for actor, a in visible.items():
            by_motion[a.kind, a.family, a.start % 100, a.end - a.start].append(actor)
        groups = by_motion.values()
    else:
        groups = ((actor,) for actor in visible)  # original one-actor bin scan

    bins = defaultdict(list)
    for group in groups:
        work["groups"] += 1
        x = visible[group[0]]
        slot = (x.start % 100) // 5
        bins[x.kind, x.family, slot].append(group)
        for neighbor in ((slot - 1) % 20, slot, (slot + 1) % 20):
            for other in bins.get((x.kind, x.family, neighbor), ()):
                if other is group and len(group) == 1:
                    continue
                work["phase_checks"] += 1
                y = visible[other[0]]
                turns = (x.start - y.start + 50) // 100
                if (abs(x.start - y.start - 100 * turns) > 5 or
                        abs(x.end - y.end - 100 * turns) > 5):
                    continue
                if other is group:
                    yield from combinations(group, 2)
                else:
                    yield from product(group, other)


def indexed(frames, work, *, grouped=True, runs=None):
    """Count all peer time and retain each qualifying run with its exact boundaries."""
    first = len(runs) if runs is not None else 0
    try:
        return _indexed(frames, work, grouped, runs)
    except Exception:
        if runs is not None:
            del runs[first:]
        raise


def _indexed(frames, work, grouped, runs):
    totals, hits, active = Counter(), [], {}
    now = 0
    def finish(now):
        for key, (start, x, y, end_x, end_y) in active.items():
            if runs is not None:
                runs.append((key, start, now, end_x - x, end_y - y))
            if min(end_x - x, end_y - y) >= 200:
                hits.append((key, start, now))

    for frame in classified(frames):
        counts = Counter()
        following = {}
        for a in frame.visible.values():
            totals[a.kind, False] += counts[a.kind] * frame.duration
            counts[a.kind] += 1
        for left, right in matching_pairs(frame.visible, work, grouped):
            work["pair_updates"] += 1
            pair = (left, right) if left < right else (right, left)
            x, y = frame.visible[pair[0]], frame.visible[pair[1]]
            key = (pair, x.kind, x.family, x.instance, y.instance, pair in frame.authored)
            prior = active.get(key)
            if (frame.cut or prior is None
                    or prior[3:] != (x.start - (x.step or 0), y.start - (y.step or 0))
                    or (prior[3] - prior[4] + 50) // 100 != (x.start - y.start + 50) // 100):
                first = now, x.start, y.start
            else:
                first = prior[:3]
                del active[key]
            following[key] = (*first, x.end, y.end)
        for left, right in frame.authored:
            kind = frame.visible[left].kind
            totals[kind, False] -= frame.duration
            totals[kind, True] += frame.duration
        finish(now)
        active = following
        work["peak_pairs"] = max(work["peak_pairs"], len(active))
        now += frame.duration
    finish(now)
    return +totals, sorted(hits)


def matched_rows(visible, ranks, work):
    """Yield higher-ranked peers in sparse words of at most 64 bits."""
    members = defaultdict(lambda: defaultdict(int))
    peers = defaultdict(lambda: defaultdict(int))
    bins = defaultdict(list)
    for actor, loop in visible.items():
        start = loop.start % 100
        # Remove the same whole turns from both endpoints. Never wrap the end alone.
        group = (loop.kind, loop.family, start, start + loop.end - loop.start)
        if group not in members:
            bins[loop.kind, loop.family, start // 5].append(group)
        word, bit = divmod(ranks[actor], 64)
        members[group][word] |= 1 << bit

    def include(left, right):
        for word, bits in members[right].items():
            peers[left][word] |= bits
            work["unions"] += 1

    for groups in bins.values():
        groups.sort(key=lambda g: g[3])
        work["sort_keys"] += len(groups)
    for (kind, family, slot), groups in bins.items():
        # Within a bin starts already agree to tolerance. Earlier ends are
        # monotone, so the first miss excludes the entire remaining prefix.
        adjacent = bins.get((kind, family, (slot + 1) % 20), ())
        lift = 100 if slot == 19 else 0
        lo = 0
        for i, group in enumerate(groups):
            include(group, group)  # the row filter also removes self
            for j in range(i - 1, -1, -1):
                work["range_checks"] += 1
                if group[3] - groups[j][3] > 5:
                    break
                include(group, groups[j])
                include(groups[j], group)
            # The neighboring bin's lower bound can only rise. Charge
            # both stopping comparisons and lift both endpoints at the seam.
            while lo < len(adjacent):
                work["range_checks"] += 1
                if adjacent[lo][3] + lift >= group[3] - 5:
                    break
                lo += 1
            for j in range(lo, len(adjacent)):
                other = adjacent[j]
                work["range_checks"] += 1
                if other[3] + lift > group[3] + 5:
                    break
                work["start_checks"] += 1
                if other[2] + lift - group[2] <= 5:
                    include(group, other)
                    include(other, group)

    for group, words in members.items():
        for word, bits in words.items():
            while bits:
                bit = bits & -bits
                bits ^= bit
                rank = 64 * word + bit.bit_length() - 1
                for block, mask in peers[group].items():
                    work["row_visits"] += 1
                    if block >= word:
                        higher = mask if block > word else mask & -(bit << 1)
                        if higher:
                            yield rank, block, higher


def masked(frames, work, runs=None):
    """Discover the roster by replay when the producer cannot declare it."""
    frames = replay(frames)
    actors = sorted({p for f in frames for p in f.visible})
    return _sweep(actors, frames, work, runs)


def streamed(actors, frames, work, runs=None):
    """One pass with an independently declared, ordered actor roster."""
    actors = tuple(actors)
    if any(type(a) is not int or i and a <= actors[i-1] for i, a in enumerate(actors)):
        raise ValueError("require a strictly sorted integer roster")
    first = len(runs) if runs is not None else 0
    try:
        return _sweep(actors, classified(frames, snapshot=True), work, runs)
    except Exception:
        # A late bad interval or an interrupted source invalidates this sample.
        # Retain the charged work and only the caller's previous samples.
        if runs is not None:
            del runs[first:]
        raise


def _sweep(actors, frames, work, runs):
    ranks = {actor: i for i, actor in enumerate(actors)}
    totals, hits, active = Counter(), [], {}
    previous, now = {}, 0

    def close(row, first, bits, start, partners):
        rank, block, joined = row
        left = actors[rank]
        # Continuity has preserved all identities through the last interval.
        x = previous[left]
        one = x.end - start
        while bits:
            bit = bits & -bits
            bits ^= bit
            right = actors[64 * block + bit.bit_length() - 1]
            y = previous[right]
            key = ((left, right), x.kind, x.family, x.instance, y.instance, joined)
            two = y.end - partners[right]
            work["expansions"] += 1
            if runs is not None:
                runs.append((key, first, now, one, two))
            if min(one, two) >= 200:
                hits.append((key, first, now))

    for frame in frames:
        steady, authored, counts = defaultdict(int), defaultdict(int), Counter()
        wide_step = False
        by_step = compatible = None
        for actor, loop in frame.visible.items():
            if actor not in ranks:
                raise ValueError("actor outside declared roster")
            totals[loop.kind, False] += counts[loop.kind] * frame.duration
            counts[loop.kind] += 1
            prev = previous.get(actor) if not frame.cut else None
            step = loop.step or 0
            if prev and prev[:3] == loop[:3] and prev.end + step == loop.start:
                word, bit = divmod(ranks[actor], 64)
                steady[word] |= 1 << bit
                if step >= 90:
                    wide_step = True
        # Two matched endpoints can switch integer bands only across a gap
        # of at least 100 - 2*5. Filter such joins without expanding pairs.
        if wide_step:
            by_step, compatible = defaultdict(lambda: defaultdict(int)), {}
            for actor, loop in frame.visible.items():
                word, bit = divmod(ranks[actor], 64)
                by_step[word][loop.step or 0] |= 1 << bit
                work["step_writes"] += 1
        for left, right in frame.authored:
            kind = frame.visible[left].kind
            totals[kind, False] -= frame.duration
            totals[kind, True] += frame.duration
            block, bit = divmod(ranks[right], 64)
            authored[ranks[left], block] |= 1 << bit

        current = {}
        for rank, block, mask in matched_rows(frame.visible, ranks, work):
            planned = mask & authored.get((rank, block), 0)
            if planned:
                current[rank, block, True] = planned
            if mask ^ planned:
                current[rank, block, False] = mask ^ planned
        work["scratch_writes"] += len(current)
        following = {}
        for identity, claim in active.items():
            row, first = identity
            bits, start, partners = claim
            rank, block, _ = row
            both = steady[block] if steady[rank // 64] & (1 << (rank % 64)) else 0
            keep = bits & both & current.get(row, 0)
            if keep and wide_step:
                step = frame.visible[actors[rank]].step or 0
                if (step, block) not in compatible:
                    mask = 0
                    for delta, members in by_step[block].items():
                        work["step_checks"] += 1
                        if abs(step - delta) <= 10:
                            mask |= members
                    compatible[step, block] = mask
                keep &= compatible[step, block]
            if bits ^ keep:
                close(row, first, bits ^ keep, start, partners)
            if keep:
                following[identity] = claim if keep == bits else (keep, start, partners)
                current[row] ^= keep
                work["scratch_writes"] += 1
        # Share at most one word of opening phases per new partner block.
        # A long-lived bit need not pin the rest of its original crowd.
        openings = None
        for row, bits in current.items():
            if bits:
                if openings is None:
                    openings = defaultdict(dict)
                    for actor, loop in frame.visible.items():
                        openings[ranks[actor] // 64][actor] = loop.start
                    work["phase_writes"] += len(frame.visible)
                rank, block, _ = row
                following[row, now] = bits, frame.visible[actors[rank]].start, openings[block]
        work["peak_rows"] = max(work["peak_rows"], len(active) + len(current) + len(following))
        active, previous = following, frame.visible
        now += frame.duration
        work["mask_writes"] += len(active)
        work["peak_masks"] = max(work["peak_masks"], len(active))
    for (row, first), (bits, start, partners) in active.items():
        close(row, first, bits, start, partners)
    return +totals, sorted(hits)


def scan_pairs(frames, work):
    """Enumerate all actor pairs independently and segment each pair's timeline."""
    frames = replay(frames)
    actors = sorted({p for f in frames for p in f.visible})
    totals, hits = Counter(), []
    for pair in combinations(actors, 2):
        groups = []
        now, last = 0, None
        for frame in frames:
            x, y = (frame.visible.get(p) for p in pair)
            joined = pair in frame.authored
            if x and y and x.kind == y.kind:
                totals[x.kind, joined] += frame.duration
                work["pair_visits"] += 1
            if x and y and x[:2] == y[:2]:
                begin = Fraction(x.start - y.start, 100)
                end = Fraction(x.end - y.end, 100)
                # The full relative motion must fit in one closed tolerance band.
                if max(abs(begin - round(begin)), abs(end - round(begin))) <= Fraction(1, 20):
                    key = (pair, x.kind, x.family, x.instance, y.instance, joined)
                    dx, dy = x.step or 0, y.step or 0
                    if (frame.cut or not last or last[0] != key
                            or last[1] + dx != x.start or last[2] + dy != y.start
                            or round(Fraction(last[1] - last[2], 100)) != round(begin)):
                        groups.append((key, now, []))
                    else:
                        # Only a continuing pair receives the boundary advances.
                        groups[-1][2].append((0, dx, dy))
                    groups[-1][2].append((frame.duration, x.end - x.start, y.end - y.start))
                    last = key, x.end, y.end
                    now += frame.duration
                    continue
            last = None
            now += frame.duration
        for key, start, spans in groups:
            duration, one, two = map(sum, zip(*spans))
            if one >= 200 and two >= 200:
                hits.append((key, start, start + duration))
    return +totals, sorted(hits)


def observations(case):
    """Produce the same input, including allocation, for each side of the comparison."""
    if case == "restart":
        for i in range(12):
            yield Frame(1, {p: Loop(0, 0, int(p <= i), 200*i, 200*i + 200) for p in range(12)})
        return
    if case == "sparse":
        for i in range(600):
            yield Frame(9, {p: Loop(0, p % 4, p, i, i+1)
                            for p in range(64) if (p+i//5) % 64 < 6})
        return
    groups = {"dense": 1, "eight": 8}[case]
    for i in range(600):
        yield Frame(9, {p: Loop(0, p % groups, p, i, i+1) for p in range(64)},
                    frozenset({(0, 8)}))


def benchmark():
    """Report traced allocation separately from process time. Include sorted hit output."""
    import gc
    from statistics import median
    from time import process_time_ns
    import tracemalloc

    for case in ("dense", "eight", "sparse", "restart"):
        def retained():
            return masked(list(observations(case)), Counter())

        def direct():
            return streamed(range(64), observations(case), Counter())

        reference = indexed(observations(case), Counter())
        if retained() != reference or direct() != reference:
            raise AssertionError(case)
        del reference
        timings, peaks = defaultdict(list), {}
        for route in (retained, direct):
            gc.collect()
            tracemalloc.start()
            result = route()
            peaks[route] = tracemalloc.get_traced_memory()[1]
            tracemalloc.stop()
            del result
        for i in range(8):
            for route in ((direct, retained) if i % 2 else (retained, direct)):
                gc.collect()
                start = process_time_ns()
                result = route()
                timings[route].append(process_time_ns() - start)
                del result
        for route in (retained, direct):
            print(case, route.__name__, peaks[route], "traced B",
                  round(median(timings[route])/10**6, 3), "median process ms")


class Variety(unittest.TestCase):
    def test_sampling(self):
        active = windows = samples = 0
        for stage, expected in (("S", (6, 160)), ("H", (28, 640))):
            draws = set()
            rows = m7_campaign.template(stage)["runs"]
            slots = [("campaign", (r["route"], r["magic"]), 1, r) for r in rows]
            slots.extend(("life", r["study"], r["replicate"], r)
                         for r in m7_life.template(stage)["runs"]
                         if r["study"] in {"town", "continuity"})
            for arm, assignment, replicate, row in slots:
                hours = row["intervals"][-1]["hour"]
                self.assertIn(hours, (100, 300))
                active += hours
                for b in range(hours // 5):
                    draws.add((stage, arm, assignment, replicate, b))
                for start in ([0, 75, 275] if hours == 300 else [0, 75]):
                    self.assertEqual(sum(start <= 5*b < start + 25 for b in range(hours // 5)), 5)
                    windows += 1
            self.assertEqual((len(slots), len(draws)), expected)
            samples += len(draws)
        self.assertEqual((active, samples * 300, windows * 2 * 5), (4000, 800 * 300, 710))

    def test_selection_with_tied_ranks(self):
        # A frozen choice with every rank tied exercises the stable ID tie-break.
        def pick(rows, last):
            available = defaultdict(list)
            for family, take, resident, eligible in rows:
                if resident and eligible:
                    available[family].append(take)
            if not available:
                return None
            family = min(available, key=lambda f: (f == last, f))
            return family, min(available[family])

        a, mirrored, b = (1, 1, True, True), (1, 2, True, True), (2, 3, True, True)
        absent, private = (3, 4, False, True), (4, 5, True, False)
        for rows in permutations((a, mirrored, b, absent, private)):
            self.assertEqual(pick(rows, 1), (2, 3))
            self.assertEqual(pick(rows, None), (1, 1))
        self.assertEqual(pick([mirrored, a, absent, private], 1), (1, 1))
        self.assertIsNone(pick([absent, private], 1))

    def test_encounters(self):
        same = Frame(1, {p: Loop(0, 1, 0, 0, 100) for p in (4, 2)})
        other = same._replace(visible={2: same.visible[2], 4: Loop(0, 2, 1, 0, 100)})
        alone = Frame(1, {4: same.visible[4]})
        self.assertEqual(mannerisms([other, same, same, other, alone, other, same._replace(cut=True)]),
                         {(2, 4, 0, 0): True, (2, 4, 5, 0): False, (2, 4, 6, 0): True})

    def test_recurring(self):
        acts = [Act(i, i % 8, i // 8 % 2, i // 128, i // 32 % 3) for i in range(256)]
        work = Counter()
        rows = recurrence(acts, work)
        self.assertEqual(rows, scan_acts(acts, work))
        self.assertEqual(rows[16], (0, 2, 16))
        self.assertEqual(rows[96], (80, 1, 80))
        self.assertEqual(rows[128], (None, 1, None))
        self.assertEqual((work["visits"], work["lookups"]), (32640, 512))
        self.assertEqual(rows, recurrence(iter(acts), Counter()))
        self.assertEqual(rows, scan_acts(iter(acts), Counter()))

    def check_pairs(self, frames):
        work, expected, actual = Counter(), [], []
        totals, hits = indexed(frames, work, runs=expected)
        self.assertEqual((totals, hits), scan_pairs(frames, work))
        single = Counter()
        self.assertEqual((totals, hits), indexed(frames, single, grouped=False))
        self.assertEqual(work["pair_updates"], single["pair_updates"])
        work["single_checks"] = single["phase_checks"]
        self.assertEqual((totals, hits), masked(frames, work, actual))
        self.assertEqual(sorted(actual), sorted(expected))  # includes short, rejected runs
        roster = sorted({p for frame in frames for p in frame.visible})
        streamed_runs = []
        self.assertEqual((totals, hits), streamed(roster, iter(frames), Counter(), streamed_runs))
        self.assertEqual(streamed_runs, actual)
        return totals, hits, work

    def test_boundaries(self):
        def sample(start, end, offset=5, delta=0, family=0, instance=1, **kw):
            return Frame(7, {1: Loop(0, 0, 1, start, end),
                             2: Loop(0, family, instance, start + offset, end + offset + delta)}, **kw)
        # Wrap, equality at 5%, both directions, holds, and no double counting.
        for offset in (-95, 95, -5, 5, 100):
            frames = [sample(0, 90, offset), sample(90, 90, offset), sample(90, 410, offset)]
            totals, hits, _ = self.check_pairs(frames)
            self.assertEqual(totals, {(0, False): 21})
            self.assertEqual([h[1:] for h in hits], [(0, 21)])
        for frame in (sample(0, 200, 6), sample(0, 200, 0, -1),
                      sample(0, 200, 0, 100), sample(0, 200, family=1)):
            self.assertEqual(self.check_pairs([frame])[:2], ({(0, False): 7}, []))
        self.assertEqual(len(self.check_pairs([sample(0, 200)])[1]), 1)

    def test_discontinuities(self):
        first = Frame(3, {p: Loop(0, 1, 1, 0, 100) for p in (3, 4)})
        second = Frame(8, {p: Loop(0, 1, 1, 100, 200) for p in (3, 4)})
        self.assertEqual([h[1:] for h in self.check_pairs([first, second])[1]], [(0, 11)])
        for suffix in ([second._replace(cut=True)], [first], [Frame(1, {}), second],
                       [second._replace(authored=frozenset({(3, 4)}))]):
            self.assertFalse(self.check_pairs([first, *suffix])[1])
        for field in ("kind", "family", "instance"):
            changed = {p: loop._replace(**{field: 2}) for p, loop in second.visible.items()}
            self.assertFalse(self.check_pairs([first, Frame(8, changed)])[1])

    def test_displayed_quarter_turns(self):
        # Four frozen landmarks and two independently observed returns to pose 0.
        def displayed(ordinal, previous=None):
            cycle, cell = divmod(ordinal, 4)
            phase = 100 * cycle + (0, 25, 50, 75)[cell]
            if previous is not None and ordinal not in (previous, previous + 1):
                raise ValueError("missing or reordered displayed pose")
            step = 25 if previous is not None and ordinal != previous else 0
            return Frame(250, {p: Loop(0, 0, p, phase, phase, step) for p in (1, 2)})

        key = ((1, 2), 0, 0, 1, 2, False)
        frames = [displayed(0)] + [displayed(i, i-1) for i in range(1, 9)]
        unknown = [Frame(250, {p: Loop(0, 0, p, t, t) for p in (1, 2)})
                   for t in range(0, 201, 25)]
        for route in (indexed, masked, scan_pairs):
            with self.assertRaisesRegex(ValueError, "unclassified"):
                route(iter(unknown), Counter())
        for missing in (2, 5, 7):
            with self.assertRaises(ValueError):
                displayed(missing, 3)
        totals, hits, work = self.check_pairs(frames)
        self.assertEqual((totals, hits), ({(0, False): 2250}, [(key, 0, 2250)]))
        self.assertEqual((work["mask_writes"], work["phase_writes"], work["expansions"],
                          work["step_checks"]), (9, 2, 1, 0))
        # Do not infer a return at the end of an incomplete recording.
        rows = []
        self.assertEqual(streamed((1, 2), iter(frames[:-1]), Counter(), rows),
                         ({(0, False): 2000}, []))
        self.assertEqual(rows, [(key, 0, 2000, 175, 175)])
        still = displayed(4, 4)
        self.assertFalse(self.check_pairs([still] * 12)[1])
        self.assertEqual(self.check_pairs([*frames[:5], still, *frames[5:]])[1],
                         [(key, 0, 2500)])
        # A confirmed break has no successor claim, even if endpoints look regular.
        for middle in ([still], [still._replace(cut=True)], [Frame(1, {}), still]):
            self.assertFalse(self.check_pairs([*frames[:4], *middle, *frames[5:]])[1])
        # Both actors can keep stepping while a change of pair status resets the run.
        changed = [f._replace(authored={(1, 2)}) for f in frames[4:]]
        self.assertEqual(self.check_pairs(frames[:4] + changed)[:2],
                         ({(0, False): 1000, (0, True): 1250}, []))

    def test_stepped_band_and_progress(self):
        def held(left, right, dx=0, dy=0):
            return Frame(1, {1: Loop(0, 1, 1, left, left, dx),
                             2: Loop(0, 1, 2, right, right, dy)})
        key = ((1, 2), 0, 1, 1, 2, False)
        # The relative phase moves from -5 to +5 through a verified step.
        frames = [held(0, 5), held(99, 94, 99, 89), held(190, 185, 91, 91),
                  held(210, 205, 20, 20)]
        self.assertEqual(self.check_pairs(frames)[1], [(key, 0, 4)])
        # A 90-point step by only one actor changes the offset from +5 to +95.
        # Both sides pass separately, but their nearest whole turns differ.
        frames = [held(0, -5), held(95, 90, 95, 95), held(185, 90, 90),
                  held(260, 165, 75, 75), held(295, 200, 35, 35)]
        totals, hits, work = self.check_pairs(frames)
        self.assertEqual((totals, hits), ({(0, False): 5}, []))
        self.assertGreater(work["step_checks"], 0)
        rows = []
        masked(frames, Counter(), rows)
        self.assertEqual(rows, [(key, 0, 2, 95, 95), (key, 2, 5, 110, 110)])
        # Other actor can be just short even at a passing relative phase.
        frames = [held(0, 0), held(75, 75, 75, 75), held(150, 150, 75, 75),
                  held(200, 199, 50, 49)]
        self.assertFalse(self.check_pairs(frames)[1])
        self.assertEqual(self.check_pairs(frames + [held(200, 200, 0, 1)])[1],
                         [(key, 0, 5)])

    def test_held_cels_and_tier_change(self):
        key = ((1, 2), 0, 0, 1, 2, False)
        for cadence in (2, 3):
            for lag in (0, 25):
                frames = []
                for i in range(9 * cadence):
                    cell, repeat = divmod(i, cadence)
                    step = 25 if cell and not repeat else 0
                    frames.append(Frame(1, {p: Loop(0, 0, p, t, t, step)
                                            for p, t in ((1, 25*cell), (2, 25*cell - lag))}))
                self.assertEqual(self.check_pairs(frames)[:2],
                                 ({(0, False): len(frames)}, [] if lag else [(key, 0, len(frames))]))

        # Mesh → held impostor → mesh. A verified shared landmark keeps
        # the same loop. A different pose on promotion breaks the run.
        def mesh(start):
            return Frame(2, {p: Loop(0, 0, p, start, start + 50) for p in (1, 2)})
        holds = [Frame(1, {p: Loop(0, 0, p, t, t, 25 if t > 50 else 0) for p in (1, 2)})
                 for t in range(50, 151, 25)]
        self.assertEqual(self.check_pairs([mesh(0), *holds, mesh(150)])[1], [(key, 0, 9)])
        self.assertFalse(self.check_pairs([mesh(0), *holds, mesh(151)])[1])

    def test_stepped_crowd_across_words(self):
        # Both cohorts match on either side of a jump. Only same-cohort
        # pairs stay in the same whole-turn band across the boundary.
        phases = ((0, -5), (95, 90), (185, 90), (260, 165), (295, 200))
        frames = []
        for i, row in enumerate(phases):
            actors = {}
            for p in range(66):
                phase = row[p % 2]
                step = phase - phases[i-1][p % 2] if i else 0
                actors[p] = Loop(0, 0, p, phase, phase, step)
            frames.append(Frame(1, actors))
        totals, hits, work = self.check_pairs(frames)
        self.assertEqual(totals, {(0, False): 2145 * 5})
        self.assertEqual([(key[0], start, end) for key, start, end in hits],
                         [((a, b), 0, 5) for a, b in combinations(range(66), 2) if a % 2 == b % 2])
        self.assertEqual((work["step_writes"], work["step_checks"], work["expansions"]),
                         (132, 10, 2145 + 33*33))

    def test_bad_step_claims(self):
        first = Frame(2, {p: Loop(0, 0, p, 0, 0) for p in (1, 2)})
        next_pose = Loop(0, 0, 1, 25, 25, 25)
        second = Frame(3, {1: next_pose})
        for frames in ([second], [first, second._replace(cut=True)], [first, Frame(1, {}), second],
                       [Frame(1, {1: first.visible[1]._replace(start=-1)}), second],
                       *([first, Frame(3, {1: next_pose._replace(**changes)})] for changes in
                         ({"instance": 2}, {"family": 1}, {"kind": 1}, {"end": 26},
                          {"step": True}, {"step": None}, {"step": 25.0}, {"step": -1},
                          {"step": 26}, {"start": 100, "end": 100, "step": 100}))):
            for route in (indexed, masked, scan_pairs):
                with self.assertRaises(ValueError):
                    route(iter(frames), Counter())
            rows = ["earlier"]
            with self.assertRaises(ValueError):
                streamed((1, 2), iter([first, Frame(1, {}), *frames]), Counter(), rows)
            self.assertEqual(rows, ["earlier"])

    def test_single_pass_reused_buffers_and_unseen_roster_entries(self):
        # Two full cycles followed by a short match with a changed authored
        # status. Both visibility and pair buffers are reused and then cleared.
        roster = range(-65, 65)
        frames = [Frame(7, {p: Loop(0, 3, p, i*100, (i+1)*100) for p in (-65, 0, 64)},
                        frozenset({(-65, 64)}) if i < 2 else frozenset()) for i in range(3)]

        def source():
            scratch, pairs = {}, set()
            for frame in frames:
                scratch.update(frame.visible)
                pairs.update(frame.authored)
                yield Frame(frame.duration, scratch, pairs)
                scratch.clear()
                pairs.clear()

        expected, runs = [], []
        result = indexed(frames, Counter(), runs=expected)
        self.assertEqual(result[0], {(0, False): 49, (0, True): 14})
        self.assertEqual((len(result[1]), len(expected)), (3, 4))
        self.assertEqual(scan_pairs(source(), Counter()), result)
        self.assertEqual(masked(source(), Counter(), runs), result)
        self.assertEqual(sorted(runs), sorted(expected))
        runs.clear()
        self.assertEqual(streamed(iter(roster), source(), Counter(), runs), result)
        self.assertEqual(sorted(runs), sorted(expected))

    def test_invalid_stream_and_late_failure(self):
        sample = Frame(1, {p: Loop(0, 1, p, 0, 200) for p in (0, 1)})
        for actors in ((1, 0), (0, 0), (0, True), (0, 1.0), (0,), ()):
            with self.assertRaises(ValueError):
                streamed(actors, iter([sample]), Counter())
        for invalid in (sample._replace(duration=0), sample._replace(duration=-1),
                        sample._replace(duration=True), sample._replace(cut=1),
                        Frame(1, {True: sample.visible[1]}),
                        Frame(1, {1: Loop(0, 1, 1, 0, 200.0)}),
                        Frame(1, {0: sample.visible[0], 1: Loop(2, 1, 1, 0, 200)}, {(0, 1)}),
                        *(sample._replace(authored={pair}) for pair in
                          ((0, 0), (1, 0), (0, 2), (0, True), (0,), 0))):
            with self.assertRaises(ValueError):
                scan_pairs(iter([invalid]), Counter())
            with self.assertRaises(ValueError):
                masked(iter([invalid]), Counter())
            runs, work = ["earlier sample"], Counter()
            with self.assertRaises(ValueError):
                streamed((0, 1), iter([sample, Frame(1, {}), invalid]), work, runs)
            self.assertEqual(runs, ["earlier sample"])
            self.assertEqual(work["expansions"], 1)

    def test_sparse_dense_and_churn(self):
        for case, pairs, hits in (("dense", 2016, 2016), ("eight", 2016, 224),
                                  ("sparse", 15, 0), ("restart", 66, 187)):
            rows, expected, work = [], [], Counter()
            totals, matches = streamed(range(64), observations(case), work, rows)
            self.assertEqual(sum(totals.values()), pairs * (12 if case == "restart" else 5400))
            self.assertEqual(len(matches), hits)
            self.assertEqual((totals, matches), indexed(observations(case), Counter(), runs=expected))
            self.assertEqual(sorted(rows), sorted(expected))
            self.assertEqual(work["peak_masks"], {"dense": 64, "eight": 57,
                                                   "sparse": 2, "restart": 66}[case])
            if case in ("dense", "eight"):
                self.assertEqual(work["phase_writes"], 64)

    def test_crowds(self):
        for families, expected in ((8, 224), (1, 2016)):
            loops = {p: Loop(0, p % families, 0, 0, 200) for p in range(64)}
            totals, hits, work = self.check_pairs([Frame(9, loops, frozenset({(0, 8)}))])
            self.assertEqual(totals, {(0, True): 9, (0, False): 2015 * 9})
            self.assertEqual((work["pair_visits"], work["single_checks"], len(hits)),
                             (2016, expected, expected))
            self.assertEqual((work["groups"], work["phase_checks"], work["pair_updates"]),
                             (families, families, expected))
            masks = 64 - families + 1  # each family's last actor has no row, one authored split
            self.assertEqual((work["peak_pairs"], work["peak_masks"], work["mask_writes"]),
                             (expected, masks, masks))
            self.assertEqual((work["sort_keys"], work["range_checks"], work["unions"],
                              work["row_visits"], work["expansions"]),
                             (families, 0, families, 64, expected))

    def test_distinct_advances(self):
        # The grouped baseline still tests every pair. Stop after the first distant end.
        loops = {p: Loop(0, 0, p, 0, 200 + p) for p in range(64)}
        _, hits, work = self.check_pairs([Frame(9, loops)])
        self.assertEqual((work["groups"], work["phase_checks"], work["single_checks"]),
                         (64, 2016, 2016))
        self.assertEqual(len(hits), sum(range(59, 64)))
        self.assertEqual((work["sort_keys"], work["range_checks"], work["unions"],
                          work["row_visits"], work["expansions"]), (64, 305 + 58, 674, 64, 305))
        self.assertEqual((work["pair_updates"], work["mask_writes"]), (305, 63))

    def test_sustained_alignment(self):
        frames = [Frame(9, {p: Loop(0, 0, p, 25*i, 25*i + 25) for p in range(64)},
                        frozenset({(0, 8)})) for i in range(8)]
        _, hits, work = self.check_pairs(frames)
        self.assertEqual((work["pair_updates"], work["mask_writes"]), (16128, 512))
        self.assertEqual((work["peak_pairs"], work["peak_masks"]), (2016, 64))
        self.assertEqual((work["scratch_writes"], work["peak_rows"]), (960, 192))
        self.assertEqual((work["sort_keys"], work["unions"], work["row_visits"]), (8, 8, 512))
        self.assertEqual((work["expansions"], len(hits)), (2016, 2016))
        self.assertEqual({h[1:] for h in hits}, {(0, 72)})

    def test_fragmented_starts(self):
        # Restart one successive actor per frame. A row ends up with a
        # distinct first frame for each of its higher-ranked partners.
        frames = [Frame(1, {p: Loop(0, 0, int(p <= i), 200*i, 200*i + 200)
                            for p in range(12)}) for i in range(12)]
        _, hits, work = self.check_pairs(frames)
        self.assertEqual((work["peak_pairs"], work["peak_masks"]), (66, 66))
        self.assertEqual((work["expansions"], len(hits)), (187, 187))

    def test_adjacent_bins_and_word_boundaries(self):
        # All 1,024 cross-bin candidates miss at the end.
        loops = {p: Loop(0, 0, p, 4 + p % 2, 204 + p % 2 + 100*p) for p in range(64)}
        _, hits, work = self.check_pairs([Frame(5, loops)])
        self.assertEqual((len(hits), work["range_checks"]), (0, 62 + 63 + 32))
        ids = [17*p - 900 for p in range(67)]
        loops = {p: Loop(0, 0, p, -3, 97) for p in reversed(ids)}
        planned = frozenset((ids[p], ids[q]) for p, q in ((0, 63), (0, 65), (64, 66)))
        next_loops = {p: Loop(0, 0, p, 97, 197) for p in ids}
        del next_loops[ids[63]]
        suffix = Frame(6, next_loops, frozenset({(ids[0], ids[65])}))
        _, hits, _ = self.check_pairs([Frame(5, loops, planned), suffix])
        self.assertEqual([key[0] for key, _, _ in hits if key[-1]], [(ids[0], ids[65])])
        self.assertEqual(len(hits), 66*65//2 - 1)

    def test_tightly_packed_endpoints(self):
        # Every distinct group matches every other. The adjacent-bin sweep
        # adds 18 lower-bound tests and prunes nothing.
        loops = {i: Loop(0, 0, i, a, b) for i, (a, b) in
                 enumerate(product(range(2, 8), range(207, 213)))}
        _, hits, work = self.check_pairs([Frame(5, loops)])
        self.assertEqual((len(hits), work["phase_checks"], work["range_checks"]), (630, 630, 648))
        self.assertEqual(work["start_checks"], 324)

    def test_groups_across_wrap(self):
        # At 95%, the peers at 0% match but the peers at 1% do not.
        loops = {p: Loop(0, 1, p, t, t + 200) for p, t in enumerate((95, -5, 0, 100, 1, 101))}
        frame = Frame(3, loops, frozenset({(0, 2), (1, 5)}))
        totals, hits, work = self.check_pairs([frame])
        self.assertEqual((work["groups"], work["phase_checks"], work["single_checks"]),
                         (3, 6, 15))
        self.assertEqual(totals, {(0, True): 6, (0, False): 39})
        self.assertEqual((work["pair_updates"], len(hits)), (11, 11))
        self.assertEqual([key[0] for key, _, _ in hits if key[-1]], [(0, 2)])

    def test_individual_continuity(self):
        # A full-turn jump is invisible to the phase groups. It still breaks a run.
        first = {p: Loop(0, 1, p, p * 100, p * 100 + 100) for p in (3, 1, 4, 2)}
        second = {p: Loop(0, 1, p, a.end, a.end + 100) for p, a in reversed(first.items())}
        second[4] = Loop(0, 1, 4, 600, 700)
        frames = [Frame(3, first, frozenset({(1, 2)})),
                  Frame(8, second, frozenset({(1, 2), (2, 3)}))]
        totals, hits, work = self.check_pairs(frames)
        self.assertEqual((work["phase_checks"], work["pair_updates"]), (2, 12))
        self.assertEqual(totals, {(0, True): 19, (0, False): 47})
        self.assertEqual(hits, [(((1, 2), 0, 1, 1, 2, True), 0, 11),
                                (((1, 3), 0, 1, 1, 3, False), 0, 11)])

    def test_vendor_beat(self):
        first = {p: Loop(0, 1, p, 0, 200) for p in (1, 2, 3)}
        second = {p: Loop(0, 1, p, 200, 400) for p in first}
        frames = [Frame(5, first, frozenset({(1, 2)})), Frame(6, second)]
        totals, hits, work = self.check_pairs(frames)
        self.assertEqual((work["phase_checks"], work["pair_updates"]), (2, 6))
        self.assertEqual(totals, {(0, True): 5, (0, False): 28})
        self.assertEqual([(key[0], key[-1], start, end) for key, start, end in hits],
                         [((1, 2), False, 5, 11), ((1, 2), True, 0, 5),
                          ((1, 3), False, 0, 11), ((2, 3), False, 0, 11)])

    def test_seeded_equivalence(self):
        rng = Random(123)
        for _ in range(50):
            frames, loops = [], {}
            for i in range(24):
                current = {}
                for p in rng.sample(range(9), 9):
                    if rng.randrange(12) == 0:
                        continue
                    old = loops.get(p)
                    if old is None or rng.randrange(8) == 0:
                        old = Loop(rng.randrange(2), rng.randrange(2), i, 0, rng.randrange(-6, 7))
                    current[p] = old._replace(start=old.end, end=old.end + rng.choice((0, 49, 50, 51, 100)))
                authored = frozenset((a, b) for a, b in combinations(sorted(current), 2)
                                     if current[a].kind == current[b].kind and rng.randrange(8) == 0)
                frames.append(Frame(rng.randrange(1, 8), current, authored, rng.randrange(12) == 0))
                loops = current
            self.check_pairs(frames)


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark"]:
        benchmark()
    else:
        unittest.main()
