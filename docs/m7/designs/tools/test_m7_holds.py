"""D14 / D44. Every duration, independently delayed receipts and individual costs."""
import argparse
from collections import Counter
from hashlib import sha256
from itertools import product
from pathlib import Path
import struct
import subprocess
import sys
import unittest

if __package__:
    from .afternoon import holds as h, interrupt, questions
    from .bells import visit as garden
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from afternoon import holds as h, interrupt, questions
    from bells import visit as garden

DEEP = False
NATIVE = None


def flags(x):
    return x.stock() & 1 == 0, x.stock() & 4 == 0


def delivered(row, t, delays):
    return tuple(a+d if a+d <= t else None for a, d in zip(row.launch, delays))


def split_ranges(normal, late, limit):
    """All normalized questions guaranteed to force opposite answers."""
    for key, (x, y) in enumerate(zip(normal, late), 1):
        lo, hi = min(x, y) + limit, max(x, y) - 1
        if lo <= hi:
            yield key, lo, hi


def normal(y):
    return (0, y) if y <= 528 else (y - 528, 528)


def late(z):
    return 181, z - 684


def witnesses(limit, earliest=False):
    """Each of these pairs has its own disjoint set of allowed cuts."""
    if earliest and limit <= 480:
        yield normal(708), (0, 516)
        yield normal(max(517, 181 + limit)), late(1212)
        yield (normal(180 + limit) if limit >= 337 else (265, 528)), late(1212)
        if limit >= 379:
            yield normal(299), (0, 433)
        return
    if earliest and (505 <= limit <= 524 or 526 <= limit <= 527):
        yield normal(181 + limit), late(1212)
    if limit <= 480:
        yield normal(708), (0, 433)
        if limit > 228:
            yield (265, 528), late(1212)
        return
    yield normal(299), (0, 433)
    yield normal(517), (0, 433)
    for y in range(97 + limit, 709, 1092 - 2 * limit):
        if y > 180 + limit:
            break
        yield normal(y), late(y + 588 - limit)
        a = y + 1092 - 2 * limit
        if a <= 708:
            yield normal(a), late(a + limit - 504)


def verify_lower(case, limit, tests, earliest=False):
    deadline = h.cutoff(limit) if earliest else 2340
    case.assertTrue(all(0 <= t <= deadline for _, t in tests))

    def allowed(pair):
        a, b = (h.play(*q).launch for q in pair)
        case.assertTrue(a[3] <= 792 < b[3])
        return {(key, t) for key, lo, hi in split_ranges(a, b, limit)
                for t in range(lo, min(deadline, hi) + 1)}

    consumed = set()
    count = 0
    for pair in witnesses(limit, earliest):
        must = allowed(pair)
        case.assertTrue(must.intersection(tests))
        case.assertTrue(consumed.isdisjoint(must))
        consumed.update(must)
        count += 1
    if not earliest and 282 <= limit <= 480:
        # At least one ticket-1 and one ticket-4 test. Both additional
        # pairs exclude ticket 1, and no ticket-4 test solves them both.
        case.assertTrue(count == 2 and {key for key, _ in consumed} == {1, 4})
        first = allowed((normal(708), late(1212))) & consumed
        second = allowed((normal(180), (0, 486))) & consumed
        case.assertEqual({key for key, _ in first | second}, {4})
        case.assertTrue(first and second and first.isdisjoint(second))
        count += 1
    case.assertEqual(count, len(tests), (limit, count, tests))


class Crossing(unittest.TestCase):
    def test_partition(self):
        counts, raw = Counter(), bytearray(853 * 528 + 1)
        for b in h.batches():
            counts[b.row.stock()] += b.weight
            # The only zero duration goes in the last byte.
            for q, d in b.inputs():
                index = q*528 + max(0, d-1)
                raw[index] += 1
        self.assertEqual(raw, b"\1"*450385)
        self.assertEqual(counts, {7: 285570, 6: 45906, 5: 35280, 3: 68425, 1: 15204})
        self.assertEqual((len(h.batches()), len(h.histories())), (2293, 2113))

    def test_independent_replay(self):
        # Check at least one real request per distinct reopening against
        # the original tick-by-tick engine. Its private hold budget is 528.
        q = h.gate.FOUR
        rows = h.gate.ticks(q, 1, 528)
        for b in h.batches():
            r, d = next(b.inputs())
            plan, times = h.gate.policy(q, 1, d, rows, (r,) if d else ())
            self.assertEqual(times, [(b.end - d, b.end)] if d else [])
            self.assertEqual(b.row.launch, tuple(dict(plan)[k] for k in range(1, 5)))
        for r, row in enumerate(h.day.supply()):
            self.assertEqual(row, h.play(r, 528 if r < 853 else 0))

    def test_invalid_inputs(self):
        for case in ((0, 0), (853, 1), (0, True), (-1, 1), (1, 529), (True, 1), (854, 0)):
            self.assertRaises(ValueError, h.play, *case)
        for d in (-1, 65536, True, None, 0.5):
            self.assertRaises(ValueError, h.cutoff, d)
        self.assertRaises(ValueError, h.cutoff, 20, advice=1)
        self.assertRaises(ValueError, h.notice, 546, (None,)*4)
        for seen in ((), (1, 2, False, None), (0, 1, 517, None), (None,)*5, (0, 1, 2, -1)):
            self.assertRaises(ValueError, h.notice, 0, seen)

    def test_flag_breaks(self):
        # Earlier release changes the order. Two tools can miss together.
        x = h.play(0, 516)
        y = h.play(97, 528)
        self.assertEqual((x.stock(), y.stock()), (1, 6))
        self.assertEqual((x.light(), y.light()), (False, False))
        self.assertEqual(h.play(0, 517).stock(), 7)
        self.assertFalse(any((bag | x.stock()) == 7 == (bag | y.stock())
                             for bag in (3, 5, 6)))
        self.assertFalse(h.scan(h.histories()))

    def test_price_of_knowledge(self):
        for d in range(547):
            for advice in (False, True):
                x, y = (h.play(*v) for v in h.bottleneck(d, advice=advice))
                self.assertTrue(not flags(x)[1] and flags(y)[1])
                if advice:
                    self.assertTrue(flags(x)[0])
                self.assertEqual(h.distinguish(x.launch, y.launch, d),
                                 h.cutoff(d, advice=advice))
        self.assertEqual(h.cutoff(400)-h.cutoff(400, advice=True), 148)
        self.assertEqual(h.cutoff(545), 1337)
        self.assertIsNone(h.cutoff(546))
        # At 546 even the complete time-stamped reports can be identical.
        x, y = (h.play(*p) for p in h.bottleneck(546))
        latest = tuple(map(max, x.launch, y.launch))
        for raw in (x, y):
            self.assertEqual(latest, delivered(raw, 2400,
                tuple(z-b for z, b in zip(latest, raw.launch))))

    def test_common_posting(self):
        # For fixed d the bit is decreasing in arrival 1,2, increasing
        # in 4, independent of 3. The two extremes bracket the entire box,
        # including complete silence on the last tick before a receipt.
        tags = {}
        for stock in {row.stock() for row in h.histories()}:
            windows = tuple(tuple(trip.window for trip in party) for party in
                            garden._routes(stock, (False, False), 59, 70))
            tags[stock] = garden._tickets((1, 1, 1), windows[1:], windows[0])
        trials = range(546) if DEEP else (0, 1, 336, 337, 400, 444, 445, 527, 528, 545)
        for d, simple in product(trials, (False, True)):
            t = h.cutoff(d, advice=simple)
            for raw in h.histories():
                bad = flags(raw)[1]
                stock = raw.stock()
                for delays in ((d, d, 0, 0), (0, 0, d, d)):
                    yes = h.notice(d, delivered(raw, t, delays), advice=simple)
                    if not simple:
                        self.assertEqual(yes, bad)
                    # Two backups. Dad's break at 12:59 or 13:05.
                    self.assertEqual(stock | (6 if yes else 3), 7)
                    self.assertIn("E" if yes else "L", tags[stock])
                    # West calls first. With exact local lamp, East can tell
                    # whether to count from the second call or from the first.
                    self.assertEqual(yes and raw.stop[3] > 1212, bad)

    def test_race(self):
        # Only 42 has positive margin on both sides. With a strict test,
        # 41 also works because an exact tie is classified as normal.
        x = h.play(0, 516)
        y = h.play(97, 528)
        self.assertEqual(x.launch[3] - x.launch[0], 588)
        self.assertEqual(y.launch[0] - y.launch[3], 504)
        self.assertEqual([n for n in range(589) if 545+n < 588 and 545 < 504+n], [42])
        self.assertEqual([n for n in range(589) if 545+n < 588 and 545 <= 504+n], [41, 42])
        normal = delivered(h.play(0, 180), 1337, (0, 0, 0, 545))
        late = delivered(h.play(0, 433), 1337, (545, 0, 0, 0))
        self.assertEqual((normal[3]-normal[0], late[3]-late[0]), (41, 43))
        self.assertFalse(h.notice(545, normal))
        self.assertTrue(h.notice(545, late))
        self.assertFalse(h.notice(545, delivered(y, 1337, (0, 0, 0, 545))))
        self.assertTrue(h.notice(545, delivered(x, 1337, (545, 545, 0, 0))))

    def test_causal_bounds_with_idle(self):
        # Independent scalar check. Once clear, each order's earliest suffix
        # dominates every idle variant for deadlines and positive delay.
        ready = (0, 300, 180, 480, 180)
        due = (0, 1320, 1020, 1860, 1800)

        def suffix(x, *sent):
            for order in ((1, 3, 2, 4), (1, 2, 3, 4), (1, 2, 4, 3),
                          (2, 1, 3, 4), (2, 1, 4, 3), (2, 4, 1, 3)):
                if order[:len(sent)] != sent:
                    continue
                times, t, last = {}, x, None
                for p in order[len(sent):]:
                    if last is not None:
                        t += 84 if p % 2 == last % 2 else 504
                    t = max(t, ready[p])
                    if t > due[p]:
                        break
                    times[p], last = t, p
                else:
                    yield times

        # A request at 493 rules out waiting that long. Try every first
        # launch followed by a maximal request one tick later.
        self.assertFalse(list(suffix(493 + 528)))
        self.assertEqual([(p, s) for p in (1, 2) for s in range(ready[p], 493)
                          if any(suffix(s + 504 + 528, p))], [(2, 180)])
        # Holding at 265 or 769 if the next launch is postponed loses a
        # formerly timely awl or shuttle. Their launch cuts are 792 and 1212.
        self.assertEqual(list(suffix(684 + 528, 2)), [{1: 1212, 3: 1296, 4: 1800}])
        self.assertEqual(list(suffix(769 + 528, 2, 4)), [{1: 1297, 3: 1381}])
        self.assertEqual([r for r in suffix(180 + 528) if r[4] <= 792],
                         [{2: 708, 4: 792, 1: 1296, 3: 1380}])

        for x in range(433, 517):
            costs = set()
            for r in suffix(x):
                if (r[1] > 1212) + (r[3] > 1380) + (r[4] > 792) > 1:
                    continue
                dt = [max(0, r[p] - x - d) for p, d in enumerate((0, 504, 1092, 588), 1)]
                costs.add((max(dt), sum(dt), sum(t > 0 for t in dt)))
            self.assertEqual(costs, {(504, 1008, 2), (588, 588, 1)})
        for x in range(625, 709):
            self.assertEqual([r[4] - (x + 84) for r in suffix(x) if r[1] <= 1212], [1008])

    def test_cost_of_redirecting(self):
        # Reconstruct schedules, including spacing, without using the
        # re-dispatcher's dynamic program.
        limits = {p: (i, ready, due, lag) for i, lane in enumerate(h.gate.FOUR)
                  for p, ready, due, lag in lane}
        fixed = lambda b: h.retain(b, 1644)
        for mode, n, start in ((h.divert, 71526, 1308), (fixed, 56322, 1644)):
            pay = Counter()
            edited = set()
            for b in h.batches():
                r = mode(b)
                edited.add(r)
                self.assertLess(max(r.stop), 2340)
                schedule = sorted((t, p) for p, t in enumerate(r.launch, 1))
                before = sorted((t, p) for p, t in enumerate(b.row.launch, 1))
                self.assertEqual(schedule[:b.taken], before[:b.taken])
                if b.taken < 4:
                    self.assertGreaterEqual(schedule[b.taken][0], b.end)
                self.assertTrue(r.launch[0] < r.launch[2] and r.launch[1] < r.launch[3])
                for k, (t, p) in enumerate(schedule):
                    side, first, last, lag = limits[p]
                    self.assertTrue(first <= t <= last)
                    if k:
                        s, other = schedule[k-1]
                        self.assertGreaterEqual(t-s, 72+lag if side == limits[other][0] else 504)
                self.assertEqual(r.stop, tuple(t+age for t, age in zip(r.launch, (540, 540, 504, 504))))
                self.assertIn(r.stock(), (7, 6, 5) if r.light() else (7, 3, 5))
                if mode is h.divert and not r.light():
                    self.assertIn(r.stock(), (7, 3))
                self.assertEqual(r.stop[3] > 1212, flags(r)[1])
                pay[h.displacement(b.row, r)] += b.weight
            self.assertEqual(h.scan(edited), ((start, 1753),))
            self.assertEqual(pay[(0, 0, 0)], 431611)
            self.assertEqual(max(t for _, t, _ in pay), 1008)
            self.assertEqual(tuple(sum(key[i]*w for key, w in pay.items()) for i in range(3)),
                             (18774, 12538512, n))

    def test_preserve_by_name(self):
        for peak, upper, pay, count in ((True, 504, 15325632, 30408),
                                        (False, 588, 8939952, 15204)):
            edited, delayed, total, max_wait = set(), 0, 0, 0
            for b in h.batches():
                old = b.row
                new = h.retime(b, peak=peak)
                self.assertTrue(old.stock() & new.stock() == old.stock())
                if new != old:
                    self.assertEqual(old.stock(), 1)
                    self.assertIn(new, h.continuations(b))
                    starts = (504, 0, 588, 1092) if peak else (588, 0, 672, 84)
                    self.assertEqual(new.launch, tuple(b.end + v for v in starts))
                dt = [max(0, y-x) for y, x in zip(new.launch, old.launch)]
                delayed += sum(v > 0 for v in dt) * b.weight
                total += sum(dt) * b.weight
                max_wait = max(max_wait, *dt)
                dark = new.launch[3] > 792
                self.assertEqual(dark, not new.stock() & 4)
                self.assertIn(7 ^ new.stock(), (4,) if dark else (0, 1, 2))
                edited.add(new)
            self.assertEqual((max_wait, total, delayed), (upper, pay, count))
            self.assertEqual(h.scan(edited), ((1308, 1753),))
        self.assertEqual([h.play(r, 528).launch[3] for r in (180,181)], [792,1800])

    def test_studio(self):
        self.assertEqual(h.display().encode(), interrupt.DATA.read_bytes())
        pieces = h.runs()
        self.assertEqual(sum(map(len, pieces)), 11)
        for batch in h.batches():
            end = batch.end
            (a, _, origin, step), = [r for r in pieces[batch.taken] if r[0] <= end <= r[1]]
            self.assertEqual(tuple(x+(end-a)*y for x, y in zip(origin, step)),
                             tuple(t for row in h.policies(batch) for t in row.launch))
        self.assertEqual(interrupt.report(0, 433, 545)["original"]["example"]["missing"],
                         ["lap", "awl"])

    def test_two_reads_too_few(self):
        # A six-row obstruction. Try every distinct first split. Within
        # each answer, one more check works iff the opposite pairs have a
        # common separating question. Conditioning on a common yes or no
        # cannot create a new cut between two surviving receipt intervals.
        for d in range(295, 379):
            t = h.cutoff(d)
            normal_rows = (normal(708), (265, 528), normal(max(517, 181+d)),
                           normal(min(299, d-72)))
            pairs = []
            for p, q in product(normal_rows, ((0, 516), late(1212))):
                a, b = h.play(*p).launch, h.play(*q).launch
                cuts = {(i, s) for i, lo, hi in split_ranges(a, b, d)
                        for s in range(lo, min(t, hi)+1)}
                pairs.append((a, b, cuts))
            for k in range(4):
                # Possible answers change at the earliest and latest arrival.
                times = {0} | {r[k]+lag for a, b, _ in pairs for r in (a, b)
                               for lag in (0, d) if r[k]+lag <= t}
                for s in times:
                    yes = [cuts for a, b, cuts in pairs if max(a[k], b[k]) <= s]
                    no = [cuts for a, b, cuts in pairs if min(a[k], b[k])+d > s]
                    self.assertTrue((yes and not set.intersection(*yes)) or
                                    (no and not set.intersection(*no)), (d, k, s))

    def test_fewest_questions(self):
        def every_answer(node, row, lag, label):
            # Even if a later question about the same receipt may give
            # an independent answer, the test must never guess wrong.
            if type(node) is bool:
                if node != label:
                    self.fail((row, lag, node, label))
                return
            (ticket, tick), yes, no = node
            event = row[ticket-1]
            if event <= tick:
                every_answer(yes, row, lag, label)
            if event + lag > tick:
                every_answer(no, row, lag, label)

        counts, changes = {}, []
        for d, early in product(range(546), (False, True)):
            root = questions.tree(d, earliest=early)
            tests, depth = questions.metrics(root)
            self.assertEqual(len(set(tests)), len(tests))
            extra = early and 295 <= d <= 378  # see test_two_reads_too_few
            self.assertEqual(depth, 3 if extra else len(tests).bit_length())
            verify_lower(self, d, set(tests), early)
            if not early:
                counts[d] = len(tests)
            elif d <= 528 and (not changes or changes[-1][1:] != (len(tests), depth)):
                changes.append((d, len(tests), depth))
            if DEEP or d in (0, 228, 229, 281, 282, 294, 295, 336, 337, 378, 379, 480,
                             481, 504, 505, 524, 525, 526, 527, 528, 544, 545):
                for raw in h.histories():
                    every_answer(root, raw.launch, d, not raw.stock() & 4)
        self.assertEqual([counts[d] for d in (0, 229, 282, 481, 525, 544, 545)],
                         [1, 2, 3, 4, 6, 35, 69])
        self.assertEqual(changes, [(0, 3, 2), (295, 3, 3), (379, 4, 3), (505, 6, 3),
                                   (526, 8, 4), (528, 7, 3)])
        for q, dur in ((0, 517), (0, 433), (181, 1), (115, 528)):
            row = h.play(q, dur)
            self.assertEqual(questions.bulletin(545, lambda i, t: row.launch[i-1] <= t),
                             not row.stock() & 4)
        for d in (546, False, -1):
            self.assertRaises(ValueError, questions.tree, d)
        self.assertRaises(ValueError, questions.bulletin, 5, lambda i, t: 1)
        self.assertRaises(ValueError, questions.tree, 0, earliest=1)
        read = []
        def ask(i, t):
            read.append((i, t))
            return h.play(180, 528).launch[i-1] <= t
        self.assertFalse(questions.bulletin(0, ask, earliest=True))
        self.assertEqual(read, [(2, 180), (1, 516)])

    def test_clock_readback(self):
        cases = ("\n".join(h.clock_cases())+"\n").encode()
        self.assertEqual(len(cases.splitlines()), 2114)
        self.assertEqual(cases.splitlines()[0], b"m7-clock 1 4 2113 546")
        if NATIVE:
            rows = h.histories()
            for mode in ("--cases", "--pairs"):
                out = subprocess.check_output([NATIVE, mode], input=cases, timeout=30)
                result = out.decode("ascii").splitlines()
                self.assertEqual(len(result), 547)
                for d, line in enumerate(result):
                    k, t, p, q = line.split()
                    self.assertEqual(int(k), d)
                    self.assertEqual(t, str(h.cutoff(d)) if d < 546 else "inf")
                    self.assertTrue(0 < int(p) <= len(rows) and 0 < int(q) <= len(rows))
                    x, y = rows[int(p)-1], rows[int(q)-1]
                    self.assertFalse(flags(x)[1])
                    self.assertTrue(flags(y)[1])
                    self.assertEqual(h.distinguish(x.launch, y.launch, d), h.cutoff(d))

    def test_launch_order(self):
        # Byte order for a second implementation or compiled version.
        # Request-major, duration-minor, then the uninterrupted day.
        def sequence():
            cells = bytearray(450385 * 16)
            for b in h.batches():
                for r, d in b.inputs():
                    pos = r*528 + max(0, d-1)
                    struct.pack_into(">4I", cells, pos*16, *b.row.launch)
            return sha256(cells).hexdigest()

        self.assertEqual(sequence(), "e0fa5c89a5dc33d51165bf223cd6a7d6f1b8cc6697a36d737a6cda9f0227f33b")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--native", type=Path)
    parser.add_argument("--deep", action="store_true")
    options, more = parser.parse_known_args()
    DEEP = options.deep
    if options.native:
        NATIVE = str(options.native.resolve(strict=True))
    unittest.main(argv=[sys.argv[0], *more])
