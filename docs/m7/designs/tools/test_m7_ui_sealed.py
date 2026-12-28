"""D19 immutable first read on display 71 of a new, unissued cold lead.

Only the first source read advances. No earlier mapping, GPU upload, draw,
publication or old-lease credit. All timing and ownership are synthetic.
"""
from hashlib import sha256
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_transfer_cold as cold
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_transfer_cold as cold


hud, lead, paid, s = cold.hud, cold.lead, cold.paid, cold.s
cap, PAGE, AT = cold.cap, hud.compact.page, paid.AT
N = hud.compact.rounded(hud.SIZE)
COLD = 176*s.MIB
CHECKPOINT = Struct("<2Q12I32s32s")
MANDATORY_READ = sum(s._us(n, cap.source) for n in (cold.m.MANDATORY[0], cold.m.MANDATORY[-1]))


class Window(NamedTuple):
    pin: int
    checked: int
    closed: int
    mapped: int
    release: int
    loads: tuple


def _grant(index):
    return hud.grant(index)._replace(lease=6001+index)


def _window(ticket, *, read=COLD):
    """Service sensitivity only. The accepted grant fixes the original checks."""
    if type(read) is not int or not 0 < read <= cap.source:
        raise ValueError("source rate")
    earlier, screen = ticket.trace.displays[AT-1:AT+1]
    poll, active = ticket.polls[AT-1:AT+1]
    # Date 71 serializes mandatory work, one complete padded pass with
    # scratch, then its normal ledger close with the extra 128 B seal.
    pin = poll.ready + MANDATORY_READ - cold.RECORD
    transfer = s._us(N, read)
    digest = s._us(N, cap.source)
    state = 2*s._us(PAGE, cap.source)
    checked = pin + cap.setup + transfer + digest + state
    closed = checked + cold.RECORD
    # Date 72 keeps three setups, both digest charges, the stage write,
    # all ledger work, the full scratch page and all four old appointments.
    # The mandatory worker is independent, as in the fresh cold contract.
    mapped = (lead.LIVE+s.UI.ready + 3*cap.setup + transfer + 2*digest
              + s._us(N, cap.stage) + state + cold.RECORD)
    release = paid.expected(_grant(0), 3).finished
    loads = tuple(row.charged + s.MANDATORY + s.HI0 + delta
                  for row, delta in ((earlier, N+2*PAGE), (screen, -N)))
    if (closed > poll.submit or active.ready+MANDATORY_READ > active.submit
            or mapped > screen.asset.ready or release >= (AT+1)*1000000//30
            or max(loads) > s.LIMIT or 30080+CHECKPOINT.size > lead.BOOK):
        raise BufferError("late, unaffordable or incomplete immutable input")
    return Window(pin, checked, closed, mapped, release, loads)


def plan(cold_ticket):
    """Only an unissued reference calendar can seed a new source lease.

    The deltas exclude the fourth mandatory leg, paid by the caller on
    all dates. Check the two complete loads independently here as well.
    """
    reference = cold.plan(cold.permit())
    if not s._same(cold_ticket, reference):
        raise ValueError("wrong initial cold calendar")
    _window(cold_ticket)
    return _grant(0), N+2*PAGE, -N


def _checkpoint(g, window):
    return CHECKPOINT.pack(g.lease, g.generation, g.version, g.store, g.surface,
                           g.epoch, g.batch, g.frame, g.actors[0], window.pin,
                           window.checked, window.closed, window.release, N,
                           g.control, g.source)


class _Pin:
    """Offline model of an actor-owned, single-use immutable source pin."""
    def __init__(self, index, g, window, source, *, live):
        if (not s._same(g, _grant(index)) or not s._same(live, g)
                or not s._same(window, _window(cold.plan(cold.permit())))
                or type(source) is not bytes or len(source) != N
                or sha256(source).digest() != g.control):
            raise ValueError("unapproved source, lease or first pass")
        self.g, self.window, self.source = g, window, source
        self.state = bytearray(_checkpoint(g, window))
        self.used = False

    def write(self, source, target, *, live):
        if self.used:
            raise ValueError("spent source pin")
        self.used = True
        if (source is not self.source or not s._same(live, self.g)
                or self.state != _checkpoint(self.g, self.window)
                or type(target) is not memoryview or target.readonly or target.format != "B"
                or target.ndim != 1 or not target.c_contiguous or len(target) != hud.SIZE):
            raise ValueError("wrong storage, checkpoint, lease or mapping")
        return _second(self.g, source, target)


def _second(g, source, target):
    """One physical pass with shared loaded blocks, including the padded tail.

    Check both independent labels before the private writer may join.
    """
    whole, mapped = sha256(), sha256()
    for i in range(0, N, 64):
        block = source[i:i+64]
        whole.update(block)
        if i < hud.SIZE:
            mapped.update(block)
            target[i:i+64] = block
    if whole.digest() != g.control or mapped.digest() != g.source:
        raise ValueError("discard private mapping and retire lease")
    return mapped.digest()


def verify(grant, ring, row, *, events=None):
    """Resume an existing private ring on the fixed screen date. Offline only."""
    index = next((i for i in range(3) if s._same(grant, _grant(i))), None)
    if index is None or not s._same(row, hud.display().asset):
        raise ValueError("foreign grant or writer date")
    g = grant
    if events is None:
        events = tuple(paid.expected(g, i) for i in range(4))
    if type(events) is not tuple or len(events) != 4:
        raise ValueError("four reader events required")
    window = _window(cold.plan(cold.permit()))
    _, expanded, masks, source = hud.compact.cook(index)
    pin = _Pin(index, g, window, source, live=g)
    book = paid._Receipts(g, hud.display(), hud.SIZE)
    with ring.write(row, 0, hud.SIZE, lead.LIVE+s.UI.ready, row.ready) as target:
        digest = pin.write(source, target, live=g)
    with ring.seal(row, row.ready) as sealed:
        if digest != g.source or sealed != source[:hud.SIZE]:
            raise ValueError("different private image")
        for event in events[:3]:
            book.append(event, live=g)
        final = hud.replay(sealed, expanded, masks)
    book.append(events[3], live=g)
    if book.published(live=g) != final or pin.source is not source:
        raise ValueError("wrong final map or expired source")
    return events


class Sealed(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.ticket = cold.plan(cold.permit())
        cls.window = _window(cls.ticket)

    def test_prepaid_dates_and_unchanged_reader(self):
        q = self.ticket
        self.assertEqual(plan(q), (_grant(0), 851968, -819200))
        self.assertEqual((CHECKPOINT.size, 30080+CHECKPOINT.size), (128, 30208))
        self.assertEqual(self.window, Window(2373478, 2381957, 2382153, 2415643,
                                             2432420, (56763232, 59835840)))
        self.assertEqual(q.polls[AT-1].submit-self.window.closed, 6514)
        self.assertEqual(hud.READY-self.window.mapped, 445)
        self.assertEqual(_window(q, read=167731368).mapped, hud.READY)
        self.assertRaises(BufferError, _window, q, read=167731367)
        self.assertRaises(ValueError, plan, q._replace(screen=()))
        self.assertRaises(BufferError, _window, q._replace(polls=(
            *q.polls[:AT-1], q.polls[AT-1]._replace(ready=q.polls[AT-1].ready+6515),
            *q.polls[AT:])))
        for i in range(3):
            ring = lead.ring._Ring()
            ring.frame = AT
            ring.joined = q.trace.displays[56].asset.remapped
            events = verify(_grant(i), ring, q.trace.displays[AT].asset)
            self.assertEqual((events[0].started, events[-1].finished), (2416088, 2432420))
            self.assertEqual((ring.mapped, ring.joined), (803840, 2432400))
            self.assertEqual(ring.digest.digest(), _grant(i).source)

    def test_changed_storage_padding_or_seal(self):
        g, window = _grant(0), self.window
        source = hud.compact.cook(0)[-1]
        with memoryview(bytearray(hud.SIZE)) as dst:
            for i in (0, hud.SIZE-1, hud.SIZE, N-1):
                bad = source[:i]+bytes([source[i]^1])+source[i+1:]
                self.assertRaises(ValueError, _Pin, 0, g, window, bad, live=g)
                # Fault injection into the second producer, even in the
                # normally uncopied tail. None of these outputs can seal.
                self.assertRaises(ValueError, _second, g, bad, dst)
            for prior in (hud.grant(0), cold.permit().screen, _grant(1), g._replace(epoch=True)):
                self.assertRaises(ValueError, _Pin, 0, g, window, source, live=prior)
                pin = _Pin(0, g, window, source, live=g)
                self.assertRaises(ValueError, pin.write, source, dst, live=prior)
                self.assertRaises(ValueError, pin.write, source, dst, live=g)
            for bad in (bytes(bytearray(source)), memoryview(source), source[:-1]):
                pin = _Pin(0, g, window, source, live=g)
                self.assertRaises(ValueError, pin.write, bad, dst, live=g)
            for i in (0, 63, 64, 127):
                pin = _Pin(0, g, window, source, live=g)
                pin.state[i] ^= 1
                self.assertRaises(ValueError, pin.write, source, dst, live=g)


if __name__ == "__main__":
    unittest.main()
