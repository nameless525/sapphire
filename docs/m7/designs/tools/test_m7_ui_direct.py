"""D19 direct mapping for the three prequalified strip cooks on live 24.

Separate offline grant. Keep both immutable source reads, original decode
debit, private ring, four joins, atlas refill, unrelated work and deadlines.
"""
from hashlib import sha256
from pathlib import Path
from struct import unpack_from
import sys
import unittest

if __package__:
    from . import test_m7_ui_compact as compact
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_ui_compact as compact


paid, lead, ui, s = compact.paid, compact.lead, compact.ui, compact.s
SIZE = compact.STORED
READY = 2_416_088
DIRECT = ("54a52749b1df3f35d997cb9a2e0b04621c5c1874789550216cdc99b4c381974e",
          "ecb553f29fcb83effa33ee571270f8ccf08be8c21c983f65e10acdae92947aab",
          "4c824729eb708b74c44e8c7672ac302801b01217c5aaf5bb6a6780f8d33eb41a")


def grant(index):
    prior = paid.grant(index, compact=True)
    return prior._replace(version=3, lease=3001+index, source=bytes.fromhex(DIRECT[index]),
                          dates=(READY, *prior.dates[1:]))


def display(*, read=lead.cap.source):
    """Replace only the writer and bytes on the approved screen date."""
    old = lead.plan(lead.permit()).displays[paid.AT]
    cap, page, n = lead.cap, compact.page, compact.rounded(SIZE)
    if type(read) is not int or not 0 < read <= cap.source:
        raise ValueError("unqualified service")
    # Bill source twice and all three mapped legs, rounded separately.
    # Time both hashes separately from transfer, with no external reread.
    charged = 3*s.MANDATORY + 2*lead.BOOK + 2*page + 5*n
    ready = lead.LIVE+s.UI.ready + 3*cap.setup + 2*s._us(n, read) + s._us(n, cap.stage)
    ready += sum(s._us(k, cap.source) for k in (n, n, 2*lead.BOOK, page, page))
    if ready+60 > old.asset.submitted:
        raise BufferError("late after reader checks")
    return old._replace(asset=old.asset._replace(ready=ready, ui=SIZE),
                        whole_slot_ready=ready, charged=charged)


class Book(paid._Receipts):
    def __init__(self, index, g, screen):
        if not s._same(g, grant(index)) or not s._same(screen, display()):
            raise ValueError("wrong direct grant or calendar")
        super().__init__(g, screen, SIZE)


def write(index, g, source, dst):
    if not s._same(g, grant(index)):
        raise ValueError("wrong direct writer grant")
    return _copy(g, source, dst)


def _copy(g, source, dst):
    """Use the same loaded bytes for the second pass hash and direct copy."""
    if (type(source) is not bytes
            or len(source) != compact.rounded(SIZE) or sha256(source).digest() != g.control
            or type(dst) is not memoryview or dst.readonly or dst.format != "B"
            or dst.ndim != 1 or not dst.c_contiguous or len(dst) != SIZE):
        raise ValueError("foreign source, lease or mapping")
    digest = sha256()
    for i in range(0, SIZE, 64):
        block = source[i:i+64]
        digest.update(block)
        dst[i:i+64] = block
    if digest.digest() != g.source:
        raise ValueError("discard private writer")
    return digest.digest()


def replay(view, expanded, masks):
    """Offline byte oracle for the actual offsets, three draws and final map."""
    if not view.readonly or len(view) != SIZE:
        raise ValueError("unsealed range")
    image = bytes(view[:ui.IMAGE])
    if image != expanded[:ui.IMAGE]:
        raise ValueError("book, pins, SDF or strip image")
    draws = (*ui.BASES, ui.EXTRAS+ui.N)
    cursor = ui.ui.aligned(ui.IMAGE+ui.STREAM, 256)
    removed = compact.END-compact.START
    for base in ui.BASES:
        if unpack_from("<I", view, cursor)[0] != base:
            raise ValueError("wrong painter order")
        cursor += ui.ui.aligned(10304, 256)
    if cursor+removed != ui.RECORDS:
        raise ValueError("wrong binding alignment")
    for first, end in zip(draws, draws[1:]):
        for i in range(max(ui.EXTRAS, first), end):
            word = unpack_from("<I", view, cursor+i*ui.STRIDE+12)[0]
            pos = (i-ui.EXTRAS)*ui.ui.MASK
            if ui.packed(image, word) != masks[pos:pos+ui.ui.MASK]:
                raise ValueError("wrong glyph")
    theme = ui.ui.aligned(cursor+draws[-1]*ui.STRIDE, 256)
    if (theme+2048 != SIZE or view[compact.START:] != expanded[compact.END:]
            or view[ui.IMAGE:compact.START] != expanded[ui.IMAGE:compact.START]):
        raise ValueError("changed records, theme, refill or alignment")
    # All three draws have finished. Replay the three actual XZ regions
    # with aligned source pitches and an exact 96-byte tail beside the pins.
    atlas = bytearray(image)
    offset = ui.IMAGE
    for x, y, w, h in ((512, 0, 512, 256), (768, 256, 256, 238), (768, 494, 96, 1)):
        for row in range(y, y+h):
            at = row*1024+x
            atlas[at:at+w] = view[offset:offset+w]
            offset += ui.ui.aligned(w, 256)
    if offset != compact.START:
        raise ValueError("refill extent")
    return sha256(atlas).digest()


class DirectScreen(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.trace, cls.screen = lead.plan(lead.permit()), display()

    def test_same_reader_and_reservations(self):
        if __package__:
            from . import m7_grid_admission as joint
        else:
            import m7_grid_admission as joint
        # The shifted buffer-copy sources cannot change any shader binding.
        manifest = joint.grid.floor.boot.example()
        audit = joint._programs(manifest)
        self.assertEqual((audit["keys"], audit["coexisting"], audit["sites_to_repeat"]),
                         (45, 50, 65))
        for profile in (manifest.fixed, manifest.floor):
            for role in ("ui", "map", "photo_panels"):
                raw = profile.blobs["17D", role]
                self.assertEqual(sha256(raw+b":strips-v1").digest(), grant(0).program)
        for banks, peak in ((1, 1595074842), (3, 1609197850)):
            self.assertEqual(lead._price(self.trace.old, banks=banks, extra=compact.page)["peak"],
                             peak)

    def test_private_writer_draws_and_exact_publication(self):
        self.assertEqual((SIZE, SIZE % 256, self.screen.asset.decoded), (803840, 0, 995840))
        for index in range(3):
            g, row = grant(index), self.screen.asset
            book = Book(index, g, self.screen)
            _, expanded, masks, source = compact.cook(index)
            # The canonical final prefix cannot serve as a persistent
            # dictionary. Even allowing unaligned starts, glyph zero
            # has neither a full linear span nor any valid strip pair.
            final_map = source[ui.IMAGE:ui.IMAGE+ui.STREAM]
            first = masks[:ui.ui.MASK]
            self.assertNotIn(first, final_map)
            for width in range(1, 12):
                self.assertFalse(all(p in final_map for p in ui._parts(first, width)))
            # Resume the isolated writer after the last mapping on date 56.
            ring = ui.ring._Ring()
            ring.frame = row.frame
            ring.joined = max(r.asset.remapped for r in self.trace.displays[:row.frame] if r.asset)
            with ring.write(row, 0, SIZE, lead.LIVE+s.UI.ready, row.ready) as dst:
                digest = write(index, g, source, dst)
            with ring.seal(row, row.ready) as sealed:
                self.assertEqual(sha256(sealed).digest(), digest)
                self.assertEqual(sealed, source[:SIZE])
                for stage in range(3):
                    book.append(paid.expected(g, stage), live=g)
                self.assertRaises(ValueError, book.published, live=g)
                final = replay(sealed, expanded, masks)
            self.assertEqual((ring.mapped, ring.joined), (SIZE, row.remapped))
            book.append(paid.expected(g, 3)._replace(evidence=final), live=g)
            self.assertEqual(book.published(live=g), g.final)
            self.assertEqual(book.cost, 59_257_696)

    def test_old_rights_and_cancellation(self):
        g = grant(0)
        for prior, old in ((paid.grant(0), self.trace.displays[paid.AT]),
                           (paid.grant(0, compact=True), compact.display(self.trace))):
            self.assertRaises(ValueError, Book, 0, prior, self.screen)
            self.assertRaises(ValueError, Book, 0, g, old)
            self.assertRaises(ValueError, paid.Book, 0, g, old, compact=prior.version == 2)
            self.assertRaises(ValueError, Book(0, g, self.screen).append,
                              paid.expected(prior, 0), live=g)
        for stage in range(4):
            book = Book(0, g, self.screen)
            for i in range(stage):
                book.append(paid.expected(g, i), live=g)
            due = paid.expected(g, stage)
            self.assertRaises(ValueError, book.append, due._replace(current=False), live=g)
            self.assertRaises(ValueError, book.append, due, live=g)
            self.assertRaises(ValueError, book.published, live=g)
        source = compact.cook(0)[-1]
        with memoryview(bytearray(SIZE)) as dst:
            for i in (0, compact.START-1, compact.START, SIZE-1, len(source)-1):
                bad = source[:i]+bytes([source[i]^1])+source[i+1:]
                self.assertRaises(ValueError, write, 0, g, bad, dst)
                self.assertFalse(any(dst))
            self.assertRaises(ValueError, write, 0, g, source, dst[:-1])
            self.assertRaises(ValueError, write, 0, g, source, dst.toreadonly())

    def test_traffic_and_cold_refusal(self):
        g = grant(0)
        self.assertEqual(tuple(self.screen.asset[-5:-1]), g.dates)
        a, b, c, d = (paid.expected(g, i) for i in range(4))
        self.assertEqual((a.started, b.started, c.started-b.finished, d.finished),
                         (2416088, a.finished, 8852, 2432420))
        self.assertEqual(display(read=176*s.MIB).asset.ready, 2420082)
        self.assertRaises(ValueError, Book, 0, g, display(read=176*s.MIB))
        # Vary only the two source reads, keeping hashes and book work
        # at the original rates. Equal endpoint uses all pre-submit slack.
        self.assertEqual(display(read=119_277_811).asset.ready+60, g.dates[1])
        self.assertRaises(BufferError, display, read=119_277_810)
        self.assertRaises(BufferError, display, read=96*s.MIB)
        other = lead.permit().other
        costs = [r.charged+n for r, n in zip(self.trace.displays, other)]
        base = self.screen.charged+other[paid.AT]
        costs[paid.AT] = paid.price(base)
        self.assertEqual((max(costs), sum(costs)-sum(other)), (59517280, 911131072))
        self.assertEqual(paid.price(base, extra=742304), s.LIMIT)
        fetch = ui.STREAM+3*10304+(ui.N+ui.EXTRAS)*ui.STRIDE+2048
        self.assertEqual(paid.price(base, extra=fetch), 59536416)
        for extra in (742305, compact.rounded(SIZE), 2*1280*590*4):
            self.assertRaises(BufferError, paid.price, base, extra=extra)


if __name__ == "__main__":
    unittest.main()
