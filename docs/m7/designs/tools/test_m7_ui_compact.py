"""D19 cold compact source on live 24 of a separately authorized lead.

Offline proof only. Require one immutable source in the existing reservation,
one extra 16 KiB working page and producer-side hashes on the two reads.
"""
from hashlib import sha256
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_ui_strips_receipts as paid
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_ui_strips_receipts as paid


lead, ui = paid.lead, paid.ui
s, page = lead.s, lead.w.PAGE
START, PAD, END = 716_544, 908_352, 908_544
STORED = ui.SIZE - (END-START)


def rounded(n):
    return lead.w.ceil_div(n, page)*page


def cook(index):
    """Omit only the unused third strip upload and its alignment bytes."""
    g = paid.grant(index, compact=True)
    old, packed, masks, _ = ui.trial(dense=index == 1, mixed=index == 2)
    ui.validate(old, packed, masks)
    if (sha256(old).digest() != paid.grant(index).control
            or sha256(packed).digest() != g.source
            or any(packed[START:PAD]) or packed[PAD:END] != b"\xfe"*(END-PAD)):
        raise ValueError("uncertified input")
    source = (packed[:START]+packed[END:]).ljust(rounded(STORED), b"\x00")
    if sha256(source).digest() != g.control:
        raise ValueError("compact source changed")
    return old, packed, masks, source


def write(index, grant, source):
    """Hash the stored image first. Reconstruct directly into the private ring.

    The live producer must reuse each loaded block for SHA and the writer.
    Python arrays and all subsequent byte comparisons are offline oracles.
    """
    if (not s._same(grant, paid.grant(index, compact=True))
            or type(source) is not bytes or len(source) != rounded(STORED)
            or sha256(source).digest() != grant.control):
        raise ValueError("unapproved compact source or lease")
    ring = bytearray(lead.m.STAGE)
    scratch = bytearray(page)
    scratch[64:128] = b"\xfe"*64
    digest = sha256()
    cursor = 0
    with memoryview(source) as raw, memoryview(scratch) as tile, memoryview(ring) as dst:
        def emit(block):
            nonlocal cursor
            digest.update(block)
            dst[cursor:cursor+64] = block
            cursor += 64

        for i in range(0, START, 64):
            emit(raw[i:i+64])
        for _ in range(START, PAD, 64):
            emit(tile[:64])
        for _ in range(PAD, END, 64):
            emit(tile[64:128])
        for i in range(START, STORED, 64):
            emit(raw[i:i+64])
        if cursor != ui.SIZE or any(raw[STORED:]) or digest.digest() != grant.source:
            raise ValueError("discard unsealed writer")
    return ring


def display(trace):
    """Price all services on the source date, substituting only its writer."""
    old = trace.displays[paid.AT]
    row = old.asset
    stored, constants, expanded = map(rounded, (STORED, END-START, ui.SIZE))
    # Book and mandatory lanes stay. The receipt book adds four read/write
    # pairs separately. Keep the original decoded debit and whole mapping.
    if (old.charged != 3*s.MANDATORY+2*lead.BOOK+4*ui.SIZE
            or row.mapping != row.ui or row.ui != ui.SIZE or row.decoded != ui.SIZE):
        raise ValueError("changed baseline")
    charged = (3*s.MANDATORY+2*lead.BOOK+2*page
               + 2*stored+constants+3*expanded)
    # Three setups. Two compact reads and constant generation. Charge both
    # hashes at the source floor in addition to the full writer at stage rate.
    cap = lead.cap
    ready = lead.LIVE+s.UI.ready + 3*cap.setup + s._us(expanded, cap.stage)
    ready += sum(s._us(n, cap.source) for n in
                 (stored, stored, constants, stored, expanded, 2*lead.BOOK, page, page))
    return old._replace(asset=row._replace(ready=ready), whole_slot_ready=ready, charged=charged)


class CompactScreen(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.trace = lead.plan(lead.permit())
        cls.display = display(cls.trace)

    def test_every_staged_byte_receipt_and_final_map(self):
        self.assertEqual((STORED, rounded(STORED)), (803840, 819200))
        self.assertEqual((START, END, ui.SIZE), (ui.IMAGE+192256, 908544, 995840))
        for index in range(3):
            old, packed, masks, source = cook(index)
            g = paid.grant(index, compact=True)
            book = paid.Book(index, g, self.display, compact=True)
            ring = write(index, g, source)
            image = bytes(ring[:ui.SIZE])
            self.assertEqual(image, packed)
            self.assertEqual((len(ring), any(ring[ui.SIZE:])), (4*1048576, False))
            ui.validate(old, image, masks)
            atlas = bytearray(image[:ui.IMAGE])
            ui.ui.refill(atlas, image[ui.IMAGE:ui.IMAGE+ui.STREAM], ui.STREAM)
            evidence = (sha256(source).digest(), sha256(image).digest(), g.program, sha256(atlas).digest())
            for stage, digest in enumerate(evidence):
                event = paid.expected(g, stage)
                self.assertEqual(event.evidence, digest)
                book.append(event, live=g)
            self.assertEqual(book.published(live=g), evidence[-1])
            self.assertEqual(book.cost, 59_994_976)

    def test_no_other_source_or_lease(self):
        g = paid.grant(2, compact=True)
        source = cook(2)[-1]
        for i in (0, START-1, START, STORED-1, STORED, len(source)-1):
            corrupt = source[:i]+bytes([source[i]^1])+source[i+1:]
            self.assertRaises(ValueError, write, 2, g, corrupt)
        for bad in (bytearray(source), memoryview(source), source[:-1], source+b"\0"):
            self.assertRaises(ValueError, write, 2, g, bad)
        for changed in (paid.grant(2), paid.grant(0, compact=True), g._replace(epoch=True),
                        g._replace(generation=12), g._replace(dates=paid.DATES)):
            self.assertRaises(ValueError, write, 2, changed, source)
        self.assertRaises(ValueError, paid.Book, 2, g, self.trace.displays[paid.AT], compact=True)

    def test_timing_and_charged_boundaries(self):
        g = paid.grant(0, compact=True)
        row = self.display.asset
        self.assertEqual((row.ready, row.submitted, row.fence, row.remapped),
                         (2417547, 2425000, 2430400, 2432400))
        a, b, c, d = (paid.expected(g, i) for i in range(4))
        self.assertEqual((a.started, b.started, c.finished, d.started),
                         (row.ready, a.finished, row.submitted, row.remapped))
        self.assertEqual((c.started-b.finished, d.finished), (7393, 2432420))
        self.assertEqual((paid.AT+1)*1000000//30-d.finished, 913)
        prices = [r.charged+n for r, n in zip(self.trace.displays, lead.permit().other)]
        self.assertEqual(prices[paid.AT]+ui.SIZE, 60_104_032)
        base = self.display.charged+lead.permit().other[paid.AT]
        prices[paid.AT] = paid.price(base)
        self.assertEqual((max(prices), sum(prices)-sum(lead.permit().other)), (59994976, 911868352))
        self.assertEqual(paid.price(base, extra=5024), s.LIMIT)
        for extra in (5025, page, rounded(ui.SIZE), lead.BREAKS):
            self.assertRaises(BufferError, paid.price, base, extra=extra)
        for banks, peak in ((1, 1595074842), (3, 1609197850)):
            cost = lead._price(self.trace.old, banks=banks, extra=page)
            self.assertEqual((cost["peak"], cost["fit"], cost["comfortable"]), (peak, 72, 0))

    def test_dense_external_draw_sensitivity(self):
        # A different question from the padded display quote. If exact GPU
        # uploads plus one cold draw fetch all land inside 60 us, how much
        # bandwidth is needed before unrelated work, blending or padding?
        records = 3*10304 + (ui.N+ui.EXTRAS)*ui.STRIDE + 2048
        copy = ui.IMAGE+ui.STREAM+records
        fetch = records+ui.STREAM
        self.assertEqual((copy, fetch), (803008, 278720))
        self.assertEqual(lead.w.ceil_div((2*copy+fetch)*1000000, 60), 31_412_266_667)
        # Add the draw only if it is absent from every other charge.
        base = self.display.charged+lead.permit().other[paid.AT]
        self.assertEqual(paid.price(base)+fetch-s.LIMIT, 273696)
        self.assertRaises(BufferError, paid.price, base, extra=fetch)


if __name__ == "__main__":
    unittest.main()
