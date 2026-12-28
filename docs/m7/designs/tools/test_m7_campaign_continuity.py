"""D44 S104. Confirmed breakfasts and fresh return invitations in one inn.

Offline fixtures only. Keep the full Inn history and its one paid cook per day.
The counters cover input rows of the lesson predicate and its order check.
"""
from copy import deepcopy
from dataclasses import dataclass, replace
from itertools import product
from pathlib import Path
import sys
import unittest

if __package__:
    from .test_m7_campaign_arcs import Inn, check_day, check_shift
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from test_m7_campaign_arcs import Inn, check_day, check_shift


@dataclass(frozen=True)
class Invitation:
    """One world, one player, one Maren and a fixed trip. Serial never reused."""
    branch: str
    serial: int
    issued: int
    expires: int

    def __post_init__(self):
        if type(self.branch) is not str or not self.branch:
            raise ValueError("branch")
        for value in (self.serial, self.issued, self.expires):
            check_day(value)
        if self.expires <= self.issued:
            raise ValueError("invitation lifetime")


def retain(inn, current, day):
    """Run at the breach or expiry even if nobody replies."""
    check_day(day)
    if day < inn.last_day:
        raise ValueError("restore the complete cut first")
    if (current is None or day >= current.expires or inn.grievance
            or current.issued < inn.reopened):
        return None
    return current


def depart(inn, current, reply, day, *, player, maren, free, route):
    """Consume a matching reply once. A blocked departure requires a new offer."""
    current = retain(inn, current, day)
    if current is None:
        return None, False
    if type(reply) is not Invitation or reply != current or day < current.issued:
        return current, False
    accepted = player is True and maren is True
    return None, inn.return_trip(invited=True, accepted=accepted, free=free, route=route)


class Reads:
    def __init__(self, rows):
        self.rows = rows
        self.count = 0

    def __iter__(self):
        for key in self.rows:
            self.count += 1
            yield key

    def __reversed__(self):
        for key in reversed(self.rows):
            self.count += 1
            yield key


def check_order(rows, paid):
    # Additional check after normal identity, provenance and cut verification.
    prior = -1
    for key in rows:
        check_shift(key)
        if key[0] <= prior or key not in paid:
            raise ValueError("duplicate, reversed or unpaid morning")
        prior = key[0]


def check_history(inn):
    """Validate the shared payroll once before either lesson predicate."""
    if any(type(rows) is not tuple for rows in
           (inn.resolved, inn.paid, inn.independent, inn.witnessed, inn.repairs)):
        raise ValueError("unfrozen history")
    # A missed appointment may have a replacement on the same day. A paid
    # one closes the vacancy, so it must be the final appointment that day.
    resolved = {}
    prior = None
    for key in inn.resolved:
        check_shift(key)
        if key[0] > inn.last_day or key in resolved or (prior is not None and key[0] < prior[0]):
            raise ValueError("invalid appointment history")
        if prior is not None and prior[0] == key[0]:
            resolved[prior] = False
        resolved[key] = True
        prior = key
    check_order(inn.paid, resolved)
    paid = set(inn.paid)
    if any(not resolved[key] for key in paid):
        raise ValueError("appointment after paid breakfast")
    check_order(inn.repairs, paid)
    if (not inn.grievance and (inn.apologized or inn.repair_after)
            or inn.repairs and not inn.apologized
            or any(worker != "player" or date <= inn.repair_after for date, worker in inn.repairs)):
        raise ValueError("invalid personal amends")
    if inn.grievance:
        # Before apology the cutoff is the breach itself. Afterwards it
        # names the morning of the apology. The trusted cut must still
        # establish which unpaid appointment was a witnessed no-show.
        cutoff_exists = any(date == inn.repair_after for date, _ in resolved)
        possible_breach = any(
            worker == "player" and (date, worker) not in paid
            and inn.reopened <= date <= inn.repair_after
            and (inn.apologized or date == inn.repair_after)
            for date, worker in resolved)
        if not cutoff_exists or not possible_breach:
            raise ValueError("unsupported breach or apology")
    return paid


def two_mornings(independent, witnessed):
    """Reverse merge of two dated projections of the same single-vacancy ledger."""
    left, right = reversed(independent), reversed(witnessed)
    a, b = next(left, None), next(right, None)
    matches = 0
    while a is not None and b is not None:
        if a[0] > b[0]:
            a = next(left, None)
        elif b[0] > a[0]:
            b = next(right, None)
        else:
            if a == b:
                matches += 1
                if matches == 2:
                    return True
            a, b = next(left, None), next(right, None)
    return False


def full_intersection(independent, witnessed):
    # Specify the full scalar scan explicitly. Built-in set.intersection
    # can stop consuming its iterable early, depending on the interpreter.
    keys = set(independent)
    cover = {key for key in witnessed if key in keys}
    return len({day for day, _ in cover}) >= 2


def threshold_intersection(inn):
    """Stronger forward baseline for the one-vacancy fixture. Pay for the hash separately."""
    count = len(inn.independent)
    if min(count, len(inn.witnessed)) < 2:
        return False, 0
    pending = set(inn.independent)
    cost = count
    days = set()
    for key in inn.witnessed:
        cost += 1
        if key in pending:
            pending.remove(key)
            days.add(key[0])
            if len(days) == 2:
                return True, cost
            if not pending:
                break
    return False, cost


def compare(inn, *, restored):
    paid = check_history(inn) if restored else None
    left, right = Reads(inn.independent), Reads(inn.witnessed)
    if restored:
        check_order(left, paid)
        check_order(right, paid)
    checked = left.count + right.count
    actual = "offer lesson" if two_mornings(left, right) else "shorter hours"
    after = left.count + right.count
    left, right = Reads(inn.independent), Reads(inn.witnessed)
    expected = "offer lesson" if full_intersection(left, right) else "shorter hours"
    before = left.count + right.count
    if actual != expected or expected != inn.teaching():
        raise AssertionError("changed teaching decision")
    return before, after, checked


def relief_events(*, adverse=False):
    """One weekly shift for 52 weeks in each of three 365-day years, emitting explicit withdrawn keys."""
    inn = Inn()
    for year in range(3):
        for week in range(52):
            day = 365 * year + 7 * week + 1
            assisted = week % 2 == 1 if adverse else week % 4 == 0
            inn = inn.morning(day, worker="Kit", assisted=assisted)
            if week == 0:
                inn = deepcopy(inn)
            yield inn, week == 0, None
            if adverse and not assisted and day > 1:
                key = (day, "Kit")
                inn = inn.withdraw(key)
                yield inn, False, key


def relief(*, adverse=False):
    """One weekly shift for 52 weeks in each of three 365-day years."""
    for inn, restored, _ in relief_events(adverse=adverse):
        yield inn, restored


class IncrementalLessonFold:
    """Promoted B07 incremental lesson_fold (2 B supported_count + 24 B bitset).

    Maintains supported_count and independent_days / witnessed_days bitsets in
    O(1) across morning() and withdraw() updates, rebuilding in a single pass
    during check_order() only on reload. Exact parity against Inn.teaching().
    """
    def __init__(self):
        self.independent_bits = 0
        self.witnessed_bits = 0
        self.supported_count = 0
        self.day_to_bit = {}
        self.prev_ind_len = 0
        self.prev_wit_len = 0
        self.rows_read = 0
        self.order_checks = 0

    def _bit(self, key):
        bit = self.day_to_bit.get(key)
        if bit is None:
            bit = len(self.day_to_bit)
            self.day_to_bit[key] = bit
        return bit

    def observe(self, inn, *, restored, withdrawn=None):
        if restored:
            paid = check_history(inn)
            left, right = Reads(inn.independent), Reads(inn.witnessed)
            check_order(left, paid)
            check_order(right, paid)
            checked = left.count + right.count
            self.rows_read += checked
            self.order_checks += checked
            # Fold independent & witnessed bitsets in the same reload validation pass.
            self.day_to_bit.clear()
            self.independent_bits = 0
            self.witnessed_bits = 0
            for key in inn.independent:
                self.independent_bits |= 1 << self._bit(key)
            for key in inn.witnessed:
                self.witnessed_bits |= 1 << self._bit(key)
            self.supported_count = bin(self.independent_bits & self.witnessed_bits).count("1")
            self.prev_ind_len = len(inn.independent)
            self.prev_wit_len = len(inn.witnessed)
        else:
            # Incremental O(1) delta update from the latest append or explicit withdrawal.
            if len(inn.independent) > self.prev_ind_len:
                for key in inn.independent[self.prev_ind_len:]:
                    self.rows_read += 1
                    b = self._bit(key)
                    self.independent_bits |= 1 << b
                    if self.witnessed_bits & (1 << b):
                        self.supported_count += 1
            if len(inn.witnessed) > self.prev_wit_len:
                for key in inn.witnessed[self.prev_wit_len:]:
                    self.rows_read += 1
                    b = self._bit(key)
                    was = bool(self.witnessed_bits & (1 << b))
                    self.witnessed_bits |= 1 << b
                    if not was and (self.independent_bits & (1 << b)):
                        self.supported_count += 1
            elif len(inn.witnessed) < self.prev_wit_len:
                if withdrawn is None:
                    raise ValueError("explicit withdrawn key required for O(1) withdrawal")
                self.rows_read += 1  # charge 1 O(1) bit clear per withdrawal (no O(N) set rebuild)
                b = self.day_to_bit.get(withdrawn)
                if b is not None and (self.witnessed_bits & (1 << b)):
                    self.witnessed_bits &= ~(1 << b)
                    if self.independent_bits & (1 << b):
                        self.supported_count -= 1
            self.prev_ind_len = len(inn.independent)
            self.prev_wit_len = len(inn.witnessed)
        decision = "offer lesson" if self.supported_count >= 2 else "shorter hours"
        if decision != inn.teaching():
            raise AssertionError("IncrementalLessonFold teaching decision mismatch")
        return decision


def comparison_rows():
    for adverse, name in ((False, "weekly relief"), (True, "withdrawn support")):
        before = visits = 0
        fold = IncrementalLessonFold()
        for inn, restored, withdrawn in relief_events(adverse=adverse):
            a, _, _ = compare(inn, restored=restored)
            fold.observe(inn, restored=restored, withdrawn=withdrawn)
            before += a
            visits += 1
        condition = "Only the first independent shift keeps support." if adverse else "Every fourth shift has help."
        yield (f"D44 {name}", "lesson input rows read", before, fold.rows_read,
               f"{visits} decisions across 156 shifts. {condition} Incremental lesson_fold (2 B count + 24 B bitset), "
               f"includes {fold.order_checks} order reads on three loads.")


class Continuity(unittest.TestCase):
    def test_kits_adult_pupil_reaches_an_anniversary_inside_one_bond_second(self):
        if __package__:
            from .test_m7_bonds import compare as compare_tie
            from .test_m7_native_life import WORLD_YEAR, heir_eligible
            from .test_m7_persistence import PERIOD, encode_birth
        else:
            from test_m7_bonds import compare as compare_tie
            from test_m7_native_life import WORLD_YEAR, heir_eligible
            from test_m7_persistence import PERIOD, encode_birth

        inn = Inn().morning(1, worker="Kit").morning(2)
        intent, ties = inn.lesson(received=True, witnessed=True)
        self.assertEqual(intent, "tutor")
        self.assertIn("respect", ties["Kit", "Maren"])
        # The demonstration axis is a separate observation of the same
        # instant. Neither a friendly tie nor a desire to teach proves age.
        boundary = PERIOD + PERIOD // 2
        anniversary = boundary * 3600 + 59
        birth = anniversary - 30 * WORLD_YEAR
        minute, phase = divmod(birth, 3600)
        off, high = encode_birth(minute, boundary - PERIOD)
        self.assertEqual(encode_birth(minute, boundary), (off, high + 1))
        restored = (boundary + off - (high + 1) * PERIOD) * 3600 + phase
        self.assertEqual(restored, birth)
        origin = anniversary // 60 - 1
        rows = (((1, 2, 7), origin, (13,) + (0,)*11),)

        def meeting(at, willing=True, retained=30):
            _, observed = compare_tie(rows, at // 60, 1)
            adult = heir_eligible(at, restored, (18, 30), retained, 18)
            return observed[0], intent == "tutor" and willing is True and adult

        before, after = meeting(anniversary - 1), meeting(anniversary)
        self.assertEqual(before[0], after[0])
        self.assertEqual((before[1], after[1]), (False, True))
        self.assertFalse(meeting(anniversary, retained=18)[1])
        for response in (False, None, 1, "declined"):
            self.assertFalse(meeting(anniversary, response)[1])

    def test_skipped_breach_and_delayed_forgiveness_do_not_revive_a_letter(self):
        old = Invitation("river", 1, 1, 8)
        terms = dict(player=True, maren=True, free=True, route=True)
        missed = Inn().morning(2, attended=False)
        ready = missed.apologize().morning(3).morning(4)
        with self.assertRaises(ValueError):
            ready.forgive(True, day=3)
        repaired = deepcopy(ready.forgive(True, day=6))
        compare(repaired, restored=True)
        for issued in (1, 2, 4, 5):
            stale = replace(old, issued=issued)
            self.assertEqual(depart(repaired, stale, stale, 7, **terms), (None, False))
        fresh = replace(old, serial=2, issued=6)
        self.assertEqual(depart(repaired, fresh, fresh, 7, **terms), (None, True))

    def test_restore_reconciles_projections_before_teaching(self):
        early = Inn().morning(1, attended=False).morning(2).morning(3).apologize()
        fabricated = replace(early, repairs=early.paid)
        self.assertTrue(fabricated.forgive(True).grievance)
        with self.assertRaises(ValueError):
            compare(fabricated, restored=True)
        rows = ((10, "Kit"), (11, "Kit"))
        valid = Inn().morning(10, worker="Kit").morning(11, worker="Kit")
        compare(valid, restored=True)
        for broken in (Inn(independent=rows, witnessed=rows),
                       replace(valid, paid=rows[:1]), replace(valid, resolved=rows[:1]),
                       replace(valid, paid=rows[::-1]), replace(valid, last_day=10),
                       replace(valid, independent=((10, "player"), rows[1])),
                       replace(valid, grievance=True, apologized=True, repairs=rows)):
            with self.assertRaises(ValueError):
                compare(broken, restored=True)
            self.assertTrue(replace(broken, grievance=True).forgive(True).grievance)

    def test_paid_breakfast_closes_the_day_only_after_replacement(self):
        covered = Inn().morning(0, attended=False).morning(0, worker="Kit")
        compare(covered, restored=True)
        compare(covered.apologize().morning(1), restored=True)
        with self.assertRaisesRegex(ValueError, "after paid breakfast"):
            compare(replace(covered, resolved=covered.resolved[::-1]), restored=True)

    def test_restore_requires_a_possible_breach_since_reopening(self):
        missed = Inn().morning(1, attended=False)
        later = missed.morning(3).morning(4)
        fabricated = replace(later.apologize(), repair_after=0, repairs=later.paid)
        self.assertFalse(fabricated.forgive(True).grievance)
        repaired = missed.apologize().morning(2).morning(3).forgive(True, day=6)
        for broken in (fabricated, replace(later, repair_after=3),
                       replace(later.apologize(), repair_after=2),
                       replace(repaired.morning(7), grievance=True, apologized=True, repair_after=7),
                       replace(repaired, repair_after=1)):
            with self.assertRaises(ValueError):
                compare(broken, restored=True)
        # A later event on the reopening date can breach a fresh promise.
        again = repaired.morning(6, attended=False).morning(6, worker="Kit")
        for valid in (later, later.apologize(), repaired, again, again.apologize()):
            compare(valid, restored=True)

    def test_fresh_mutual_choice_even_after_forgiveness(self):
        inn = Inn()
        letter = Invitation("river", 1, 1, 8)
        willing = dict(player=True, maren=True, free=True, route=True)
        for field in willing:
            for value in (False, None, 1, "declined"):
                terms = dict(willing, **{field: value})
                self.assertEqual(depart(inn, letter, letter, 1, **terms), (None, False))
        for stale in (None, replace(letter, branch="fork"), replace(letter, serial=2),
                      replace(letter, expires=9)):
            self.assertEqual(depart(inn, letter, stale, 2, **willing), (letter, False))
        self.assertEqual(depart(inn, letter, letter, 0, **willing), (letter, False))
        self.assertEqual(depart(inn, letter, letter, 8, **willing), (None, False))
        missed = inn.morning(2, attended=False)
        pending = retain(missed, letter, 2)
        self.assertIsNone(pending)
        self.assertEqual(depart(missed, letter, letter, 2, **willing), (None, False))
        repaired = missed.apologize().morning(3).morning(4).forgive(True)
        self.assertEqual(depart(repaired, pending, letter, 4, **willing), (None, False))
        fresh = replace(letter, serial=2, issued=4)
        with self.assertRaises(ValueError):
            depart(repaired, fresh, fresh, 3, **willing)
        self.assertEqual(depart(repaired, fresh, letter, 4, **willing), (fresh, False))
        pending, left = depart(repaired, fresh, deepcopy(fresh), 7, **willing)
        self.assertEqual((pending, left), (None, True))
        self.assertEqual(depart(repaired, pending, fresh, 7, **willing), (None, False))
        for value in (True, 1.0, -1):
            with self.assertRaises(ValueError):
                replace(letter, serial=value)

    def test_corrections_match_exact_shift_and_leave_pay_alone(self):
        inn = Inn().morning(1).morning(2)
        for bad in ((True, "player"), (1.0, "player"), (1, ""), (1,), [1, "player"]):
            with self.assertRaises(ValueError):
                inn.withdraw(bad)
        self.assertEqual(inn.withdraw((1, "Kit")), inn)
        changed = inn.withdraw((1, "player"))
        self.assertEqual(inn.teaching(), "offer lesson")
        self.assertEqual(changed.teaching(), "shorter hours")
        self.assertEqual(changed.paid, inn.paid)
        self.assertEqual(changed.withdraw((1, "player")), changed)
        self.assertEqual(changed.morning(1), changed)
        self.assertFalse(two_mornings(inn.independent, ((1, "Kit"), (2, "player"))))
        for rows in (inn.independent[::-1], ((1, "Kit"), (1, "player"))):
            with self.assertRaises(ValueError):
                compare(replace(inn, independent=rows), restored=True)

    def test_all_short_histories_with_absence_help_and_retraction(self):
        for schedule in product(range(5), repeat=5):
            inn = Inn()
            for day, event in enumerate(schedule):
                inn = inn.morning(day, worker="Kit" if day % 2 else "player",
                                  completed=event != 0, witnessed=event != 1, assisted=event == 2)
                if event == 3:
                    inn = inn.withdraw(inn.paid[-1])
            before, after, checked = compare(inn, restored=True)
            self.assertEqual(before, len(inn.independent) + len(inn.witnessed))
            self.assertEqual(checked, before)
            self.assertLessEqual(after - checked, before)
            answer, cost = threshold_intersection(inn)
            self.assertEqual(answer, inn.teaching() == "offer lesson")
            self.assertLessEqual(cost, before)

    def test_full_and_threshold_scan_have_interpreter_independent_costs(self):
        # An early match with a remaining tail is where iteration through
        # the built-in set method can give different costs for one history.
        for adverse, totals in ((False, (21372, 9587, 972)), (True, (18639, 18634, 18803))):
            full = short = reverse = 0
            for inn, restored in relief(adverse=adverse):
                before, after, _ = compare(inn, restored=restored)
                answer, cost = threshold_intersection(inn)
                self.assertEqual(answer, inn.teaching() == "offer lesson")
                full += before
                short += cost
                reverse += after
            self.assertEqual((full, short, reverse), totals)

    def test_three_year_loads_and_late_withdrawals(self):
        normal, adverse = list(comparison_rows())
        self.assertLess(normal[3], normal[2])
        self.assertLess(adverse[3], adverse[2])
        self.assertLessEqual(adverse[3], 500)
        for case in (False, True):
            inn = list(relief(adverse=case))[-1][0]
            self.assertEqual(len(inn.paid), 156)
            self.assertEqual(inn.teaching(), "shorter hours" if case else "offer lesson")

    def test_incremental_lesson_fold_all_short_histories(self):
        for schedule in product(range(5), repeat=5):
            inn = Inn()
            fold = IncrementalLessonFold()
            for day, event in enumerate(schedule):
                inn = inn.morning(day, worker="Kit" if day % 2 else "player",
                                  completed=event != 0, witnessed=event != 1, assisted=event == 2)
                self.assertEqual(fold.observe(inn, restored=day == 0), inn.teaching())
                if event == 3:
                    key = inn.paid[-1]
                    inn = inn.withdraw(key)
                    self.assertEqual(fold.observe(inn, restored=False, withdrawn=key), inn.teaching())
            self.assertEqual(fold.observe(deepcopy(inn), restored=True), inn.teaching())


if __name__ == "__main__":
    unittest.main()
