"""M7 LC11/12. Independent interval, private evidence and consequence checks."""
from dataclasses import replace
from itertools import product
import json
from math import gcd
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from . import watch
    from .valley import regulars as v
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import watch
    from valley import regulars as v


def literal(signs, history=watch.EMPTY):
    rows = list(history)
    for i, s in enumerate(signs):
        rows.pop(0)
        rows.append(s)
        if (rows[3] == "+" and rows[4:] == ["-", "-"]
                and sum(row == "+" for row in rows[:4]) >= 3):
            return watch.Stop(i + 1, "".join(rows), True)
    return watch.Stop(len(signs), "".join(rows), False)


def intervals(rule, start, count):
    """Signed absolute times, deliberately enumerate each intersecting visit."""
    durations = []
    for i in range(count):
        a = start + i * rule.p
        b = a + rule.w
        k = (a - rule.b) // rule.q
        at = rule.b + k * rule.q
        duration = 0
        while at < b:
            duration = max(duration, min(b, at + rule.h) - max(a, at))
            at += rule.q
        durations.append(duration)
    return durations


def floors(n, a, b, m):
    """Sum floor((a*i + b)/m) for 0 <= i < n, by transposing lattice rows."""
    value = 0
    while True:
        quotient, a = divmod(a, m)
        value += quotient * n * (n - 1) // 2
        quotient, b = divmod(b, m)
        value += quotient * n
        n, b = divmod(a * n + b, m)
        if not n:
            return value
        a, m = m, a


class Rotation(unittest.TestCase):
    def test_wide_selector_by_prefix_counts(self):
        rng = Random(64)
        for _ in range(2000):
            m = rng.randint(1, watch.U32)
            x, d = rng.randrange(m), rng.randrange(m)
            width = rng.choice((1, rng.randint(1, m)))
            k = watch._first(x, d, m, width)
            if k is None:
                self.assertGreaterEqual(x % gcd(m, d), width)
            else:
                self.assertTrue(0 <= k < m)
                self.assertLess((x + k * d) % m, width)
                # The difference counts misses. Every earlier date must miss.
                self.assertEqual(floors(k, d, x + m - width, m) - floors(k, d, x, m), k)

    def test_one_exact_interval_and_three_possible_intervals(self):
        peak = 0
        for q in range(1, 29):
            for d in range(q):
                for length in range(1, q + 1):
                    cells = watch._support(q, length, d)
                    peak = max(peak, len(cells))
                    support = {x for a, b in cells for x in range(a, b)}
                    self.assertEqual(len(support), sum(b - a for a, b in cells))
                    lo, hi = watch._window(q, length, min(d, q - d))
                    for x in range(q):
                        signs = [(x + i * d) % q < length for i in range(-3, 3)]
                        possible = signs[3] and sum(signs[:4]) >= 3
                        mirror = (length - 1 - x) % q if 2 * d > q else x
                        if (x in support) != possible or (lo <= mirror < hi) != (
                                possible and not any(signs[4:])):
                            self.fail((q, d, length, x, cells, lo, hi))
        self.assertEqual(peak, 3)

    def test_physical_oracle(self):
        rng = Random(11)
        for p in range(1, 7):
            for q in range(2, 9):
                for b, h, w in product(range(q), range(1, q), range(1, p + 1)):
                    for r in range(1, min(w, h) + 1):
                        rule = watch.Rule(p, w, q, h, b, r)
                        history = "".join(rng.choices("?+-", k=6))
                        start = rng.choice((0, 2**32 - 1))
                        n = rng.randrange(25)
                        signs = ["+" if x >= r else "-" for x in intervals(rule, start, n)]
                        want = literal(signs, history)
                        self.assertEqual(rule.exact(start, n, history), want)
                        self.assertEqual(rule.guarded(start, n, signs.__getitem__, history), want)

    def test_late_tide_and_single_second(self):
        case = v.Trial()
        rule = case.tide
        reads = []

        def read(i):
            reads.append(i)
            return case.read(i)

        durations = intervals(rule, 0, 14_600)
        self.assertEqual(durations[3598:3604], [0, 120, 2400, 120, 0, 0])
        expected = watch.Stop(3604, "-+++--", True)
        self.assertEqual(literal(["+" if t >= 120 else "-" for t in durations]), expected)
        self.assertEqual(rule.exact(0, 14600), expected)
        self.assertEqual(rule.guarded(0, 14600, read), expected)
        self.assertEqual(reads, list(range(3598, 3604)))
        rest = rule.guarded(3604 * v.DAY, 14600 - 3604, lambda i: read(i + 3604), expected.history)
        self.assertFalse(rest.wake)
        self.assertEqual(reads[6:], list(range(14594, 14600)))
        self.assertFalse(replace(rule, h=3841).exact(0, 14600).wake)
        self.assertEqual(rule.exact(0, 3603), (3603, "--+++-", False))

    def test_invalid_domains_and_world_endpoint(self):
        rule = v.Trial().tide
        for key, value in (("r", 0), ("p", 2399), ("h", 119), ("b", rule.q),
                           ("q", rule.h), ("p", 2**32), ("w", True), ("r", 120.0)):
            with self.assertRaises(ValueError):
                replace(rule, **{key: value})
        last = watch.U64 - rule.w
        self.assertEqual(rule.exact(last, 1).used, 1)
        for start, n, history in ((last + 1, 1, watch.EMPTY), (0, 2**64, watch.EMPTY),
                                  (0, 0, "x-----"), (0, 0, "++"), (-1, 0, watch.EMPTY)):
            with self.assertRaises(ValueError):
                rule.exact(start, n, history)
        # A dense envelope need not make the exact calculation linear.
        huge = watch.Rule(1, 1, watch.U32, 1, 5, 1)
        self.assertEqual(huge.exact(0, watch.U64), (watch.U64, "------", False))


class Evidence(unittest.TestCase):
    def test_coverage_is_continuous_and_confirmed(self):
        def close(rows, visible, confirmed=True):
            return watch.close(240, 120, rows, visible, confirmed=confirmed)
        full = ((0, 240),)
        split = ((0, 119), (121, 240))
        self.assertEqual(close(full, split), "?")
        self.assertEqual(close(split, full), "-")
        self.assertEqual(close(full, ((120, 240),)), "+")
        self.assertEqual(close(((1, 60), (60, 121)), full), "+")
        self.assertEqual(close((), ((0, 239),)), "?")
        self.assertEqual(close((), full), "-")
        for report in (None, False, 1):
            with self.assertRaises(ValueError):
                close((), full, report)
        for rows in (((1, 0),), ((0, 18), (17, 19)), ((0, 241),), ((1, True),), [(0, 1)]):
            with self.assertRaises(ValueError):
                close(full, rows)

    def test_suppression_creates_cue_and_every_seam(self):
        rule = watch.Rule(2, 1, 2, 1, 0, 1)
        self.assertFalse(rule.exact(0, 6).wake)
        self.assertTrue(rule.guarded(0, 6, "++++--".__getitem__).wake)
        for signs in product("+?-", repeat=6):
            want = literal(signs)
            for cut in range(7):
                prior = literal(signs[:cut])
                if not prior.wake:
                    rest = rule.guarded(2 * cut, 6 - cut, signs[cut:].__getitem__, prior.history)
                    self.assertEqual(rest._replace(used=rest.used + cut), want)

    def test_changing_spans_and_no_future_reads(self):
        rng = Random(12)
        history = watch.EMPTY
        for _ in range(2000):
            p, q = rng.randint(1, 90), rng.randint(2, 100)
            rule = watch.Rule(p, rng.randint(1, p), q, rng.randrange(1, q), rng.randrange(q), 1)
            n = rng.randrange(70)
            signs = [rng.choice("++?-" if t else "?-") for t in intervals(rule, 0, n)]
            reads = []

            def read(i):
                reads.append(i)
                return signs[i]

            got = rule.guarded(0, n, read, history)
            self.assertEqual(got, literal(signs, history))
            self.assertEqual(reads, sorted(set(reads)))
            self.assertTrue(all(0 <= i < got.used for i in reads))
            history = got.history

    def test_unresolved_and_off_envelope(self):
        rule = watch.Rule(2, 1, 2, 1, 1, 1)
        for sign in (True, None, "miss", "", "+"):
            with self.assertRaises(ValueError):
                rule.guarded(0, 1, lambda _: sign)
        with self.assertRaises(ValueError):
            rule.guarded(0, 1, lambda _: None, "??+++-")


def play(through=v.END, **options):
    return v.advance(v.start(v.Trial(**options)), through, confirmed=through)


class Regulars(unittest.TestCase):
    def test_a_lesson_then_a_shift_then_one_purchase(self):
        before = play(v.at(6, v.MORNING) - 1)
        self.assertEqual((before.lise, before.booking, before.slots), (0, "", (5, 6)))
        held = play(v.at(6, v.MORNING))
        self.assertEqual((held.lise, held.kettle, held.booking, held.guild.lessons),
                         (6, "-+++--", "lesson", 0))
        learned = play(v.at(6, v.BENCH))
        self.assertEqual((learned.guild.trained_on, learned.slots, learned.yuni), ((6, 0), (5, 6), 0))
        reserve = play(v.at(7, v.MORNING))
        self.assertEqual((reserve.booking, reserve.fuel, reserve.free_fuel, reserve.served), ("relief", 1, 0, 0))
        later = play(v.at(7, v.BENCH))
        self.assertEqual((later.booking, later.fuel, later.served, later.guild.covering), ("", 0, 7, 1))
        self.assertEqual((later.sketch, later.yuni, later.stall.stock), ("++?+--", 7, 1))
        self.assertEqual(later.view("Player")["crew"], ["Nell", "Bram"])
        self.assertEqual(later.view("Yuni")["coins"], 2)
        end = play()
        self.assertEqual((end.slots, end.view("Yuni")["coins"]), ((5, 6, 8, 9, 10), 0))
        self.assertFalse(end.view("Player")["ochre"])
        self.assertTrue(end.view("Yuni")["ochre"])
        ledger = v.trade.restart(end.stall)
        receipt, = ledger.window
        self.assertEqual(v.trade.decide(ledger, receipt.command, 9, (90, 8)), (ledger, receipt))

    def test_absence_does_not_decide_a_no_show(self):
        absent = play(elsewhere=True)
        declined = play(elsewhere=True, offer=False)
        withdrawn = play(elsewhere=True, cleared=False)
        self.assertEqual(absent.view("Nell")["missed_shift"], 7)
        for other in (declined, withdrawn):
            self.assertNotIn("missed_shift", other.view("Nell"))
            self.assertEqual(absent.view("Yuni"), other.view("Yuni"))
            self.assertEqual(absent.view("Player"), other.view("Player"))
            self.assertEqual((other.served, other.yuni, other.fuel), (0, 7, 1))
        self.assertEqual(play().missed_shift, 0)
        self.assertEqual(play(freight_due=True).slots, (5, 6, 7, 8, 9, 10))
        self.assertEqual(play(fuel=0).guild.lessons, 0)
        self.assertEqual(play(buy=False, player_order=False).stall.stock, 1)

    def test_replan_at_each_real_decision(self):
        def go(cut, t):
            return v.advance(cut, t, confirmed=t)

        hearing = v.at(6, v.MORNING)
        invited = play(hearing - 1, study=False, offer=False, buy=False)
        held = go(v.revise(invited, study=True), hearing)
        learned = go(held, v.at(6, v.BENCH))
        booked = go(v.revise(learned, offer=True), v.at(7, v.MORNING))
        self.assertEqual(booked.booking, "relief")
        self.assertEqual(v.restore(booked.save(), booked.case, booked.through), booked)
        revoked = v.revise(booked, cleared=False)
        self.assertEqual(go(revoked, v.END), play(cleared=False, buy=False))
        self.assertEqual(go(revoked, v.at(7, v.BENCH)).free_fuel, 1)
        table = go(booked, v.at(7, v.BENCH))
        self.assertEqual((table.yuni, table.stall.stock), (7, 1))
        order = v.revise(table, buy=True)
        self.assertEqual(go(order, v.END), play())
        self.assertEqual(go(table, v.END), play(buy=False))
        for cut, edit in ((held, {"study": False}), (booked, {"offer": False}),
                          (go(booked, v.at(7, 7200)), {"cleared": False}),
                          (go(table, v.at(7, v.MARKET)), {"buy": True}),
                          (invited, {"mist": True}), (invited, {"branch": 2})):
            with self.assertRaises(ValueError):
                v.revise(cut, **edit)

    def test_only_own_evidence_and_current_audience(self):
        at = v.at(7, v.BENCH)
        cut, twin = play(at), play(at, errand="letters")
        self.assertNotEqual(cut.view("Kit"), twin.view("Kit"))
        for who in ("Lise", "Yuni", "Nell", "Player"):
            self.assertEqual(cut.view(who), twin.view(who))
            self.assertNotIn("errand", cut.view(who))
            self.assertEqual("memory" in cut.view(who), who in ("Lise", "Yuni"))
        for audience, support, willing in product(((), ("Kit",), ("Kit", "Player"), ("Nell",)),
                                                  (True, False), (True, False)):
            heard = cut.aside(audience, support=support, willing=willing)
            self.assertEqual(bool(heard), audience == ("Kit",) and support and willing)
        for quiet in (play(at, returns=False), play(at, speak=False), play(at + 1)):
            self.assertEqual(quiet.aside(("Kit",), support=True, willing=True), "")
            self.assertEqual((quiet.fuel, quiet.stall), (0, cut.stall))
        self.assertFalse(play(mist=True).lise)
        shutter = play(shutter=True)
        self.assertEqual((shutter.lise, shutter.served, shutter.yuni), (6, 7, 0))
        self.assertTrue(shutter.view("Player")["ochre"])
        self.assertEqual(play(seconds=3841).lise, 0)

    def test_split_skip_replay_and_pending_holds(self):
        points = {0, v.MORNING - 1, v.MORNING, 1300 * v.DAY, v.PREFIX * v.DAY, v.END}
        for day, offset in product((4, 5, 6, 7), (v.MORNING, v.BENCH, v.MARKET)):
            points.update(v.at(day, offset) + delta for delta in (-1, 0, 1))
        for case in (v.Trial(), v.Trial(elsewhere=True), v.Trial(shutter=True), v.Trial(mist=True)):
            opening = cut = v.start(case)
            for t in sorted(points):
                cut = v.advance(cut, t, confirmed=t)
                saved = cut.save()
                cut = v.restore(saved, case, t)
                self.assertEqual(v.advance(cut, t, confirmed=t).save(), saved)
            self.assertEqual(cut, v.advance(opening, v.END, confirmed=v.END, reference=True))

    def test_unconfirmed_and_mixed_cuts_fail_closed(self):
        t = v.at(6, v.MORNING)
        previous = play(t - 1)
        held = play(t)
        with self.assertRaises(ValueError):
            v.advance(previous, t, confirmed=t - 1)
        self.assertFalse(previous.booking)
        data = held.save()
        for raw, case, time in ((data, v.Trial(branch=2), t), (data, v.Trial(run=2), t),
                                (data, held.case, t + 1), (data + b" ", held.case, t),
                                (data.replace(b"lesson", b"relief"), held.case, t)):
            with self.assertRaises(ValueError):
                v.restore(raw, case, time)
        for field, value in (("mist", 1), ("seconds", 3840), ("fuel", True), ("run", 0)):
            with self.assertRaises(ValueError):
                v.Trial(**{field: value})

    def test_independent_consequence_table(self):
        names = ("mist", "shutter", "freight_due", "teach", "study", "fit", "offer",
                 "cleared", "elsewhere", "buy")
        for flags in product((False, True), repeat=len(names)):
            mist, shutter, due, teach, study, fit, offer, cleared, away, buy = flags
            lesson = not mist and not due and teach and study
            trained = lesson and fit
            promised = trained and offer and cleared
            relief = promised and not away
            noticed = lesson and (relief or away) and not shutter
            cut = play(**dict(zip(names, flags)))
            actual = (bool(cut.lise), 7 not in cut.slots, bool(cut.guild.trained_on[0]),
                      bool(cut.missed_shift), bool(cut.served), bool(cut.yuni), cut.view("Yuni")["ochre"])
            self.assertEqual(actual, (not mist, lesson, trained, promised and away,
                                      relief, noticed, noticed and buy), flags)
            outside = cut.guild.funds + sum(cut.guild.wages[:2])
            self.assertEqual(outside + sum(dict(cut.stall.balances).values()), 8)
            self.assertEqual((cut.stall.stock, len(cut.stall.window)), (0, 1))
        self.assertEqual(json.loads(json.dumps(v.studio())), v.studio())


if __name__ == "__main__":
    unittest.main()
