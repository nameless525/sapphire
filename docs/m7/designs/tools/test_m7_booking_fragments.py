"""Permanent WS1 owner boundaries and temporary booking cutoffs.

Use the existing calendar, tickets and operator charges. No rider rejoins a
run. A temporary split can close only after both parts have settled to the
same ordinary state, and still pays a join. This is a service-count fixture.
"""
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_booking_cycle as cycle
    from .experiments.world import _Appointments, _Rider, _Run, _reserve
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_booking_cycle as cycle
    from experiments.world import _Appointments, _Rider, _Run, _reserve


envelope = cycle.envelope


def renew(current, receipt, seats, *, settled=None, extra=0, final=None):
    """Reserve the recurring suffix before accepting a new divergence.

    The settlement certificate is the actual paid post-service partition.
    Preserve a new boundary if states on its two sides differ. Also keep
    original interleaving cuts so future tickets begin on those riders.
    Never shorten a permanent partition, even after later convergence.
    """
    journal, rows = cycle.settlement(receipt, current, settled)
    if receipt.venue in journal.owner.closing:
        raise ValueError("pending final settlement")
    if journal.proposal is not None and journal.release[2] == journal.owner.through:
        raise ValueError("active booking proposal")
    template = cycle.permanent(journal.template, receipt, rows)
    step = receipt.step + journal.period
    if any(cycle.dates(when, period)[0] <= step
           for venue, (when, period) in journal.owner.due.items() if venue != receipt.venue):
        raise ValueError("out-of-order calendar")
    # Validate each descriptor and the cumulative cursor before pinning
    # a permanent refinement. Only individual runs have the 1,024-ID cap.
    end = current.cursor
    for run in template:
        end = _reserve(end, run.size)
    if type(seats) is not int or not 0 <= seats <= end-current.cursor:
        raise ValueError("unsupported seat count")
    bound = envelope(template, step, journal.period, join_at_issue=journal.owner.join_at_issue)
    if not cycle.fits(bound, journal.period == 1, extra):
        raise ValueError("unfunded future split")
    # Include the next full ticket interval after today's fresh issue.
    if final is None:
        cycle.reserve(current, journal, template, step+journal.period, end, extra)
    else:
        if (final is not journal.owner.final.get(receipt.venue) or extra != final.other
                or bound.serve > final.allowance):
            raise ValueError("unfunded closing service")
        cycle.reserve(current, journal, template, step, current.cursor, extra)
    # Hold new acknowledgement, refinement and proposal together until the
    # serialized owner accepts the final comparison. A late refusal must
    # also retain any acknowledgement already pinned before this attempt.
    owner = journal.owner
    pins = owner._journals[journal]
    try:
        proof = cycle.approved(receipt, current, settled=settled)
        if template is not pins[0]:
            template = cycle.refine(receipt, current, proof, template)
        proposal = cycle.plan(template, current, receipt, proof, step, seats)
        if any(n > cap for n, cap in zip(proposal[2][:4], bound[:4])):
            raise ValueError("uncovered work")
        return cycle.commit(*proposal, current=current, extra=extra, final=final)
    finally:
        # Only a completed installation replaces the writer's paid pair.
        # Roll back private work on the original writer, even if a reader
        # replaced or deleted the journal's owner during this attempt.
        if owner._journals[journal][2] is pins[2]:
            journal.owner = owner
            (journal.template, journal.period, journal.paid,
             journal.release, journal.proposal, _) = pins
            owner._journals[journal] = pins


def retire(current, receipt, final, *, settled):
    """Last-reader confirmation in the original pool's prepaid retirement slot."""
    if settled is None:
        raise ValueError("missing final settlement")
    journal, rows = cycle.settlement(receipt, current, settled)
    calendar, venue = journal.owner, receipt.venue
    closing = calendar.closing.get(venue)
    if (closing is None or closing[0] is not final or closing[1] != receipt.charge
            or final.settlement <= calendar.through
            or any(cycle.dates(t, p)[0] <= final.settlement for t,p in calendar.due.values())
            or any(other.settlement < final.settlement for other,_ in calendar.closing.values())
            or not cycle.follow.admitted(final.settlement, cycle.follow.reservation(
                final.settlement, receipt.charge + final.other))):
        raise ValueError("unpaid or out-of-order final settlement")
    calendar.closed[venue] = final, receipt.charge, rows
    del calendar.closing[venue]
    calendar.through = final.settlement
    calendar._cut = calendar._snapshot()
    return receipt.charge


def opening(offset, joined, period=3, *, extra=0):
    queue = cycle.follow.separate_opening(offset, joined)
    return cycle.service(cycle.Calendar(queue), 42, 1, 2, period=period, extra=extra)


def changed_prefix(receipt, n):
    """Confirm one different residual on the just-completed ordinary prefix."""
    stop = receipt.owners[0][0].first + receipt.seats
    return tuple((r, state._replace(residual=n) if r.first+r.size == stop else state)
                 for r, state in receipt.owners)


class PermanentBoundaries(unittest.TestCase):
    def test_last_ticket_or_date_can_honor_the_prepaid_final_visit(self):
        top = (1 << 64)-1
        for cursor, step in ((top-1,42), (1,top-2)):
            owner = cycle.Calendar(_Appointments([_Run(1,1,0)], [], cursor))
            queue, old = cycle.service(owner, step, 1, 1)
            final = owner.final[1]
            self.assertEqual(final, cycle.FinalService(step+1, step+2, 32, 0))
            before = owner._cut
            with self.assertRaises(ValueError):
                renew(queue, old, 1)
            with self.assertRaisesRegex(ValueError, "closing"):
                renew(queue, old, 1, final=final._replace())
            owner.final[1] = final._replace()
            with self.assertRaisesRegex(ValueError, "changed calendar"):
                renew(queue, old, 1, final=owner.final[1])
            owner.final[1] = final
            self.assertEqual(owner._cut, before)
            fresh, last = renew(queue, old, 1, final=final)
            cycle.BookingCycle.verify(self, last, cursor, 1, 1)
            self.assertEqual((fresh.cursor, last.step, owner.due), (cursor+1, step+1, {}))
            self.assertEqual(last.journal.paid[1][:4], (2,0,2,2))
            self.assertEqual(owner.closing, {1:(final,2)})
            for bad in (None, (), ((last.owners[0][0], cycle.FOUNDING._replace(rights=0)),)):
                with self.assertRaises(ValueError):
                    retire(fresh, last, final, settled=bad)
            with self.assertRaises(ValueError):
                renew(fresh, last, 1)
            self.assertEqual(retire(fresh, last, final, settled=last.owners), 2)
            self.assertEqual((owner.through, owner.closed, owner.closing),
                             (step+2, {1:(final,2,last.owners)}, {}))
            with self.assertRaises(ValueError):
                retire(fresh, last, final, settled=last.owners)
            with self.assertRaises(ValueError):
                cycle.service(owner, step+3, 1, 1)

    def test_closing_cannot_overtake_the_other_venue_or_lose_its_tickets(self):
        top = (1 << 64)-1
        owner = cycle.Calendar(_Appointments([_Run(1,2,0), _Run(3,2,2,2)], [], top-4))
        queue, one = cycle.service(owner, 45, 1, 2, period=12)
        queue, two = cycle.service(owner, 48, 2, 2, period=12)
        a, b = owner.final[1], owner.final[2]
        queue, first = renew(queue, one, 1, final=a)
        with self.assertRaisesRegex(ValueError, "out-of-order"):
            retire(queue, first, a, settled=first.owners)
        queue, second = renew(queue, two, 1, final=b)
        self.assertEqual((queue.cursor, owner.due), (top, {}))
        with self.assertRaisesRegex(ValueError, "out-of-order"):
            retire(queue, second, b, settled=second.owners)
        self.assertEqual(retire(queue, first, a, settled=first.owners), 3)
        self.assertEqual(retire(queue, second, b, settled=second.owners), 3)
        self.assertEqual((owner.through, owner.closing), (70, {}))

    def test_last_representable_dates_hold_the_paid_state_on_expiry(self):
        top = (1 << 64)-1
        for period in (1, 3, 12):
            calendar = cycle.Calendar(_Appointments([_Run(1, 2, 0)], [], 2))
            queue, old = cycle.service(calendar, top-3*period, 1, 1, period=period)
            queue, old = renew(queue, old, 1)
            pins = calendar._journals[old.journal]
            with self.assertRaisesRegex(ValueError, "exhausted service calendar"):
                renew(queue, old, 1)
            self.assertIs(calendar._journals[old.journal], pins)
            self.assertEqual((calendar.through, calendar.due, queue.cursor),
                             (top-2*period, {1:(top-period, period)}, 4))

    def test_direct_acknowledgement_and_refinement_cannot_strand_the_next_date(self):
        queue, old = opening(4, 22, period=1, extra=2)
        journal = old.journal
        pins = journal.owner._journals[journal]
        with self.assertRaisesRegex(ValueError, "future split"):
            cycle.approved(old, queue, settled=changed_prefix(old, 118))
        self.assertIs(journal.owner._journals[journal], pins)
        proof = cycle.approved(old, queue)
        pins = journal.owner._journals[journal]
        with self.assertRaisesRegex(ValueError, "future split"):
            cycle.refine(old, queue, proof, cycle.due(queue, 1))
        self.assertIs(journal.owner._journals[journal], pins)
        _, new = renew(queue, old, 4, extra=2)
        self.assertEqual(new.journal.paid[1][:4], (10, 1, 9, 10))

    def test_direct_service_cannot_erase_a_paid_difference_after_convergence(self):
        queue, old = opening(0, 23, period=1)
        basis = old.journal.template
        proof = cycle.approved(old, queue, settled=changed_prefix(old, 118))
        plan = cycle.plan(basis, queue, old, proof, 43, 4)
        queue, new = cycle.commit(*plan, current=queue)
        self.assertEqual(tuple(r.first for r in new.journal.template), (1, 3, 769))
        equal = tuple((r, cycle.FOUNDING) for r, _ in new.owners)
        release = cycle.approved(new, queue, settled=equal)
        with self.assertRaisesRegex(ValueError, "stale occurrence"):
            cycle.plan(basis, queue, new, release, 44, 5)
        _, next_visit = renew(queue, new, 5, settled=equal)
        self.assertEqual(tuple(r.first for r in next_visit.journal.template), (1, 3, 769))

    def test_every_mask_and_cut_preserves_excluded_singletons(self):
        for size in range(1, 7):
            for mask in range(1 << size):
                riders = tuple(_Rider(i+1, i) for i in range(size) if mask >> i & 1)
                opening = _Appointments([_Run(1, size, 0, holes=mask)], riders, size)
                queue, old = cycle.service(cycle.Calendar(opening), 42, 1, size, period=3)
                expected = tuple(sorted({1, *(r.cit for r in riders)}))
                for seats in range(size+1):
                    cursor = queue.cursor
                    queue, new = renew(queue, old, seats)
                    work = new.journal.paid[1]
                    self.assertEqual(tuple(r.first for r in new.journal.template), expected)
                    self.assertEqual(work.settle, old.charge)
                    self.assertEqual(work.issue, 1+len(expected)+len(riders))
                    self.assertEqual(work.serve, 1+len(new.owners)+len(riders))
                    cycle.BookingCycle.verify(self, new, cursor, 1, size)
                    old = new

    def test_founding_visit_must_afford_its_successor_before_publication(self):
        queue = cycle.follow.separate_opening(0, 18)
        owner = cycle.Calendar(queue)
        # Today's 15 + 16 + 16 fits. The next 16 + 1 + 15 + 16 + 16 cannot.
        today = cycle.Work(0, 0, cycle.issue_price(queue, 1), queue.quote(2)[3], (42,)*3)
        bound = envelope(cycle.due(queue, 1), 43, 1)
        self.assertEqual((sum(today[:4])+16, sum(bound[:4])+16), (47, 64))
        self.assertTrue(cycle.fits(today, True))
        with self.assertRaisesRegex(ValueError, "future split"):
            opening(0, 18, period=1)
        with self.assertRaisesRegex(ValueError, "future split"):
            cycle.service(owner, 42, 1, 2)
        self.assertEqual((owner.image, owner.through, owner.due, owner._journals),
                         (queue.checkpoint(), -1, {}, {}))
        # A different opening fits with two other charges. A third fails.
        with self.assertRaisesRegex(ValueError, "future split"):
            opening(4, 22, period=1, extra=3)
        opening(4, 22, period=1, extra=2)
        # The rejected visit left the original calendar unassigned.
        actual, first = cycle.service(owner, 42, 1, 2, period=3)
        _, second = renew(actual, first, 3)
        self.assertEqual(second.journal.paid[1], bound._replace(dates=(43, 44, 45)))

    def test_no_loose_partition_stale_acknowledgement_or_proposal_replacement(self):
        queue, old = opening(4, 22, period=1)
        journal = old.journal
        owner = journal.owner
        proof = cycle.approved(old, queue)
        expected = cycle.permanent(journal.template, old, proof.rows)
        self.assertEqual(tuple(r.first for r in expected), (1, 737, 769, 773))
        pins = owner._journals[journal]
        for key in ("ticket", "holes", "first", "size", "venue"):
            changed = expected[0]._replace(**{key: getattr(expected[0], key)+1})
            with self.assertRaisesRegex(ValueError, "refinement"):
                cycle.refine(old, queue, proof, (changed, *expected[1:]))
            self.assertIs(owner._journals[journal], pins)
        with self.assertRaisesRegex(ValueError, "refinement"):
            cycle.refine(old, queue, proof._replace(rows=old.owners), expected)
        with self.assertRaisesRegex(ValueError, "changed settlement"):
            renew(queue, old, 4, settled=changed_prefix(old, 119))
        self.assertIs(owner._journals[journal], pins)
        # Even a fully normalized template cannot supersede an active plan.
        cycle.refine(old, queue, proof, expected)
        proposal = cycle.plan(expected, queue, old, proof, 43, 3)
        pins = owner._journals[journal]
        with self.assertRaisesRegex(ValueError, "active booking proposal"):
            renew(queue, old, 4)
        self.assertIs(owner._journals[journal], pins)
        _, result = cycle.commit(*proposal, current=queue, extra=2)
        self.assertEqual((result.step, result.seats), (43, 3))

    def test_late_refusal_preserves_prior_acknowledgement_and_paid_journal(self):
        for approved in (False, True):
            queue, old = opening(4, 22, period=1)
            journal = old.journal
            owner = journal.owner
            if approved:
                cycle.approved(old, queue)
            pins = owner._journals[journal]
            with patch.object(cycle, "forecast", side_effect=ValueError("late denial")):
                with self.assertRaisesRegex(ValueError, "late denial"):
                    renew(queue, old, 3, extra=2)
            self.assertIs(owner._journals[journal], pins)
            self.assertIs(cycle._journal(old, queue), journal)
            self.assertEqual((owner.image, owner.through, owner.due), (queue.checkpoint(), 42, {1: (43, 1)}))
            _, result = renew(queue, old, 3, extra=2)
            self.assertEqual(result.journal.paid[1][:4], (10, 1, 9, 10))

    def test_disjoint_pools_cannot_promise_the_same_last_link_or_tickets(self):
        top = (1 << 64)-1
        for idle, cursor, reason in ((1021, 2048, "future descriptor"), (0, top-3, "ticket")):
            # The two two-person pools are both fully served today. Either
            # can split or use two tickets independently on its next date.
            runs = [_Run(1, 2, 0), _Run(3, 2, 2, 2)] + [
                _Run(5+i, 1, 4+i, 3) for i in range(idle)]
            owner = cycle.Calendar(_Appointments(runs, [], cursor))
            queue, _ = cycle.service(owner, 45, 1, 2, period=12)
            frozen = owner.image, owner.through, owner.due.copy(), owner._journals.copy()
            with self.assertRaisesRegex(ValueError, reason):
                cycle.service(owner, 48, 2, 2, period=12)
            self.assertEqual((owner.image, owner.through, owner.due, owner._journals), frozen)
            self.assertEqual(queue.cursor, cursor)

    def test_invalid_capacity_does_not_acknowledge_or_refine(self):
        queue, receipt = opening(4, 12)
        journal = receipt.journal
        snapshot = vars(journal).copy(), journal.owner.image
        for seats in (-1, True, 1.0, 801):
            with self.assertRaisesRegex(ValueError, "seat count"):
                renew(queue, receipt, seats, settled=changed_prefix(receipt, 118))
            self.assertEqual((vars(journal), journal.owner.image), snapshot)
        # An invalid request cannot pin the proposed residual.
        _, new = renew(queue, receipt, 3, settled=changed_prefix(receipt, 119))
        self.assertEqual(new.owners[0][1].residual, 119)

    def test_reserve_future_split_with_every_idle_link_pinned(self):
        def full(size, idle, owner_type=cycle.Calendar):
            runs = [_Run(1, size, 0)] + [_Run(i, 1, i, 2) for i in range(10, 10+idle)]
            owner = owner_type(_Appointments(runs, [], 10+idle))
            return cycle.service(owner, 42, 1, min(2, size))

        # Either one ordinary run or two refined runs occupy the last
        # available slot before today's full booking. Both can split later.
        with self.assertRaisesRegex(ValueError, "future descriptor"):
            full(2, 1023)
        for size, idle, owner_type in ((2, 1023, cycle._VisitControl), (3, 1022, cycle.Calendar)):
            queue, receipt = full(size, idle, owner_type)
            journal = receipt.journal
            frozen = vars(journal).copy(), journal.owner.image
            with self.assertRaisesRegex(ValueError, "future descriptor"):
                renew(queue, receipt, size, settled=changed_prefix(receipt, 118))
            self.assertEqual((vars(journal), journal.owner.image), frozen)
        # A singleton never splits. With one spare slot, an ordinary cut
        # may repeatedly use it after the preceding temporary cut retires.
        queue, receipt = full(1, 1023)
        queue, receipt = renew(queue, receipt, 1)
        self.assertEqual(len(queue.runs), 1024)
        queue, receipt = full(2, 1022)
        for seats in (2, 1, 1, 2):
            queue, receipt = renew(queue, receipt, seats)
            self.assertEqual(len(queue.runs), 1023 + (seats == 1))

    def test_multi_run_refinement_preflights_the_last_ticket(self):
        runs = [_Run(1, 1024, 0), _Run(1025, 3, 1024, holes=1)]
        rider = _Rider(1025, 1024)
        top = (1 << 64)-1
        for cursor in ((1 << 32)-1024, top-2054, top-1027, top-1026):
            opening = _Appointments(runs, [rider], cursor)
            owner = cycle.Calendar(opening)
            if cursor == top-1026:
                with self.assertRaisesRegex(ValueError, "ticket reservation"):
                    cycle.service(owner, 42, 1, 2)
                owner = cycle._VisitControl(opening)
            queue, old = cycle.service(owner, 42, 1, 2)
            rows = changed_prefix(old, 118)
            journal = old.journal
            before = (owner.image, owner.through, journal.template, journal.paid)
            if cursor >= top-1027:
                # Fail either today's issuance or the next promised visit.
                with self.assertRaisesRegex(ValueError, "ticket reservation"):
                    renew(queue, old, 1026, settled=rows)
                self.assertEqual((owner.image, owner.through, journal.template, journal.paid), before)
                self.assertIsNone(journal.proposal)
                self.assertIsNone(journal.release)
                continue
            with self.assertRaisesRegex(ValueError, "seat count"):
                renew(queue, old, 1028, settled=rows)
            self.assertEqual((owner.image, owner.through, journal.template, journal.paid), before)
            queue, paid = renew(queue, old, 1026, settled=rows)
            self.assertEqual(queue.cursor, cursor+1027)
            self.assertEqual(queue.riders[1025].ticket, cursor+1024)
            self.assertEqual([r.size for r in journal.template], [2, 1022, 3])
            self.assertEqual([s.residual for _, s in paid.owners], [118, 117, 117, 117])
            cycle.BookingCycle.verify(self, paid, cursor, 1, 1027)
            if queue.cursor == top-1027:
                # The current visit alone could consume the last ticket.
                with self.assertRaisesRegex(ValueError, "ticket reservation"):
                    renew(queue, paid, 1024)
                self.assertEqual((owner.through, owner.due), (43, {1: (44, 1)}))
            else:
                again, second = renew(_Appointments.restore(owner.image), paid, 1024)
                self.assertEqual(again.cursor, cursor+2054)
                cycle.BookingCycle.verify(self, second, cursor+1027, 1, 1027)
        # Preserve the scalar positive endpoint as a one-visit control.
        last = cycle._VisitControl(_Appointments(runs, [rider], top-1027))
        queue, old = cycle.service(last, 42, 1, 2)
        proof = cycle.approved(old, queue, settled=changed_prefix(old, 118))
        template = cycle.refine(old, queue, proof, cycle.due(queue, 1))
        final = cycle.plan(template, queue, old, proof, 43, 1026)
        closed, paid = cycle.commit(*final, current=queue)
        self.assertEqual(closed.cursor, top)
        cycle.BookingCycle.verify(self, paid, top-1027, 1, 1027)

    def verify(self, receipt, first_ticket, riders, residuals):
        # Expand the authoritative owner image independently from the paid
        # decisions, including ticket order and all original individual IDs.
        individual = {p.cit for p, _ in receipt.decisions if isinstance(p, _Rider)}
        self.assertEqual(individual, riders)
        values = {}
        for run, state in receipt.owners:
            self.assertEqual(state._replace(residual=117), cycle.FOUNDING)
            for i in range(run.size):
                if not (run.holes >> i) & 1:
                    values[run.first+i] = state.residual
        self.assertEqual(values, residuals)
        cycle.BookingCycle.verify(self, receipt, first_ticket, 1, 800)

    def test_original_divergent_cut_no_longer_accumulates_splits(self):
        for offset, joined in ((0, 11), (4, 12)):
            queue, old = opening(offset, joined)
            riders = {r.cit for r in queue.riders.values() if r.venue == 1}
            self.assertEqual(len(riders), 14)
            expected = {i: 118 if i == 2 else 117 for i in range(1, 801) if i not in riders}
            pinned = cycle.due(queue, 1)
            self.assertEqual(len(pinned), 15)
            unrelated = tuple(r for r in queue.by_id if r.venue != 1)
            peaks = [0] * 4
            # Include 2 -> 3 -> 4 -> 5, the old failing history. Next
            # cover every possible cutoff once, including no seats at all.
            for i, seats in enumerate((3, 4, 5, *range(801))):
                before, cursor = old, queue.cursor
                settlement = changed_prefix(old, 118) if i == 0 else None
                queue, old = renew(queue, old, seats, settled=settlement)
                if i == 0:
                    self.assertEqual(before.owners[0][1].residual, 117)
                self.assertEqual(old.journal.template, pinned)
                self.assertEqual(tuple(r for r in queue.by_id if r.venue != 1), unrelated)
                self.assertEqual(queue.cursor, cursor+800)
                self.verify(old, cursor, riders, expected)
                paid, work = old.journal.paid
                self.assertIs(paid, old)
                self.assertEqual(work.settle, before.charge)
                self.assertEqual(work.joins, len(before.owners)-15)
                peaks = list(map(max, peaks, work[:4]))
                if seats in (0, 4, 799):
                    queue = _Appointments.restore(queue.checkpoint())
            self.assertEqual(peaks, [31, 1, 30, 31])
            self.assertEqual(len(old.journal.template), 15)

    def test_tight_permanent_bounds_with_uneven_lengths(self):
        # The first 24 compatible groups were authored together. The two
        # openings retain their respective two or three original riders.
        for offset, period, limit in ((0, 3, 27), (4, 3, 26), (0, 1, 6), (4, 1, 5)):
            queue, old = opening(offset, 23, period)
            riders = {r.cit for r in queue.riders.values() if r.venue == 1}
            self.assertEqual(riders, {1, 769} if not offset else {1, 769, 773})
            self.assertEqual(limit + len(riders), 29 if period == 3 else 8)
            expected = {i: 117 for i in range(1, 801) if i not in riders}
            # Keep every divergent boundary. Alternate short and long
            # portions, leaving a long span that can always split again.
            first = 1
            for n in range(1, limit+1):
                value = 117+n
                stop = old.seats
                for i in range(first, stop+1):
                    if i not in riders:
                        expected[i] = value
                first = stop+1
                cursor = queue.cursor
                queue, old = renew(queue, old, stop+1+(n % 5)**2,
                                   settled=changed_prefix(old, value))
                self.verify(old, cursor, riders, expected)
                if len(old.journal.template) == limit:
                    break
            template = old.journal.template
            self.assertEqual(len(template), limit)
            self.assertGreater(max(r.size for r in template), 400)
            # Two successive partial cuts attain all independent maxima.
            queue, old = renew(queue, old, 600)
            queue, old = renew(queue, old, 601)
            work = old.journal.paid[1]
            self.assertEqual(work, envelope(template, old.step, period))
            self.assertEqual(max(work.charges(period == 1))+16, 48 if period == 3 else 46)
            self.verify(old, queue.cursor-800, riders, expected)
            # An extra permanent split is unsafe even if this particular
            # proposed visit has no contenders crossing the last seat.
            more = envelope(cycle.due(queue, 1), old.step+period, period)
            self.assertEqual(max(more.charges(period == 1))+16, 49)
            snapshot = old.journal.owner.image, old.journal.paid, old.journal.template
            with self.assertRaisesRegex(ValueError, "future split"):
                renew(queue, old, 800, settled=changed_prefix(old, 250))
            self.assertEqual((old.journal.owner.image, old.journal.paid, old.journal.template), snapshot)

    def test_settlement_and_integer_limits_remain_binding(self):
        queue, old = opening(4, 12)
        template = old.journal.template
        with self.assertRaisesRegex(ValueError, "unpartitioned"):
            envelope(template, 45, 3)
        rows = changed_prefix(old, 118)
        for invalid in (old._replace(seats=3), old._replace(charge=1)):
            with self.assertRaises(ValueError):
                renew(queue, invalid, 3, settled=rows)
        with self.assertRaises(ValueError):
            renew(queue, old, 3, settled=rows[:-1])
        other, competing = opening(4, 12)
        with self.assertRaisesRegex(ValueError, "future split"):
            renew(other, competing, 800, settled=changed_prefix(competing, 118), extra=1)
        queue, fresh = renew(queue, old, 3, settled=rows)
        self.assertEqual(fresh.journal.paid[1].joins, 0)
        with self.assertRaises(ValueError):
            renew(queue, old, 4, settled=rows)
        # Equal values later still leave the durable ownership break.
        converged = tuple((r, cycle.FOUNDING) for r, _ in fresh.owners)
        queue, fresh = renew(queue, fresh, 4, settled=converged)
        self.assertEqual(fresh.journal.template[0].size, 2)
        self.assertEqual(fresh.journal.paid[1].joins, 1)

    def test_zero_splittable_members_and_first_over_budget(self):
        # One ordinary ID, a fully excluded singleton and one ordinary
        # member following a rider. None can require a capacity split.
        tiny = _Appointments([_Run(1, 1, 0), _Run(2, 1, 1, holes=1), _Run(3, 2, 2, holes=1)],
                             [_Rider(2, 1), _Rider(3, 2)], 4)
        queue, old = cycle.service(cycle.Calendar(tiny), 42, 1, 1)
        for seats in (0, 2, 3, 1, 4):
            queue, old = renew(queue, old, seats)
            self.assertEqual(old.journal.paid[1][:4], (6, 0, 6, 6))
        # Independently drive actual scalar settlement and issuance through
        # the first unsupported count, without our prospective bound.
        for count, period in ((30, 3), (9, 1)):
            runs = [_Run(1+3*i, 3, 3*i) for i in range(count)]
            base = _Appointments(runs, [], 3*count)
            with self.assertRaisesRegex(ValueError, "future split"):
                cycle.service(cycle.Calendar(base), 42, 1, 2, period=period)
            queue, old = cycle.service(cycle._VisitControl(base), 42, 1, 2, period=period)
            proof = cycle.approved(old, queue)
            proposal = cycle.plan(tuple(runs), queue, old, proof, 42+period, 5)
            work = proposal[-1]
            self.assertEqual(work, envelope(runs, 42+period, period))
            self.assertEqual(max(work.charges(period == 1))+16, 49)
            with self.assertRaisesRegex(ValueError, "unpaid"):
                cycle.commit(*proposal, current=queue)

    def test_four_venues_retain_separate_states_and_ticket_ranges(self):
        owner = cycle.Calendar(cycle.follow.separate_opening(4, 12))
        receipts = {}
        for venue in range(1, 5):
            queue, receipts[venue] = cycle.service(owner, 42+3*venue, venue, 2, period=12)
        peak = 0
        for wave, seats in enumerate((3, 4, 5, 100, 0)):
            for venue in range(1, 5):
                old = receipts[venue]
                settled = changed_prefix(old, 117+venue) if not wave else None
                cursor = queue.cursor
                queue, new = renew(queue, old, seats, settled=settled)
                self.assertEqual(new.step, old.step+12)
                self.assertEqual(new.owners[0][1].residual, 117+venue)
                self.assertEqual(new.owners[0][0].ticket, cursor)
                self.assertEqual(queue.cursor, cursor+(800 if venue == 1 else 416))
                for other, previous in receipts.items():
                    if other != venue:
                        self.assertEqual(cycle.due(queue, other), tuple(r for r, _ in previous.owners))
                peak = max(peak, *new.journal.paid[1].charges(False))
                receipts[venue] = new
                queue = _Appointments.restore(owner.image)
        self.assertEqual(peak+16, 48)


if __name__ == "__main__":
    unittest.main()
