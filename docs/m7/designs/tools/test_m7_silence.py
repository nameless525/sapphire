"""D14 / D44. Three offers with unreliable receipts and independent witnesses."""
import argparse
from itertools import permutations, product
from pathlib import Path
import random
import shutil
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from .afternoon import channels as w, chime, dispatch as d, silence as s
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from afternoon import channels as w, chime, dispatch as d, silence as s

NATIVE = LUAU = None
DEEP = False


def scan(rows, t, lag, lost, receipt):
    result = -1
    for row in rows:
        if any(value >= 0 and not 0 <= value-x <= lag
               for value, x in zip(receipt, row.launch)):
            continue
        if sum(value < 0 and x <= t-lag for value, x in zip(receipt, row.launch)) > lost:
            continue
        result &= row.stock()
    return result


def prefixes(fixed):
    rng = random.Random(173)
    rows = s.source(fixed)
    for i in range(4096 if DEEP else 160):
        lag = rng.choice((0, 1, 84, 85, 228, 229, 545, 696, 697, rng.randrange(2401)))
        lost = rng.randrange(5)
        t = rng.randrange(2401) if i % 2 else s.deadline(lag, lost, fixed=fixed) or 2400
        real = rng.choice(rows).launch
        times = [x + rng.randrange(lag+1) for x in real]
        for j in rng.sample(range(4), lost):
            times[j] = -1
        if i % 5 == 0:
            times[rng.randrange(4)] = rng.randrange(t+1)
        yield t, lag, lost, tuple(x if x <= t else -1 for x in times)



def cap(boxes, lag, lost):
    """A box is a set of same-shortage rows. Keep only guaranteed gaps,
    and delay each side as far as its own coordinate maxima permit."""
    groups = list(zip(*boxes))
    indices = [i for i, col in enumerate(groups)
               if max(a for a, b in col) > lag + min(b for a, b in col)]
    if len(indices) <= lost:
        return 10000
    return min(sorted(box[i][1] for i in indices)[lost] for box in boxes) + lag


def box(rows):
    return tuple((min(c), max(c)) for c in zip(*(h.launch for h in rows)))


class Records(unittest.TestCase):
    def test_chain_cover(self):
        for fixed in (False, True):
            chains = s.index(fixed)
            ids = [(265, 528), (769, 528), (181, 528), (97, 528)]
            if not fixed:
                ids += [(0, 433), (0, 300)]
            extremes = [s.holds.play(*k).launch for k in ids]
            self.assertEqual(len(chains), len(extremes))
            self.assertCountEqual((r for c in chains for r in c.launches),
                                  (h.launch for h in s.source(fixed)))
            # Every monotone cover needs at least this many chains.
            self.assertTrue(set(extremes).issubset(h.launch for h in s.source(fixed)))
            for x, y in permutations(extremes, 2):
                self.assertFalse(s.precedes(x, y))

    def test_owner_and_reader_agree(self):
        for fixed in (False, True):
            for args in prefixes(fixed):
                self.assertEqual(s.omissions(*args, fixed=fixed),
                                 scan(s.source(fixed), *args), args)

    def test_input_validation(self):
        for i, bad in enumerate((-1, True, 5, (1, 2, 3, 44))):
            args = [43, 1, 0, (-1,)*4]
            args[i] = bad
            self.assertRaises(ValueError, s.omissions, *args)
        self.assertEqual(s.omissions(43, 1, 0, (1, 2, 3, 4)), -1)
        self.assertEqual(s.omissions(43, 1, 0, (-1,)*4), 0)


    def test_every_upper_bound(self):
        # Independently bound all conflicting triples in six families. A row
        # short two tools need only be checked against shuttle shortages.
        all_rows = s.source()
        by = {k: [r for r in all_rows if 7 ^ r.stock() == k] for k in (1, 2, 4, 6)}
        shuttle = [box([r for r in by[1] if (r.launch[1] == 180) == test])
                   for test in (True, False)]
        awl = [box([r for r in by[4] if (r.launch[1] == 180) == test])
               for test in (True, False)]
        cases = [(x, box(by[6])) for x in shuttle]
        cases += [(x, box(by[2]), y) for x, y in product(shuttle, awl)]
        for fixed in (False, True):
            if fixed:
                # The full hold leaves only 85 conflicting triples.
                groups = [[box([row]) for row in s.source(True) if row.stock() == k]
                          for k in (6, 5, 3)]
                cases = list(product(*groups))
                self.assertEqual(len(cases), 85)
            for lag, lost in s.sweep():
                if not DEEP and lag not in (0, 1, 84, 85, 228, 229, 444, 445, 503, 504,
                                            545, 546, 696, 697, 1535, 1536):
                    continue
                top = max(cap(c, lag, lost) for c in cases)
                self.assertEqual(s.deadline(lag, lost, fixed=fixed), None if top == 10000 else top,
                                 (fixed, lag, lost))


    def assert_blocks(self, rows, lag, lost, deadline):
        bad = 0
        for h in rows:
            bad |= 7 ^ h.stock()
        self.assertEqual(bad, 7)
        time, common = s.conflict(rows, lag, lost)
        self.assertEqual(time, deadline)
        through = time-1 if time else 1800+lag
        for row in rows:
            self.assertTrue(s.possible(row.launch, through, lag, lost, common))

    def test_every_lower_bound(self):
        for fixed in (False, True):
            names = {r.launch: r for r in s.source(fixed)}
            cache = {}
            for lag, lost in s.sweep():
                q = s.bottleneck(lag, lost, fixed=fixed)
                if q not in cache:
                    cache[q] = [names[s.holds.play(*arg).launch] for arg in q]
                self.assert_blocks(cache[q], lag, lost, s.deadline(lag, lost, fixed=fixed))

    def test_third_bag_matters(self):
        # At the SAME terminal deadline all three bags can be forced by
        # different valid prefixes. No pair alone covers these observations.
        t = s.deadline(696, 0)
        self.assertEqual(t, 1212)
        self.assertIsNone(s.binary(696, 0))
        force = []
        for params in (((0, 516),), ((265, 445), (769, 109)), ((115, 528), (181, 1))):
            rows = [s.holds.play(*k) for k in params]
            collide, observed = s.conflict(rows, 696, 0)
            self.assertIsNone(collide)
            force.append(s.omissions(t, 696, 0, tuple(x if x <= t else -1 for x in observed)))
        self.assertEqual(force, [1, 4, 2])


    def test_silence_readback(self):
        queries = list(s.sweep())
        for fixed in (False, True):
            rows = s.source(fixed)
            lines = list(s.cases(queries, fixed=fixed))
            self.assertEqual(lines[0], f"m7-silence 1 4 3 {len(rows)}")
            self.assertEqual(len(lines), 1 + len(rows) + len(queries))
            if NATIVE:
                raw = subprocess.check_output([NATIVE], input=("\n".join(lines)+"\n").encode(),
                                              timeout=30).decode("ascii").splitlines()
                self.assertEqual(len(raw), len(queries))
                for line, (lag, lost) in zip(raw, queries):
                    a, b, t, *ids = line.split()
                    self.assertEqual((int(a), int(b), len(ids)), (lag, lost, 3))
                    self.assertTrue(all(0 < int(j) <= len(rows) for j in ids))
                    bad = [rows[int(j)-1] for j in ids]
                    for k, h in enumerate(bad):
                        self.assertFalse(h.stock() >> k & 1)
                    expected = s.deadline(lag, lost, fixed=fixed)
                    self.assertEqual(t, "inf" if expected is None else str(expected))
                    self.assert_blocks(bad, lag, lost, expected)

    def test_every_pair_of_bags(self):
        queries = list(s.sweep())
        best = [10000]*len(queries)
        for pair in (3, 5, 6):
            lines = list(s.cases(queries, offers=pair))
            self.assertEqual(lines[0], "m7-silence 1 4 2 2113")
            if NATIVE:
                raw = subprocess.check_output([NATIVE], input=("\n".join(lines)+"\n").encode(),
                                              timeout=30).decode("ascii").splitlines()
                self.assertEqual(len(raw), len(queries))
                for i, line in enumerate(raw):
                    lag, lost, t, *_ = line.split()
                    self.assertEqual((int(lag), int(lost)), queries[i])
                    if t != "inf":
                        best[i] = min(best[i], int(t))
        if NATIVE:
            self.assertEqual(best, [s.binary(*q) or 10000 for q in queries])

    def test_luau_inputs(self):
        # See keeper_check.luau for additional VM-native controls.
        rows = s.source()
        cases = [(2400, 0, 0, h.launch) for h in rows]
        cases.extend(prefixes(False))
        for lag, lost in s.sweep():
            t = s.deadline(lag, lost)
            if t is None:
                continue
            _, common = s.conflict([s.holds.play(*k) for k in s.bottleneck(lag, lost)], lag, lost)
            self.assertEqual(s.omissions(t-1, lag, lost, common), 0)
            cases.append((t-1, lag, lost, common))
        if LUAU:
            with tempfile.TemporaryDirectory() as name:
                here = Path(name)
                shutil.copyfile(Path(s.__file__).with_name("keeper.luau"), here / "keeper.luau")
                code = ['local serve = require("./keeper")']
                for t, lag, lost, receipt in cases:
                    args = ",".join(map(str, (t, lag, lost, *receipt)))
                    code.append(f"assert(serve({args}) == {s.omissions(t, lag, lost, receipt)})")
                code.append(f"print({len(cases)})")
                runner = here / "run.luau"
                runner.write_text("\n".join(code), encoding="ascii")
                out = subprocess.check_output([LUAU, "-O2", runner], timeout=30)
                self.assertEqual(int(out), len(cases))


class Channels(unittest.TestCase):
    def test_receive(self):
        # Adding ticket 2 to the same channel makes one pulse ambiguous.
        signal = (("A", 625),)
        self.assertEqual(w.omissions("AAAA", 625, 109, 0, signal), 0)
        self.assertEqual(w.omissions("A.AA", 625, 109, 0, signal), 1)
        self.assertEqual(w.omissions("AAAA", 625, 109, 0, ()), 6)
        self.assertEqual(w.omissions("....", 4200, 2400, 0, ()), 0)
        self.assertEqual(w.omissions("A...", 1800, 0, 0, ()), -1)
        self.assertEqual(w.omissions("A...", 625, 109, 0, signal*2), -1)
        for code, data in (("AAAAA", ()), ("AAAZ", ()), ("A...", (("B", 0),)),
                           ("AAAA", (("A", True),)), ("AAAA", (["A", 625],)),
                           ("AAAA", (("A", 626),)), ("AAAA", (("A", 0),)*5)):
            self.assertRaises(ValueError, w.omissions, code, 625, 109, 0, data)

    def test_match_without_ticket_ids(self):
        # Enumerate original IDs, exact losses and delays, then forget the
        # labels. Check both directions over the independent prefix universe.
        from itertools import combinations_with_replacement
        for code in w.schemes():
            parts = w.groups(code)
            groups = [list(combinations_with_replacement(range(3), count))
                      for count in range(5)]
            options = [sum(groups[:len(ids)+1], []) for _, ids in parts]
            records = [tuple((label, t) for (label, _), ts in zip(parts, values) for t in ts)
                       for values in product(*options)]
            launches = product(range(3), repeat=4) if DEEP else (
                (0, 1, 1, 2), (2, 1, 2, 0), (0, 0, 0, 0))
            for start in launches:
                legal = {}
                for delays in product(*[(-1, 0, 1) if c != "." else (0,) for c in code]):
                    visible = tuple(sorted((c, x+d) for c, x, d in zip(code, start, delays)
                                           if c != "." and d >= 0 and x+d <= 2))
                    legal[visible] = min(legal.get(visible, 5), delays.count(-1))
                for r in records:
                    heard = w._heard(parts, 2, r)
                    needed = legal.get(r, 5)
                    # Check both sides of the actual erasure threshold.
                    for lost in (max(0, needed-1), min(needed, 4)):
                        self.assertEqual(w._possible(parts, start, 2, 1, lost, heard),
                                         needed <= lost, (code, start, r, lost))

    def test_projection(self):
        for code in ("....", "AAAA", "ABAC", "A.AB", "ABCD"):
            catalog = w.project(code, 2)
            self.assertEqual(len(catalog.labels), 4-code.count("."))
            self.assertEqual(len(catalog.ranks), len(set(catalog.ranks)))
            self.assertEqual(len(catalog.ranks), len(catalog.origins))
            stocks = {h.launch: h.stock() for h in s.source()}
            for rank, origins in zip(catalog.ranks, catalog.origins):
                for bit, (x, cut) in origins.items():
                    self.assertFalse(stocks[x] & bit)
                    self.assertLessEqual(len(cut), 2)
                    expected = sorted((code[i], w.ABSENT if i in cut else t)
                                      for i, t in enumerate(x) if code[i] != ".")
                    self.assertEqual(expected, list(zip(catalog.labels, rank)))

    def test_schedule_frontiers(self):
        self.assertEqual(len(set(w.schemes())), 52)
        self.assertEqual(sum("." not in c for c in w.schemes()), 15)
        for lost, (last, base) in enumerate(w.FRONTIER):
            self.assertEqual(s.deadline(last, lost), base+last)
            self.assertIsNone(s.deadline(last+1, lost))
        if not NATIVE:
            return
        curves = list(w.classify(NATIVE, DEEP))
        self.assertEqual(len(curves), 52)
        self.assertEqual({c for c, exact, _ in curves if all(exact)},
                         {"ABAC", "ABBC", "ABCD"})
        self.assertEqual({c for c, _, works in curves if all(works)},
                         {"A.AB", "A.BC", "ABAB", "ABAC", "ABBC", "ABCB", "ABCD"})
        for e, best in enumerate(((2, 2), (3, 3), (3, 2))):
            points = [(4-c.count("."), len(set(c) - {"."}))
                      for c, exact, _ in curves if exact[e]]
            self.assertIn(best, points)
            self.assertTrue(all(x >= best[0] and y >= best[1] for x, y in points))
        if DEEP:
            # Check all pieces in the published anonymous pulse table and
            # the trade if a single code must cover every loss budget.
            for c, e, bound, target in (
                ("AAAA", 0, 209, lambda l: 516+l if l <= 108 else min(792, 600+l)+l),
                ("AAAA", 1, 192, lambda l: 792+l if l <= 108 else 1188+2*l),
                ("AAAA", 2, 0, lambda l: 1380+l),
                ("A.AB", 1, 228, lambda l: 1104+l),
                ("ABAB", 1, 228, lambda l: 792+l if l <= 144 else 876+2*l),
                ("A.AA", 0, 168, lambda l: 516+l),
            ):
                rows = w.check(NATIVE, c, e, range(bound+1))
                self.assertEqual([r["deadline"] for r in rows],
                                 [target(l) for l in range(bound+1)], (c, e))
        for c, e, lags, expected in (
            ("AAAA", 0, (108, 109, 192, 209, 210), [624, 818, 984, 1001, None]),
            ("AAAA", 1, (108, 109, 192, 193), [900, 1406, 1572, None]),
            ("AAAA", 2, (0, 1), [1380, None]),
            ("A.AA", 0, (168, 169), [684, 1190]),
            ("ABAB", 1, (144, 145, 228), [936, 1166, 1332]),
            ("A.AB", 1, (0, 228), [1104, 1332]),
        ):
            rows = w.check(NATIVE, c, e, lags)
            self.assertEqual([row["deadline"] for row in rows], expected, c)
            for row in rows:
                self.assertEqual(w.omissions(c, row["through"] or 4200, row["lag"], e,
                                              row["common"]), 0)

class Receiver(unittest.TestCase):
    def test_state_cover(self):
        counts = (((720, 0, 1368, 1945), (720, 0, 1368, 1945)),
                  ((504, 1295, 1368, 1453), (637, 1319, 1368, 1453)),
                  ((1945, 720, 1368, 0), (1945, 720, 1368, 0)))
        for e, (last, _) in enumerate(w.FRONTIER):
            for code, expected in zip(("ABAC", chime.SPARSE[e]), counts[e]):
                self.assertEqual(chime.audit(e, code, last), expected)
                chime.audit(e, code, 0)
                self.assertRaises(ValueError, chime.audit, e, code, last+1)
        self.assertEqual(chime.OMIT, ((2, 0, 4, 1), (1, 2, 4, 1), (1, 2, 4, 0)))

    def test_state_embedding(self):
        # Check each individual launch's attainable local results against the
        # certified envelope. This covers the product because delays are
        # independent and the per-history loss allowance stays unchanged.
        for e, (last, _) in enumerate(w.FRONTIER):
            top = chime.windows(e, last)
            starts = {c: {r.launch[i] for r in s.source() for i, a in enumerate("ABAC") if a == c}
                      for c in "ABC"}
            for label, values in starts.items():
                bounds = {x: set(chime.options(top, label, x, last)) for x in values}
                lags = range(last+1) if DEEP else (0, 1, last//2, last-1, last)
                for lag in lags:
                    ranges = chime.windows(e, lag)
                    for x in values:
                        result = chime.options(ranges, label, x, lag)
                        if not result or not bounds[x].issuperset(result):
                            self.fail((e, label, lag, x))

    def test_luau_chime(self):
        expected = sum(12*(base+lag+1) for last, base in w.FRONTIER for lag in range(last+1))
        self.assertEqual(expected, 11178756)
        if LUAU:
            path = Path(chime.__file__).with_name("chime_check.luau")
            out = subprocess.check_output([LUAU, "-O2", path], timeout=45)
            self.assertEqual(int(out), expected)

class Transmission(unittest.TestCase):
    def test_minimum_traffic(self):
        bounds = d.transmission_bounds()
        self.assertEqual(bounds, ((None, 341959, 386311), (765729, None, None),
                                  (429193, 852347, 1024975)))
        for e, row in enumerate(d.audit()):
            self.assertEqual(s.deadline(0, e), d.BASE[e])
            self.assertEqual(row["inputs"], 450385)
            self.assertEqual(row["lag"], (1884, 1608, 1020)[e])
            self.assertEqual(row["total_sent"], min(x for x in bounds[e] if x is not None))
            self.assertEqual(max(row["sends"]), (1, 3, 3)[e])
            self.assertEqual(row["deletions_including_none"], (450385, 1216114, 1024352)[e])
            self.assertEqual(row["distinct_walk_checks"], (84, 120, 84)[e])

    def test_possible_symbols(self):
        # Independent enumeration of all local send functions on five mornings.
        self.assertFalse(d.smaller(0, 1, 1))
        self.assertTrue(d.smaller(0, 2, 1))
        self.assertFalse(d.smaller(1, 1, 3))
        self.assertFalse(d.smaller(1, 2, 2))
        self.assertTrue(d.smaller(1, 2, 3))
        self.assertFalse(d.smaller(1, 2, 3, repeated=True))
        self.assertTrue(d.smaller(1, 3, 3, repeated=True))

    def test_duplicates_change_the_loan(self):
        row = s.holds.play(265, 528)
        self.assertEqual(d.signal(1, row), (0, 1, 0, 2))
        self.assertTrue(row.stock() & d.omit(1, (1,)))
        self.assertFalse(row.stock() & d.omit(1, (1, 1)))
        # A real pair of flips after losing ticket 4 needs the opposite decision.
        other = s.holds.play(769, 528)
        self.assertEqual(d.signal(1, other), (1, 1, 0, 2))
        self.assertTrue(other.stock() & d.omit(1, (1, 1)))
        self.assertFalse(other.stock() & d.omit(1, (1,)))

    def test_dispatch_luau(self):
        code = ['local check, walk, count = table.unpack(require("./dispatch_check"))']
        # Compare the entire emitter domain directly. The checker also
        # sends every distinct morning and erasure pattern through Luau.
        for e in range(3):
            for i in range(1, 5):
                expected = "".join(str(d.send(e, i, t)) for t in range(1801))
                code.append(f'check({e},{i},"{expected}")')
        for h in s.source():
            code.append("walk(" + ",".join(map(str, (*h.launch, h.stock()))) + ")")
        code.append("print(count())")
        visits = sum(1 for h in s.source() for e in range(3)
                     for _ in d.deliveries(d.signal(e, h), e))
        self.assertEqual(visits, 11828)
        if LUAU:
            with tempfile.TemporaryDirectory() as name:
                here = Path(name)
                folder = Path(d.__file__).parent
                for source in ("dispatch.luau", "dispatch_check.luau"):
                    shutil.copyfile(folder / source, here / source)
                runner = here / "run.luau"
                runner.write_text(chr(10).join(code), encoding="ascii")
                out = subprocess.check_output([LUAU, "-O2", runner], timeout=45)
                self.assertEqual(int(out), visits)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", type=Path)
    parser.add_argument("--luau", type=Path)
    parser.add_argument("--deep", action="store_true")
    options, more = parser.parse_known_args()
    DEEP = options.deep
    NATIVE, LUAU = (p.resolve(strict=True) if p else None for p in (options.native, options.luau))
    unittest.main(argv=[sys.argv[0], *more])
