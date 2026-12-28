"""D40 three returning peers sharing one bulk egress with live input.

This starts after independent admission of each attempt. The immutable
lease and its cost match test_m7_coop_rejoin. A completion here ends a
local transport borrow only. No roster, repair or gameplay credit changes.
"""
from fractions import Fraction
from pathlib import Path
from statistics import median
from struct import Struct
import sys
from time import process_time_ns
import tracemalloc
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_coop as wire, test_m7_coop_rejoin as join
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_coop as wire
    import test_m7_coop_rejoin as join


FRAME = Struct("<II")
# Illustrative caps, including 96 B per dispatch for costs beyond the
# application stream. The shared resource includes lower-layer queues.
CHUNK, FRAMING = 416, 96
LIMIT = 1 << 64


class Owner(NamedTuple):
    run: int
    epoch: int
    slot: int
    incarnation: int


class Receipt(NamedTuple):
    owner: Owner
    lease: object  # process-local borrow identity, never sent or restored
    attempt: int
    serial: int
    offset: int
    size: int


def check_owner(owner):
    if (type(owner) is not Owner or len(owner) != 4 or not all(
            type(n) is int and 0 <= n < LIMIT for n in owner) or not 1 <= owner.slot <= 3):
        raise ValueError("returning peer")


class Cursor:
    """One masked page in ordinal order. Offset includes region headers."""
    __slots__ = ("owner", "attempt", "needed", "index", "local", "offset")

    def __init__(self, owner, attempt, needed):
        self.owner, self.attempt, self.needed = owner, attempt, needed
        self.index = self.local = self.offset = 0

    def fill(self, target, chunks):
        # Stage the successor position privately until the exact writer
        # releases this borrow. A failed dispatch can repeat the same bytes.
        i, local, total = self.index, self.local, 0
        while i < len(chunks) and total < len(target):
            if not self.needed & (1 << i):
                i += 1
                continue
            data = chunks[i]
            if local < FRAME.size:
                header = FRAME.pack(i, len(data))
                count = min(len(target)-total, FRAME.size-local)
                target[total:total+count] = header[local:local+count]
            else:
                start = local-FRAME.size
                count = min(len(target)-total, len(data)-start)
                target[total:total+count] = memoryview(data)[start:start+count]
            local += count
            total += count
            if local == FRAME.size+len(data):
                i, local = i+1, 0
        return total, i, local


class Sender:
    """One immutable generation, three private cursors and one writer lease."""

    def __init__(self, pin, owners):
        if (type(pin) is not join.net.PinnedRegions or type(owners) is not tuple
                or len(owners) != 3):
            raise ValueError("join shape")
        for owner in owners:
            check_owner(owner)
        if (tuple(o.slot for o in owners) != (1, 2, 3)
                or any(o[:2] != owners[0][:2] for o in owners)):
            raise ValueError("join owners")
        self.pin, self.owners = pin, owners
        self.lease = object()
        self.high = [0]*3
        self.cursors = [None]*3
        self.next = self.serial = 0
        self.pending = None
        self.buffer = None

    def admit(self, owner, attempt, manifest, request, *, approved):
        """Install only a newly authorized attempt. Recheck on replacement."""
        check_owner(owner)
        k = owner.slot-1
        if (owner != self.owners[k] or approved is not True or type(attempt) is not int
                or not self.high[k] < attempt < LIMIT or type(manifest) is not bytes
                or manifest != self.pin.manifest):
            raise ValueError("unapproved request")
        have = join.net._mask(self.pin.page, request)
        if have >> len(self.pin.chunks):
            raise ValueError("unknown region")
        needed = ((1 << len(self.pin.chunks))-1) ^ have
        self.cursors[k] = Cursor(owner, attempt, needed) if needed else None
        self.high[k] = attempt

    def revoke(self, owner, attempt):
        check_owner(owner)
        k = owner.slot-1
        if owner != self.owners[k] or type(attempt) is not int or self.high[k] != attempt:
            raise ValueError("stale revocation")
        self.cursors[k] = None  # no more sends, retain any outstanding borrow

    def _piece(self, k, cursor):
        if self.buffer is None:
            self.buffer = bytearray(CHUNK)
        size, i, local = cursor.fill(self.buffer, self.pin.chunks)
        return memoryview(self.buffer)[:size].toreadonly(), i, local

    def issue(self, *, critical):
        if type(critical) is not bool:
            raise ValueError("unknown service pressure")
        if critical or self.pending is not None:
            return None
        for delta in range(3):
            k = (self.next+delta) % 3
            cursor = self.cursors[k]
            if cursor is None:
                continue
            if self.serial >= LIMIT-1:
                raise BufferError("retire sender")
            view, i, local = self._piece(k, cursor)
            size = len(view)
            if not size:
                raise ValueError("empty dispatch")
            receipt = Receipt(cursor.owner, self.lease, cursor.attempt, self.serial+1, cursor.offset, size)
            self.pending = receipt, view, i, local
            self.next, self.serial = (k+1) % 3, self.serial+1
            return receipt, view
        return None

    def retire(self, receipt, *, complete):
        if type(receipt) is not Receipt or len(receipt) != 6 or not self.pending:
            raise ValueError("missing borrow")
        check_owner(receipt.owner)
        if (type(complete) is not bool or receipt.lease is not self.lease
                or any(type(n) is not int for n in receipt[2:])
                or receipt != self.pending[0]):
            raise ValueError("wrong completion")
        _, view, i, local = self.pending
        view.release()
        self.pending = None
        k = receipt.owner.slot-1
        cursor = self.cursors[k]
        if cursor is None or cursor.attempt != receipt.attempt or not complete:
            return False
        cursor.offset += receipt.size
        cursor.index, cursor.local = i, local
        if not cursor.needed >> i:
            self.cursors[k] = None
        return True


OWNERS = tuple(Owner(31, 7, i, 1000+i) for i in (1, 2, 3))


def setup(chunks):
    rows = tuple((len(data), join.net._root(data)) for data in chunks)
    page = join.net._root(join.net._manifest(rows))
    pin = join.net.PinnedRegions(join.identity(page), page, chunks)
    return pin, rows


def requests(pin, rows, misses):
    # Each peer has a different contiguous stale run, including wrap.
    for k, n in enumerate(misses):
        cache = {i: data for i, data in enumerate(pin.chunks) if (i-5*k) % len(rows) >= n}
        yield join.net._request(pin.page, rows, cache)


def admitted(pin, plans, sender_type=Sender):
    sender = sender_type(pin, OWNERS)
    for owner, (request, _) in zip(OWNERS, plans):
        sender.admit(owner, 1, pin.manifest, request, approved=True)
    return sender


def drain(sender, receive):
    count = 0
    while True:
        issued = sender.issue(critical=False)
        if issued is None:
            if sender.pending or any(sender.cursors):
                raise AssertionError("unfinished cursor")
            return count
        receipt, view = issued
        receive(receipt, view)
        if not sender.retire(receipt, complete=True):
            raise AssertionError("unexpected supersession")
        count += 1


class Pressure(unittest.TestCase):
    def test_every_byte_matches_whole_responses_even_across_header_splits(self):
        for sizes in ((65536,)*32, (0, 403, 407, 405, 1, 408, 409, 10000)):
            pin, rows = setup(tuple(bytes([i])*n for i, n in enumerate(sizes)))
            for misses in ((0, 0, 0), (2, 2, 2), (0, 1, 7), (32, 32, 32)):
                plans = tuple(requests(pin, rows, misses))
                sender = admitted(pin, plans)
                outputs = [bytearray() for _ in OWNERS]

                def record(ticket, view):
                    out = outputs[ticket.owner.slot-1]
                    self.assertEqual(ticket.offset, len(out))
                    self.assertTrue(view.readonly and view.obj is sender.buffer)
                    self.assertTrue(0 < ticket.size == len(view) <= CHUNK)
                    out.extend(view)

                count = drain(sender, record)
                self.assertEqual(count, sum((len(out)+CHUNK-1)//CHUNK for out in outputs))
                for data, (request, hits) in zip(outputs, plans):
                    expected = pin.respond(pin.manifest, request)
                    self.assertEqual(bytes(data), expected)
                    self.assertEqual(join.net._assemble(pin.page, rows, hits, bytes(data)), pin.chunks)

    def test_churn_and_failed_dispatch_cannot_retire_new_owner_work(self):
        pin, rows = setup(join.fixture(500)[0])
        plans = tuple(requests(pin, rows, (2, 2, 2)))
        sender = admitted(pin, plans)
        self.assertIsNone(sender.issue(critical=True))
        for attempt in range(2, 34):
            for owner in OWNERS:
                receipt, view = sender.issue(critical=False)
                self.assertEqual((receipt.owner, receipt.offset), (owner, 0))
                before = bytes(view)
                sender.revoke(owner, attempt-1)
                sender.admit(owner, attempt, pin.manifest, plans[owner.slot-1][0], approved=True)
                self.assertIsNone(sender.issue(critical=False))
                self.assertEqual(bytes(view), before)
                self.assertFalse(sender.retire(receipt, complete=True))
                self.assertRaises(ValueError, bytes, view)
                self.assertRaises(ValueError, sender.retire, receipt, complete=True)
        for owner in OWNERS:
            receipt, view = sender.issue(critical=False)
            self.assertEqual((receipt.owner, receipt.offset), (owner, 0))
            self.assertFalse(sender.retire(receipt, complete=False))
        actual = [bytearray() for _ in OWNERS]
        drain(sender, lambda r, data: actual[r.owner.slot-1].extend(data))
        for data, (request, _) in zip(actual, plans):
            self.assertEqual(data, pin.respond(pin.manifest, request))

    def test_authority_and_typed_callbacks_checked_before_mutation(self):
        pin, rows = setup(join.fixture(20)[0])
        plans = tuple(requests(pin, rows, (2, 2, 2)))
        sender = admitted(pin, plans)
        owner, request = OWNERS[0], plans[0][0]
        for bad in (owner._replace(epoch=6), owner._replace(slot=True), owner._replace(run=31.0),
                    owner._replace(incarnation=1002)):
            self.assertRaises(ValueError, sender.admit, bad, 2, pin.manifest, request, approved=True)
        for a, manifest, packet, approved in ((1, pin.manifest, request, True),
                                             (2, bytes(32), request, True),
                                             (2, pin.manifest, bytes(33), True),
                                             (2, pin.manifest, request, 1)):
            self.assertRaises(ValueError, sender.admit, owner, a, manifest, packet, approved=approved)
        ticket, view = sender.issue(critical=False)
        self.assertEqual(ticket.attempt, 1)
        foreign = admitted(pin, plans)
        other, _ = foreign.issue(critical=False)
        for bad in (other, ticket._replace(owner=OWNERS[1]), ticket._replace(serial=True),
                    ticket._replace(size=float(len(view))), ticket._replace(offset=1)):
            self.assertRaises(ValueError, sender.retire, bad, complete=True)
            self.assertIsNone(sender.issue(critical=False))
        self.assertTrue(sender.retire(ticket, complete=True))
        self.assertTrue(foreign.retire(other, complete=True))

    def test_shared_egress_residual_against_all_seeded_repairs(self):
        # 8 decimal Mbit/s link, one extra microsecond per queued byte.
        # Price independent nonpreemptible tails at three egress cuts.
        # Four stages each still owe the complete prior 3 ms budget.
        tick = Fraction(1_000_000, 60)
        for p, expected in ((2, 0), (5, 3)):
            repairs = tuple(wire.repair_opportunities(p).values())

            def misses(blocked):
                fec = ack = 0
                for window, repair in repairs:
                    at = (3+4*window)*tick
                    sent = at + 3000 + blocked
                    repair_sent = sent + (10000, 33000)[repair] + 3000 + blocked
                    solved = repair_sent + 60000 + 3000
                    checked = solved + blocked + 60000 + 3000
                    fec += solved >= 14*tick
                    ack += checked >= 17*tick
                return fec, ack

            self.assertEqual(misses(CHUNK+FRAMING), (0, 0))
            self.assertEqual(misses(555), (0, 0))
            self.assertEqual(misses(556), (0, expected))
            self.assertEqual(misses(3*(CHUNK+FRAMING)), (0, expected))
            self.assertEqual(17*tick - (7*tick+33000+120000+4*3000+3*512), Fraction(392, 3))


def paired(trial, first, second):
    samples = ([], [])
    for trial_index in range(12):
        for arm in (trial_index % 2, 1-trial_index % 2):
            start = process_time_ns()
            trial(arm)
            elapsed = process_time_ns()-start
            if trial_index:
                samples[arm].append(elapsed/1e6)
    for arm, name in enumerate((first, second)):
        tracemalloc.start()
        try:
            trial(arm)
            peak = tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()
        print(name, round(median(samples[arm]), 3), "ms", peak, "peak B")


def benchmark_retries():
    if __package__:
        from . import test_m7_project_actions as project
    else:
        import test_m7_project_actions as project
    rpc = project.rpc
    wire = project.extension(project.PRESS, project.PRESS, project.PRESS, project.RALLY, mask=15)
    history = {(rpc.RUN, rpc.EPOCH-1, rpc.SLOT, "StageScript", "coop", rpc.BASE+i):
               (i, project.commands(((project.PROJECT, project.WHISTLE),))[4:]) for i in range(4096)}
    project.receive(wire, history)

    def trial(private):
        log = rpc.RetryLog(history) if private else history
        for _ in range(96):
            if project.receive(wire, log) != (None,)*4:
                raise AssertionError("duplicate application")

    paired(trial, "96 raw imports", "96 retries after one import")


def benchmark():
    """App response storage only. Same shared pin and independent peers.

    Include the cursor, callback receipts and all transient views. A
    discard sink consumes the exact application stream in 416 B pieces.
    The reference holds each whole response until completing the drain.
    """
    class Whole(Sender):
        def _piece(self, k, cursor):
            data = self.outputs[k]
            end = min(cursor.offset+CHUNK, len(data))
            view = memoryview(data)[cursor.offset:end]
            return view, len(self.pin.chunks) if end == len(data) else 0, 0

    pin, rows = setup(join.fixture(65536)[0])
    for missing in (0, 2, 32):
        plans = tuple(requests(pin, rows, (missing,)*3))

        def trial(bounded):
            sender = admitted(pin, plans, Sender if bounded else Whole)
            if not bounded:
                sender.outputs = tuple(pin.respond(pin.manifest, packet) for packet, _ in plans)
            if drain(sender, lambda receipt, data: None) != expected:
                raise AssertionError("dispatch count")

        expected = 3*((missing*65544+CHUNK-1)//CHUNK)
        paired(trial, f"{missing} {expected} whole", f"{missing} {expected} cursor")
    benchmark_retries()


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        unittest.main()
