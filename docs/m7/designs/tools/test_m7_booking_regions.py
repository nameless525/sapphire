"""Fresh D24 calendar with a join paid immediately before fresh issuance.

Run python3 -ISB designs/tools/test_m7_booking_regions.py. A serialized
operator and service projection. The confirmed calendar, receipts and peer
inputs require external backing. No engine, codec, WU or timing claim.
"""
from copy import deepcopy
from pathlib import Path
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_booking_fragments as bookings
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_booking_fragments as bookings


c = bookings.cycle
limits = c.follow.limits
PROFILE = ("MC", 48)
ROSTERS = (("ML", "DH"), ("DH",), ("DH", "MH"), ("DH", "ML", "DL"))
FIRST = c.EIGHT_HOURS//2


class Request(NamedTuple):
    writer: c.Calendar
    through: int
    generation: int
    peers: tuple
    profile: tuple
    venue: int
    step: int
    seats: int
    rows: tuple
    cuts: tuple


def inputs(old, generation, peers, seats, rows):
    """One trusted input frontier. Both supply and competing owners can change."""
    writer = old.journal.owner
    step, period = writer.due[old.venue]
    extra = writer.final[old.venue].other
    cuts = tuple((t, c.follow.reservation(t, extra)) for t in c.dates(step, period))
    return Request(writer, writer.through, generation, peers, PROFILE, old.venue, step, seats, rows, cuts)


def publish(queue, old, quoted, live):
    """Check actual peer and service cuts *before* any new settlement pin.

    The fresh reads and the old receipt are supplied by independent owners
    under one writer fence. This fixture has no speculative service.
    """
    if (type(live) is not Request or len(live) != len(Request._fields)
            or not c.exact(quoted, live) or not c.exact(live.profile, PROFILE)
            or type(live.generation) is not int or not 0 < live.generation < 1 << 64
            or live.rows is None):
        raise ValueError("changed regional request")
    journal, rows = c.settlement(old, queue, live.rows)
    owner = journal.owner
    if (live.writer is not owner or type(owner) is not c.Calendar or not owner.join_at_issue
            or journal.period != c.EIGHT_HOURS or old.venue not in owner.due
            or not c.exact((live.through, live.venue, live.step),
                           (owner.through, old.venue, owner.due[old.venue][0]))
            or live.step != FIRST+(live.generation-1)*c.EIGHT_HOURS+3*(old.venue-1)
            or type(live.cuts) is not tuple or len(live.cuts) != 3):
        raise ValueError("stale regional calendar")
    template = c.permanent(journal.template, old, rows)
    work = c.envelope(template, live.step, journal.period, join_at_issue=True)
    extra = owner.final[old.venue].other
    for record, when, price in zip(live.cuts, work.dates, work.charges(False)):
        group = c.follow.JOINT._replace(ws1=c.follow.JOINT.ws1+price)
        if (type(record) is not tuple or len(record) != 2 or not c.exact(record[0], when)
                or not limits.fits(live.peers, when, group, record[1], frozen=live.profile)
                or record[1].other.ws1 < extra):
            raise ValueError("unfunded regional service")
    return bookings.renew(queue, old, live.seats, settled=rows, extra=extra)


def _oracle(receipt, start, first, states, riders):
    """Expand each receipt independently, including denied riders and residuals."""
    count = 0
    owner = iter(receipt.owners)
    for part, accepted in receipt.decisions:
        if part.venue != receipt.venue:
            raise ValueError("crossed venue")
        if type(part) is c._Rider:
            if part.cit not in riders or not part.pending:
                raise ValueError("wrong exception")
            entries = ((part.cit, part.ticket),)
        else:
            run, state = next(owner)
            if part != run or state._replace(residual=117) != c.FOUNDING:
                raise ValueError("changed fragment")
            entries = []
            for offset in range(part.size):
                cit = part.first+offset
                if bool(part.holes >> offset & 1) != (cit in riders):
                    raise ValueError("wrong ownership")
                if cit not in riders:
                    if states[cit-first] != state.residual:
                        raise ValueError("lost residual")
                    entries.append((cit, part.ticket+offset))
            if not entries and accepted is not False:
                raise ValueError("granted empty fragment")
        for cit, ticket in entries:
            if cit != first+count or ticket != start+count or accepted is not (count < receipt.seats):
                raise ValueError("wrong grant, denial or ticket")
            count += 1
    if count != len(states) or next(owner, None) is not None or receipt.charge != len(receipt.decisions)+1:
        raise ValueError("missing booking")


def regional():
    """Three bursts a day for four weeks at constant 1x, never move a due date."""
    opening = c.follow.separate_opening(4, 12)
    cursor = (1 << 32)-401
    queue = c._Appointments(opening.runs, opening.riders.values(), cursor)
    owner = c.Calendar(queue, join_at_issue=True)
    visits = {}
    states = {v: [117]*(800 if v == 1 else 416) for v in range(1, 5)}
    riders = set(queue.riders)
    refusal = changes = decisions = full = paid = 0
    maximum = [0, 0, 0]
    for wave in range(84):
        if wave:
            # Authoritative journals stay pinned across a queue reload.
            queue = c._Appointments.restore(owner.image)
        for v, residuals in states.items():
            at = FIRST + wave*c.EIGHT_HOURS + 3*(v-1)
            first = 1 if v == 1 else 801+416*(v-2)
            width = len(residuals)
            if not wave:
                queue, new = c.service(owner, at, v, 2, period=c.EIGHT_HOURS)
                start = first-1
            else:
                old = visits[v]
                start = cursor
                # Keep 2 and 4 new permanent differences respectively.
                amend = wave <= (2 if v == 1 else 4)
                rows = bookings.changed_prefix(old, 117+wave) if amend else old.owners
                seats = wave+2 if wave <= 5 else (0, width, 1, width-1,
                        (wave*97+v) % width, 7, width//2)[wave % 7]
                request = inputs(old, wave+1, ROSTERS[wave % len(ROSTERS)], seats, rows)
                if not amend and len(old.owners) > len(old.journal.template):
                    # A new residual at this interior FIFO cut would make
                    # the next arbitrary seat supply unsafe, even at zero today.
                    bad = request._replace(rows=bookings.changed_prefix(old, 250))
                    pins = owner._journals[old.journal]
                    before = owner._cut
                    try:
                        publish(queue, old, bad, bad)
                    except ValueError as error:
                        if (str(error) != "unfunded regional service" or owner._cut is not before
                                or owner._journals[old.journal] is not pins):
                            raise
                        refusal += 1
                    else:
                        raise ValueError("accepted excess regional change")
                queue, new = publish(queue, old, request, inputs(old, wave+1, request.peers, seats, rows))
                if amend:
                    residuals[old.seats-1] = 117+wave
                    changes += 1
                cursor += width
                ordinary = len(new.journal.template)
                individual = sum(first <= r < first+width for r in riders)
                predicted = c.Work(old.charge, len(old.owners)-ordinary,
                                   1+ordinary+individual, new.charge, (at-2, at-1, at), True)
                if not c.exact(new.journal.paid[1], predicted):
                    raise ValueError("lost booking charge")
            if new.step != at or queue.cursor != cursor:
                raise ValueError("moved visit or wrong ticket interval")
            _oracle(new, start, first, residuals, riders)
            decisions += width
            visits[v] = new
            charges = tuple(16+n for n in new.journal.paid[1].charges(False))
            maximum = list(map(max, maximum, charges))
            full += charges.count(48)
            paid += sum(charges)
    return dict(days=28, visits=84*len(visits), decisions=decisions, changes=changes,
                refused=refusal, cursor=cursor, peak=maximum, full_dates=full, ws1=paid,
                next_due=[owner.due[v][0] for v in visits])


class RegionTests(unittest.TestCase):
    def test_twenty_eight_days(self):
        encoded = []
        checkpoint = c._Appointments.checkpoint
        def observed(queue):
            data = checkpoint(queue)
            encoded.append(len(data))
            return data
        with patch.object(c._Appointments, "checkpoint", observed):
            result = regional()
        self.assertEqual(result, dict(days=28, visits=336, decisions=172032, changes=14,
                refused=184, cursor=4295136879, peak=[48, 48, 48], full_dates=556, ws1=47736,
                next_due=[146016000, 146016003, 146016006, 146016009]))
        self.assertEqual((len(encoded), sum(encoded), max(encoded)), (2527, 27216045, 11043))

    def test_skew_through_ml_population_limit(self):
        def opening(widths):
            runs = []
            cursor = 0
            for width in widths:
                runs.append(c._Run(cursor+1, width, cursor))
                cursor += width
            return c._Appointments(runs, (), cursor)

        # Keep every prior interval. No 1,025th ID, retroactive compaction
        # or 25,001st ML resident. One whole additional run now fits.
        widths = [826]*28+[848]
        base = opening(widths)
        self.assertEqual(base.cursor, 23976)
        c.service(c.Calendar(base), FIRST, 1, 1, period=3)
        full = opening(widths+[1024])
        self.assertEqual(full.cursor, 25000)
        with self.assertRaisesRegex(ValueError, "future split"):
            c.service(c.Calendar(full), FIRST, 1, 1, period=3)
        owner = c.Calendar(full, join_at_issue=True)
        queue, old = c.service(owner, FIRST, 1, 1, period=3)
        _oracle(old, 0, 1, [117]*25000, set())
        for seats in (24999, 2, 23976, 0, 25000):
            cursor = queue.cursor
            queue, old = bookings.renew(queue, old, seats)
            _oracle(old, cursor, 1, [117]*25000, set())
            if seats == 24999:
                work = old.journal.paid[1]
                legacy = work._replace(join_at_issue=False)
                self.assertEqual(legacy.charges(False), (33, 31, 32))
                self.assertEqual(work.charges(False), (32, 32, 32))
                self.assertEqual(sum(work.charges(False)), sum(legacy.charges(False)))
        # One extra boundary still fails even on the same exact population.
        with self.assertRaisesRegex(ValueError, "future split"):
            c.service(c.Calendar(opening(widths+[1, 1023]), join_at_issue=True),
                      FIRST, 1, 25000, period=3)

    def test_fifteen_riders_all_cutoffs_and_closing(self):
        for offset, joined in ((0, 10), (4, 11)):
            opening = c.follow.separate_opening(offset, joined)
            with self.assertRaisesRegex(ValueError, "future split"):
                c.service(c.Calendar(opening), FIRST, 1, 2, period=3)
            owner = c.Calendar(opening, join_at_issue=True)
            queue, old = c.service(owner, FIRST, 1, 2, period=3)
            riders = {r.cit for r in queue.riders.values() if r.venue == 1}
            self.assertEqual(len(riders), 15)
            idle = tuple(r for r in queue.by_id if r.venue != 1)
            for i in range(801):
                # Coprime permutation includes both extremes and every rider.
                seats = (i*97)%801
                cursor = queue.cursor
                queue, old = bookings.renew(queue, old, seats)
                _oracle(old, cursor, 1, [117]*800, riders)
                self.assertEqual(len(old.journal.template), 15)
                self.assertEqual(tuple(r for r in queue.by_id if r.venue != 1), idle)
                self.assertLessEqual(max(old.journal.paid[1].charges(False)), 32)
            final = owner.final[1]
            queue, last = bookings.renew(queue, old, 3, final=final)
            self.assertEqual(bookings.retire(queue, last, final, settled=last.owners), 32)
            self.assertEqual(owner.through, final.settlement)

    def test_receipt_generation_even_at_identical_queue_bytes(self):
        owner = c.Calendar(c._Appointments([c._Run(1, 2, 0), c._Run(3, 2, 2, 2)], (), 4))
        queue, old = c.service(owner, 45, 1, 2, period=12)
        proof = c.approved(old, queue)
        candidate = c.plan(old.journal.template, queue, old, proof, 57, 1)
        live, _ = c.service(owner, 48, 2, 2, period=12)
        self.assertEqual(live.checkpoint(), queue.checkpoint())
        pins = owner._journals[old.journal]
        with self.assertRaises(ValueError):
            c.commit(*candidate, current=live)
        with self.assertRaises(ValueError):
            c.plan(old.journal.template, live, old, proof, 57, 2)
        self.assertIs(owner._journals[old.journal], pins)
        queue, fresh = bookings.renew(live, old, 2)
        self.assertEqual((owner.through, queue.cursor, fresh.seats), (57, 6, 2))

    def test_pinned_join_price_and_other_work(self):
        opening = c.follow.separate_opening(4, 12)
        owner = c.Calendar(opening, join_at_issue=True)
        queue, old = c.service(owner, FIRST, 1, 2, period=3, extra=2)
        pins = owner._journals[old.journal]
        for extra in (0, 1, 3):
            with self.assertRaises(ValueError):
                bookings.renew(queue, old, 3, extra=extra)
            self.assertIs(owner._journals[old.journal], pins)
        owner.join_at_issue = False
        with self.assertRaisesRegex(ValueError, "changed calendar"):
            bookings.renew(queue, old, 3, extra=2)
        owner.join_at_issue = True
        proposal = c.plan(old.journal.template, queue, old, c.approved(old, queue), FIRST+3, 3)
        with self.assertRaisesRegex(ValueError, "missing competing"):
            c.commit(*proposal, current=queue)
        # Same tickets, seats and assignments. A changed individual backing
        # still has a different image and cannot replace the pinned proposal.
        staged, result, work = proposal
        foreign = c._Appointments(staged.runs, staged.riders.values(), staged.cursor,
                                  individual_limit=staged.individual_limit-1)
        pins = owner._journals[old.journal]
        with self.assertRaisesRegex(ValueError, "changed successor"):
            c.commit(foreign, result, work, current=queue, extra=2)
        self.assertIs(owner._journals[old.journal], pins)
        _, new = c.commit(*proposal, current=queue, extra=2)
        self.assertEqual(owner.final[1].other, 2)
        self.assertFalse(c.fits(new.journal.paid[1]._replace(join_at_issue=1), False))
        # No gain on a single date. Preserve the 49-operator refusal there.
        runs = [c._Run(3*i+1, 3, 3*i) for i in range(9)]
        with self.assertRaisesRegex(ValueError, "future split"):
            c.service(c.Calendar(c._Appointments(runs, (), 27), join_at_issue=True), FIRST, 1, 1)

    def test_peer_change_restore_and_denied_owners(self):
        owner = c.Calendar(c.follow.separate_opening(4, 11), join_at_issue=True)
        queue, old = c.service(owner, FIRST, 1, 2, period=c.EIGHT_HOURS)
        job = inputs(old, 2, ("DH",), 3, old.owners)
        saved, pins = owner._cut, owner._journals[old.journal]
        for changed in (job._replace(peers=("ML", "DH")), job._replace(seats=4),
                        job._replace(generation=True), job._replace(step=job.step+1),
                        job._replace(through=FIRST-1), job._replace(profile=("MC", 64))):
            with self.assertRaises(ValueError):
                publish(queue, old, job, changed)
        for bad in (job._replace(generation=1), job._replace(generation=2.),
                    job._replace(profile=("DA", 128)), job._replace(peers=()),
                    job._replace(cuts=job.cuts[:2]), job._replace(cuts=job.cuts[::-1])):
            with self.assertRaises(ValueError):
                publish(queue, old, bad, bad)
        for i, (at, cut) in enumerate(job.cuts):
            for unpaid in (cut._replace(other=limits.Load(1, 0, 0)), cut._replace(commands=33),
                           cut._replace(retiring=cut.retiring[:-1]),
                           cut._replace(last_use=(at,)+cut.last_use[1:])):
                bad = job._replace(cuts=job.cuts[:i]+((at, unpaid),)+job.cuts[i+1:])
                with self.assertRaisesRegex(ValueError, "unfunded regional"):
                    publish(queue, old, bad, bad)
                self.assertIs(owner._journals[old.journal], pins)
                self.assertIs(owner._cut, saved)
        # Independent writer restored at exactly the same queue and through
        # step must reacquire its inputs. No transfer of prior authority.
        restored = deepcopy(old.journal).paid[0]
        q = c._Appointments.restore(owner.image)
        with self.assertRaisesRegex(ValueError, "stale regional"):
            publish(q, restored, job, job)
        approved = inputs(restored, 2, ("ML", "DH"), 3, restored.owners)
        fresh, receipt = publish(q, restored, approved, approved)
        self.assertEqual((fresh.cursor, receipt.seats), (2848, 3))
        self.assertIs(owner._cut, saved)
        with self.assertRaises(ValueError):
            publish(fresh, restored, approved, approved)


if __name__ == "__main__":
    unittest.main()
