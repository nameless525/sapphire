"""D44, D28. Independent tests of the fourth hook.

Run with python3 -ISB. Add --deep for six-turn words, every flexible
window, the 384 policy combinations and every raw post-debit mass.
"""
from collections import Counter
from dataclasses import replace
from itertools import product
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import valley
    from .valley import baskets as b
    from .valley.baskets import capacity as cap, practice, projection
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import valley
    from valley import baskets as b
    from valley.baskets import capacity as cap, practice, projection

DEEP = False
Q = practice.ecology.Q


def _stock(rows, k, x, capacity, locked=0):
    # No scaled arithmetic. Keep every physical (stock, deliveries owed).
    frontier = {(x, locked)}
    for t, (order, offer) in enumerate(rows, 1):
        after = set()
        for on_hook, owe in frontier:
            if on_hook < order:
                return t
            after.add((min(capacity, on_hook - order + offer), max(0, owe - offer)))
            if offer and not owe:
                after.add((on_hook - order, k - 1))
        frontier = after
    return None


def _dates(t, window):
    first = (t - 1) // 24 * 24 + 1
    dates = [i for i in range(first, first + 24) if i % 5]
    return [i for i in dates if i >= first + 24 - window] if window else dates[-1:]


def _rota(count):
    return [(int(i % 3 != 0), int(i % 5 != 0 and i not in _dates(i, 0)))
            for i in range(1, count + 1)]


def _calendar(window, k, x, capacity, *, reserve=True):
    """Forward exploration until first shortage or closure under recurrence.

    Normally book the full lesson date in advance. For the size comparison
    decide on the day itself using the same clock fields as the verifier.
    """
    root = (1, 0, x, 0)
    depth = {root: 1}
    queue = [root]
    edges = 0
    dates = {i: _dates(i, window) for i in range(1, 121)}
    for state in queue:
        t, booking, stock, owed = state
        after = stock - int(t % 3 != 0)
        if after < 0:
            return depth[state], len(queue), edges
        if reserve:
            options = dates[t] if t % 24 == 1 else (booking,)
        elif not booking and t in dates[t]:
            options = (t,) if t == dates[t][-1] else (0, t)
        else:
            options = (booking,)
        for day in options:
            eligible = int(t % 5 != 0 and t != day)
            hold = (day if reserve else int(day != 0)) if t % 24 else 0
            # With same-day decisions, 1 means an earlier appointment.
            for sell in ((False, True) if eligible and not owed else (False,)):
                edges += 1
                child = (t % 120 + 1, hold, min(capacity, after + eligible - sell),
                         k - 1 if sell else max(0, owed - eligible))
                if child not in depth:
                    depth[child] = depth[state] + 1
                    queue.append(child)
    return None, len(queue), edges


def _relax(window, k):
    """Reverse recurrence on a materialized graph. No block composition."""
    root = (1, False)
    pending, graph = [root], {}
    for v in pending:
        t, done = v
        choices = {(d == t) for d in _dates(t, window) if d >= t} if not done else {False}
        graph[v] = []
        for lesson in choices:
            q = (t % 120 + 1, bool(t % 24 and (lesson or done)))
            graph[v].append((q, int(t % 3 != 0), int(t % 5 != 0 and not lesson)))
            if q not in pending:
                pending.append(q)
    future = dict.fromkeys(pending, 0)
    for _ in range(len(graph) + 1):
        current = {v: max(k * d + max(0, future[q] - (k - 1) * a) for q, d, a in edges)
                   for v, edges in graph.items()}
        if current == future:
            return (current[root] + k - 1) // k, (max(current.values()) + k - 1) // k
        future = current
    return None, None


def _example(check, x, capacity):
    lessons, fares = check.example()
    stock, wait = x, 0
    for t in range(1, check.failure.turn + 1):
        if t % 24 == 1 and len(set(lessons).intersection(_dates(t, check.window))) != 1:
            raise ValueError("bad appointment")
        stock -= int(t % 3 != 0)
        if stock < 0:
            return t
        if t in fares:
            if wait or t in lessons or not t % 5:
                raise ValueError("unavailable berth")
            wait = check.k - 1
        elif t % 5 and t not in lessons:
            stock = min(capacity, stock + 1)
            wait = max(0, wait - 1)
    return None


class Supply(unittest.TestCase):
    def test_words_and_opening_promises(self):
        n = 6 if DEEP else 4
        checks = 0
        for rows in product(((0, 0), (1, 0), (0, 1), (1, 1)), repeat=n):
            for k in range(1, 5):
                for c in range(k):
                    value = b.fixed(rows, k, c)
                    for capacity in range(4):
                        for x in range(capacity + 1):
                            bad = value.opening > k * x or value.rise > k * capacity
                            self.assertEqual(bad, _stock(rows, k, x, capacity, c) is not None)
                            checks += 1
                for cut in range(n + 1):
                    self.assertEqual(b.fixed(rows[:cut], k).then(b.fixed(rows[cut:], k)),
                                     b.fixed(rows, k))
        self.assertEqual(checks, 409600 if DEEP else 25600)

    def test_fixed_calendar_and_carry_across_blocks(self):
        rows = _rota(12000)
        self.assertEqual(tuple(map(sum, zip(*rows[:120]))), (80, 91))
        for k, cap, x, expected in ((1, 3, 2, 4), (8, 3, 2, 221), (9, 3, 2, None),
                                   (9, 2, 2, 26), (9, 3, 1, 2)):
            c = b.certify(k, 0, x, cap)
            self.assertEqual(_stock(rows, k, x, cap), expected)
            self.assertEqual(c.failure and c.failure.turn, expected)
            for m in (0, 1, 2, 3, 31, 100):
                self.assertEqual(c.block.repeated(m), b.fixed(rows[:m * 120], k))
        self.assertEqual(b.certify(8).block, (3, 13, 12, 22))
        self.assertEqual(b.certify(9).block, (-8, 12, 10, 22))
        self.assertEqual(b.certify(8).failure, (70, 221))
        self.assertEqual((b.fixed(rows[:220], 8).rise, b.fixed(rows[:221], 8).rise), (24, 25))
        self.assertEqual(len(b.certify(8).example()[1]), 15)
        ways = [1]
        for count in range(1, 92):
            ways.append(ways[-1] + ways[max(0, count - 9)])
        self.assertEqual(ways[91], 84392484)
        # Large distances use exact integers and the same two walks.
        far = b.certify(8, opening=2, hooks=2**32 - 1)
        self.assertEqual(far.failure.turn, _stock(rows, 8, 2, 2**32 - 1))
        self.assertEqual(far.failure.turn, 266)
        far = b.certify(8, opening=2**32 - 1, hooks=2**32 - 1)
        self.assertGreater(far.failure.turn, 10**12)
        self.assertRaises(ValueError, far.example)

    def test_flexible_dates_and_first_failures(self):
        windows = range(2, 25) if DEEP else (2, 12, 13, 18, 19, 24)
        checks = 0
        for w in windows:
            for k in (8, 9, 10):
                minimum = _relax(w, k)
                for cap, x in product((2, 3, 4), (1, 2)):
                    c = b.certify(k, w, x, cap)
                    self.assertEqual((c.opening, c.hooks), minimum)
                    first = _calendar(w, k, x, cap)[0]
                    self.assertEqual(first, c.failure and c.failure.turn, (k, w, x, cap))
                    if first:
                        self.assertEqual(_example(c, x, cap), first)
                    checks += 1
        self.assertEqual(checks, 414 if DEEP else 108)
        for w in range(2, 25):
            fail = b.certify(9, w).failure
            self.assertEqual(fail and fail.turn, None if w <= 12 else 86 if w <= 18 else 56)

    def test_live_frontier_and_literal_control_sizes(self):
        for k, counts in ((9, (3995, 5716)), (128, (42656, 56218))):
            c = b.certify(k, 24, 2, 4)
            self.assertEqual((c.states, c.edges, c.opening, c.hooks), (233, 324, 2, 4))
            self.assertEqual(_calendar(24, k, 2, 4, reserve=False), (None, *counts))

    def test_more_restrictive_freight_cannot_replace_every_hook(self):
        # Any increase in spacing only removes choices. At the next wider
        # window a single sale defeats *every* finite spacing.
        self.assertEqual(b.certify(10, 20).hooks, 3)
        for w, cap, end in ((0, 2, 26), (21, 3, 77), (24, 3, 74)):
            c = b.certify(2**32 - 1, w, 2, cap)
            self.assertEqual(c.failure.turn, end)
            plan = b.Bookings(*c.example())
            self.assertEqual(len(plan.fares), 1)
            rows = b.Runner(b.Policy(rack=cap), plan).advance(end)
            self.assertEqual([r.turn for r in rows if r.missed], [end])
            self.assertEqual([r.turn for r in rows if r.freight == "sold"], list(plan.fares))

    def test_invalid_proof_inputs(self):
        for change in (dict(k=True), dict(k=0), dict(window=1), dict(window=25),
                       dict(opening=2.0), dict(opening=4)):
            self.assertRaises(ValueError, b.certify, **change)
        self.assertRaises(ValueError, b.fixed, [(1, False)], 9)
        self.assertRaises(ValueError, b.fixed, [], 9, -1)
        self.assertRaises(ValueError, b.certify().example)
        self.assertRaises(ValueError, b.Block().repeated, 1 << 64)


def _pilot(p):
    """Separate closed schedules for the eight binary/ternary pilot inputs.

    No sample after a refused lesson. Losing the successor pauses production
    after 24. In this material only a disclosed edge permits success on 27.
    """
    gap = not p.teach or p.job == 3
    recovers = gap and p.teach and p.release and p.access
    dates = set()
    for end in range(24, 301, 24):
        if not gap or end == 24 and p.teach:
            dates.add(end - (end % 5 == 0))
    if recovers:
        for end in range(51, 301, 24):
            dates.add(end - (end % 5 == 0))
    k = owed = 0
    spares = 2
    missed, terms = [], []
    for t in range(1, 301):
        if t % 3:
            if p.vote == "yes":
                offer = (9, 9, 8) if missed and p.remedy else (9, 8, 0)
                if offer[p.berth - 2] > k:
                    k = offer[p.berth - 2]
                    terms.append((t, k))
            if spares:
                spares -= 1
            elif p.extra:
                return terms, missed, t
            else:
                missed.append(t)
        active = not gap or t <= 24 or (recovers and t > 27)
        if active and t % 5 and t not in dates:
            if owed:
                spares = min(3, spares + 1)
                owed -= 1
            else:
                owed = max(0, k - 1)
    return terms, missed, None


def _observed(rows):
    return ([(r.turn, r.pact.proposed) for r in rows if r.motion and r.motion == r.pact],
            [r.turn for r in rows if r.missed],
            next((r.turn for r in rows if r.blanks and not r.fruit), None))


class Practice(unittest.TestCase):
    def audit(self, policy, rows):
        holders = {-1: "rack", 0: "rack"}
        balances = Counter(court=6000, port=3000, lab=policy.aid)
        wear, kits = 4, policy.kits
        local, moved = {1}, set()
        for t, r in enumerate(rows, 1):
            rack = tuple(i for i in holders if holders[i] == "rack")
            self.assertEqual((r.turn, r.opening), (t, rack))
            old = min(rack) if rack and r.demand == 2 and r.fruit else None
            self.assertEqual(r.used, old)
            for item, place in r.custody():
                if item == t:
                    self.assertNotIn(item, holders)
                else:
                    self.assertEqual((item, holders[item], place), (old, "rack", "spent"))
                    self.assertLessEqual(t - item, 6)
                holders[item] = place
            self.assertEqual(tuple(i for i in holders if holders[i] == "rack"), r.hooks)
            self.assertLessEqual(len(r.hooks), r.places)
            self.assertEqual(r.shipped, int(bool(r.fruit)) + int(old is not None))
            self.assertLessEqual(r.shipped, r.demand)
            self.assertEqual(r.fruit, 2 if r.blanks == 1 else 0)
            if r.keeper:
                self.assertIn(r.keeper, local)
            if r.assay:
                self.assertEqual(r.assay.passed, r.assay.fold == 1 and r.assay.soak == policy.target)
                self.assertNotIn(r.assay.maker, local | moved)
                if r.assay.passed:
                    local.add(r.assay.maker)
            if r.moved:
                local.remove(r.moved)
                moved.add(r.moved)
            if r.successor:
                self.assertIn(r.successor, local)
            if r.bench == "repair":
                self.assertEqual(wear, 0)
                kits -= 1
                wear = 4
            if r.bench in ("press", "study", "teach"):
                self.assertGreater(wear, 0)
                wear -= 1
            self.assertEqual((r.teeth, r.kits), (wear, kits))
            receipts = Counter()
            for payer, who, amount, purpose in r.payments:
                self.assertTrue(purpose)
                self.assertGreater(amount, 0)
                self.assertGreaterEqual(balances[payer], amount)
                balances[payer] -= amount
                balances[who] += amount
                receipts[who] += amount
            expected = Counter(cutter=r.blanks, cook=r.shipped, grower=r.fruit + r.shipped,
                               clerk=int(bool(r.motion)), weaver=int(bool(r.fruit)),
                               carpenter=2 * int(r.fitted_for is not None),
                               fitter=int(r.bench == "repair"), skipper=int(bool(r.shipped)))
            if r.bench in ("press", "teach"):
                expected[str(r.keeper)] += 2
            if r.assay:
                expected[str(r.assay.maker)] += 1 if r.assay.teacher else 2
            if r.moved:
                expected[str(r.moved)] += policy.job
                expected.update(("porter", "host"))
            if r.freight == "sold":
                expected["skipper"] += 4
                if r.pact:
                    expected["skipper"] += r.pact.retainer
                    expected["held"] += 3 * (r.pact.proposed - 1)
            elif r.freight != "plain":
                expected["skipper"] += 3
            self.assertEqual(receipts, +expected)
            self.assertEqual(balances["held"], 3 * (r.duty.owed if r.duty else 0))
            self.assertEqual(sum(balances.values()), 9000 + policy.aid)
        self.assertEqual(len(holders), sum(r.blanks == 1 for r in rows) + 2)
        return balances

    def test_same_appointments_and_final_rack_different_meals(self):
        a, c = [b.Runner(b.Policy(rack=n), b.PAIR).advance(56) for n in (3, 4)]
        self.assertEqual([r.turn for r in a if r.missed], [56])
        self.assertFalse(any(r.missed for r in c))
        self.assertEqual([(r.hooks, r.used) for r in a[:23]], [(r.hooks, r.used) for r in c[:23]])
        self.assertEqual((a[23].hooks, c[23].hooks), ((21, 22, 23), (21, 22, 23, 24)))
        self.assertEqual((a[23].custody(), c[23].custody()), (((24, "neighbor"),), ((24, "rack"),)))
        self.assertEqual((a[28].used, c[28].used), (26, 24))
        self.assertEqual((a[54].hooks, c[54].hooks), ((), (53,)))
        self.assertEqual((a[55].used, c[55].used, c[55].hooks), (None, 53, (56,)))
        self.assertEqual(a[55].hooks, c[55].hooks)
        small, large = self.audit(b.Policy(), a), self.audit(b.Policy(rack=4), c)
        self.assertEqual(large - small, Counter(carpenter=2, cook=1, grower=1))
        self.assertEqual(small - large, Counter(court=2, port=2))
        self.assertEqual((small["cook"], large["cook"], small["held"]), (93, 94, 21))
        self.assertEqual(b.Runner(b.Policy(rack=4, install=False), b.PAIR).advance(56), a)
        self.assertEqual(b.Runner(b.Policy(rack=4, allowance=1), b.PAIR).advance(56), a)

    def test_hire_after_the_first_refused_basket(self):
        small = b.Runner(b.Policy(), b.PAIR).advance(56)
        early = b.Runner(b.Policy(rack=4), b.PAIR).advance(56)
        p = b.Policy(rack=4, after_spill=True)
        late = b.Runner(p, b.PAIR).advance(56)
        self.audit(p, late)
        self.assertEqual(small[:24], late[:24])
        self.assertEqual([(r.turn, r.fitted_for) for r in late if r.fitted_for is not None],
                         [(25, 24)])
        self.assertEqual((late[23].freight, late[28].used), ("overflow", 26))
        self.assertEqual((early[38].freight, late[38].freight), ("overflow", "stored"))
        self.assertEqual(late[38].hooks, (36, 37, 38, 39))
        self.assertEqual(late[44:], early[44:])
        self.assertEqual(late[55].used, 53)
        # No evidence to hire. The greedy K=8 shortage still happens.
        waiting = b.Runner(replace(p, berth=3)).advance()
        self.assertFalse(any(r.places == 4 for r in waiting))
        self.assertEqual(_observed(waiting)[1], [266])

    def test_generated_adversaries_are_real_paid_histories(self):
        for k, window, hooks in ((8, 0, 3), (9, 0, 2), (9, 13, 3), (9, 24, 3)):
            c = b.certify(k, window, 2, hooks)
            plan = b.Bookings(*c.example())
            p = b.Policy(berth=11 - k, rack=hooks)
            rows = b.Runner(p, plan).advance(c.failure.turn)
            self.assertEqual([r.turn for r in rows if r.missed], [c.failure.turn])
            self.assertEqual(tuple(r.turn for r in rows if r.freight == "sold"), plan.fares)
            self.audit(p, rows)

    def test_detached_orchard_and_loss(self):
        before = valley.simulate(reference=True).checkpoint()
        p = b.Policy(job=3, extra=True)
        runner = b.Runner(p)
        rows = runner.advance()
        self.audit(p, rows)
        self.assertEqual((len(rows), _observed(rows)), (33, ([(1, 9)], [], 28)))
        self.assertEqual(rows[27].payments, (("court", "cutter", 2, "reed blanks"),))
        self.assertEqual((rows[27].blanks, rows[27].shipped), (2, 0))
        self.assertTrue(all(not r.payments and not r.blanks and not r.demand for r in rows[28:]))
        mass = 7 * Q // 2
        for r in rows:
            if r.turn >= 28:
                mass = mass * (mass // 8) // Q
            self.assertEqual(r.habitat.season, 5 + 2 * r.turn)
            self.assertEqual(tuple(map(sum, r.habitat.lanes[:2])),
                             ((6 if r.turn < 28 else 2) * Q, mass))
        self.assertEqual(mass, 0)
        self.assertEqual(before, valley.simulate().checkpoint())
        self.assertEqual(runner.advance(), rows)
        with patch.object(practice, "simulate", return_value=valley.start().advance(9)):
            self.assertRaises(ValueError, b.Runner)

    def test_post_debit_invariant(self):
        for z in range(4 * Q, 8 * Q + 1, 1 if DEEP else 257):
            real = practice.ecology.step(z, Q, 8 * Q)
            self.assertEqual(real, min(8 * Q, z + z * (Q - z // 8) // Q))
            self.assertGreaterEqual(real, 6 * Q)

    def test_terms_opposition_silence_and_withdrawal(self):
        base = b.Runner().advance()
        self.audit(b.Policy(), base)
        self.assertEqual(Counter(r.bench for r in base), Counter(press=228, teach=12, repair=60))
        self.assertEqual([r.turn for r in base if r.keeper != r.successor], list(range(24, 301, 24)))
        self.assertEqual(_observed(base), ([(1, 9)], [], None))
        raised = b.Runner(b.Policy(berth=3)).advance()
        self.assertEqual(_observed(raised), ([(1, 8), (268, 9)], [266], None))
        self.assertEqual(raised[267].motion.missed, 266)
        self.assertEqual(raised[267].duty, (1, 263, 4))
        self.assertIsNone(raised[272].duty)
        self.assertEqual(raised[273].duty, (268, 274, 8))
        self.assertEqual(_observed(b.Runner(b.Policy(berth=4)).advance()),
                         ([(5, 8)], [4, 5, 7, 146], None))
        for vote in ("no", "silent"):
            refused = b.Runner(b.Policy(vote=vote)).advance()
            self.assertEqual(refused[0].motion.votes, ("yes", vote, "no"))
            self.assertEqual(len(_observed(refused)[1]), 198)
            self.assertFalse(any(r.duty or r.pact for r in refused))
        self.assertEqual(b.Runner(b.Policy(skipper=False)).advance(1)[0].motion.votes, ())
        p = b.Policy(withdraw=2, blocked=2)
        loss = b.Runner(p).advance(14)
        self.audit(p, loss)
        self.assertEqual(loss[1].custody()[-1], (2, "kitchen"))
        self.assertEqual(loss[1].duty, loss[0].duty)
        self.assertFalse(any(r.pact or r.motion for r in loss[1:]))
        self.assertEqual([r.turn for r in loss if r.freight == "sold"], [1, 13, 14])

    def test_material_and_permission_control_independent_recovery(self):
        counts = []
        for reveal, varied, target in product((False, True), (False, True), (0, 1)):
            p = b.Policy(job=3, release=reveal, varied=varied, target=target)
            rows = b.Runner(p).advance()
            self.audit(p, rows)
            counts.append(sum(r.missed for r in rows))
        self.assertEqual(counts, [182, 182, 182, 1, 0, 1, 1, 0])
        p = b.Policy(job=3, release=True)
        private = b.Runner(replace(p, release=False)).advance(55)
        public = b.Runner(p).advance(55)
        self.assertEqual(private[:25], public[:25])
        self.assertEqual((public[23].moved, public[23].successor), (2, None))
        self.assertEqual((public[25].assay.passed, public[26].assay.passed), (False, True))
        self.assertEqual((public[26].successor, public[50].successor), (3, 4))
        self.assertEqual(private, b.Runner(replace(p, revoke=26)).advance(55))
        self.assertEqual(private, b.Runner(replace(p, access=False)).advance(55))
        self.assertEqual(public, b.Runner(replace(p, revoke=28)).advance(55))
        self.assertIsNone(b.Runner(replace(p, revoke=27)).advance(27)[-1].successor)
        self.assertIsNone(b.Runner(replace(p, aid=3)).advance(27)[-1].successor)
        self.assertEqual(b.Runner(replace(p, passage=False)).advance(24)[-1].successor, 2)
        for who in ("rack", "kitchen"):
            self.assertEqual([r.view(who) for r in private[:27]], [r.view(who) for r in public[:27]])
        self.assertRaises(ValueError, public[26].view, "board")

    def test_a_new_candidate_does_not_inherit_trial_history(self):
        p = b.Policy(job=3, release=True, target=0, occupied=49)
        rows = b.Runner(p, b.Bookings((24, 48, 49), ())).advance(54)
        # Pia succeeds on the first try, leaving one stipend. Eli enrolls
        # after the earlier booking. The next appointment is occupied.
        self.assertEqual([r.assay.maker for r in rows if r.assay], [2, 3, 4])
        self.assertEqual([r.turn for r in rows if r.bench == "study"], [26, 52])
        self.assertEqual((rows[51].assay.soak, rows[51].successor), (0, 4))
        self.assertEqual(self.audit(p, rows)["lab"], 0)

    def test_missing_inputs_never_create_work(self):
        for p in (b.Policy(room=False), b.Policy(licensed=False)):
            self.assertTrue(all(r.bench == "plain" for r in b.Runner(p).advance(40)))
        for p in (b.Policy(student=False), b.Policy(teach=False), b.Policy(occupied=24)):
            rows = b.Runner(p).advance(24)
            self.assertIsNone(rows[-1].successor)
            self.assertIsNone(rows[-1].assay)
        self.assertEqual([r.bench for r in b.Runner(b.Policy(kits=0)).advance(6)][4:],
                         ["plain", "plain"])

    def test_partition_replay_and_failed_publication(self):
        p = b.Policy(rack=4)
        whole = b.Runner(p, b.PAIR)
        whole.advance(56)
        reloaded = b.Runner(p, b.PAIR)
        for t in (0, 1, 18, 24, 29, 54, 55, 56):
            reloaded.advance(t)
            cut = reloaded.checkpoint()
            reloaded = b.Runner(p, b.PAIR)
            reloaded.restore(cut)
            self.assertEqual(reloaded.advance(t), whole.rows[:t])
            self.assertEqual(reloaded.checkpoint(), cut)
        self.assertEqual(reloaded.checkpoint(), whole.checkpoint())
        for bad in (b"", bytearray(cut), cut[:-1], cut + b"x", cut.replace(b"carpenter", b"collector")):
            self.assertRaises(ValueError, reloaded.restore, bad)
            self.assertEqual(reloaded.checkpoint(), cut)
        self.assertRaises(ValueError, b.Runner(b.Policy(), b.PAIR).restore, cut)
        self.assertRaises(ValueError, b.Runner(p).restore, cut)
        with patch.object(practice.ecology, "sweep", return_value=(whole.rows[-1].habitat, (), 0)):
            self.assertRaises(ValueError, reloaded.advance, 57)
        self.assertEqual(reloaded.checkpoint(), cut)
        for day in (True, 1.0, 55, 73):
            self.assertRaises(ValueError, reloaded.advance, day)
        for args in (dict(teach=1), dict(job=True), dict(withdraw=-1), dict(vote=False)):
            self.assertRaises(ValueError, b.Policy, **args)
        for lesson, fare in (((5,), ()), ((1,), (1,)), ((1, 1), ()), ((True,), ()), ([], ())):
            self.assertRaises(ValueError, b.Bookings, lesson, fare)

    def test_pilot_independent_schedules(self):
        count = 0
        for berth, job in product((2, 3, 4), (2, 3)):
            for i, bits in enumerate(product((False, True), repeat=6)):
                if not DEEP and i not in (0, 39, 51, 63):
                    continue
                release, access, remedy, extra, teach, vote = bits
                p = b.Policy(berth=berth, job=job, release=release, access=access,
                             remedy=remedy, extra=extra, teach=teach, vote="yes" if vote else "no")
                rows = b.Runner(p).advance()
                self.assertEqual(_observed(rows), _pilot(p), p)
                count += 1
        self.assertEqual(count, 384 if DEEP else 24)

    def test_studio(self):
        data = b.studio()
        self.assertEqual(json.loads(json.dumps(data, allow_nan=False)), data)
        self.assertEqual((len(data["proof"]), len(data["cases"])), (120, 13))
        for name, rack in (("three", 3), ("four", 4), ("later", 4)):
            rows = b.Runner(b.Policy(rack=rack, after_spill=name == "later"), b.PAIR).advance(56)
            self.assertEqual(len(data[name]), len(rows))
            for frame, r in zip(data[name], rows):
                self.assertEqual((frame["turn"], frame["hooks"], frame["used"]),
                                 (r.turn, list(r.hooks), r.used))
                self.assertEqual(frame["shipped"], r.view("kitchen")["meals"])
                self.assertEqual(frame["wages"]["cook"], r.shipped)
        self.assertEqual(data["cases"][-1]["events"][-1]["moths"], 0)


class MarginalCapacity(unittest.TestCase):
    def test_every_extension_in_one_sparse_pass(self):
        # Interpret both signs as actual attempts, not as precomputed losses.
        # Simulate every base + extension separately. In this independent
        # reference an empty take and a full return simply fail.
        n = 14 if DEEP else 10
        for word in product((False, True), repeat=n):
            for base, start in ((0, 0), (2, 1), (3, 3)):
                states = [start] * (n + 1)
                f = cap.Frontier()
                for offer in word:
                    first = None
                    for k, stock in enumerate(states):
                        ok = stock < base + k if offer else stock > 0
                        if ok:
                            states[k] += 1 if offer else -1
                            if first is None:
                                first = k
                        if first is not None:
                            self.assertTrue(ok)
                    if first != 0:
                        self.assertEqual(f.unit(offer), first)
                # Check the actual final marginal counts too.
                for k in range(1, n + 1):
                    self.assertEqual(states[k] - states[k - 1],
                                     sum(p >= k for p in f.boundaries) & 1)

    def test_compressed_runs_match_independent_bitsets_and_the_bound(self):
        from itertools import groupby
        from math import isqrt
        for n in range(16 if DEEP else 11):
            peak = 0
            for word in product((False, True), repeat=n):
                m, expected = 0, []
                for plus in word:
                    bit = (m + 1) & ~m if plus else m & -m
                    m ^= bit
                    expected.append(bit.bit_length() or None)
                f = cap.Frontier()
                actual = []
                for plus, group in groupby(word):
                    for first, count in f.batch(plus, len(list(group))):
                        self.assertGreater(count, 0)
                        actual.extend(range(first, first + count) if first else [None] * count)
                self.assertEqual(actual, expected)
                self.assertEqual(f.boundaries, tuple(i + 1 for i in reversed(range(n))
                                                     if (m ^ (m >> 1)) & (1 << i)))
                self.assertLessEqual(sum(f.boundaries), n)
                peak = max(peak, len(f.boundaries))
            self.assertEqual(peak, (isqrt(8 * n + 1) - 1) // 2)

    def test_million_events_and_full_integer_domain(self):
        f = cap.Frontier()
        for size in reversed(range(1, 1414)):
            self.assertEqual(f.batch(bool(size & 1), size), ((1, size),))
        self.assertEqual(f.boundaries, tuple(range(1413, 0, -1)))
        self.assertEqual(sum(f.boundaries), 998991)
        spans = f.batch(False, 1009)
        self.assertEqual(spans[:-1], tuple((n, 1) for n in range(1, 1414, 2)))
        self.assertEqual(spans[-1], (None, 302))
        self.assertFalse(f.boundaries)
        f = cap.Frontier()
        self.assertEqual(f.batch(True, cap.MAX), ((1, cap.MAX),))
        self.assertEqual(f.batch(False, 0), ())
        for sign, count in ((1, 0), (True, False), (False, -1), (True, 1), (False, cap.MAX+1)):
            self.assertRaises(ValueError, f.batch, sign, count)
            self.assertEqual(f.boundaries, (cap.MAX,))

    def test_every_commission_and_displacement(self):
        three, four, later = projection._bookings()
        event = cap.comparison(three, four, later)
        self.assertEqual(event["marginal"], [[24, "spill", 1], [39, "spill", 2], [56, "miss", 1]])
        self.assertEqual(len(event["four"]["changes"]), 20)
        self.assertEqual(len(event["later"]["changes"]), 10)
        for branch, candidate in (("four", four), ("later", later)):
            moves = event[branch]["changes"]
            # Verify physical identities on each changed demand and receipt.
            first = moves[0]["turn"]
            self.assertIsNone(moves[0]["take"])
            self.assertEqual(moves[0]["spare"], first)
            self.assertEqual(three[first-1].freight, "overflow")
            self.assertEqual(candidate[first-1].freight, "stored")
            actual = [(c.turn, c.used, a.used) for a, c in zip(three, candidate) if c.used != a.used]
            self.assertEqual(actual, [(m["turn"], m["take"], m["spare"]) for m in moves[1:]])
            self.assertTrue(all(a["spare"] == c["take"] for a, c in zip(moves, moves[1:])))
            self.assertEqual(actual[-1], (56, 53, None))
        # Each morning tested by a separate queue, allowing a hypothetical
        # expansion even on a date without a real booking.
        for day in range(1, 57):
            queue = [-1, 0]
            saved = served = None
            for row in three:
                if row.demand == 2 and queue:
                    queue.pop(0)
                    if row.missed and not served:
                        served = row.turn
                if row.freight in ("stored", "overflow") and len(queue) < 3 + int(row.turn >= day):
                    queue.append(row.turn)
                    if not saved and row.freight == "overflow":
                        saved = row.turn
            windows = [r for r in event["windows"] if r["start"] <= day <= r["end"]]
            self.assertEqual([(w["saved"], w["served"]) for w in windows], [(saved, served)])

    def test_changed_inputs_stop_a_displacement_explanation(self):
        a, c, late = projection._bookings()
        for bad in (c[:-1], (), c[:5] + (replace(c[5], blanks=2),) + c[6:],
                    c[:-1] + (replace(c[-1], payments=a[-1].payments),),
                    late[:24] + (replace(late[24], fitted_for=23),) + late[25:],
                    c[:28] + (replace(c[28], used=26),) + c[29:]):
            with self.assertRaises(ValueError):
                cap.transfer(a, bad)
        self.assertEqual(cap.transfer(a[:55], c[:55])["closing"], 53)
        self.assertEqual(cap.transfer(a, a)["changes"], [])



if __name__ == "__main__":
    if "--deep" in sys.argv:
        DEEP = True
        sys.argv.remove("--deep")
    unittest.main()
