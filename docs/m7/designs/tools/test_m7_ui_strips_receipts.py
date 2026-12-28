"""D19 choice on the separate 105-date lead. One issued option per book.

The grants, actor identities and program hashes are independent synthetic
inputs. These tests do not prove live actor authority, rates or a boot key.
"""
from hashlib import sha256
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_grid_lead as lead, test_m7_ui_strips as ui
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_grid_lead as lead
    import test_m7_ui_strips as ui


HEADER = Struct("<16Q32s32s32s32s")
EVENT = Struct("<QQIIII32s")
BYTES = HEADER.size + 4*EVENT.size
ACTORS = (41, 72, 113, 151)  # source, mapped writer, queue, retirement
# Independent pin of the corrected joint cook's synthetic XZ descriptor
# with m7_grid_admission._programs' strips-v1 replacement marker.
PROGRAM = bytes.fromhex("e5a77ef9c8ab201f9d5e5fec47b1b4f5d27d6aedd23234a2e41d46ddc0c1cd04")
AT = lead.LEAD+lead.s.UI.frame
DATES = (2403551, 2425000, 2430400, 2432400)
# One independent control and final map per source. The third option would
# need its own approval before the transition, never an in-flight revision.
RAW = ("8db372d679fbf5f6d64aa688454f5644f67785e69503e67957c524668a90d44a",
       "00bbd5e5bd12a6a82d1cd84d72a52f903b97a6f4a50c397dce59fc9efa06afb7",
       "e41143f3fd94e8812b8e95f7633bc751ba37e4b59bd059d1f95e009a5afc26b0")
FINAL = ("1c50547949a03f246c9c374e3eeb4b51a6c92ad05cb9e2e1c8f34fd245b6c74f",
         "1eecf8b1432ca6a03f3b4d48117ba8f746dda7be5b037195c9ead6bb2d5eb8e3",
         "29b6e042b7e57466600479a29602fa11748bd4b0d2ac3a3c7b874064c9855c19")
COMPACT = ("32deedfb43541ede5eb5313f9517a8a9d120d31d320427806ea18b3fc17e6e7b",
           "fdce7a11cadb300165e894bf7840e3dabbbb590d982651717aab3533735f2d19",
           "0ea1f6c8f31a93d07f28fe81176f424095fc6145da530b03293f74950d615152")
COMPACT_READY = 2417547


class Grant(NamedTuple):
    version: int
    lease: int
    store: int
    surface: int
    epoch: int
    generation: int
    batch: int
    frame: int
    actors: tuple
    dates: tuple
    control: bytes
    source: bytes
    final: bytes
    program: bytes


class Receipt(NamedTuple):
    actor: int
    lease: int
    stage: int
    started: int
    finished: int
    current: bool
    evidence: bytes


def grant(index, *, compact=False):
    if type(index) is not int or not 0 <= index < 3 or type(compact) is not bool:
        raise ValueError("unapproved choice")
    source = (ui.SCREEN_HASH, ui.DENSE_HASH, ui.MIXED_HASH)[index]
    version = 2 if compact else 1
    dates = (COMPACT_READY, *DATES[1:]) if compact else DATES
    control = COMPACT[index] if compact else RAW[index]
    return Grant(version, 1000*version+1+index, 51, 73, 1, 11, 19, AT, ACTORS, dates,
                 bytes.fromhex(control), bytes.fromhex(source), bytes.fromhex(FINAL[index]), PROGRAM)


def expected(g, stage):
    # A current sealed source, joined exact mapping, installed program and
    # successful final-map fence/remap. No separate GPU readback on the path.
    ready, submit, _, retired = g.dates
    start = (ready, ready+20, submit-20, retired)[stage]
    digest = (g.control if g.version in (2, 3, 4) else g.source, g.source, g.program, g.final)[stage]
    return Receipt(g.actors[stage], g.lease, stage, start, start+20, True, digest)


def price(base, *, extra=0, refill=False):
    """Extra traffic in addition to all four screen directions and ledger."""
    if (type(base) is not int or base < 0 or type(extra) is not int or extra < 0
            or type(refill) is not bool):
        raise ValueError("unknown debit")
    cost = base + 4*2*BYTES + extra + (lead.BREAKS if refill else 0)
    if cost > lead.s.LIMIT:
        raise BufferError("display traffic")
    return cost


def _display(compact):
    display = lead.plan(lead.permit()).displays[AT]
    if compact:
        debit = 3*lead.s.MANDATORY + 2*lead.BOOK + 32768 + 2*819200 + 196608 + 3*999424
        return display._replace(asset=display.asset._replace(ready=COMPACT_READY),
                                charged=debit, whole_slot_ready=COMPACT_READY)
    return display


class _Receipts:
    """Shared record layout. Each variant must first check its exact grant and calendar."""
    def __init__(self, g, display, extent):
        row = display.asset
        if ((row.ready, row.submitted, row.fence, row.remapped) != g.dates
                or row.ui != extent or row.mapping != row.ui
                or g.dates[-1]+20 >= (AT+1)*1000000//30):
            raise BufferError("late writer or receipt")
        self.cost = price(display.charged+lead.permit().other[AT])
        self.g = g
        self.cursor = 0
        self.data = bytearray(BYTES)
        HEADER.pack_into(self.data, 0, *g[:8], *g.actors, *g.dates, *g[10:])

    def append(self, event, *, live):
        if not 0 <= self.cursor < 4:
            raise ValueError("inactive lease")
        due = expected(self.g, self.cursor)
        if not lead.s._same(live, self.g) or lead.s._same(event, due._replace(current=False)):
            # A confirmed failure or withdrawal spends the lease. Before
            # queue submission discard private work. After it, also retire
            # the uncertain image before reuse. No same-date fallback.
            self.cursor = -1
            self.data[0] = 0
            raise ValueError("retired")
        if not lead.s._same(event, due):
            raise ValueError("stale, wrong or out-of-order receipt")
        EVENT.pack_into(self.data, HEADER.size+self.cursor*EVENT.size, *event)
        self.cursor += 1

    def published(self, *, live):
        if self.cursor != 4 or not lead.s._same(live, self.g):
            raise ValueError("incomplete or withdrawn")
        g = self.g
        if HEADER.unpack_from(self.data) != (*g[:8], *g.actors, *g.dates, *g[10:]):
            raise ValueError("changed choice")
        for stage in range(4):
            if EVENT.unpack_from(self.data, HEADER.size+stage*EVENT.size) != expected(g, stage):
                raise ValueError("changed receipt")
        return g.final


class Book(_Receipts):
    """Offline oracle for one independently selected, non-reusable lease."""
    def __init__(self, index, g, display, *, compact=False):
        if not lead.s._same(g, grant(index, compact=compact)):
            raise ValueError("foreign grant")
        if not lead.s._same(display, _display(compact)):
            raise ValueError("wrong calendar")
        super().__init__(g, display, ui.SIZE)


class PaidScreen(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.display = lead.plan(lead.permit()).displays[AT]

    def test_once_per_choice_and_exact_current_seal(self):
        for index in range(3):
            g = grant(index)
            book = Book(index, g, self.display)
            raw, packed, masks, _ = ui.trial(dense=index == 1, mixed=index == 2)
            ui.validate(raw, packed, masks)
            self.assertEqual((sha256(raw).digest(), sha256(packed).digest()), (g.control, g.source))
            atlas = bytearray(packed[:ui.IMAGE])
            ui.ui.refill(atlas, packed[ui.IMAGE:ui.IMAGE+ui.STREAM], ui.STREAM)
            for stage in range(4):
                self.assertRaises(ValueError, book.published, live=g)
                book.append(expected(g, stage), live=g)
            self.assertEqual(book.published(live=g), sha256(atlas).digest())
            self.assertRaises(ValueError, book.append, expected(g, 3), live=g)
            self.assertRaises(ValueError, book.published, live=g._replace(batch=20))
            for where in (0, 255, 256, 320, 384, 511):
                book.data[where] ^= 1
                self.assertRaises(ValueError, book.published, live=g)
                book.data[where] ^= 1

    def test_no_cross_actor_or_predecessor_credit(self):
        g = grant(2)
        legacy = sha256(b"qualified-joint-boot:17D:strips-v1:synthetic").digest()
        self.assertRaises(ValueError, Book, 2, g._replace(program=legacy), self.display)
        for change in (dict(batch=True), dict(frame=72.0), dict(store=1), dict(surface=74),
                       dict(epoch=True), dict(generation=10), dict(actors=ACTORS[::-1]),
                       dict(program=bytes(32)), dict(source=grant(0).source), dict(final=bytearray(g.final))):
            self.assertRaises(ValueError, Book, 2, g._replace(**change), self.display)
        self.assertRaises(ValueError, Book, 2, g, self.display._replace(current=1))
        book = Book(2, g, self.display)
        for stage in range(4):
            event = expected(g, stage)
            original = bytes(book.data)
            for wrong in (expected(g, (stage+1)%4), expected(grant(0), stage),
                          event._replace(current=1),
                          event._replace(started=event.started-1), event._replace(finished=event.finished+1),
                          event._replace(actor=ACTORS[(stage+1)%4]), event._replace(evidence=bytes(32))):
                self.assertRaises(ValueError, book.append, wrong, live=g)
            self.assertEqual(bytes(book.data), original)
            book.append(event, live=g)

    def test_withdrawal_at_every_cut_retires_the_exact_lease(self):
        g = grant(0)
        for cut in range(4):
            for live, success in ((g, False), (g._replace(generation=12), True)):
                book = Book(0, g, self.display)
                for stage in range(cut):
                    book.append(expected(g, stage), live=g)
                event = expected(g, cut)
                self.assertRaises(ValueError, book.append, event._replace(current=success), live=live)
                self.assertRaises(ValueError, book.append, event, live=g)
                self.assertRaises(ValueError, book.published, live=g)
                self.assertEqual(book.data[0], 0)

    def test_budget_rejects_both_unfunded_fallbacks(self):
        self.assertEqual((HEADER.size, EVENT.size, BYTES), (256, 64, 512))
        self.assertEqual(80*128+16*256+6*256+105*128+256+BYTES, 30080)
        self.assertLessEqual(30080, lead.BOOK)
        self.assertEqual(lead.s._us(2*BYTES, lead.cap.source), 4)
        base = self.display.charged+lead.permit().other[AT]
        self.assertEqual((base, price(base)), (59108192, 59112288))
        spare = lead.s.LIMIT-price(base)
        self.assertEqual(price(base, extra=spare), lead.s.LIMIT)
        self.assertRaises(BufferError, price, base, extra=spare+1)
        self.assertRaises(BufferError, price, base, extra=ui.SIZE)
        self.assertRaises(BufferError, price, base, refill=True)
        self.assertEqual(price(base-lead.BREAKS, refill=True), price(base))

    def test_compact_requires_its_own_lease_and_bound(self):
        display = _display(True)
        for index in range(3):
            g = grant(index, compact=True)
            full = grant(index)
            self.assertRaises(ValueError, Book, index, full, display, compact=True)
            self.assertRaises(ValueError, Book, index, g, self.display, compact=True)
            self.assertRaises(ValueError, Book, index, g, display)
            book = Book(index, g, display, compact=True)
            self.assertEqual(book.cost, 59994976)
            self.assertEqual(full.source, g.source)
            self.assertNotEqual(expected(g, 0).evidence, expected(full, 0).evidence)
            for stage in range(4):
                self.assertRaises(ValueError, book.append, expected(full, stage), live=g)
                book.append(expected(g, stage), live=g)
            self.assertEqual(book.published(live=g), full.final)


if __name__ == "__main__":
    unittest.main()
