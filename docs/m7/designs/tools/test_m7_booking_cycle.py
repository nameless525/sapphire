"""Fresh WS1 tickets after complete settlement, using unchanged D24 prices.

Only the constrained founding fixtures here have a contiguous ID/FIFO span,
all riders still eligible and no spills. An exact owner projection stands
for settled state. The comparison never signs a live lease, WU or timing.
"""
from bisect import bisect_right
from collections import Counter
from dataclasses import fields, is_dataclass
from math import gcd
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_seat_followup as follow
    from .experiments.world import _Appointments, _Rider, _Run, _reserve
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_seat_followup as follow
    from experiments.world import _Appointments, _Rider, _Run, _reserve


class Receipt(NamedTuple):
    step: int
    venue: int
    seats: int
    decisions: tuple
    charge: int
    owners: tuple
    journal: object


class State(NamedTuple):
    # Exact post-settlement projection of a homogeneous ordinary fragment.
    # Masked riders always keep their own owner and ticket position.
    pattern: int
    route: int
    rights: int
    rate: int
    residual: int
    revision: int


FOUNDING = State(3, 7, 2, -5, 117, 20)
# Additional authored cadence at constant 1x, three visits per world day.
# Only the service dates are modeled. No skipped-tick gameplay authority.
EIGHT_HOURS = 8*3600*60


class Approval(NamedTuple):
    # Independent final-reader acknowledgement and complete owner projection.
    receipt: Receipt
    rows: tuple


class Work(NamedTuple):
    settle: int
    joins: int
    issue: int
    serve: int
    dates: tuple  # settlement, issue, service
    join_at_issue: bool = False

    def charges(self, same_step):
        if self.join_at_issue and not same_step:
            return self.settle, self.joins + self.issue, self.serve
        return (sum(self[:4]),) if same_step else (self.settle + self.joins, self.issue, self.serve)


class FinalService(NamedTuple):
    """Alternative to issuing another booking, authorized before taking the date."""
    visit: int
    settlement: int
    allowance: int
    other: int


class Calendar:
    """One serialized simulation owner for all venues in a fresh world.

    Only the owner holds the live checkpoint and next due dates. A caller
    may retain projections for reads. No projection confers writer rights.
    """
    def __init__(self, opening, *, join_at_issue=False):
        if (type(opening) is not _Appointments or type(join_at_issue) is not bool
                or join_at_issue and type(self) is not Calendar):
            raise ValueError("unverified founding calendar")
        # Fixed before the first appointment. A fresh calendar may keep the
        # acknowledged pieces intact until joining just before fresh issue.
        self.join_at_issue = join_at_issue
        self.image = opening.checkpoint()
        self.through = -1
        self.due = {}
        self.final = {}    # outstanding preauthorizations per pool
        self.closing = {}  # pending final settlements
        self.closed = {}   # paid terminal debits, never reissued
        self._journals = {}
        self._cut = self._snapshot()

    def _snapshot(self):
        tables = self.due, self.final, self.closing, self.closed
        if any(type(table) is not dict for table in tables):
            raise ValueError("changed calendar")
        return self.image, self.through, *(tuple(table.items()) for table in tables), self.join_at_issue

    def _check_cut(self):
        if (not exact(self._snapshot(), self._cut)
                or any(self.final[k] is not pin for k, pin in self._cut[3])
                or any(self.closing[k][0] is not pair[0] for k, pair in self._cut[4])):
            raise ValueError("changed calendar")

    def _record(self, journal, *, extra=None):
        # Receipts expose a journal to readers. Pin its immutable entries
        # separately here, including the actual local writer identity.
        if extra is None:
            extra = self._journals[journal][5]
        self._journals[journal] = (journal.template, journal.period, journal.paid,
                                   journal.release, journal.proposal, extra)

    def check(self, queue):
        self._check_cut()
        if type(queue) is not _Appointments or queue.checkpoint() != self.image:
            raise ValueError("stale calendar projection")

    def _install(self, result, work, staged, *, founding=False, extra=0, final=None):
        # Serialized, disjoint calendar only. Concurrent or overlapping
        # service would need a joint forecast and a different admission.
        venue = result.venue
        start, _, step = work.dates
        period = result.journal.period
        if (work.join_at_issue is not self.join_at_issue
                or start <= self.through or venue in self.closed or venue in self.closing
                or (venue not in self.due) != founding
                or (not founding and self.due[venue] != (step, period))
                or work.dates != dates(step, period) or result.step != step
                or step + period >= 1 << 64):
            raise ValueError("duplicate, changed or exhausted service")
        for exit_plan, _ in self.closing.values():
            if exit_plan.settlement <= step or any(
                    (exit_plan.settlement-t) % period == 0 for t in work.dates):
                raise ValueError("pending final settlement")
        for v, (when, cycle) in self.due.items():
            if v == venue:
                continue
            scheduled = dates(when, cycle)
            # Two periodic obligations intersect exactly when their
            # offsets agree modulo the greatest common divisor.
            if (scheduled[0] <= step or any((a-b) % gcd(cycle, period) == 0
                                            for a in work.dates for b in scheduled)):
                raise ValueError("overlapping or out-of-order service")
        # Encode once at the installation fence. Check the same immutable
        # bytes we will retain, including for an explicit final visit.
        image = staged.checkpoint()
        if not founding and result.journal.proposal[2] != image:
            raise ValueError("unpaid or changed successor")
        if final is not None:
            if (founding or type(self) is not Calendar or final is not self.final.get(venue)
                    or final.visit != step or extra != final.other or result.charge > final.allowance):
                raise ValueError("unfunded closing service")
            self.closing[venue] = final, result.charge
            del self.due[venue], self.final[venue]
        else:
            if type(self) is Calendar:
                bound = forecast(staged, result, extra=extra)
                # The following period's first slot already belongs to
                # this pool. Use it for retirement alone if service ends.
                at = dates(step+2*period, period)[0]
                allowance = 48 - follow.JOINT.ws1 - extra
                if (bound.serve > allowance
                        or not follow.admitted(at, follow.reservation(at, allowance+extra))):
                    raise ValueError("unfunded final settlement")
                self.final[venue] = FinalService(step+period, at, allowance, extra)
            self.due[venue] = step + period, period
        self.image, self.through = image, step
        self._cut = self._snapshot()


class _VisitControl(Calendar):
    """Legacy counterexamples that pay only the current visit."""


class Journal:
    """Single-writer local pins outside the caller's replaceable receipts."""
    def __init__(self, owner, template, period):
        self.owner = owner
        self.template = template
        self.period = period
        self.paid = self.release = self.proposal = None


def _journal(receipt, queue):
    # Validate the full current queue at each API entry. In this serialized
    # call owner.image is now the exact wire image for release comparisons.
    if (type(receipt) is not Receipt or len(receipt) != len(Receipt._fields)
            or type(receipt.journal) is not Journal
            or any(not hasattr(receipt.journal, name) for name in
                   ("owner", "template", "period", "paid", "release", "proposal"))
            or type(receipt.journal.owner) not in (Calendar, _VisitControl)):
        raise ValueError("invalid booking receipt")
    journal = receipt.journal
    journal.owner.check(queue)
    pinned = journal.owner._journals.get(journal)
    entries = (journal.template, journal.period, journal.paid, journal.release, journal.proposal)
    if pinned is None or any(a is not b for a, b in zip(entries, pinned)):
        raise ValueError("stale booking journal")
    return journal


def dates(step, period):
    if (type(step) is not int or not 2 <= step < 1 << 64 or
            type(period) is not int or period not in (1, 3, 12, EIGHT_HOURS)):
        raise ValueError("unsupported appointment dates")
    return (step, step, step) if period == 1 else (step-2, step-1, step)


def exact(a, b):
    if type(a) is not type(b):
        return False
    if isinstance(b, tuple):
        return len(a) == len(b) and all(exact(x, y) for x, y in zip(a, b))
    if is_dataclass(b):
        return all(exact(getattr(a, f.name), getattr(b, f.name)) for f in fields(b))
    return a == b


def due(queue, venue):
    return tuple(r for r in queue.by_id if r.venue == venue)


def issue_price(queue, venue):
    # One pool reservation, one per descriptor and per individual booking.
    return 1 + len(due(queue, venue)) + sum(r.venue == venue for r in queue.riders.values())


def _quote(queue, step, venue, seats, journal, prior=()):
    staged, decisions, remaining, charge = queue.quote(seats, venue)
    if remaining or staged.individuals or charge != issue_price(staged, venue):
        raise ValueError("unsupported spill or seat count")
    starts = tuple(r.first for r, _ in prior)
    owners = tuple((r, prior[bisect_right(starts, r.first)-1][1] if starts else FOUNDING)
                   for r in due(staged, venue))
    return staged, Receipt(step, venue, seats, tuple(decisions), charge, owners, journal)


def service(owner, step, venue, seats, *, period=1, extra=0):
    """Founding visit only. Pin the prospective schedule before publication."""
    schedule = dates(step, period)
    if type(owner) not in (Calendar, _VisitControl) or type(venue) is not int:
        raise ValueError("missing calendar")
    owner._check_cut()
    queue = _Appointments.restore(owner.image)
    template = due(queue, venue)
    # Reissuance reserves one contiguous ID and ticket span. An absent
    # pool, a cancelled rider or an exception from another pool cannot
    # enter this recurring fixture, even if today's quote alone fits.
    if (not template or any(a.first + a.size != b.first or a.ticket + a.size != b.ticket
                            for a, b in zip(template, template[1:]))
            or any((r.venue == venue) != (queue._owner(r.cit).venue == venue)
                   or (r.venue == venue and not r.pending) for r in queue.riders.values())):
        raise ValueError("unsupported founding pool")
    journal = Journal(owner, template, period)
    staged, receipt = _quote(queue, step, venue, seats, journal)
    work = Work(0, 0, issue_price(queue, venue), receipt.charge, schedule, owner.join_at_issue)
    if not fits(work, period == 1, extra):
        raise ValueError("unfunded founding visit")
    owner._install(receipt, work, staged, founding=True, extra=extra)
    journal.paid = receipt, work
    owner._record(journal, extra=extra)
    return staged, receipt


def settlement(receipt, queue, settled):
    # A positive fixture assumes every decision fully discharged and all
    # ordinary owners confirmed at their founding eligibility. Separate
    # controls withhold this acknowledgement or change a residual.
    journal = _journal(receipt, queue)
    if (journal.paid[0] is not receipt or receipt.venue in journal.owner.closed
            or tuple(r for r, _ in receipt.owners) != due(queue, receipt.venue)
            or {p for p, _ in receipt.decisions if isinstance(p, _Rider)}
            != {r for r in queue.riders.values() if r.venue == receipt.venue}):
        raise ValueError("stale owner")
    rows = receipt.owners if settled is None else settled
    if (type(rows) is not tuple or len(rows) != len(receipt.owners)
            or any(type(row) is not tuple or len(row) != 2
                   or not exact(row[0], old[0]) or type(row[1]) is not State
                   or len(row[1]) != len(State._fields)
                   or any(type(v) is not int for v in row[1])
                   or row[1]._replace(residual=FOUNDING.residual) != FOUNDING
                   or not 0 <= row[1].residual < 256
                   for row, old in zip(rows, receipt.owners))):
        raise ValueError("unverified settlement")
    if journal.release is not None and not exact(rows, journal.release[0].rows):
        raise ValueError("changed settlement")
    return journal, rows


def approved(receipt, queue, *, settled=None):
    journal, rows = settlement(receipt, queue, settled)
    if receipt.venue in journal.owner.closing:
        raise ValueError("pending final settlement")
    snapshot = journal.owner.image
    if type(journal.owner) is Calendar and not exact(rows, receipt.owners):
        # Acknowledgement fixes the residual. A direct caller must not
        # strand the booked visit by pinning an unaffordable new split.
        reserve(queue, journal, permanent(journal.template, receipt, rows),
                receipt.step+journal.period, queue.cursor, journal.owner._journals[journal][5])
    if journal.release is not None:
        prior, pinned, through = journal.release
        if snapshot == pinned and through == journal.owner.through:
            return prior
        # Another venue can advance the calendar even without changing a
        # single queue byte. Reprice against the new complete opening.
        journal.proposal = None
    proof = Approval(receipt, rows)
    journal.release = proof, snapshot, journal.owner.through
    journal.owner._record(journal)
    return proof


def _partition(template, rows, venue):
    # Each original run must have an exact ordered partition, preserving
    # ID, ticket and mask offsets. No exception is converted into a member.
    if not rows:
        raise ValueError("missing settlement")
    first_run = rows[0][0]
    offset = first_run.ticket - first_run.first
    i = 0
    compatible = True
    for run in template:
        if run.venue != venue or i == len(rows):
            raise ValueError("eligibility coverage")
        state = rows[i][1]
        end = run.first + run.size
        first = run.first
        while first < end:
            if i == len(rows):
                raise ValueError("missing fragment")
            part, live = rows[i]
            if (part.venue != venue or part.first != first or first + part.size > end
                    or part.ticket - first != offset
                    or part.holes != (run.holes >> (first-run.first)) & ((1 << part.size)-1)):
                raise ValueError("incompatible ownership")
            compatible &= live == state
            first += part.size
            i += 1
    if i != len(rows):
        raise ValueError("extra fragment")
    return compatible


def permanent(template, receipt, rows):
    """Derive the fresh eligibility runs from a complete paid partition.

    ID order is FIFO in these contiguous fixtures, including masked riders.
    A rider at the cutoff still owns its own leading mask. Even equal states
    cannot erase an original run, a rider or an earlier permanent break.
    """
    _partition(template, rows, receipt.venue)
    starts = {run.first for run in template}
    cutoff = rows[0][0].first + receipt.seats
    keep = []
    for i, (run, state) in enumerate(rows):
        if (run.first == cutoff and run.first not in starts and not run.holes
                and state == rows[i-1][1]):
            keep[-1] = keep[-1]._replace(size=keep[-1].size + run.size)
        else:
            keep.append(run)
    # Preserve the independent template including its original ticket base
    # when no new durable boundary was introduced.
    return template if len(keep) == len(template) else tuple(keep)


def envelope(runs, step, period, *, join_at_issue=False):
    """Bound each of the three separately charged passes at any seat cutoff.

    A leading rider cannot interleave again. No two ranges can both straddle
    the FIFO cutoff. A single ordinary member cannot straddle it either.
    """
    if not runs or any(r.holes not in (0, 1) for r in runs):
        raise ValueError("unpartitioned ticket stream")
    base = 1 + len(runs) + sum(r.holes for r in runs)
    split = int(any(r.size-r.holes > 1 for r in runs))
    return Work(base+split, split, base, base+split, dates(step, period), join_at_issue)


def reserve(queue, journal, template, step, cursor, extra):
    """Price the next arbitrary cutoff and back one fresh visit per due pool."""
    bound = envelope(template, step, journal.period, join_at_issue=journal.owner.join_at_issue)
    if step + journal.period >= 1 << 64:
        raise ValueError("exhausted service calendar")
    if not fits(bound, journal.period == 1, extra):
        raise ValueError("unfunded future split")
    paid = journal.owner._journals.get(journal)
    if paid is not None and extra < paid[5]:
        raise ValueError("missing competing operators")
    # Count the retiring venue at its maximum after reissue. All idle
    # links remain pinned, including unsplit active pools' future cuts.
    links = sum(r.venue != template[0].venue for r in queue.by_id) + len(template) + bound.joins
    for run in template:
        cursor = _reserve(cursor, run.size)
    for other, (basis, period, paid, release, _, _) in journal.owner._journals.items():
        if other is journal:
            continue
        prior = paid[0]
        if prior.venue not in journal.owner.due:
            continue  # links remain pinned, no further ticket promise
        retained = permanent(basis, prior, release[0].rows if release else prior.owners)
        split = envelope(retained, prior.step+period, period).joins
        links += max(0, len(retained) + split - len(prior.owners))
        for run in retained:
            cursor = _reserve(cursor, run.size)
    if links > 1024:
        raise ValueError("future descriptor or venue link capacity")
    return bound


def forecast(queue, receipt, *, extra=0):
    """Assume unchanged settlement only. This grants no approval or tickets."""
    journal = receipt.journal
    template = permanent(journal.template, receipt, receipt.owners)
    return reserve(queue, journal, template, receipt.step+journal.period, queue.cursor, extra)


def refine(receipt, queue, approval, template):
    """Pin all paid cuts or the exact independently derived refinement."""
    journal = _journal(receipt, queue)
    paid = due(queue, receipt.venue)
    if (journal.paid[0] is not receipt or journal.release is None
            or journal.release[0] is not approval or journal.release[1] != journal.owner.image
            or journal.release[2] != journal.owner.through
            or journal.proposal is not None):
        raise ValueError("unverified booking refinement")
    required = permanent(journal.template, receipt, approval.rows)
    if not exact(template, paid) and (required is journal.template or not exact(template, required)):
        raise ValueError("unverified booking refinement")
    if type(journal.owner) is Calendar:
        reserve(queue, journal, template, receipt.step+journal.period,
                queue.cursor, journal.owner._journals[journal][5])
    journal.template = template
    journal.owner._record(journal)
    return template


def plan(template, current, receipt, approval, step, seats):
    """Private successor. No credits refunded, no mutation on failure.

    template is the independently pinned tuple of eligibility runs.
    Only fresh tickets use it. If any ordinary state diverges keep the actual
    fragments, including every paid interleaving and past capacity boundary.
    """
    journal = _journal(receipt, current)
    schedule = dates(step, journal.period)
    if (type(approval) is not Approval or len(approval) != len(Approval._fields)
            or approval.receipt is not receipt
            or journal.paid[0] is not receipt or journal.release is None
            or approval is not journal.release[0] or journal.owner.image != journal.release[1]
            or journal.release[2] != journal.owner.through
            or not exact(template, journal.template)
            or type(approval.rows) is not tuple
            or step != receipt.step + journal.period):
        raise ValueError("unsettled or stale occurrence")
    venue = receipt.venue
    old = due(current, venue)
    individual = tuple(r for r in current.riders.values() if r.venue == venue)
    if (current.individuals or not old or any(not r.pending for r in individual)
            or tuple(r for r, _ in approval.rows) != old
            or tuple(p for p, _ in receipt.decisions if not isinstance(p, _Rider)) != old
            or {p for p, _ in receipt.decisions if isinstance(p, _Rider)} != set(individual)
            or receipt.charge != issue_price(current, venue)):
        raise ValueError("unverified settlement")

    compatible = _partition(template, approval.rows, venue)
    chosen = template if compatible else old
    joins = len(old) - len(chosen)
    base = end = current.cursor
    runs = [r for r in current.runs if r.venue != venue]
    # The 1,024-member bound is per descriptor. Check each successive
    # ticket interval, retaining the entire cursor privately until commit.
    for run in chosen:
        runs.append(run._replace(ticket=end))
        end = _reserve(end, run.size)
    riders = [r._replace(ticket=base+r.cit-old[0].first) if r.venue == venue else r
              for r in current.riders.values()]
    fresh = _Appointments(runs, riders, end, individual_limit=current.individual_limit)
    staged, result = _quote(fresh, step, venue, seats, journal, approval.rows)
    # Revisit all old fragments, riders and pool at retirement, then pay
    # each join, the complete issuance and the actual new service separately.
    work = Work(issue_price(current, venue), joins, issue_price(fresh, venue),
                result.charge, schedule, journal.owner.join_at_issue)
    journal.proposal = result, work, staged.checkpoint()
    journal.owner._record(journal)
    return staged, result, work


def commit(staged, result, work, *, current, extra=0, final=None):
    """Install the exact paid proposal once. Failed proposals grant no successor."""
    journal = _journal(result, current)
    if (type(staged) is not _Appointments or journal.release is None
            or journal.owner.image != journal.release[1]
            or journal.release[2] != journal.owner.through
            or journal.proposal is None or journal.proposal[0] is not result
            or journal.proposal[1] is not work
            or not fits(work, journal.period == 1, extra)):
        raise ValueError("unpaid or changed successor")
    # A caller of the low-level plan may have preserved a differing
    # settlement by choosing all paid fragments without a separate refine.
    # Pin that distinction before the next visit can converge.
    basis = journal.template
    if type(journal.owner) is Calendar and not _partition(basis, journal.release[0].rows, result.venue):
        basis = permanent(basis, journal.paid[0], journal.release[0].rows)
    journal.owner._install(result, work, staged, extra=extra, final=final)
    journal.template = basis
    journal.paid = result, work
    journal.release = journal.proposal = None
    journal.owner._record(journal, extra=extra)
    return staged, result


def fits(work, same_step, extra=0):
    # Distinct dates are part of a different founding calendar. Never turn
    # one committed step into three. Include the 16/49/14 group at every cut.
    if (type(extra) is not int or extra < 0 or type(same_step) is not bool
            or type(work) is not Work or len(work) != len(Work._fields)
            or type(work.join_at_issue) is not bool
            or type(work.dates) is not tuple or len(work.dates) != 3
            or any(type(n) is not int or n < 0 for n in work[:4] + work.dates)
            or not 2 <= work.dates[-1] < 1 << 64
            or work.dates != dates(work.dates[-1], 1 if same_step else 3)):
        return False
    return all(follow.admitted(t, follow.reservation(t, ops + extra))
               for t, ops in zip(work.dates, work.charges(same_step)))


class BookingCycle(unittest.TestCase):
    def test_one_pool_can_reissue_more_than_one_descriptor_of_tickets(self):
        runs = [_Run(1, 1024, 0), _Run(1025, 1, 1024)]
        for cursor in (1025, (1 << 64) - 1025):
            opening = _Appointments(runs, [], cursor)
            owner = Calendar(opening)
            if cursor != 1025:
                with self.assertRaisesRegex(ValueError, "ticket"):
                    service(owner, 41, 1, 0)
                self.assertEqual((owner.image, owner.through, owner.due), (opening.checkpoint(), -1, {}))
                owner = _VisitControl(opening)
            queue, first = service(owner, 41, 1, 0)
            proof = approved(first, queue)
            if cursor == 1025:
                candidate = plan(due(opening, 1), queue, first, proof, 42, 1024)
                fresh, result = commit(*candidate, current=queue)
                self.assertEqual(fresh.cursor, 2050)
                self.verify(result, cursor, 1, 1025)
            else:
                with self.assertRaisesRegex(ValueError, "ticket"):
                    plan(due(opening, 1), queue, first, proof, 42, 1024)
                self.assertEqual((owner.image, owner.through), (queue.checkpoint(), 41))

    def test_only_eligible_recurring_pools_can_take_a_date(self):
        run = _Run(1, 2, 0, holes=1)
        for queue in (_Appointments([], [], 0),
                      _Appointments([run], [_Rider(1, 0, venue=2)], 2),
                      _Appointments([run], [_Rider(1, 0, pending=False)], 2),
                      _Appointments([_Run(1, 1, 0), _Run(3, 1, 1)], [], 2),
                      _Appointments([_Run(1, 1, 0), _Run(2, 1, 2)], [], 3)):
            owner = Calendar(queue)
            with self.assertRaises(ValueError):
                service(owner, 42, 1, 0)
            self.assertEqual((owner.through, owner.image, owner.due), (-1, queue.checkpoint(), {}))

    def test_identical_projection_does_not_transfer_a_calendar_or_its_payment(self):
        opening = _Appointments([_Run(1, 1, 0)], [], 1)
        left, right = Calendar(opening), Calendar(opening)
        q, first = service(left, 42, 1, 1)
        other, second = service(right, 42, 1, 0)
        self.assertEqual(q.checkpoint(), other.checkpoint())
        journal = first.journal
        proof = approved(first, q)
        candidate = plan(due(opening, 1), q, first, proof, 43, 1)
        for name, value in (("owner", right), ("paid", second.journal.paid),
                            ("release", None), ("proposal", None), ("template", ())):
            original = getattr(journal, name)
            setattr(journal, name, value)
            with self.assertRaises(ValueError):
                commit(*candidate, current=other)
            setattr(journal, name, original)
            self.assertEqual((left.through, right.through), (42, 42))
        left.due.clear()
        with self.assertRaises(ValueError):
            service(left, 43, 1, 1)
        left.due[1] = (43, 1)
        commit(*candidate, current=q)
        self.assertEqual((left.through, right.through), (43, 42))
        for bad in (None, tuple(first), tuple.__new__(Receipt, ())):
            with self.assertRaises(ValueError):
                approved(bad, q)

    def test_refinement_freezes_only_the_paid_fragments(self):
        opening = _Appointments([_Run(1, 8, 0)], [], 8)
        owner = Calendar(opening)
        queue, first = service(owner, 42, 1, 2)
        proof = approved(first, queue)
        original, split = due(opening, 1), due(queue, 1)
        paid = first.journal.paid
        for bad in (original, split[::-1], split[:1], (split[0]._replace(holes=1), split[1])):
            with self.assertRaises(ValueError):
                refine(first, queue, proof, bad)
            self.assertEqual(first.journal.template, original)
        self.assertEqual(refine(first, queue, proof, split), split)
        self.assertIs(first.journal.paid, paid)
        self.assertEqual((owner.through, owner.image), (42, queue.checkpoint()))
        with self.assertRaises(ValueError):
            plan(original, queue, first, proof, 43, 3)
        candidate = plan(split, queue, first, proof, 43, 3)
        with self.assertRaises(ValueError):
            refine(first, queue, proof, split)
        queue, second = commit(*candidate, current=queue)
        proof = approved(second, queue)
        with self.assertRaises(ValueError):
            refine(second, queue, proof, original)
        staged, _, work = plan(split, queue, second, proof, 44, 8)
        self.assertEqual([r.size for r in due(staged, 1)], [2, 6])
        self.assertEqual((work.joins, staged.cursor), (1, 24))

    def verify(self, receipt, start, first, size):
        rows = []
        for part, grant in receipt.decisions:
            if isinstance(part, _Rider):
                rows.append((part.ticket, part.cit, part.venue, grant))
            else:
                rows.extend((part.ticket+i, part.first+i, part.venue, grant)
                            for i in range(part.size) if not (part.holes >> i) & 1)
        self.assertEqual(rows, [(start+i, first+i, receipt.venue, i < receipt.seats)
                                for i in range(size)])

    def test_every_cut_as_both_predecessor_and_successor(self):
        for offset, joined, same in ((0, 11, False), (4, 12, False),
                                     (0, 21, True), (4, 22, True)):
            opening = follow.separate_opening(offset, joined)
            template = due(opening, 1)
            idle = tuple(r for r in opening.by_id if r.venue != 1)
            period = 1 if same else 3
            queue, receipt = service(Calendar(opening), 42, 1, 0, period=period)
            self.assertTrue(fits(receipt.journal.paid[1], same))
            seen = Counter()
            peak = [0, 0, 0, 0]
            # 97 is coprime to 801. End back at zero. The next eligible
            # geometry is invariant, independent of the previous seat count.
            for n in range(1, 802):
                seats = n*97 % 801
                cursor = queue.cursor
                candidate = plan(template, queue, receipt, approved(receipt, queue),
                                 receipt.step + period, seats)
                work = candidate[2]
                self.assertTrue(fits(work, same))
                queue, receipt = commit(*candidate, current=queue)
                self.assertEqual(queue.cursor, cursor+800)
                self.assertEqual(tuple(r for r in queue.by_id if r.venue != 1), idle)
                self.verify(receipt, cursor, 1, 800)
                seen[seats] += 1
                peak = list(map(max, peak, work[:4]))
            self.assertEqual(seen, Counter(range(801)))
            # Bound even an arbitrary previous/next cutoff pair by summing
            # independent maxima. Charge all old fragments and joins.
            maximum = Work(*peak, work.dates)
            r = 10 if same else 30
            self.assertEqual(maximum[:4], (r, 1 + int(bool(offset)), r-1-int(bool(offset)), r))
            self.assertTrue(fits(maximum, same))
            self.assertFalse(fits(maximum, same, 33-max(maximum.charges(same))))
            if same:
                self.assertEqual(sum(maximum[:4])+16, 46)
            else:
                self.assertFalse(fits(maximum, True))

    def test_nonuniform_residual_keeps_boundaries_and_fails_before_overflow(self):
        for offset, joined in ((0, 11), (4, 12)):
            opening = follow.separate_opening(offset, joined)
            template = due(opening, 1)
            queue, receipt = service(_VisitControl(opening), 42, 1, 2, period=3)
            for i in range(3):
                part, state = receipt.owners[0]
                rows = ((part, state._replace(residual=118)), *receipt.owners[1:])
                changed = approved(receipt, queue, settled=rows)
                saved = queue.checkpoint()
                staged, result, work = plan(template, queue, receipt, changed, receipt.step+3, 3+i)
                self.assertEqual(work[:4], (30+i, 0, 30+i, 31+i))
                self.assertEqual(fits(work, False), i < 2)
                self.assertEqual([s.residual for _, s in result.owners[:2]], [118, 117])
                self.verify(result, queue.cursor, 1, 800)
                self.assertEqual(queue.checkpoint(), saved)
                if i < 2:
                    queue, receipt = commit(staged, result, work, current=queue)
                else:
                    with self.assertRaises(ValueError):
                        commit(staged, result, work, current=queue)
                    with self.assertRaises(ValueError):
                        approved(result, staged)

    def test_separate_prices_no_repayment_or_free_joins(self):
        for offset, joined in ((0, 21), (4, 22)):
            for removed, total in ((0, 46), (1, 52)):
                opening = follow.separate_opening(offset, joined-removed)
                if removed:
                    with self.assertRaisesRegex(ValueError, "future split"):
                        service(Calendar(opening), 42, 1, 2)
                queue, receipt = service(_VisitControl(opening), 42, 1, 2)
                _, _, work = plan(due(opening, 1), queue, receipt, approved(receipt, queue), 43, 3)
                self.assertEqual(sum(work[:4]) + follow.JOINT.ws1, total)
                self.assertEqual(fits(work, True), not removed)
                self.assertEqual(fits(work, True, extra=2), not removed)
                self.assertFalse(fits(work, True, extra=3))
                self.assertFalse(fits(work._replace(joins=-1), True))
                self.assertFalse(fits(work, True, extra=-1))

    def test_unsettled_changed_or_exhausted_never_reissues(self):
        opening = follow.separate_opening(4, 12)
        template = due(opening, 1)
        queue, receipt = service(Calendar(opening), 42, 1, 2, period=3)
        proof = approved(receipt, queue)
        part, state = proof.rows[0]
        saved = queue.checkpoint()
        for invalid in (None, proof._replace(receipt=receipt._replace(step=41)),
                        proof._replace(rows=proof.rows[:-1]),
                        proof._replace(rows=((part, state._replace(rights=0)), *proof.rows[1:])),
                        proof._replace(rows=proof.rows[::-1])):
            with self.assertRaises(ValueError):
                plan(template, queue, receipt, invalid, 45, 3)
        for bad in (template[:-1], (template[0]._replace(holes=0), *template[1:])):
            with self.assertRaises(ValueError):
                plan(bad, queue, receipt, proof, 45, 3)
        with self.assertRaises(ValueError):
            plan(template, queue, receipt, proof, 42, 3)
        high = _Appointments(opening.runs, opening.riders.values(), (1 << 64)-800)
        exhausted, high_receipt = service(_VisitControl(high), 42, 1, 2, period=3)
        with self.assertRaisesRegex(ValueError, "ticket"):
            plan(template, exhausted, high_receipt, approved(high_receipt, exhausted), 45, 3)
        self.assertEqual(queue.checkpoint(), saved)

    def test_pinned_venues_recur_at_distinct_authored_steps(self):
        # All four pools recur every twelve steps. Close and issue at the
        # two preceding real steps, including unrelated future reservations.
        opening = follow.separate_opening(4, 12)
        groups = (1, 2, 3, 4)
        templates = {v: due(opening, v) for v in groups}
        owner = Calendar(opening)
        last = {}
        for venue in groups:
            queue, last[venue] = service(owner, 42+3*venue, venue, 2, period=12)
            self.assertTrue(fits(last[venue].journal.paid[1], False))
        calendar = Counter()
        for cycle in range(1, 5):
            for venue in groups:
                template = templates[venue]
                old = last[venue]
                step = 42+3*venue+12*cycle
                self.assertEqual(step-old.step, 12)
                size = sum(r.size for r in template)
                seats = (3, size, 0, 2)[cycle-1]
                frozen = queue.checkpoint()
                staged, new, work = plan(template, queue, old, approved(old, queue), step, seats)
                self.verify(new, queue.cursor, template[0].first, size)
                self.assertEqual(queue.checkpoint(), frozen)
                for other in groups:
                    if other != venue:
                        self.assertEqual(due(staged, other), due(queue, other))
                for when, cost in zip(range(step-2, step+1), work.charges(False)):
                    calendar[when] += cost
                # Exact compact queue restore. Old receipts remain separate
                # until acknowledged. No issued reservation is overwritten.
                commit(staged, new, work, current=queue)
                queue, last[venue] = _Appointments.restore(staged.checkpoint()), new
        self.assertEqual((len(calendar), max(calendar.values())), (48, 32))
        self.assertTrue(all(follow.admitted(t, follow.reservation(t, n)) for t, n in calendar.items()))
        # A single added notification or simultaneous second pool at this
        # future peak fails the whole reservation, even if step one fits.
        self.assertEqual(calendar[55], 32)
        for extra in (1, 27):
            self.assertFalse(follow.admitted(55, follow.reservation(55, calendar[55]+extra)))

    def test_receipt_and_dates_must_be_the_paid_ones(self):
        opening = follow.separate_opening(4, 12)
        template = due(opening, 1)
        queue, old = service(Calendar(opening), 42, 1, 2, period=3)
        rider = next(pair for pair in old.decisions if isinstance(pair[0], _Rider))
        for bad in (old._replace(seats=800, decisions=tuple((p, False) for p, _ in old.decisions)),
                    old._replace(decisions=old.decisions + (rider,)),
                    old._replace(charge=1), old._replace(step=41)):
            with self.assertRaises(ValueError):
                approved(bad, queue)
        with self.assertRaises(ValueError):
            approved(old, queue, settled=())
        proof = approved(old, queue)
        for step in (43, 44, 46, 1 << 64):
            with self.assertRaises(ValueError):
                plan(template, queue, old, proof, step, 3)
        with self.assertRaises(ValueError):
            plan((template[0]._replace(ticket=-1), *template[1:]), queue, old, proof, 45, 3)
        staged, new, work = plan(template, queue, old, proof, 45, 3)
        self.assertEqual(work, Work(30, 2, 28, 30, (43, 44, 45)))
        self.assertFalse(fits(tuple.__new__(Work, (1,)), True))
        self.assertFalse(fits(work, True))
        self.assertFalse(fits(work._replace(dates=(43, 43, 43)), False))
        for invalid in (work._replace(joins=0), work._replace(dates=(44, 45, 46))):
            with self.assertRaises(ValueError):
                commit(staged, new, invalid, current=queue)
        with self.assertRaises(ValueError):
            approved(new, staged)
        commit(staged, new, work, current=queue)
        with self.assertRaises(ValueError):
            commit(staged, new, work, current=queue)
        with self.assertRaises(ValueError):
            approved(old, queue)

    def test_founding_dates_must_stay_disjoint_across_cycles(self):
        opening = follow.separate_opening(4, 12)
        owner = Calendar(opening)
        service(owner, 45, 1, 2, period=12)
        paid = owner.image, owner.through, owner.due.copy()
        # No initial overlap at 46..48, but period 3 repeats at 55..57.
        for step, period in ((48, 3), (56, 12), (60, 12)):
            with self.assertRaises(ValueError):
                service(owner, step, 2, 2, period=period)
            self.assertEqual((owner.image, owner.through, owner.due), paid)
        with self.assertRaises(ValueError):
            service(Calendar(opening), (1<<64)-12, 1, 2, period=12)
        service(owner, 48, 2, 2, period=12)

    def test_stale_pool_cannot_overwrite_fresh_tickets(self):
        opening = follow.separate_opening(4, 12)
        t1, t2 = due(opening, 1), due(opening, 2)
        owner = Calendar(opening)
        queue, a = service(owner, 45, 1, 2, period=12)
        queue, b = service(owner, 48, 2, 2, period=12)
        with self.assertRaises(ValueError):
            service(owner, 51, 1, 2, period=12)
        first = plan(t1, queue, a, approved(a, queue), 57, 3)
        second = plan(t2, queue, b, approved(b, queue), 60, 3)
        with self.assertRaises(ValueError):
            commit(*second, current=queue)  # cannot overtake a known earlier service
        actual, _ = commit(*first, current=queue)
        for stale in (queue, _Appointments.restore(queue.checkpoint()), actual):
            with self.assertRaises(ValueError):
                commit(*second, current=stale)
        with self.assertRaises(ValueError):
            approved(b, queue)
        self.assertEqual(owner.image, actual.checkpoint())
        updated = plan(t2, actual, b, approved(b, actual), 60, 3)
        final, _ = commit(*updated, current=actual)
        self.assertEqual(due(final, 1), due(actual, 1))
        self.assertEqual((due(final, 1)[0].ticket, due(final, 2)[0].ticket, final.cursor),
                         (2048, 2848, 3264))


if __name__ == "__main__":
    unittest.main()

