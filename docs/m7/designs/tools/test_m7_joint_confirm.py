"""One serialized, confirmed publication at J=61, gameplay step 42.

The booking calendar and recovery writer are private to this owner. Readers
only see the immutable committed projection. Copies stand for separately paid
staging, never rollback capacity or device evidence. The offline clinical
oracle checks the two reserved care operations. Any additional dispatch,
operator or outstanding consumer would need its own funded continuation.
"""
from copy import deepcopy
from dataclasses import replace
from pathlib import Path
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_booking_cycle as book, test_m7_prefix_resume as prefix
    from . import test_m7_booking_fragments as fragments
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_booking_cycle as book
    import test_m7_booking_fragments as fragments
    import test_m7_prefix_resume as prefix


j, owners = prefix.j, prefix.owners
DUE = j.DUE
CARE = (("ordinary sale", 0), ("ordinary assessment", 0))
DELAYS = 2  # Two independent WS1 charges in addition to this venue's work.
WORK = book.Work(10, 2, 8, 10, (DUE,)*3)
FULL = j.limits.FUNDED._replace(
    other=j.limits.Load(sum(WORK[:4]) + DELAYS, 0, 0), commands=32,
    held=14, retiring=tuple(range(14)), last_use=(DUE-1,)*34 + (DUE,)*15)


class Approval(NamedTuple):
    seal: j.Seal
    ticket: owners.services.Ticket


class View(NamedTuple):
    incident: j.Cut
    bookings: bytes
    next_due: tuple
    decisions: tuple
    care: object = None
    payment: object = None


class Active(NamedTuple):
    view: View
    queue: object
    receipt: book.Receipt


class Joint:
    """Single trusted writer. The paid journal outlives any failed confirmation."""

    def __init__(self, *, service=FULL, prior=2):
        opening = book.follow.separate_opening(4, 22)
        queue, receipt = book.service(book.Calendar(opening), DUE-1, 1, 2)
        self._opening = self._active = Active(
            View(j.TRACE[-1], queue.checkpoint(), (DUE, 1), receipt.decisions), queue, receipt)
        self._release = book.approved(receipt, queue)
        self._terms = book.due(opening, 1), queue, receipt, self._release, DUE
        self._proposal = book.plan(*self._terms, 3)
        self._seal = j.Seal()
        self._writer = prefix.Compatible(self._seal, prior=prior, care=True, service_cut=service)
        self._service = service
        groups = prefix.bind_visits(self._seal, (v.item for v in owners.LOCKED))
        self._primary = owners.primary(groups, prefix.WITHDRAWN[1])
        # The buyer can retain the same frozen dataclass as our proposal.
        # Compare with an independent owner copy, including nested costs.
        self._clinical_pin = deepcopy(self._primary)
        self._booking_pin = None
        self._approval = self._authorized = self._pending = None
        self._operators = 0

    @property
    def view(self):
        return self._active.view

    @property
    def debits(self):
        return self._writer.spent, self._operators

    def approve(self, buyer, ticket):
        """Trusted input from the buyer's authenticated endpoint, pinned by identity."""
        if self._approval is not None or type(ticket) is not owners.services.Ticket:
            raise ValueError("missing or repeated approval")
        ticket.validate()
        if type(buyer) is not str or buyer != "Ben" or not book.exact(ticket, self._primary.offer):
            raise ValueError("wrong buyer or terms")
        self._approval = self._authorized = Approval(self._seal, ticket)
        return self._approval

    def withdraw(self):
        self._authorized = None

    def _current(self, approval):
        if (self._active is not self._opening or self._approval is None
                or approval is not self._approval or approval is not self._authorized
                or not book.exact(self._primary, self._clinical_pin)
                or not book.exact(approval.ticket, self._clinical_pin.offer)
                or not j.exact(prefix.EXTRA, CARE)
                or not j.exact(self._service, self._writer._service)
                or not j.limits.fits(tuple(t for _, t in self._seal.peers), DUE, j.LOAD,
                                     self._service, frozen=self._seal.profile)
                or not j.exact(self._service, FULL)):
            return False
        _, queue, prior = self._opening
        staged, receipt, work = self._proposal
        try:
            journal = book._journal(prior, queue)
            return (journal.paid[0] is prior and journal.release is not None
                    and journal.release[0] is self._release and journal.release[1] == self.view.bookings
                    and journal.proposal is not None and journal.proposal[0] is receipt
                    and journal.proposal[1] is work and journal.proposal[2] == staged.checkpoint()
                    and j.exact(work, WORK) and book.fits(work, True, DELAYS))
        except ValueError:
            return False

    def _clinical(self, approval, care, paid):
        # This fixed race is known independently. A payment receipt alone
        # cannot establish a debit, an inventory change or the assessment.
        offer = self._clinical_pin.offer
        expected = owners.services.Receipt(offer, 4)
        before = self._clinical_pin.clinic
        after = replace(before, revision=3, earnings=7, dressings=0,
                        balances=(("Ada", 7), ("Ben", 6)), slots=(("Ada", 1), ("Ben", 2)),
                        history=before.history + (expected,))
        complete = owners.CareCut(after, offer, self._clinical_pin.recovering + (offer,))
        return book.exact((approval.ticket, care, paid), (offer, complete, expected))

    def prepare(self, approval, *, stop=None, abort=False, roots=j.PINNED):
        """Charge actual work once. An interrupted proposal cannot reset this writer."""
        w = self._writer
        if not self._current(approval) or self._operators:
            return False
        switch = prefix.replacement(self._seal) if w.switch is None else None
        if not w.resume(switch=switch, evidence=prefix.attestation(self._seal, True),
                        stop=stop, abort=abort, roots=roots):
            return False
        # This fixture reserves the full WS1 cut before attempting installation.
        # Preserve even failed private work. A retry at the fence reads the
        # retained result without invoking either owner again.
        self._operators = j.LOAD.ws1 + self._service.other.ws1
        try:
            _, _, (care, paid) = w.projection(True, approval.ticket)
            if not self._clinical(approval, care, paid):
                return False
            # Copy the cyclic journal first to preserve the owner's identity pins.
            # Never install anything into the publicly committed calendar here.
            journal, proposal, current = deepcopy(
                (self._opening.receipt.journal, self._proposal, self._opening.queue))
            queue, receipt = book.commit(*proposal, current=current, extra=DELAYS)
            care, paid = deepcopy((care, paid))
            view = View(w.installed, queue.checkpoint(), journal.owner.due[1],
                        receipt.decisions, care, paid)
        except ValueError:
            return False
        self._booking_pin = queue, receipt, journal, journal.owner
        self._pending = Active(view, queue, receipt)
        return True

    def confirm(self, approval):
        """Precheck every owner immediately before the sole publication store."""
        staged, w = self._pending, self._writer
        if (type(staged) is not Active or type(staged.view) is not View
                or self._booking_pin is None or not self._current(approval)
                or staged.queue is not self._booking_pin[0] or staged.receipt is not self._booking_pin[1]
                or staged.receipt.journal is not self._booking_pin[2]
                or staged.receipt.journal.owner is not self._booking_pin[3]
                or not j.exact(w._progress(), w._pin) or w.installed is not staged.view.incident
                or not j.qualified(self._seal, w.switch) or w.reader is not w.switch.readers[0]
                or not j.exact(w.tariff, j.TARIFF)
                or not self._clinical(approval, staged.view.care, staged.view.payment)
                or not w._eligible(prefix.attestation(self._seal, True))):
            return False
        try:
            # Re-resolve the live registry and dispatch boundaries without
            # replaying a kernel. The progress pin alone omits the task plan.
            tasks = w._plan(w.tariff, w.reader, w.seal.boundaries)
            # WU counts paid dispatches. The separate WS1 ledger counts
            # campaign operators, the approved venue work and both delays.
            ws1 = j.LOAD.ws1 + sum(self._proposal[2][:4]) + DELAYS
            if (not j.exact(w.tasks, tasks) or len(tasks) != 48 or not j.exact(w.spent, len(tasks))
                    or not j.exact(self._operators, ws1)
                    or len(w.private) != len(tasks)
                    or any(not j.exact(r, w.receipt(i)) for i, r in enumerate(w.private))
                    or not j.exact(w.installed.witnesses, j.occurrences(tasks))):
                return False
            paid = book._journal(staged.receipt, staged.queue)
            if (paid.paid[0] is not staged.receipt or not book.exact(paid.paid[1], WORK)
                    or paid.release is not None or paid.proposal is not None
                    or not book.exact(paid.owner.image, staged.view.bookings)
                    or not j.exact(staged.receipt[:-1], self._proposal[1][:-1])
                    or not j.exact(staged.view.decisions, staged.receipt.decisions)
                    or not j.exact(staged.view.next_due, (DUE+1, 1))
                    or paid.owner.through != DUE or paid.owner.due.get(1) != staged.view.next_due):
                return False
            book.forecast(staged.queue, staged.receipt, extra=DELAYS)
        except ValueError:
            return False
        self._active = staged
        return True

    def drain(self):
        return () if self._active is self._opening else self._writer.drain()


def accepted(tx):
    return tx.approve("Ben", tx._primary.offer)


class JointConfirm(unittest.TestCase):
    def test_sustained_probe_has_its_own_calendar_and_no_delivery_right(self):
        if __package__:
            from . import m7_admission as admission
        else:
            import m7_admission as admission
        tx = Joint()
        a = accepted(tx)
        self.assertTrue(tx.prepare(a))
        with self.assertRaisesRegex(ValueError, "confirmed booking"):
            admission._joint_renewal(tx)
        self.assertTrue(tx.confirm(a))
        view, queue, receipt = tx._active
        calendar = receipt.journal.owner
        pins = calendar._journals[receipt.journal]
        prices = []
        original = fragments.renew
        def observe(*args, **kwargs):
            q, r = original(*args, **kwargs)
            prices.append(r.journal.paid[1][:4])
            return q, r
        with patch.object(fragments, "renew", side_effect=observe):
            result = admission._joint_renewal(tx)
        # _joint_renewal runs 12 live b.renew() boundary/split witnesses (seats=4 + 11 cutoffs)
        # and verifies all 801 cutoffs (0..800) with exact prefix-sum progression.
        self.assertEqual((len(prices), prices.count((10, 1, 9, 10))), (12, 1))
        self.assertEqual(result["cutoffs"], 801)
        self.assertEqual((result["visits"], result["visits_at_peak"]), (802, 789))
        self.assertEqual(result["decisions"], 641600)
        self.assertEqual(result["peak_work"], (10, 1, 9, 10))
        self.assertIs(tx.view, view)
        self.assertIs(calendar._journals[receipt.journal], pins)
        self.assertEqual((calendar.through, calendar.due, queue.cursor), (42, {1:(43,1)}, 2848))
        self.assertEqual(tuple(map(len, tx.drain())), (2,3))
        self.assertEqual(tx.drain(), ((), ()))

    def test_same_projection_does_not_transfer_another_transactions_writer(self):
        tx, foreign = Joint(), Joint()
        a, b = accepted(tx), accepted(foreign)
        self.assertTrue(tx.prepare(a))
        self.assertTrue(foreign.prepare(b))
        staged, old = tx._pending, tx.view
        self.assertEqual(staged.view, foreign._pending.view)
        for change in (dict(queue=foreign._pending.queue), dict(receipt=foreign._pending.receipt),
                       dict(queue=foreign._pending.queue, receipt=foreign._pending.receipt)):
            tx._pending = staged._replace(**change)
            self.assertFalse(tx.confirm(a))
            self.assertIs(tx.view, old)
            self.assertEqual((tx.debits, tx.drain()), ((48, 48), ()))
        tx._pending = staged
        self.assertTrue(tx.confirm(a))
        self.assertTrue(foreign.confirm(b))
        self.assertIsNot(tx.view.care.offer, a.ticket)

    def test_changed_buyer_object_cannot_also_change_the_comparison(self):
        tx = Joint()
        a, old = accepted(tx), tx.view
        self.assertTrue(tx.prepare(a))
        prior = a.ticket.sequence
        try:
            object.__setattr__(a.ticket, "sequence", prior+1)
            self.assertFalse(tx.confirm(a))
            self.assertIs(tx.view, old)
            self.assertEqual((tx.debits, tx.drain()), ((48, 48), ()))
        finally:
            object.__setattr__(a.ticket, "sequence", prior)
        self.assertTrue(tx.confirm(a))

    def test_next_visit_keeps_each_rider_and_only_closes_the_settled_fifo_cut(self):
        tx = Joint()
        approval = accepted(tx)
        self.assertTrue(tx.prepare(approval))
        self.assertTrue(tx.confirm(approval))
        view, queue, old = tx._active
        journal = old.journal
        owner = journal.owner
        self.assertEqual(tuple(r.first for r, _ in old.owners), (1, 4, 737, 769, 773))
        self.assertEqual(book.forecast(queue, old, extra=DELAYS), book.Work(10, 1, 9, 10, (43,)*3))
        divergent = fragments.changed_prefix(old, 118)
        keep_all = fragments.envelope(book.due(queue, 1), 43, 1)
        self.assertEqual(sum(keep_all[:4])+j.LOAD.ws1+DELAYS, 51)
        pins = owner._journals[journal]
        for rows, extra in ((divergent, DELAYS), (None, DELAYS+1)):
            with self.assertRaisesRegex(ValueError, "future split"):
                fragments.renew(queue, old, 4, settled=rows, extra=extra)
            self.assertIs(owner._journals[journal], pins)
            self.assertIs(book._journal(old, queue), journal)
            self.assertEqual((owner.through, owner.due, queue.cursor), (42, {1: (43, 1)}, 2848))
            self.assertIs(tx.view, view)
            self.assertEqual(tx.debits, (48, 48))
        # Retry the same paid state after each denial. Include cuts right on
        # riders and between the two riders in the last founding range.
        for step, seats in enumerate((4, 736, 737, 768, 769, 771, 772, 773, 799, 800, 0), 43):
            cursor = queue.cursor
            queue, old = fragments.renew(book._Appointments.restore(owner.image), old, seats,
                                         extra=DELAYS)
            self.assertEqual(tuple((r.first, r.holes) for r in journal.template),
                             ((1, 1), (737, 1), (769, 1), (773, 1)))
            self.assertEqual(tuple(r.cit for r in queue.riders.values() if r.venue == 1),
                             (1, 737, 769, 773))
            self.assertEqual((owner.due, old.step, queue.cursor), ({1: (step+1, 1)}, step, cursor+800))
            if step == 43:
                self.assertEqual(journal.paid[1], book.Work(10, 1, 9, 10, (43,)*3))
            book.BookingCycle.verify(self, old, cursor, 1, 800)

    def test_recheck_complete_clinical_projection_before_delivery(self):
        tx = Joint()
        old, approval = tx.view, accepted(tx)
        self.assertTrue(tx.prepare(approval))
        staged = tx._pending
        view = staged.view
        care, paid = view.care, view.payment
        ticket = replace(care.offer, slot=float(care.offer.slot))
        aliased = replace(paid, ticket=ticket)
        # Corrupt a separate staging image after its constructor checks.
        stale = deepcopy(care.clinic)
        object.__setattr__(stale, "history", care.clinic.history[:-1]+(aliased,))
        calls = tuple(tx._writer.calls)
        for changed in (view._replace(care=care._replace(offer=None)),
                        view._replace(care=care._replace(offer=ticket)),
                        view._replace(care=care._replace(recovering=care.recovering[:-1]+(ticket,))),
                        view._replace(care=care._replace(clinic=stale)),
                        view._replace(payment=replace(paid, paid=4.0)),
                        view._replace(payment=replace(paid, fee=False)),
                        view._replace(payment=aliased)):
            tx._pending = staged._replace(view=changed)
            self.assertFalse(tx.confirm(approval))
            self.assertIs(tx.view, old)
            self.assertEqual((tx.debits, tx.drain()), ((48, 48), ()))
        tx._pending = staged
        self.assertTrue(tx.confirm(approval))
        self.assertEqual((tuple(tx._writer.calls), tx.debits), (calls, (48, 48)))
        self.assertEqual(tuple(map(len, tx.drain())), (2, 3))

    def test_only_one_fence_advances_all_owners(self):
        tx = Joint()
        old = tx.view
        approval = accepted(tx)
        self.assertTrue(tx.prepare(approval))
        self.assertIs(tx.view, old)
        self.assertEqual((tx.drain(), tx.debits), ((), (48, 48)))
        self.assertTrue(tx.confirm(approval))
        new = tx.view
        self.assertEqual((old.incident.clock.steps, old.next_due, old.payment), (41, (42, 1), None))
        self.assertEqual((new.incident.clock.steps, new.next_due), (42, (43, 1)))
        self.assertEqual((book._Appointments.restore(old.bookings).cursor,
                          book._Appointments.restore(new.bookings).cursor), (2048, 2848))
        self.assertEqual((new.payment.paid, new.care.clinic.earnings, new.care.clinic.dressings),
                         (4, 7, 0))
        self.assertEqual(tuple(t.buyer for t in new.care.recovering), ("Ada", "Ben"))
        self.assertEqual(tx._active.receipt.seats, 3)
        self.assertEqual(len(tx._writer.calls), 48)
        self.assertFalse(tx.confirm(approval))
        self.assertFalse(tx.prepare(approval))
        self.assertIs(tx.view, new)
        self.assertEqual(tuple(map(len, tx.drain())), (2, 3))
        self.assertEqual(tx.drain(), ((), ()))

    def test_stale_booking_before_and_after_private_work(self):
        for prepared in (False, True):
            tx = Joint()
            before, approval = tx.view, accepted(tx)
            if prepared:
                self.assertTrue(tx.prepare(approval))
            book.plan(*tx._terms, 4)  # Supersede the three-seat proposal.
            self.assertFalse(tx.confirm(approval))
            self.assertFalse(tx.prepare(approval))
            self.assertIs(tx.view, before)
            self.assertEqual(tx.debits, (48, 48) if prepared else (2, 0))
            self.assertEqual(tx.drain(), ())

    def test_private_results_cannot_supply_approval_or_survive_revocation(self):
        tx = Joint()
        old = tx.view
        self.assertFalse(tx.prepare(None))
        for who, ticket in (("Ada", tx._primary.offer),
                            ("Ben", replace(tx._primary.offer, sequence=3))):
            with self.assertRaises(ValueError):
                tx.approve(who, ticket)
        approved = accepted(tx)
        foreign = accepted(Joint())
        self.assertFalse(tx.prepare(foreign))
        self.assertTrue(tx.prepare(approved))
        self.assertFalse(tx.confirm(foreign))
        tx.withdraw()
        self.assertFalse(tx.confirm(approved))
        self.assertIs(tx.view, old)
        self.assertEqual((tx.debits, tx.drain()), ((48, 48), ()))
        for broken in ("clinic", "calendar"):
            tx = Joint()
            approval, old = accepted(tx), tx.view
            target = (patch.object(owners, "ordinary", return_value=(tx._primary, None))
                      if broken == "clinic" else patch.object(book, "commit", side_effect=ValueError))
            with target:
                self.assertFalse(tx.prepare(approval))
            self.assertFalse(tx.confirm(approval))
            self.assertFalse(tx.prepare(approval))
            self.assertIs(tx.view, old)
            self.assertEqual((tx.debits, tx.drain()), ((48, 48), ()))

    def test_interrupted_confirmation_never_refunds_a_dispatch(self):
        for stop in (2, 31, 47):
            tx = Joint()
            approval, old = accepted(tx), tx.view
            self.assertFalse(tx.prepare(approval, stop=stop))
            self.assertEqual(tx.debits, (stop, 0))
            self.assertTrue(tx.prepare(approval))
            self.assertIs(tx.view, old)
            self.assertTrue(tx.confirm(approval))
            self.assertEqual((len(tx._writer.calls), tx.debits), (48, (48, 48)))
        tx = Joint()
        approval, old = accepted(tx), tx.view
        self.assertFalse(tx.prepare(approval, stop=31, abort=True))
        self.assertFalse(tx.prepare(approval))
        self.assertEqual(tx.debits, (32, 0))
        self.assertIs(tx.view, old)
        tx = Joint()
        approval = accepted(tx)
        self.assertFalse(tx.prepare(approval, roots=()))
        self.assertEqual(tx.debits, (48, 0))
        self.assertTrue(tx.prepare(approval))
        self.assertTrue(tx.confirm(approval))
        self.assertEqual(len(tx._writer.calls), 48)

    def test_recheck_clinic_and_activation_at_the_confirmation_fence(self):
        tx = Joint()
        old, approval = tx.view, accepted(tx)
        self.assertTrue(tx.prepare(approval))
        staged = tx._pending
        stale = staged.view.care._replace(clinic=tx._primary.clinic)
        tx._pending = staged._replace(view=staged.view._replace(care=stale))
        self.assertFalse(tx.confirm(approval))
        tx._pending = staged._replace(view=staged.view._replace(decisions=old.decisions))
        self.assertFalse(tx.confirm(approval))
        tx._pending = staged
        with patch.object(j, "IMAGE", replace(j.IMAGE, epoch=j.IMAGE.epoch + 1)):
            self.assertFalse(tx.confirm(approval))
        self.assertEqual((tx.debits, tx.drain()), ((48, 48), ()))
        self.assertIs(tx.view, old)

    def test_recheck_live_owners_and_paid_plan_without_replay(self):
        tx = Joint()
        old, approval = tx.view, accepted(tx)
        self.assertTrue(tx.prepare(approval))
        w = tx._writer
        calls = tuple(w.calls)
        for change in (patch.dict(owners.REGISTRY, {"Ben": owners.REGISTRY["Ada"]}),
                       patch.object(w, "tasks", ()),
                       patch.object(w, "tasks", w.tasks[::-1]),
                       patch.object(prefix, "EXTRA", prefix.EXTRA[::-1]),
                       patch.object(tx, "_operators", 48.0)):
            with change:
                self.assertFalse(tx.confirm(approval))
        # A matching live plan cannot legitimize a reordered paid journal.
        with patch.object(w, "private", w.private[::-1]):
            with patch.object(w, "_pin", w._progress()):
                self.assertFalse(tx.confirm(approval))
        self.assertIs(tx.view, old)
        self.assertEqual((tx.debits, tx.drain()), ((48, 48), ()))
        self.assertTrue(tx.confirm(approval))
        self.assertEqual((tuple(w.calls), tx.debits), (calls, (48, 48)))

    def test_service_costs_and_actual_last_use(self):
        # A mismatch already present at issuance cannot start work. A later
        # mismatch must preserve the two original debits and publish nothing.
        with patch.object(prefix, "EXTRA", ()), self.assertRaisesRegex(ValueError, "original dispatch"):
            Joint()
        tx = Joint()
        approval = accepted(tx)
        with patch.object(prefix, "EXTRA", ()):
            self.assertFalse(tx.prepare(approval))
            self.assertEqual(tx.debits, (2, 0))
        for cut in (FULL._replace(last_use=(41,)*33+(42,)*16),
                    FULL._replace(retiring=tuple(range(13))), FULL._replace(commands=33),
                    FULL._replace(other=j.limits.Load(33, 0, 0)), FULL._replace(staging=1791)):
            tx = Joint(service=cut)
            self.assertFalse(tx.prepare(accepted(tx)))
            self.assertEqual(tx.debits, (2, 0))
        tx = Joint(prior=3)
        self.assertFalse(tx.prepare(accepted(tx)))
        self.assertEqual(tx.debits, (3, 0))


if __name__ == "__main__":
    # Run the same module imported by m7_admission. A second Joint defined
    # under __main__ cannot satisfy the admission owner's exact type check.
    unittest.main(module=__spec__.name if __spec__ else Path(__file__).stem)
