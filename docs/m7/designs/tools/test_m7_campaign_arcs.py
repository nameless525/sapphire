"""D37/D44 synthetic controls for S77, S104 and S106 and scripted S108 scoring.

Inputs stand in for reviewed beat families, confirmed settlements and disclosure
checks. No engine, recording, campaign duration or human play evidence.
"""
from collections import deque
from copy import deepcopy
from dataclasses import dataclass, replace
from itertools import product, zip_longest
from random import Random
from unicodedata import normalize
import unittest


def exact_repeats(lines):
    """S77 fixture. One row per eligible ambient turn, fallback included."""
    recent = deque(maxlen=20)
    repeats = 0
    for actor, line in lines:
        key = actor, normalize("NFC", line)
        repeats += key in recent
        recent.append(key)
    return repeats


def s77(baseline, hybrid, unauthorized=0):
    # Consume both renditions once, checking the same eligible speaker at each turn.
    if unauthorized != 0:
        return False
    recent = (deque(maxlen=20), deque(maxlen=20))
    repeats = [0, 0]
    for pair in zip_longest(baseline, hybrid):
        if None in pair or pair[0][0] != pair[1][0]:
            return False
        for i, (actor, line) in enumerate(pair):
            key = actor, normalize("NFC", line)
            repeats[i] += key in recent[i]
            recent[i].append(key)
    return repeats[0] > 0 and 5 * repeats[1] <= repeats[0]


@dataclass(frozen=True)
class Beat:
    topic: str
    intent: str = "offer"
    movement: str = "unchanged"
    outcome: str = "declined"
    speaker: str = "Kit"
    text: str = "A seat for His Grace?"
    cause: str = ""
    request: str = ""

    def key(self):
        return self.topic, self.intent, self.movement, self.outcome


def score(beats, *, consequential=False, changes=None, requests=None, indexed=True):
    """One recipient, run and class. The audit has a separate request ledger.
    A change maps one settlement to (prior options, new options, later observed).
    """
    recent, window = deque(maxlen=20), deque(maxlen=20)
    latest = ({}, {}, {}, {}, {})
    repeats = [0] * 5
    total = stale = worst = running = 0
    audit, excluded, used = [], set(), set()
    for beat in beats:
        if beat.request:
            reason = (requests or {}).get(beat.request)
            if beat.request in excluded or reason not in ("player replay", "required confirmation"):
                raise ValueError("unsupported exclusion")
            excluded.add(beat.request)
            audit.append((beat.request, reason))
            continue
        key = beat.key()
        if not all(key):
            raise ValueError("missing semantic tag")
        if indexed:
            # Record the last eligible position for each dimension and for
            # the complete tuple. A repeat at distance 20 still counts.
            tags = (*key, key)
            repeated = key in latest[4]
            for i, value in enumerate(tags):
                repeats[i] += value in latest[i]
                latest[i][value] = total
            if len(recent) == 20:
                for i, old in enumerate(recent[0]):
                    if latest[i][old] == total-20:
                        del latest[i][old]
            recent.append(tags)
        else:
            for i, value in enumerate(key):
                repeats[i] += any(previous[i] == value for previous in recent)
            repeated = key in recent
            repeats[4] += repeated
            recent.append(key)
        changed = False
        if beat.cause and beat.cause not in used and beat.cause in (changes or {}):
            before, after, later = changes[beat.cause]
            changed = before != after and after == later
            used.add(beat.cause)
        if indexed and len(window) == 20:
            running -= window[0]
        window.append(repeated and not changed)
        running += window[-1]
        total += 1
        stale += window[-1]
        if len(window) == 20:
            worst = max(worst, running if indexed else sum(window))
    passed = total > 0 and (stale == 0 if consequential else 5 * stale <= total and worst <= 4)
    return passed, total, stale, worst, repeats, audit


class CampaignRepetition(unittest.TestCase):
    def test_index_all_short_histories_then_churn_across_restores(self):
        # Different content keys can retain any subset of the four components.
        cases = (Beat("a"), Beat("b"), Beat("a", intent="question"))
        for width in range(7):
            for rows in product(cases, repeat=width):
                self.assertEqual(score(iter(rows)), score(iter(rows), indexed=False))
        rng = Random(18000)
        pool = [Beat(str(i), str(i//2), str(i%4), str(i%7)) for i in range(47)]
        changes = {"shift": (1, 2, 2), "deferred": (1, 2, 1)}
        requests = {}
        rows = []
        for i in range(24000):
            beat = rng.choice(pool)
            if i % 53 == 0:
                requests[str(i)] = "required confirmation"
                beat = replace(beat, request=str(i))
            elif i % 11 == 0:
                beat = replace(beat, cause="shift" if i%2 else "deferred")
            rows.append(beat)
        for consequential in (True, False):
            options = dict(changes=changes, requests=requests, consequential=consequential)
            self.assertEqual(score(iter(rows), **options),
                             score(iter(rows), **options, indexed=False))

    def test_s77_boundary_nonzero_equal_turns_and_authorization(self):
        offline = [("Kit", "Bread")] * 6
        hybrid = [("Kit", x) for x in ("Bread", "Soup", "Pie", "Café", "Tea", "Cafe\u0301")]
        self.assertTrue(s77(offline, hybrid))  # 5 to 1, final line is fallback
        self.assertTrue(s77(iter(offline), iter(hybrid)))
        self.assertFalse(s77(iter(offline), iter(offline)))
        self.assertFalse(s77(iter(offline), iter(hybrid[:-1])))
        self.assertFalse(s77(offline, hybrid[:-2] + hybrid[:2]))  # 5 to 2
        self.assertFalse(s77(offline, hybrid[:-1]))
        self.assertFalse(s77(hybrid[:-1], hybrid[:-1]))
        self.assertFalse(s77(offline, hybrid, unauthorized=1))
        self.assertFalse(s77(offline, [(str(i), "Bread") for i in range(6)]))
        self.assertEqual(exact_repeats([("Kit", "Soup"), ("Maren", "Soup")]), 0)
        for gap in (19, 20):
            middle = [("Kit", str(i)) for i in range(gap)]
            self.assertEqual(exact_repeats(offline[:1] + middle + offline[:1]), int(gap == 19))

    def test_every_line_fresh_but_same_story(self):
        beat = Beat("supper")
        lines = ("Dinner?", "A bowl for you?", "Room for one more?", "Supper?",
                 "Hungry?", "Still serving.")
        trace = [replace(beat, text=text, speaker=("Kit", "Maren")[i % 2])
                 for i, text in enumerate(lines)]
        self.assertTrue(s77([(b.speaker, "Dinner?") for b in trace],
                            [(b.speaker, b.text) for b in trace]))
        self.assertEqual(score(trace)[:5], (False, 6, 5, 0, [5] * 5))
        for i, field in enumerate(("topic", "intent", "movement", "outcome")):
            expected = [1, 1, 1, 1, 0]
            expected[i] = 0
            self.assertEqual(score([beat, replace(beat, **{field: "other"})])[4], expected)

    def test_ambient_worst_window_short_runs_and_audited_exclusions(self):
        pool = [Beat(str(i)) for i in range(40)]  # synthetic reviewed topic families
        for n in (5, 20):
            allowed = n // 5
            self.assertTrue(score(pool[:n - allowed] + pool[:allowed])[0])
            self.assertFalse(score(pool[:n - allowed - 1] + pool[:allowed + 1])[0])
        # A low overall rate cannot conceal five stale beats across a session cut.
        trace = pool[:20] + pool[15:20] + pool[20:]
        self.assertEqual(score(trace)[:4], (False, 45, 5, 5))
        for gap in (19, 20):
            self.assertEqual(score(pool[:gap + 1] + pool[:1])[2], int(gap == 19))
        requests = {"a": "player replay", "b": "required confirmation"}
        excluded = [replace(pool[0], request=r) for r in requests]
        self.assertEqual(score(excluded, requests=requests),
                         (False, 0, 0, 0, [0] * 5, list(requests.items())))
        self.assertEqual(score(pool[:1] + excluded + pool[:1], requests=requests)[2], 1)
        with self.assertRaises(ValueError):
            score(excluded, requests={"a": "reminder"})
        with self.assertRaises(ValueError):
            score(excluded * 2, requests=requests)
        with self.assertRaises(ValueError):
            score([Beat("")])


def check_day(day):
    if type(day) is not int or day < 0:
        raise ValueError("invalid calendar day")


def check_shift(key):
    if type(key) is not tuple or len(key) != 2 or type(key[1]) is not str or not key[1]:
        raise ValueError("shift identity")
    check_day(key[0])


@dataclass(frozen=True)
class Inn:
    grievance: bool = False
    apologized: bool = False
    last_day: int = 0
    resolved: tuple = ()
    paid: tuple = ()
    witnessed: tuple = ()
    independent: tuple = ()
    repairs: tuple = ()
    # Invitations from the prior grievance interval cannot survive repair.
    reopened: int = 0
    # This fixture schedules the apology after that morning's resolution.
    repair_after: int = 0

    def __post_init__(self):
        check_day(self.last_day)
        check_day(self.reopened)
        check_day(self.repair_after)
        if max(self.reopened, self.repair_after) > self.last_day:
            raise ValueError("future reconciliation")
        if type(self.grievance) is not bool or type(self.apologized) is not bool:
            raise ValueError("invalid grievance state")

    def morning(self, day, *, worker="player", promised=True, attended=True,
                completed=True, witnessed=True, assisted=False):
        # One breakfast vacancy. A second appointment can cover a missed shift.
        key = day, worker
        check_shift(key)
        if any(type(v) is not bool for v in (promised, attended, completed, witnessed, assisted)):
            raise ValueError("invalid shift decision")
        if key in self.resolved:
            return self
        if day < self.last_day:
            raise ValueError("restore the complete cut first")
        if any(date == day for date, _ in self.paid):
            raise ValueError("breakfast already covered")
        now = replace(self, last_day=day, resolved=self.resolved + (key,))
        if not attended:
            if promised and witnessed and worker == "player":
                return replace(now, grievance=True, apologized=False, repairs=(), repair_after=day)
            return now
        if not completed:
            return now
        now = replace(now, paid=self.paid + (key,))
        if not witnessed:
            return now
        if not assisted:
            now = replace(now, independent=self.independent + (key,))
        if (promised and worker == "player" and self.grievance and self.apologized
                and day > self.repair_after):
            now = replace(now, repairs=self.repairs + (key,))
        return replace(now, witnessed=self.witnessed + (key,))

    def withdraw(self, key):
        check_shift(key)
        return replace(self, witnessed=tuple(k for k in self.witnessed if k != key))

    def apologize(self):
        if not self.grievance or self.apologized:
            return self
        return replace(self, apologized=True, repair_after=self.last_day)

    def forgive(self, willing, *, day=None):
        day = self.last_day if day is None else day
        check_day(day)
        if day < self.last_day:
            raise ValueError("restore the complete cut first")
        if willing is not True or not self.grievance or not self.apologized:
            return self
        supported = set(self.repairs).intersection(self.witnessed, self.paid)
        if len({d for d, worker in supported if worker == "player" and d > self.repair_after}) >= 2:
            return replace(self, grievance=False, apologized=False, repairs=(),
                           last_day=day, reopened=day, repair_after=0)
        return self

    def work(self, *, lesson=False):
        return "find cover" if self.grievance or lesson else "entrust shift"

    def return_trip(self, invited=False, accepted=False, free=False, route=False):
        # The invitation owner checks the live occurrence and both decisions.
        return not self.grievance and all(v is True for v in (invited, accepted, free, route))

    def teaching(self):
        cover = set(self.independent).intersection(self.witnessed)
        return "offer lesson" if len({day for day, _ in cover}) >= 2 else "shorter hours"

    def lesson(self, *, received, witnessed, covered=True):
        # One decision cut. Only Kit witnesses the sacrifice in this control.
        taught = self.teaching() == "offer lesson" and covered is True and received is True
        ties = {("Kit", "Maren"): {"rivalry"}, ("Maren", "Kit"): {"rivalry"}}
        if taught and witnessed is True:
            ties["Kit", "Maren"].add("respect")
        return ("tutor" if "respect" in ties["Kit", "Maren"] else "sell"), ties


def reunion(selected, released):
    # The fixture pins one supper and assumes a fitting mood and audience.
    return {"Maren", "player"}.issubset(selected & released)


TRIP = dict(invited=True, accepted=True, free=True, route=True)


class CompanionDecisions(unittest.TestCase):
    def test_morning_date_checked_before_retry_or_repair(self):
        missed = Inn().morning(1, attended=False).apologize()
        for day in (True, 1.0, 2.5, float("nan"), float("inf"), -1, None):
            with self.subTest(day=day), self.assertRaisesRegex(ValueError, "calendar day"):
                missed.morning(day)
            with self.assertRaisesRegex(ValueError, "calendar day"):
                replace(missed, last_day=day)
        self.assertEqual(missed.morning(1), missed)
        self.assertFalse(missed.morning(2).forgive(True).return_trip(**TRIP))

    def test_kept_broken_repaired_and_voluntary_return(self):
        kept = Inn().morning(1, completed=False)
        missed = Inn().morning(1, attended=False)
        self.assertEqual(kept.paid, ())
        self.assertNotEqual(kept.work(), missed.work())
        self.assertFalse(missed.return_trip(**TRIP))
        apology = missed.morning(2).apologize()
        once = apology.morning(3).morning(3).morning(4, witnessed=False)
        self.assertTrue(once.forgive(True).grievance)
        twice = deepcopy(once).morning(5)
        self.assertEqual(twice.forgive(False).work(), "find cover")
        breached_again = twice.morning(6, attended=False)
        self.assertTrue(breached_again.forgive(True).grievance)
        repaired = twice.forgive(True)
        self.assertEqual(repaired.work(), kept.work())
        self.assertEqual(repaired.work(lesson=True), "find cover")
        self.assertTrue(repaired.return_trip(**TRIP))
        self.assertFalse(repaired.return_trip())
        for condition in TRIP:
            missing = TRIP.copy()
            del missing[condition]
            self.assertFalse(repaired.return_trip(**missing))
            for bad in (False, 1, None, "declined"):
                self.assertFalse(repaired.return_trip(**dict(TRIP, **{condition: bad})))

    def test_invalid_shift_or_answer_cannot_grant_consent(self):
        missed = Inn().morning(1, attended=False).apologize()
        ready = missed.morning(2).morning(3)
        for bad in (1, None, "declined"):
            self.assertEqual(ready.forgive(bad), ready)
            self.assertEqual(ready.lesson(received=bad, witnessed=True)[0], "sell")
            for flag in ("apologized", "grievance"):
                with self.assertRaisesRegex(ValueError, "grievance state"):
                    replace(ready, **{flag: bad})
            for flag in ("promised", "attended", "completed", "witnessed", "assisted"):
                with self.assertRaisesRegex(ValueError, "shift decision"):
                    ready.morning(4, **{flag: bad})
        for worker in ("", None, 1):
            with self.assertRaisesRegex(ValueError, "shift identity"):
                ready.morning(4, worker=worker)

    def test_amends_are_personal_and_require_current_evidence(self):
        self.assertFalse(Inn().morning(1, promised=False, attended=False).grievance)
        missed = Inn().morning(1, attended=False)
        apology = missed.apologize()
        covered = apology.morning(1, worker="Kit").morning(2, worker="Kit")
        covered = covered.morning(3, promised=False)
        self.assertEqual(covered.teaching(), "offer lesson")
        self.assertEqual(covered.repairs, ())
        self.assertFalse(covered.forgive(True).return_trip(**TRIP))
        twice = covered.morning(4).morning(5)
        withdrawn = deepcopy(twice).withdraw((4, "player"))
        self.assertEqual(withdrawn.paid, twice.paid)
        self.assertFalse(withdrawn.morning(4).forgive(True).return_trip(**TRIP))
        self.assertTrue(twice.forgive(True).return_trip(**TRIP))

    def test_reliable_cover_and_personal_amends_are_separate(self):
        missed = Inn().morning(1, attended=False)
        apology = missed.apologize()
        helped = apology.morning(2, assisted=True).morning(3, assisted=True)
        repaired = deepcopy(helped).forgive(True)
        self.assertTrue(repaired.return_trip(**TRIP))
        self.assertEqual(repaired.teaching(), "shorter hours")
        with self.assertRaisesRegex(ValueError, "already covered"):
            repaired.morning(3, worker="Kit")
        with self.assertRaisesRegex(ValueError, "restore"):
            repaired.morning(2, worker="Kit")
        one = repaired.morning(4, worker="Kit")
        self.assertEqual(one.teaching(), "shorter hours")
        two = one.morning(5, worker="Kit")
        self.assertEqual(two.teaching(), "offer lesson")
        self.assertEqual(two.withdraw((4, "Kit")).teaching(), "shorter hours")
        self.assertEqual(len(two.paid), 4)

    def test_autonomous_cover_and_mutual_recall_after_restore(self):
        # Kit works without recruitment. Same dates, different observed service.
        for completed, decision in ((False, "shorter hours"), (True, "offer lesson")):
            inn = Inn().morning(1, worker="Kit").morning(2, worker="Kit", completed=completed)
            self.assertEqual(inn.teaching(), decision)
            self.assertEqual(deepcopy(inn).teaching(), decision)
            self.assertEqual(inn.withdraw((2, "Kit")).teaching(), "shorter hours")
            self.assertEqual(inn.lesson(received=True, witnessed=True, covered=False)[0], "sell")
            for received, witnessed in ((False, True), (True, False), (True, True)):
                shift, ties = inn.lesson(received=received, witnessed=witnessed)
                changed = completed and received and witnessed
                self.assertEqual(shift, "tutor" if changed else "sell")
                self.assertEqual(ties["Maren", "Kit"], {"rivalry"})
                self.assertIn("rivalry", ties["Kit", "Maren"])
                self.assertEqual("respect" in ties["Kit", "Maren"], changed)
        both = {"Maren", "player"}
        self.assertTrue(reunion(both, both))
        for who in both:
            self.assertFalse(reunion(both - {who}, both))
            self.assertFalse(reunion(both, both - {who}))

    def test_rewording_and_unconfirmed_repair_earn_no_credit(self):
        declined = Inn().morning(1, attended=False)
        repaired = declined.apologize().morning(2).morning(3).forgive(True)
        beat = Beat("relief", "ask", "unchanged", "agreed", speaker="Maren",
                    text="Could you open tomorrow?")
        repeat = replace(beat, text="Take the morning shift?", cause="repair")
        before, after = declined.work(), repaired.work()
        for change in (None, (before, before, before), (before, after, before)):
            changes = {} if change is None else {"repair": change}
            self.assertFalse(score([beat, repeat], consequential=True, changes=changes)[0])
        changes = {"repair": (before, after, deepcopy(repaired).work())}
        self.assertTrue(score([beat, repeat], consequential=True, changes=changes)[0])
        self.assertFalse(score([beat, repeat, repeat], consequential=True, changes=changes)[0])


def inquire(candidates, *, deliberate):
    """Candidates in resolved director order. False means ineligible."""
    if len(candidates) > 4:
        raise ValueError("candidate cap")
    if deliberate is True:
        return next((name for name, eligible in candidates if eligible is True), None)


WINTER_LOT = ("river", "winter", 0, "harvest")


@dataclass(frozen=True)
class Grain:
    state: str = "absent"
    day: int = 0
    career: str = "carrier"
    hauler: str = "player"
    binding: tuple = WINTER_LOT
    source: int = 6
    stock: tuple = (0, 0)
    allocation: tuple = ()
    tickets: tuple = ()
    opening_ticket: str = ""
    awards: int = 0

    def __post_init__(self):
        check_day(self.day)

    def accept(self, lead, *, agreed):
        if agreed is True and lead == "grain" and self.state == "absent" and self.day < 10:
            return replace(self, state="active")
        return self

    def choose(self, allocation):
        if (self.state == "active" and self.stock == (2, 0) and not self.allocation
                and type(allocation) is tuple and all(type(n) is int for n in allocation)
                and allocation in ((4, 2), (3, 3))):
            return replace(self, allocation=allocation)
        return self

    def settle(self, day, ticket=None, destination=0, sacks=0, owner="player",
               *, hauler="player", binding=WINTER_LOT):
        """Match run, quest, activation and lot. Synthetic cutoff at day ten."""
        check_day(day)
        if day < self.day:
            raise ValueError("restore the complete cut first")
        now = replace(self, day=day)
        if now.state != "active":
            return now
        if day >= 10:
            return replace(now, state="shortfall")
        if (type(ticket) is not str or not ticket or ticket in self.tickets
                or binding != self.binding or type(binding[2]) is not int
                or owner != "player" or hauler != self.hauler
                or type(destination) is not int or destination not in (0, 1)
                or type(sacks) is not int or not 0 < sacks <= self.source):
            return now
        stock = list(self.stock)
        stock[destination] += sacks
        if stock[destination] > (self.allocation or (2, 0))[destination]:
            return now
        now = replace(now, source=self.source - sacks, stock=tuple(stock),
                      tickets=self.tickets + (ticket,))
        if self.stock[0] < 2 <= now.stock[0]:
            now = replace(now, opening_ticket=ticket)
        if now.stock == self.allocation:
            return replace(now, state="complete", awards=1)
        return now

    def next_season(self):
        if self.state == "complete":
            return ("paid shift", "reduced days") if self.stock == (4, 2) else ("stall", "stall")
        return ("optional recovery",) if self.state == "shortfall" else ()

    def read_account(self, ticket, ledger, *, support=True, disclose=False):
        """The agency ledger and disclosure decision are trusted fixture inputs."""
        if not self.opening_ticket:
            return ("oven shut",)
        if ticket != self.opening_ticket or ticket not in ledger or not support:
            return ("oven open",)
        return ("oven open", "two sacks", ledger[ticket] if disclose else None)


class VoluntaryGoals(unittest.TestCase):
    def setUp(self):
        self.leads = (("harvest", False), ("grain", True), ("bread", True), ("work", True))
        self.active = Grain().accept(inquire(self.leads, deliberate=True), agreed=True)
        self.oven = self.active.settle(2, "first", 0, 2)

    def test_invalid_day_cannot_skip_the_cutoff_or_pay_a_reward(self):
        almost = self.oven.choose((4, 2)).settle(9, "market", 0, 2)
        for day in (True, 9.0, 9.5, float("nan"), float("inf"), -1, None):
            with self.subTest(day=day), self.assertRaisesRegex(ValueError, "calendar day"):
                almost.settle(day, "last", 1, 2)
            with self.assertRaisesRegex(ValueError, "calendar day"):
                replace(almost, day=day)
        self.assertEqual(almost.settle(9, "last", 1, 2).awards, 1)
        self.assertEqual(almost.settle(10, "last", 1, 2).state, "shortfall")

    def test_inquiry_limit_decline_and_quiet_season(self):
        with self.assertRaises(ValueError):
            inquire(self.leads + (("extra", False),), deliberate=True)
        self.assertIsNone(inquire(self.leads, deliberate=False))
        self.assertIsNone(inquire(self.leads[:1], deliberate=True))
        lead = inquire(self.leads, deliberate=True)
        self.assertEqual(lead, "grain")
        for bad in (1, None, "declined"):
            self.assertIsNone(inquire(self.leads, deliberate=bad))
            self.assertIsNone(inquire((("grain", bad),), deliberate=True))
            self.assertEqual(Grain().accept(lead, agreed=bad), Grain())
        quiet = Grain().accept(lead, agreed=False).settle(90)
        self.assertEqual((quiet.state, quiet.next_season()), ("absent", ()))
        self.assertEqual(quiet.accept(lead, agreed=True), quiet)

    def test_restore_branch_lock_conservation_and_no_reissue(self):
        self.assertEqual(self.oven.stock, (2, 0))
        self.assertEqual(self.oven.source, 4)
        self.assertEqual(self.active.settle(2, "first", 0, 2, "guest").stock, (0, 0))
        self.assertEqual(self.oven.settle(2, "extra", 1, 1), self.oven)
        for split, work in (((4, 2), ("paid shift", "reduced days")), ((3, 3), ("stall", "stall"))):
            def finish(start):
                chosen = start.choose(split)
                self.assertEqual(chosen.choose((3, 3) if split == (4, 2) else (4, 2)), chosen)
                self.assertEqual(chosen.settle(2, "first", 0, 1), chosen)
                self.assertEqual(chosen.settle(2, "excess", 1, 4), chosen)
                return chosen.settle(4, "second", 1, split[1]).settle(9, "third", 0, split[0] - 2)

            done = finish(self.oven)
            self.assertEqual(done, finish(deepcopy(self.oven)))
            self.assertEqual(done.source, 0)
            self.assertEqual((done.stock, done.awards, done.next_season()), (split, 1, work))
            self.assertEqual(done.accept("grain", agreed=True).settle(9, "new", 0, 1), done)
            self.assertEqual(done.settle(11).state, "complete")

    def test_foreign_receipts_cannot_reopen_the_oven_or_complete_delivery(self):
        for split in ((4.0, 2), (3, 3.0), (2, 4), (5, 1)):
            self.assertEqual(self.oven.choose(split), self.oven)
        almost = self.oven.choose((4, 2)).settle(3, "market", 0, 2)
        for index, other in ((0, "tributary"), (1, "flour"), (2, 1), (2, False), (3, "other harvest")):
            binding = list(self.active.binding)
            binding[index] = other
            self.assertEqual(self.active.settle(0, "first", 0, 2, binding=tuple(binding)), self.active)
            self.assertEqual(almost.settle(3, "last", 1, 2, binding=tuple(binding)), almost)
        self.assertEqual(almost.settle(3, "last", 1, 2).state, "complete")

    def test_career_change_and_hired_carrier_preserve_party_and_deadline(self):
        for job in ("grower", "carrier", "trader"):
            start = Grain(career=job, hauler="Kit").accept("grain", agreed=True)
            first = start.settle(1, "a", 0, 1, hauler="Kit")
            oven = first.settle(2, "b", 0, 1, hauler="Kit")
            pivot = replace(oven, career="baker")
            self.assertEqual(pivot.choose((2, 4)), pivot)
            chosen = pivot.choose((3, 3))
            self.assertEqual(chosen.settle(2, "c", 0, 1), chosen)
            self.assertEqual(chosen.settle(2, "c", 0, 1, "Kit", hauler="Kit"), chosen)
            partial = chosen.settle(3, "c", 0, 1, hauler="Kit")
            self.assertEqual(partial.source + sum(partial.stock), 6)
            self.assertEqual(partial.settle(10).state, "shortfall")
            done = deepcopy(partial).settle(9, "d", 1, 3, hauler="Kit")
            self.assertEqual((done.source, done.next_season()), (0, ("stall", "stall")))

    def test_calendar_closes_before_grants_and_skip_matches_scalar(self):
        partial = self.oven.choose((4, 2)).settle(9, "market", 0, 2)
        closed = partial.settle(10, "foundry", 1, 2)
        self.assertEqual(closed, partial.settle(10))
        self.assertEqual(closed.settle(17), partial.settle(17))
        self.assertEqual((closed.stock, closed.awards, closed.next_season()),
                         ((4, 0), 0, ("optional recovery",)))
        self.assertEqual(closed.source, 2)
        self.assertEqual(partial.settle(9, "foundry", 1, 2).state, "complete")

    def test_account_survives_recap_eviction_without_donor_leak(self):
        first = self.active.settle(1, "first", 0, 1)
        oven = first.settle(2, "second", 0, 1)
        later = deepcopy(oven.choose((3, 3)).settle(3, "third", 1, 3))
        recap = deque(later.tickets, maxlen=16)
        recap.extend(range(17))
        self.assertNotIn("second", recap)
        a = {"first": "Maren", "second": "Maren", "third": "Kit"}
        b = dict(a, second="Kit")
        self.assertEqual(first.read_account("first", a), ("oven shut",))
        read = later.read_account
        self.assertEqual(read("second", a), read("second", b))
        self.assertEqual(read("second", a), ("oven open", "two sacks", None))
        self.assertNotEqual(read("second", a, disclose=True), read("second", b, disclose=True))
        self.assertEqual(read("second", a, support=False, disclose=True), ("oven open",))
        for wrong in ("first", "third", "wrong"):
            self.assertEqual(read(wrong, a, disclose=True), ("oven open",))


if __name__ == "__main__":
    unittest.main()
