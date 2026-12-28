"""Confirmed J=61 recovery. Size one fenced, reversible installation separately
from the paid journal and irreversible receipt delivery. No prediction credit.

The two immutable byte images here are comparison oracles. In a live owner,
price the private candidate, all pins and the exact store guard separately.
Only this visit, these projections and these offsets are covered. The seven
original reservations retain their worst write coverage, including bytes for
which the service tests supply no values. No undocumented owner is assumed free.
"""
from dataclasses import astuple, replace
from pathlib import Path
from struct import pack
import sys
import unittest

if __package__:
    from . import test_m7_booking_cycle as book, test_m7_locked_undo as undo
    from . import test_m7_native_fold as native, test_m7_prefix_resume as prefix
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_booking_cycle as book
    import test_m7_locked_undo as undo
    import test_m7_native_fold as native
    import test_m7_prefix_resume as prefix


S = undo.STRIPE
J = prefix.j
owners = prefix.owners


def booking(queue, receipt):
    """Existing WS1 test checkpoint. Includes complete masks, u64 tickets and
    cursor. The ordered run/individual decision references index those rows.
    """
    journal = book._journal(receipt, queue)
    paid, work = journal.paid
    if paid is not receipt or any(state != book.FOUNDING for _, state in receipt.owners):
        raise ValueError("different booking owner")
    through = journal.owner.through
    due, period = journal.owner.due[receipt.venue]
    run_ids = {run: i for i, run in enumerate(queue.by_id)}
    riders = {queue.riders[k]: i for i, k in enumerate(sorted(queue.riders))}
    decisions = b''.join(pack('<HBB', riders[row] if row in riders else run_ids[row],
                              int(row in riders), int(ok)) for row, ok in receipt.decisions)
    return (queue.checkpoint() + pack('<3QHH5I3Q', through, due, period, receipt.venue,
            receipt.seats, receipt.charge, *work[:4], *work.dates) + decisions)


def clinic(opening, care):
    """Two paid receipt slots. Scope, policy, stock terms and buyer directory
    are immutable at this cut. Validate every referenced field by replay.
    The offer, slots and recovery orders refer to the same exact tickets.
    """
    current = opening
    body = bytearray()
    for r in care.clinic.history:
        t = r.ticket
        current, check = current.fill(t)
        if (not book.exact(r, check) or not book.exact(t.scope, opening.scope)
                or not book.exact(t.selection, opening.allowed)):
            raise ValueError("ticket does not bind this clinic")
        body.extend(pack('<4B4Q4I2Q', ('Ada', 'Ben').index(t.buyer), t.slot,
                         ('healing', 'ordinary care').index(t.route), 1, t.sequence,
                         t.generation, t.revision, t.expires, *astuple(t.cost), r.paid, r.fee))
    tickets = tuple(r.ticket for r in current.history)
    expected = owners.CareCut(current, tickets[-1] if tickets else None, tickets)
    if len(tickets) not in (0, 2) or not book.exact(care, expected):
        raise ValueError("missing settlement or recovery order")
    return (pack('<QIII3QI', current.revision, current.pr1, current.catalysts, current.dressings,
                 *(v for _, v in current.balances), current.earnings, len(tickets))
            + body.ljust(136, b'\0'))


def control(cut, viewer):
    """Current clock, authorization and reset plus the receipt to release.
    Each witness is the ordinal in the independently approved order for J.
    The already delivered prefix and the paid work journal never rewind.
    """
    order = prefix.with_care(J.scalar_order())
    if (cut.witnesses not in ((), order) or cut.effects[:3] != J.HISTORY
            or len(cut.effects) not in (3, 4) or viewer not in (prefix.RIGHTS, prefix.WITHDRAWN[0])):
        raise ValueError("different authorization or receipt history")
    effect = (pack('<4Q', *cut.effects[-1][0]) + cut.effects[-1][1]
              if len(cut.effects) == 4 else bytes(33))
    return (pack('<4Q2Q2QQ4B', *cut.clock, *cut.calendar, *cut.reset, cut.consumed,
                 cut.grant, cut.exit_due, viewer == prefix.RIGHTS, len(cut.witnesses))
            + effect + bytes(range(1, len(cut.witnesses) + 1)).ljust(len(order), b'\0'))


def census(banks, ceilings, moved):
    return pack('<BQIQQ10B', banks.current, banks.inputs.generation, *banks.inputs.calendar,
                moved.get(9, 0), *(ceilings.get(k, 0) for k in native.KEYS))


def fixture(permit=True):
    """Generate private test results through the existing scalar and packet paths."""
    opening = book.follow.separate_opening(4, 22)
    queue, old = book.service(book.Calendar(opening), 41, 1, 2)
    before = booking(queue, old)
    proposal = book.plan(book.due(opening, 1), queue, old, book.approved(old, queue), 42, 3)
    work = proposal[2]
    if work[:4] != (10, 2, 8, 10) or not book.fits(work, True, 2):
        raise ValueError("booking tariff")
    cut = J.limits.FUNDED._replace(other=J.limits.Load(sum(work[:4])+2, 0, 0), commands=32,
                                   held=14, retiring=tuple(range(14)), last_use=(41,)*34+(42,)*15)
    seal = J.Seal()
    hold = prefix.Compatible(care=True, service_cut=cut)
    if not hold.resume(evidence=prefix.attestation(seal, True), switch=prefix.replacement(seal)):
        raise ValueError("unverified recovery")
    visits = prefix.bind_visits(seal, (v.item for v in owners.LOCKED))
    initial = owners.clinic_for(visits)
    offer = owners.primary(visits, ("seam",)).offer
    world, _, (care, receipt) = hold.projection(permit, offer)
    if not book.exact(receipt, owners.services.Receipt(offer, 4)):
        raise ValueError("unpaid ordinary service")
    closed, new = book.commit(*proposal, current=queue, extra=2)
    banks = native.Banks(native.service.rows())
    # The standalone native trial seeds its 246 ordinary rows differently.
    # Use the actual paid freeze in SoA order, including every ordinary lane.
    withdrawal, frozen = (r[1][0].output for r in hold.private[:2])
    masses, detail_pin, routes = frozen
    if (len(masses) != len(banks.mass[0]) or
            tuple((k, bytes(banks.detail(0)[native.span(k)])) for k in native.KEYS) != detail_pin
            or routes != native.ROUTE or withdrawal != prefix.WITHDRAWN):
        raise ValueError("different paid opening")
    for k in range(256):
        native.write(banks.mass[0], k, prefix.TOTAL.unpack_from(masses, k * prefix.TOTAL.size))
    if b''.join(prefix.TOTAL.pack(*native.totals(banks.mass[0], k)) for k in range(256)) != masses:
        raise ValueError("lost native row")
    original = census(banks, {}, {})
    mass = bytes(banks.mass[1])
    detail = bytes(banks.detail(1))
    seasonal = bytes(banks.seasonal)
    jobs = native.service.issued_jobs(native.service.READ, native.service.kernel.PACKET)
    visits, moved, stocked, ceilings = native.run(banks, jobs, permit)
    result = tuple((k, (native.totals(banks.mass[1], k), bytes(banks.detail(1)[native.span(k)])))
                   for k in native.KEYS)
    expected = {key: ceiling for key, _, ceiling in world[3]}
    if ((result, moved, stocked) != world[:3] or visits != list(range(256))
            or expected != ceilings or stocked or set(moved) - {9}):
        raise ValueError("incomplete census")
    # Keep the full seven write extents. Opaque regions are hostile patterns,
    # never proof that their owner's actual payload fits or has these bytes.
    regions = [(bytes(n), b'\xff' * n) for n in undo.SIZES]
    regions[0] = mass, bytes(banks.mass[1])
    regions[1] = seasonal, bytes(banks.seasonal)
    regions[3] = detail, bytes(banks.detail(1))
    extra = {'booking': (before, booking(closed, new)),
             'clinic': (clinic(initial, owners.CareCut(initial, None, ())), clinic(initial, care)),
             'control': (control(hold.opening, prefix.RIGHTS),
                         control(hold.installed, withdrawal[0])),
             'census': (original, census(banks, ceilings, moved))}
    return regions, extra, hold


def changed(a, b):
    """Only legal for final stores from a separately funded frozen candidate."""
    if len(a) != len(b):
        raise ValueError("different owner extent")
    for i in range(0, len(a), 4):
        if a[i:i+4] != b[i:i+4]:
            yield i, min(len(a), i+4)


def placement(regions, extra, *, compact=True):
    if len(regions) != len(undo.SIZES):
        raise ValueError("missing exposure")
    before, after, plan = bytearray(), bytearray(), []

    def put(base, a, b, runs):
        if len(before) > base or len(a) != len(b):
            raise ValueError("overlapping or resized regions")
        before.extend(bytes(base - len(before)) + a)
        after.extend(bytes(base - len(after)) + b)
        plan.extend((base + lo, base + hi) for lo, hi in runs)

    base = 64
    for (a, b), n in zip(regions, undo.SIZES):
        if len(a) != n:
            raise ValueError("changed exposure")
        put(base, a, b, [(0, n)])
        base += ((n + 63)//64)*64 + 128
    for a, b in extra.values():
        base = ((len(before)+S-1)//S)*S
        put(base, a, b, changed(a, b) if compact else [(0, len(a))])
    return bytes(before), bytes(after), tuple(undo.intervals(plan, len(before)))


def cost(plan, extent):
    return undo.HEADER + 64 + sum(undo.masked_span(n) for _, n, _ in undo.masks(plan, extent))


def descriptor_pressure(extra):
    # D24 SoA. Bill a complete hostile rewrite of five descriptors and their
    # occupancy links even though the WS1 checkpoint already encodes some
    # fields. Independent stripe per column. No fabricated clock values are
    # interpreted as live data. Real dates must be supplied by the owner.
    return {**extra, **{f'column{i}': (bytes(n), b'\xff' * n)
                        for i, n in enumerate((20,)*4 + (10,)*4 + (60,))}}


class FrozenInstall(undo.GuardedWriter):
    """One confirmed private image. Capture the complete canonical XOR entry
    before touching each stripe. No other writer or reader may intervene.

    Reuse the regular mode selector, in-place value packer and undo decoder.
    The two pinned sources stay disjoint from the ring. The only staging
    here is the full candidate plus the separately funded owner guard.
    """
    def __init__(self, image, ring, start, free, plan, candidate, *, opening, agreed,
                 candidate_budget, guard_budget):
        if (agreed is not True or type(opening) is not bytes or image != opening
                or type(candidate) is not bytes or len(candidate) != len(image)
                or type(candidate_budget) is not int or candidate_budget < len(candidate)
                or type(guard_budget) is not int):
            raise BufferError("unfunded or unconfirmed")
        super().__init__(image, ring, start, free, plan, guard_budget=guard_budget)
        self.candidate = candidate
        # The byte guard grants exactly the stores to execute. Compare all
        # intervening bytes too, including untouched words in a partial stripe.
        cursor = 0
        for lo, hi in undo.INTERVAL.iter_unpack(self.guard):
            if any(image[i] != candidate[i] for i in range(cursor, lo)):
                raise ValueError("candidate outside guard")
            cursor = hi
        if any(image[i] != candidate[i] for i in range(cursor, len(image))):
            raise ValueError("candidate outside guard")
        # Price every entry before starting the first destructive operation.
        self.work = undo.HEADER
        for key, _, _ in self._stripes():
            n = self._size(key)
            if n:
                self.work += undo.ID_CODE + n
        self.peak = self.work + 64
        if self.peak > undo.RESERVE:
            raise BufferError("confirmed installation exceeds reservation")
        # Immutable owner references, not another copy in the undo ring.
        self._inputs = opening, candidate, self.guard, image, ring, (start, self.work, self.peak)
        self.guard_reads = 0

    def _bound(self):
        _, candidate, guard, image, ring, layout = self._inputs
        return (self.candidate is candidate and self.guard is guard
                and self.image is image and self.ring is ring
                and book.exact((self.start, self.work, self.peak), layout))

    def _stripes(self):
        return undo.windows(undo.INTERVAL.iter_unpack(self.guard), len(self.image))

    def _xor(self, raw, base, i):
        pos = base + i
        return self.image[pos] ^ self.candidate[pos] if pos < len(self.image) else 0

    def _size(self, key):
        nonzero = words = widths = 0
        for i in range(0, S, 4):
            width = 0
            for j in range(4):
                if self._xor(0, key*S, i+j):
                    nonzero += 1
                    width = j + 1
            if width:
                words += 1
                widths += width
        if not words:
            return 0
        return min(S, 64 + nonzero, 16 + 4*words, 16 + (words+3)//4 + widths)

    def store(self, *args):
        raise RuntimeError("frozen plan only")

    def _restore_raw(self):
        # Every touched stripe already has a complete XOR record.
        pass

    def seal(self, fail_after=None):
        if self.phase != 'open':
            raise RuntimeError("already consumed")
        if not self._bound() or self.image != self._inputs[0]:
            raise ValueError("changed installation lease")
        # Stream the sorted disjoint guard once. A record may overlap
        # several stripes, including an unchanged intervening stripe.
        spans = undo.INTERVAL.iter_unpack(self.guard)
        span = next(spans, None)
        self.guard_reads = int(span is not None)
        count = 0
        for key, _, _ in self._stripes():
            if self.done == fail_after:
                self.undo()
                raise BufferError("cancelled")
            # One non-interruptible stripe primitive. No externally observable
            # publication until every entry and the terminal check succeed.
            if self._size(key):
                self.put(self.end, key, 4)
                self._encode(self.end)
                count += 1
                lo, hi = key*S, (key+1)*S
                while span is not None and span[0] < hi:
                    a, b = span
                    for pos in range(max(lo, a), min(hi, b)):
                        self.image[pos] = self.candidate[pos]
                    if b > hi:
                        break
                    span = next(spans, None)
                    self.guard_reads += int(span is not None)
            self.done += 1
        if self.end != self.work or self.image != self.candidate or self.done == fail_after:
            self.undo()
            raise BufferError("publication denied")
        self.put(0, self.get(undo.HEADER, 4) if count else 0, 4)
        self.put(4, count, 4)
        self.put(8, self.end - undo.HEADER, 4)
        self.put(12, len(self.image), 4)
        self.phase = 'sealed'
        return self.end

    def publish(self):
        """Only after independent authorization and a complete fenced cut."""
        if self.phase != 'sealed' or not self._bound() or self.image != self.candidate:
            raise ValueError("not ready for publication")
        self.phase = 'retired'  # irrevocable before the first external effect


def install(before, after, plan, **limits):
    budget = dict(agreed=True, candidate_budget=len(after), guard_budget=8*len(plan))
    budget.update(limits)
    return FrozenInstall(bytearray(before), bytearray(undo.RING), undo.RING-19,
                         undo.RESERVE, plan, after, opening=before, **budget)


class JointUndo(unittest.TestCase):
    def test_equal_size_substitution_and_stale_opening_before_first_write(self):
        before, after = bytes(16), b"x" + bytes(15)
        for field, value in (("candidate", b"y" + bytes(15)), ("guard", pack("<II", 0, 2)),
                             ("image", bytearray(before)), ("start", 10)):
            w = install(before, after, [(0, 1)])
            setattr(w, field, value)
            with self.assertRaisesRegex(ValueError, "lease"):
                w.seal()
            self.assertEqual((w.done, w.image, any(w.ring)), (0, before, False))
        w = install(before, after, [(0, 1)])
        w.image[0] = 5
        with self.assertRaisesRegex(ValueError, "lease"):
            w.seal()
        self.assertEqual((w.done, w.image[0], any(w.ring)), (0, 5, False))
        w.image[0] = 0
        w.seal()
        w.candidate = bytes(bytearray(after))
        with self.assertRaisesRegex(ValueError, "publication"):
            w.publish()
        w.undo()
        self.assertEqual(w.image, before)

    def test_guard_cursor_crosses_unchanged_stripes_and_partial_tail(self):
        before = bytes(3*S+7)
        after = bytearray(before)
        after[1] = after[2*S+1] = after[-1] = 1
        w = install(before, bytes(after), [(1, 2*S+3), (3*S+2, 3*S+7)])
        w.seal()
        self.assertEqual((w.guard_reads, w.image), (2, after))
        w.undo()
        self.assertEqual(w.image, before)

    def test_rollback_projection_requires_the_same_typed_offer_and_payment(self):
        visits = prefix.bind_visits(J.Seal(), (v.item for v in owners.LOCKED))
        initial = owners.clinic_for(visits)
        primary = owners.primary(visits, ("seam",))
        care, paid = owners.ordinary(primary, primary.offer, assessed="Ben", funded=True)
        self.assertEqual(len(clinic(initial, care)), 184)
        history = care.clinic.history[:-1] + (replace(paid, paid=4.0),)
        stale = replace(care.clinic)
        object.__setattr__(stale, "history", history)
        for changed in (care._replace(offer=None),
                        care._replace(offer=replace(paid.ticket, slot=float(paid.ticket.slot))),
                        care._replace(clinic=stale)):
            with self.assertRaises(ValueError):
                clinic(initial, changed)

    def test_complete_owner_cut_and_irrevocable_delivery(self):
        for permit in (False, True):
            regions, extra, hold = fixture(permit)
            self.assertEqual(tuple(len(a) for a, b in extra.values()), (7113, 184, 170, 39))
            prior, future = (book._Appointments.restore(blob[:7005]) for blob in extra['booking'])
            self.assertEqual((prior.cursor, future.cursor), (2048, 2848))
            self.assertEqual(sum(x != y for x, y in zip(prior.by_id, future.by_id)), 5)
            self.assertEqual(sum(prior.riders[k] != future.riders[k] for k in prior.riders), 4)
            self.assertEqual((hold.spent, hold.installed.clock.steps), (48, 42))
            self.assertEqual((hold.installed.grant, hold.installed.exit_due,
                              hold.installed.consumed, hold.installed.reset), (False, True, 17, (61, 9)))
            before, after, plan = placement(regions, descriptor_pressure(extra))
            self.assertEqual(cost(plan, len(before)), 10602 + 4*permit)
            with self.assertRaises(BufferError):
                undo.MaskedWriter(bytearray(before), bytearray(undo.RING), 0, undo.RESERVE, plan)
            w = install(before, after, plan)
            self.assertEqual((len(after), len(w.guard), w.peak), (23612, 488 + 8*permit, 9444 + 4*permit))
            old_reads = 0
            for key, _, _ in w._stripes():
                if w._size(key):
                    for lo, _ in plan:
                        old_reads += 1
                        if lo >= (key+1)*S:
                            break
            used = w.seal()
            self.assertEqual((old_reads, w.guard_reads), (825 + 10*permit, 61 + permit))
            self.assertEqual(used, w.peak - 64)
            self.assertEqual(w.ring[-19:] + w.ring[:used-19], undo.reference(before, after))
            self.assertEqual(w.image, after)
            w.publish()
            delivered = hold.delivered
            self.assertEqual(hold.drain(), tuple(hold.installed.effects[len(old):] for old in delivered))
            self.assertEqual(hold.drain(), ((), ()))
            self.assertRaises(RuntimeError, w.undo)

    def test_cancel_before_each_stripe_including_final_publication(self):
        regions, extra, hold = fixture()
        before, after, plan = placement(regions, descriptor_pressure(extra))
        pinned = hold.spent, hold.private, hold.delivered
        stripes = len(list(undo.windows(plan, len(before))))
        self.assertEqual(stripes, 37)
        for cut in range(stripes + 1):
            w = install(before, after, plan)
            with self.assertRaises(BufferError):
                w.seal(cut)
            self.assertEqual((w.done, w.phase, w.image), (cut, 'retired', before))
            self.assertRaises(ValueError, w.publish)
            self.assertEqual((hold.spent, hold.private, hold.delivered), pinned)

    def test_refuse_guessed_headroom_and_unauthorized_writes(self):
        regions, extra, _ = fixture()
        before, after, plan = placement(regions, descriptor_pressure(extra))
        for refusal in (dict(agreed=False), dict(agreed=1), dict(candidate_budget=len(after)-1),
                        dict(guard_budget=8*len(plan)-1)):
            self.assertRaises(BufferError, install, before, after, plan, **refusal)
        self.assertRaises(ValueError, install, before, b'x' + after[1:], plan)
        self.assertRaises(RuntimeError, install(before, after, plan).store, 0, b'x')
        hostile = [(bytes(n), b'\xff' * n) for n in undo.SIZES]
        old, new, limits = placement(hostile, descriptor_pressure(extra))
        self.assertEqual(len(undo.reference(old, new)), 10410)
        self.assertRaises(BufferError, install, old, new, limits)
        self.assertRaises(BufferError, install, bytes(20*S), b'\xff' * (20*S), [(0, 20*S)])


if __name__ == '__main__':
    unittest.main()
