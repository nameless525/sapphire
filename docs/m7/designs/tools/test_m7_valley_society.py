"""Private social decisions, public workshop receipts and independent controls.

Run with -ISB for tests. Add --bench for an optional warm process-CPU comparison.
These are finite planning fixtures, never a release check or a population model.
"""
from collections import Counter
from dataclasses import asdict, replace
from itertools import product
import json
from pathlib import Path
from random import Random
from statistics import median
import sys
from time import process_time_ns
import unittest

if __package__:
    from .valley import customs, workshop
    from .valley.society import Day, Offer, Society, step, succession
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from valley import customs, workshop
    from valley.society import Day, Offer, Society, step, succession


def run_days(state, days, *, reference=False):
    for row in days:
        state, _ = step(state, row, reference=reference)
    return state


SHORT = (Day(1, True), Day(2, True))
MOTION = run_days(Society(7), SHORT)
BOOKED = step(MOTION, Day(3, False))[0]
BUILT = step(BOOKED, Day(4, False))[0]


def _scalar(opening, days):
    """Rebuild from dated actions. No production gate, history or graph helper.

    The independent ledger counts paid jobs, installed boards, posted slots
    and current applications. No attempt to predict the wording of notices.
    """
    reports, payments, trials = [], [], []
    proposal, reservation, built = None, None, None
    answers, instruction = (), None
    habits = [[int(d) for d in format(row, "03b")] for row in opening.histories]
    adopted = [None, None]
    failures = inspections = 0

    def link(date, source, dest):
        present = (True, date.clerk, date.weaver, date.available >= 4)
        address = bool(opening.contacts[source] & (1 << dest))
        if source == 0 and dest == 3 and date.card:
            address = True
        return (present[source] and present[dest] and address
                and date.contact_grants & (1 << (4 * source + dest)))

    def choice(i):
        if adopted[i] is not None:
            return adopted[i]
        return int(sum(habits[i][-3:]) > 1)

    for today in days:
        reports = reports + [today.day] if today.short else []
        expired = slot = False
        if proposal:
            close = proposal.day
            key = (opening.run, opening.branch, close - 1, close, proposal.revision)
            if proposal.revision != today.revision or today.withdraw == key:
                expired = True
            elif not reservation:
                paths = [p for p in (1, 2, 3) if link(proposal, 0, p)
                         and link(today, 0, p) and (p == 3 or link(today, p, 3))]
                reads = []
                for k in range(6):
                    bit = 2 ** k
                    local = today.meeting and today.readbacks & bit
                    note = today.target in ((), key) and today.letters & bit
                    reads.append(int(bool((local or note) and today.disclosed & bit)))
                risks = (reads[0] * 2 + reads[1], reads[2] + reads[3], reads[4] * 2 + reads[5])
                crew = all(risks[i] > today.outside[i] and today.willing & (1 << i)
                           and today.available & (1 << i) for i in (0, 1, 2))
                if (paths and crew and today.route and today.vote and today.land
                        and opening.funds >= 6):
                    wants = (opening.materials >= 2, today.short, today.walkable)
                    answers = tuple("yes" if w and not today.opposed & (1 << i) else "no"
                                    for i, w in enumerate(wants))
                    if answers.count("yes") > answers.count("no"):
                        reservation = today
                expired = not reservation
            elif today.willing < 7 or not (today.vote and today.land):
                expired = True
            elif (today.available == 7 and today.walkable and today.route
                  and opening.materials >= 2 and today.delivery_for in (key, ())):
                built = today
                payments.extend([2, 2, 2])
                reservation = proposal = None
            elif today.day >= close + 4:
                expired = True
        elif not built and len(reports) >= 2:
            proposal, answers = today, ()
        if expired:
            proposal = reservation = None
            reports = []
        if built:
            sample, instruction = instruction, None
            if (built.revision == today.revision and today.route and today.walkable and today.land
                    and today.available in (3, 7) and today.willing in (3, 7)):
                for i, response in enumerate(today.adopt):
                    if response >= 0:
                        adopted[i] = None if response == 2 else response
                pair = [choice(0), choice(1)]
                leader = opening.seed % 2
                if (today.meeting and today.repair and sample == pair[leader]
                        and adopted[1 - leader] is None):
                    pair[1 - leader] = sample
                    inspections += 1
                trials.append(tuple(pair))
                for i in (0, 1):
                    habits[i].append(pair[1 - i])
                slot = pair[0] == pair[1]
                if not slot:
                    failures += 1
                    if failures == 1 and today.repair and adopted[1 - leader] is None:
                        instruction = choice(leader)
        yield (today.day, proposal.day if proposal else 0, len(reports), answers,
               6 if reservation else 0, built.day if built else 0, opening.funds - sum(payments),
               sum(payments), opening.materials - 2 * bool(built), trials[-1] if trials else (),
               len(trials), failures, inspections, int(slot))


def _projection(s):
    return (s.day, s.motion, s.shortage_streak, s.votes, s.held, s.opened_on,
            s.funds, s.paid, s.materials, s.packing, s.trials, s.mismatches,
            s.samples, s.extra_capacity)


def _graphs():
    return product(*(tuple(row for row in range(16)
                           if not row & (1 << i) and bin(row).count("1") <= 2)
                     for i in range(4)))


def _reaches(graph, present, reference):
    first = workshop.relay(graph, 1, present, reference=reference)
    second = workshop.relay(graph, first, present, reference=reference)
    return bool((first | second) & 8)


class Workers(unittest.TestCase):
    def test_full_crew_is_not_a_quorum(self):
        wins = []
        for reads, willing, available in product(range(64), range(8), range(8)):
            o = Day(3, False, readbacks=reads, willing=willing, available=available)
            actual = step(MOTION, o)
            self.assertEqual(actual, step(MOTION, o, reference=True))
            if actual[0].held:
                self.assertEqual((available, willing), (7, 7))
                wins.append(reads)
        self.assertEqual(len(wins), 6)
        self.assertEqual([sum((row & ~(1 << edge)) not in wins for row in wins)
                          for edge in range(6)], [6, 6, 2, 2, 6, 0])
        # Equal amounts of information. Only the direction changes.
        self.assertIn(31, wins)
        self.assertNotIn(47, wins)
        self.assertFalse(step(MOTION, Day(3, False, outside=(3, 0, 1)))[0].held)
        for proofs, costs in product(range(64), ((0, 0, 0), (1, 2, 3), (14, 14, 14))):
            self.assertEqual(workshop.applications(proofs, costs),
                             workshop.applications(proofs, costs, reference=True))

    def test_separate_notes_disclosure_and_duplicate_paths(self):
        private = Day(3, False, meeting=False, letters=63, target=MOTION.ticket)
        self.assertEqual(step(MOTION, private)[0], BOOKED)
        # A second copy cannot substitute for missing proof.
        self.assertEqual(step(MOTION, replace(private, meeting=True, letters=47, readbacks=47)),
                         step(MOTION, replace(private, disclosed=47)))
        for visible in range(64):
            hidden = replace(private, disclosed=visible)
            absent = replace(private, letters=visible)
            self.assertEqual(step(MOTION, hidden), step(MOTION, absent))
        for stale in ((2, 1, 1, 2, 1), (1, 2, 1, 2, 1), (1, 1, 1, 2, 2), (1, 1, 3, 4, 1)):
            old = replace(private, target=stale, withdraw=stale)
            self.assertFalse(step(MOTION, old)[0].held)
            self.assertEqual(step(MOTION, replace(old, meeting=True))[0], BOOKED)

    def test_contact_survival(self):
        counts = Counter()
        for graph in _graphs():
            cases = []
            for present in (15, 13, 11, 9):
                hit = _reaches(graph, present, False)
                self.assertEqual(hit, _reaches(graph, present, True))
                cases.append(int(hit))
            counts[tuple(cases)] += 1
        self.assertEqual(counts, {(0, 0, 0, 0): 847, (1, 0, 1, 0): 231,
                                  (1, 1, 0, 0): 231, (1, 1, 1, 0): 63, (1, 1, 1, 1): 1029})

    def test_departure_at_each_stage(self):
        self.assertFalse(step(MOTION, Day(3, False, clerk=False))[0].held)
        direct = run_days(Society(7), (SHORT[0], Day(2, True, card=True, clerk=False)))
        self.assertFalse(step(direct, Day(3, False, clerk=False))[0].held)
        self.assertEqual(step(direct, Day(3, False, card=True, clerk=False))[0], BOOKED)
        for bit in (2, 128):  # withdrawn first or second referral
            self.assertFalse(step(MOTION, Day(3, False, contact_grants=65535 ^ bit))[0].held)
        self.assertEqual(step(BOOKED, Day(4, False, clerk=False))[0], BUILT)
        for absent in (1, 2, 4):
            self.assertFalse(step(BOOKED, Day(4, False, available=7 ^ absent))[0].paid)
            next_day, slot = step(BUILT, Day(5, False, available=7 ^ absent))
            self.assertEqual(slot.extra_capacity, int(absent == 4))
            self.assertEqual(next_day.wages, (2, 2, 2))
            self.assertEqual(step(next_day, Day(6, False))[1].extra_capacity, 1)


class Government(unittest.TestCase):
    def test_live_ballot_and_independent_hard_vetoes(self):
        self.assertEqual(BOOKED.votes, ("yes", "no", "yes"))
        self.assertEqual(BOOKED.held, 6)
        for oppose in range(8):
            outcome = step(MOTION, Day(3, True, opposed=oppose))[0]
            self.assertEqual(outcome.votes.count("no"), bin(oppose).count("1"))
            self.assertEqual(bool(outcome.held), bin(oppose).count("1") <= 1)
        for failure in (dict(vote=False), dict(land=False), dict(willing=6)):
            self.assertEqual(step(MOTION, Day(3, True, **failure))[0].held, 0)
            cancelled = step(BOOKED, Day(4, True, **failure))[0]
            self.assertEqual((cancelled.held, cancelled.paid, cancelled.funds), (0, 0, 6))
        self.assertFalse(step(replace(MOTION, funds=5), Day(3, True))[0].held)
        scarce = step(replace(MOTION, materials=1), Day(3, True))[0]
        self.assertEqual(scarce.votes, ("no", "yes", "yes"))
        self.assertEqual(step(scarce, Day(4, False))[0].paid, 0)

    def test_exact_hold_and_late_cargo(self):
        old = replace(BOOKED, funds=12, materials=4)
        for failure in (dict(route=False), dict(walkable=False), dict(available=5),
                        dict(delivery_for=(2, 1, 1, 2, 1))):
            for n in (1, 2, 3):
                rows = [Day(i, False, **failure) for i in range(4, 4 + n)]
                delayed = run_days(old, rows)
                self.assertEqual((delayed.funds, delayed.held, delayed.paid, delayed.materials),
                                 (12, 6 if n < 3 else 0, 0, 4))
                received = run_days(delayed, [Day(i, False) for i in range(4 + n, 10)])
                self.assertEqual((received.paid, received.funds, received.materials),
                                 (6, 6, 2) if n < 3 else (0, 12, 4))

    def test_report_order_retry_withdrawal_and_revision(self):
        self.assertFalse(run_days(Society(1), [Day(i, i != 2) for i in range(1, 4)]).motion)
        for state, day in ((MOTION, Day(3, True, available=0)), (MOTION, Day(3, True, opposed=7)),
                           (BOOKED, Day(4, True, withdraw=BOOKED.ticket)),
                           (BOOKED, Day(4, False)), (BUILT, Day(5, True))):
            after = step(state, day)[0]
            self.assertEqual(step(after, day), (after, Offer(0, ())))
            with self.assertRaises(ValueError):
                step(after, replace(day, short=not day.short))
        for day in (Day(1, True), Day(4, False)):
            with self.assertRaises(ValueError):
                step(MOTION, day)
        withdrawn = step(BOOKED, Day(4, True, revision=2))[0]
        one = step(withdrawn, Day(5, True, revision=2))[0]
        self.assertFalse(one.motion)
        fresh = step(one, Day(6, True, revision=3))[0]
        self.assertEqual(fresh.ticket, (1, 1, 5, 6, 3))
        # Returning to the same prices and people does not revive old acts.
        renewed = step(fresh, Day(7, False, withdraw=BOOKED.ticket, revision=3))[0]
        stale = step(renewed, Day(8, False, delivery_for=BOOKED.ticket, revision=3))[0]
        self.assertEqual((stale.held, stale.paid), (6, 0))
        self.assertEqual(step(stale, Day(9, False, revision=3))[0].paid, 6)
        with self.assertRaises(ValueError):
            step(stale, Day(9, False, revision=1))


class Practice(unittest.TestCase):
    def test_all_histories(self):
        outcomes = {}
        for leader in (0, 1):
            periods, mismatches = Counter(), Counter()
            for h in product(range(8), repeat=2):
                s = replace(BOOKED, seed=leader, histories=h)
                # Find the exact unassisted history orbit, before testing repair.
                orbit = []
                while s.histories not in orbit:
                    orbit.append(s.histories)
                    s = step(s, Day(s.day + 1, False, repair=False))[0]
                period = len(orbit) - orbit.index(s.histories)
                periods[period] += 1
                if h[0] % 2 == h[1] % 2:
                    self.assertEqual(period, 1)
                    self.assertLessEqual(len(orbit) - 1, 5)
                s = replace(BOOKED, seed=leader, histories=h)
                inspected = None
                for i in range(4, 10):
                    before = s
                    s = step(before, Day(i, False))[0]
                    self.assertEqual(s, step(before, Day(i, False), reference=True)[0])
                    if before.sample:
                        self.assertEqual(i, 5)
                        inspected = before.sample[1]
                self.assertIn(s.histories, ((0, 0), (7, 7)))
                if inspected is not None:
                    self.assertEqual(s.histories, (7 * inspected,) * 2)
                self.assertEqual(s.samples, int(s.mismatches > 0))
                mismatches[s.mismatches] += 1
                outcomes[h, leader] = s.histories
            self.assertEqual(periods, {1: 52, 4: 10, 2: 2})
            self.assertEqual(mismatches, {0: 32, 1: 28, 2: 4})
        self.assertEqual(sum(outcomes[h, 0] != outcomes[h, 1] for h in product(range(8), repeat=2)), 16)
        self.assertEqual((outcomes[(0, 7), 0], outcomes[(0, 7), 1]), ((0, 0), (7, 7)))

    def test_sample_must_match_next_appointment(self):
        # A copy of yesterday's fitting is an insufficient substitute. Count
        # the failure cases with both parties willing and always present.
        bad = []
        for h in product(range(8), repeat=2):
            history, old_sample, tried = h, (), False
            for _ in range(10):
                pair, history, used = customs.fit(history, sample=old_sample)
                old_sample = ()
                if pair[0] != pair[1] and not tried:
                    old_sample, tried = (0, pair[0]), True
            if history not in ((0, 0), (7, 7)):
                bad.append(h)
        self.assertEqual(len(bad), 4)
        self.assertIn((1, 6), bad)
        s = step(replace(BOOKED, histories=(0, 7)), Day(4, False))[0]
        self.assertEqual(s.sample, (1, 1))
        for barrier in (dict(meeting=False), dict(repair=False), dict(route=False),
                        dict(available=6), dict(adopt=(-1, 0)), dict(adopt=(0, -1))):
            late = step(s, Day(5, False, **barrier))[0]
            self.assertEqual((late.sample, late.samples), ((), 0))
            late = run_days(late, [Day(i, False) for i in range(6, 13)])
            self.assertEqual((late.samples, late.paid), (0, 6))

    def test_explicit_custom_and_departure(self):
        fixed = step(BOOKED, Day(4, False, adopt=(1, 0)))[0]
        after = run_days(fixed, (Day(5, False, available=3), Day(6, False, available=7)))
        self.assertEqual((after.decisions, after.packing, after.extra_capacity), ((1, 0), (1, 0), 0))
        # A worker can change her mind. Disappearance alone cannot do it.
        changed = step(after, Day(7, False, adopt=(2, -1)))[0]
        self.assertEqual((changed.packing, changed.extra_capacity), ((0, 0), 1))


class Succession(unittest.TestCase):
    def test_dated_opportunity_cost(self):
        for role, lesson, pattern, absent, accepts in product((1, 2), (True, False), (0, 1),
                                                             (0, 1, 2), (True, False)):
            options = dict(role=role, teach=lesson, demonstration=pattern,
                           absent=absent, cover=accepts)
            result = succession(**options)
            self.assertEqual(result, succession(reference=True, **options))
            # Each slot is posted on the preceding day. No recovery before
            # day 8 and the agreement cannot use a day 10 posting.
            expected = [6] if lesson else [6, 7]
            if not absent or (lesson and accepts and role == absent and pattern == 0):
                expected.extend((8, 9))
            self.assertEqual(result["slots"], expected)
            self.assertEqual(result["total"], len(expected))
            self.assertEqual(result["days"][5]["lessons"], int(lesson))
            self.assertEqual(bool(result["days"][5]["qualifications"]), lesson and not pattern)
            self.assertTrue(all(row["paid"] == 6 for row in result["days"][4:]))

    def test_lesson_boundaries(self):
        lesson = Day(5, False, teach=1, study=1, demonstration=0)
        for change in (dict(teach=0), dict(study=0), dict(study=2), dict(demonstration=-1),
                       dict(meeting=False), dict(clearance=False)):
            rejected = step(BUILT, replace(lesson, **change))[0]
            self.assertEqual((rejected.lessons, rejected.extra_capacity), (0, 1))
        attempt = step(BUILT, replace(lesson, demonstration=1))[0]
        self.assertEqual((attempt.lessons, attempt.extra_capacity, attempt.learned), (1, 0, (-1, -1)))
        retried = step(attempt, replace(lesson, day=6))[0]
        self.assertEqual((retried.lessons, retried.trained_on), (2, (6, 0)))
        no_repeat = step(retried, replace(lesson, day=7))[0]
        self.assertEqual((no_repeat.lessons, no_repeat.extra_capacity), (2, 1))
        self.assertEqual(step(BOOKED, replace(lesson, day=4))[0].lessons, 0)
        mismatched = step(replace(BOOKED, histories=(0, 7)), Day(4, False))[0]
        self.assertEqual(step(mismatched, lesson)[0].lessons, 0)
        qualified = step(BUILT, replace(lesson, adopt=(1, 1), demonstration=1))[0]
        self.assertEqual(qualified.learned, (1, -1))
        self.assertEqual(qualified.summary()["qualifications"],
                         [dict(role="packer", day=5, pattern="cross")])

    def test_no_inherited_authority_or_private_memory(self):
        skilled = step(BUILT, Day(5, False, teach=1, study=1, demonstration=0))[0]
        shift = Day(6, False, vacancy=1, cover=1, available=6, willing=6)
        for change in (dict(vacancy=0), dict(vacancy=2), dict(cover=0), dict(clearance=False),
                       dict(available=4), dict(available=5, vacancy=2, cover=2), dict(meeting=False)):
            self.assertFalse(step(skilled, replace(shift, **change))[1].extra_capacity)
        working = step(skilled, shift)[0]
        self.assertEqual(working.summary()["crew"], ["Nell", "Bram"])
        # Vary Lise's own private history and preference. Nell knows only
        # the demonstrated role. A new decision for absent Lise has no effect.
        other = replace(skilled, histories=(7, 0), decisions=(1, -1))
        absent = step(other, replace(shift, adopt=(0, -1)))[0]
        self.assertEqual(absent.summary(), working.summary())
        self.assertEqual((absent.histories[0], absent.decisions[0]), (7, 1))
        self.assertEqual(step(absent, Day(7, False))[0].packing, (1, 0))
        # An old shift is not a standing permission.
        self.assertFalse(step(working, Day(7, False, available=6))[1].extra_capacity)
        # Bram can change his fitting. Nell cannot improvise a certificate.
        changed = step(skilled, replace(shift, adopt=(-1, 1)))[0]
        self.assertEqual((changed.packing, changed.extra_capacity, changed.sample), ((0, 1), 0, ()))
        both = step(skilled, Day(6, False, teach=2, study=2, demonstration=0))[0]
        self.assertEqual(both.learned, (0, 0))
        self.assertFalse(step(both, replace(shift, day=7, available=4))[1].extra_capacity)

    def test_relief_oracle(self):
        for h, k, a, b, role, pattern in product(range(8), range(8), (-1, 0, 1),
                                                  (-1, 0, 1), (1, 2), (0, 1)):
            pair, next_state = customs.relief((h, k), (a, b), role, pattern)
            self.assertEqual((pair, next_state),
                             customs.relief((h, k), (a, b), role, pattern, reference=True))
            self.assertEqual(pair[role - 1], pattern)
            self.assertEqual(next_state[role - 1], (h, k)[role - 1])


class Replay(unittest.TestCase):
    def test_independent_ledger(self):
        rng = Random(671)
        built = 0
        for n in range(192):
            initial = Society(n, 5 if n % 12 == 0 else 6, 1 if n % 11 == 0 else 2,
                              (rng.randrange(8), rng.randrange(8)))
            trace = []
            rev = 1
            for i in range(1, 21):
                rev += rng.randrange(50) == 0
                trace.append(Day(i, rng.randrange(5) <= 2, revision=rev,
                                 card=rng.randrange(3) == 0, clerk=rng.randrange(8) != 0,
                                 route=rng.randrange(7) != 0, meeting=rng.randrange(10) != 0,
                                 readbacks=rng.choice((63, 63, rng.randrange(64))),
                                 willing=rng.choice((7, 7, 7, rng.randrange(8))),
                                 available=rng.choice((7, 7, 7, rng.randrange(8))),
                                 opposed=rng.choice((0, 0, rng.randrange(8))),
                                 walkable=rng.randrange(8) != 0, land=rng.randrange(11) != 0,
                                 repair=rng.randrange(5) != 0, vote=rng.randrange(8) != 0,
                                 adopt=(rng.choice((-1, -1, -1, 0, 1, 2)), -1)))
            state = initial
            for day, expected in zip(trace, _scalar(initial, trace)):
                new, post = step(state, day)
                self.assertEqual((new, post), step(state, day, reference=True))
                self.assertEqual(_projection(new), expected, (n, day))
                self.assertEqual(new.funds + new.paid, initial.funds)
                self.assertEqual(post.extra_capacity, new.extra_capacity)
                state = new
            built += bool(state.opened_on)
        self.assertGreater(built, 32)
        self.assertLess(built, 160)

    def test_every_cut_and_public_board(self):
        seed = Society(7, histories=(0, 7))
        rows = tuple(Day(n, n in (2, 3)) for n in range(1, 11))
        s = seed
        for i, row in enumerate(rows):
            self.assertEqual(s, run_days(seed, rows[:i], reference=True))
            # Restore private tuples and compare the first owner action.
            frozen = json.dumps(asdict(s), sort_keys=True)
            restored = Society(**{k: tuple(v) if isinstance(v, list) else v
                                  for k, v in json.loads(frozen).items()})
            self.assertEqual(step(restored, row), step(s, row, reference=True))
            s = step(s, row)[0]
            visible = s.summary()
            for hidden in ("seed", "contacts", "decisions", "recipients", "histories", "sample"):
                self.assertNotIn(hidden, visible)
            visible["events"].append("not a real event")
            self.assertNotEqual(s.summary(), visible)
        self.assertEqual((s.samples, s.extra_capacity), (1, 1))

    def test_strict_inputs_and_impossible_cuts(self):
        for kwargs in (dict(repair=1), dict(readbacks=True), dict(willing=8), dict(available=-1),
                       dict(outside=(0, 1, 15)), dict(adopt=[0, 1]), dict(revision=0),
                       dict(withdraw=(7, 1, 1, 3, 1)), dict(target=(True, 1, 1, 2, 1)),
                       dict(delivery_for=(1, 2, 3)), dict(cover=4), dict(demonstration=True)):
            with self.assertRaises(ValueError):
                Day(4, False, **kwargs)
        for kwargs in (dict(seed=-1), dict(histories=(0, 8)), dict(contacts=(1, 8, 8, 0)),
                       dict(contacts=(14, 8, 8, 0)), dict(held=6), dict(extra_capacity=1),
                       dict(wages=(2, 2, 2)), dict(events=[]), dict(samples=1), dict(run=2**64),
                       dict(branch=0), dict(branch=2**32), dict(run=True)):
            with self.assertRaises(ValueError):
                replace(Society(0), **kwargs)
        with self.assertRaises(ValueError):
            replace(BOOKED, votes=("yes", "no", "no"))
        with self.assertRaises(ValueError):
            replace(BUILT, packing=(0, 1))
        with self.assertRaises(ValueError):
            workshop.relay(workshop.CONTACTS, -1, -1)
        last = 2**32 - 1
        first = replace(Society(0), day=last - 5, last_short=True, shortage_streak=1)
        with self.assertRaisesRegex(ValueError, "calendar"):
            step(first, Day(last - 4, True))
        with self.assertRaisesRegex(ValueError, "freight date"):
            step(replace(BUILT, day=last - 1, last_trial=last - 1), Day(last, False))

    def test_bounded_state(self):
        state = BUILT
        for day in range(5, 10005):
            state = step(state, Day(day, True, adopt=(0, 1)))[0]
        self.assertEqual((state.day, state.mismatches, state.paid), (10004, 10000, 6))
        self.assertLess(len(json.dumps(asdict(state))), 1024)


def benchmark():
    """Matched logical work. Corpus creation, I/O and timings are separate."""
    graphs = tuple(_graphs())
    history = tuple(product(range(8), repeat=2))
    dates = tuple(Day(i, i in (2, 3)) for i in range(1, 11))
    initial = Society(7, histories=(0, 7))
    cases = (
        ("visibility-64", lambda ref: tuple(workshop.applications(k, reference=ref)
                                           for k in range(64)), 128),
        ("referrals-2401", lambda ref: tuple(_reaches(g, 15, ref) for g in graphs), 2),
        ("customs-64", lambda ref: tuple(customs.fit(h, reference=ref) for h in history), 32),
        ("society-10-dates", lambda ref: run_days(initial, dates, reference=ref), 24),
    )
    for name, action, repetitions in cases:
        if action(True) != action(False):
            raise AssertionError(name)
        times = {True: [], False: []}
        for i in range(9):
            for mode in ((True, False) if i % 2 == 0 else (False, True)):
                start = process_time_ns()
                for _ in range(repetitions):
                    action(mode)
                times[mode].append((process_time_ns() - start) / repetitions / 1000)
        print(f"{name} scalar_us={median(times[True]):.2f} packed_us={median(times[False]):.2f}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        unittest.main()
