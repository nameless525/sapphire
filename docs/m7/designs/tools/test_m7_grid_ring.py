"""Offline readback of the early GVP1, direct W7 and Fresh D19 mapping.

One leased 4 MiB staging buffer. The other mandatory lanes remain separately
reserved. Cooked inputs, original planes, CPU readback and hashes are test
equipment. The cuts are modeled, with no device timing or publication claim.
"""
from contextlib import contextmanager
from hashlib import sha256, shake_256
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_grid_source as writer, test_m7_ui_pages as ui
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_grid_source as writer
    import test_m7_ui_pages as ui


m, s, w, p, source = writer.m, writer.s, writer.w, writer.p, writer.source
CAP = writer.CAP
# Independent concatenation of SHAKE-256 ordinal halves, original _pack
# spans in write order and the Fresh screen (joined cold rectangles).
RING_HASH = "2c12a8adeeea562945700fa5de7ff9fba6128f97dc78c0e1617f2a9e92102224"
SCREEN_HASH = "15e04e65324a1ebbef54adcf72a808005ae43484ca5257bb34bc8369b6aeb8d3"
SCREEN_LENGTHS = (524288, 192096, 191808, 10304, 10304, 10304, 53664, 2048)


def _fresh():
    """Prepared D19 fixture. The SDF reserve and non-texture data are
    synthetic byte controls only. Put the 236 extra quads on page one.
    """
    masks = b"".join(map(ui.mask, range(2000)))
    pins = b"".join(map(ui.mask, range(2000, 2035)))
    book = bytes((x+11*y) % 256 for y in range(256) for x in range(256))
    fresh = bytearray(b"\xcd" * (1024*512))
    cut = 667*ui.MASK
    ui.cold(fresh, masks[:cut]+pins[:15*ui.MASK], book, pins[15*ui.MASK:], False)
    uniforms = tuple(base.to_bytes(4, "little")+shake_256(b"page"+bytes([i])).digest(10300)
                     for i, base in enumerate((0, 903, 1570)))
    return (bytes(fresh), masks[cut:2*cut], masks[2*cut:], *uniforms,
            shake_256(b"instances").digest(2236*24), shake_256(b"theme").digest(2048))


def _screen(target, chunks):
    # Each refill has one partial last C2 row. Never round a destination
    # width into live pins. Put alignment bytes before the theme binding.
    cursor = 0
    for i, data in enumerate(chunks):
        end = cursor+len(data)
        target[cursor:end] = data
        cursor = ui.aligned(end, 256)
        target[end:cursor] = (b"\xfe" if i in (1, 2) else b"\0") * (cursor-end)
    if cursor != len(target):
        raise BufferError("incomplete screen")


def _check_screen(view, chunks):
    """Replay all seven texture commands, checking each run before refill."""
    if not view.readonly or sha256(view).hexdigest() != SCREEN_HASH:
        raise ValueError("screen readback")
    atlas = bytearray(view[:524288])
    reference = bytearray(chunks[0])
    if atlas != reference:
        raise ValueError("first image")
    cursor = 524288
    for active, rows, tail in zip(chunks[1:3], (238, 237), (96, 64)):
        ui.refill(reference, active, 667*ui.MASK)
        for x, y, width, height in ((512, 0, 512, 256), (768, 256, 256, rows),
                                    (768, 256+rows, tail, 1)):
            for row in range(y, y+height):
                pos = row*1024+x
                atlas[pos:pos+width] = view[cursor:cursor+width]
                cursor += ui.aligned(width, 256)
        if atlas != reference:
            raise ValueError("refill changed pinned bytes")
    for data in chunks[3:]:
        if view[cursor:cursor+len(data)] != data:
            raise ValueError("screen buffer")
        cursor += ui.aligned(len(data), 256)
    if cursor != len(view):
        raise ValueError("trailing screen bytes")


def _begin(row):
    return w.ceil_div(row.frame*1_000_000, 30)


class _Ring:
    """Only a closed contiguous prefix can be extended, then sealed once."""
    def __init__(self):
        self.storage = bytearray(m.STAGE)
        self.frame = self.cursor = self.joined = self.mapped = self.peak = 0
        self.busy = False
        self.digest = sha256()

    def _closed(self):
        """Offline CPython export probe. Closing a parent memoryview does
        not close slices, casts or derived read-only views. A live export
        blocks even a one-byte resize. Restore the unused tail immediately.
        """
        try:
            self.storage.append(self.storage.pop())
        except BufferError as exc:
            raise BufferError("escaped mapping view") from exc

    @contextmanager
    def write(self, row, lo, hi, acquire, finish):
        if (self.busy or row.frame != self.frame or lo != self.cursor
                or not 0 <= lo < hi <= row.mapping <= len(self.storage)
                or not max(self.joined, _begin(row)) <= acquire < finish <= row.submitted):
            raise BufferError("writer lease")
        self.busy = True
        # Any exception leaves the lease unusable. Close even failed views.
        with memoryview(self.storage)[lo:hi] as span:
            yield span
        self._closed()
        self.cursor, self.joined = hi, finish
        self.busy = False

    @contextmanager
    def seal(self, row, ready):
        if (self.busy or self.frame != row.frame or self.cursor != row.mapping
                or self.joined != ready or ready > row.submitted
                or row.submitted+CAP.submit+CAP.fence > row.fence
                or row.fence+CAP.remap > row.remapped):
            raise BufferError("incomplete or busy mapping")
        self.busy = True
        self._closed()
        with memoryview(self.storage)[:self.cursor].toreadonly() as sealed:
            self.digest.update(sealed)
            yield sealed
        self._closed()
        self.mapped += self.cursor
        self.peak = max(self.peak, self.cursor)
        self.cursor = 0
        self.joined = row.remapped
        self.frame += 1
        self.busy = False


def _pair(ring, pair, packet, destination, finish, gather_us, stream):
    """The verified source remains pinned across both mappings. Advance
    the display inside direct's callback without saving any gathered views.
    """
    expected, body, reference = m.codec.cook(destination.ordinal)
    if not s._same(packet, expected) or packet.output_hash != destination.output_hash:
        raise ValueError("wrong stream packet")
    part = count = 0

    def close():
        row = pair[part]
        piece = row.piece
        if count != 33 or ring.cursor != piece.end-piece.start:
            raise ValueError("incomplete stream prefix")
        offset = piece.start-destination.start
        finish(row, memoryview(reference)[offset:offset+ring.cursor])
        stream["copies"] += count
        stream["staged"] += piece.end-piece.start

    def deliver(index, offset, view):
        nonlocal part, count
        if (type(index) is not int or not part <= index <= 1 or type(offset) is not int
                or type(view) is not memoryview or view.obj is not body or not view.readonly
                or view.format != "B" or view.ndim != 1 or not view.c_contiguous):
            raise ValueError("invalid stream fragment")
        if index != part:
            close()
            part, count = 1, 0
        row = pair[part]
        end = offset+len(view)
        if not 0 <= offset < end <= row.piece.end-row.piece.start or count >= 33:
            raise ValueError("stream range")
        # Use cumulative rounding, exactly one setup and 33 range charges.
        start = max(_begin(row), row.proof.verified)
        joined = start+CAP.setup+s._us(end, CAP.stage)+(count+1)*gather_us
        if joined >= w.SUBMIT+destination.ordinal*w.PERIOD:
            raise BufferError("late stream prefix")
        with ring.write(row, offset, end, ring.joined if count else start, joined) as target:
            target[:] = view
        count += 1

    source.direct(packet, body, deliver)
    if part != 1:
        raise ValueError("missing second mapping")
    close()
    stream["stored_per_pass"] += packet.stored


def _replay(original, rows, book, packets, chunks, *, gather_us=0):
    ready = writer.guarded_ready(rows, gather_us=gather_us)
    source.check_book(book)
    if type(packets) is not tuple or len(packets) != m.g.SLOTS:
        raise ValueError("source archive")
    if (type(chunks) is not tuple or any(type(x) is not bytes for x in chunks)
            or tuple(map(len, chunks)) != SCREEN_LENGTHS):
        raise ValueError("screen shape")
    templates = tuple(m.t._row_templates())
    ring = _Ring()
    buffers = tuple(bytearray(n) for n in p.EXTENTS)
    writes, bindings = [], []
    joined = sha256()
    stream = dict(stored_per_pass=0, copies=0, staged=0)
    screen = {}

    def finish(row, reference=None):
        owned, cut = writer._windows(row, gather_us)
        if cut != ready[row.frame]:
            raise BufferError("writer deadline")
        for slot, lo, hi, start, stop in owned:
            with ring.write(row, lo, hi, start, stop) as span:
                bindings.append(writer._fill(book, packets[slot], slot, span, templates))
        if row.ui:
            # The uncompressed screen_plan supplies a size only. This lease
            # immediately follows the actual GVP1 bytes on display 24.
            start = max(ring.joined, s.UI.ready)
            ui_start = row.mapping-row.ui
            if (start+CAP.setup+s._us(row.ui, CAP.stage) != cut
                    or not row.submitted+CAP.submit <= s.UI.last_reader <= row.fence):
                raise BufferError("screen cut")
            with ring.write(row, ui_start, row.mapping, start, cut) as span:
                _screen(span, chunks)
        with ring.seal(row, cut) as sealed:
            if row.piece:
                size = row.piece.end-row.piece.start
                if row.piece.start != stream["staged"] or sealed[:size] != reference:
                    raise ValueError("stream readback")
                joined.update(sealed[:size])
            if row.ui:
                _check_screen(sealed[ui_start:], chunks)
                screen.update(frame=row.frame, start=ui_start, end=len(sealed), staged=row.ui,
                              sha256=SCREEN_HASH)
            writer._copy(sealed, owned, buffers, row.frame, writes)

    # guarded_ready authenticates all dates, source releases and partitions.
    for packet, dest in zip(m.stream_fixture()[0], m.destinations()):
        f = ring.frame
        finish(rows[f])
        _pair(ring, rows[f+1:f+3], packet, dest, finish, gather_us, stream)
    for row in rows[ring.frame:]:
        finish(row)
    stream["sha256"] = joined.hexdigest()
    if (ring.frame != m.FRAMES or ring.digest.hexdigest() != RING_HASH
            or stream["sha256"] != s.payload.ROSTER_HASH or not screen):
        raise ValueError("incomplete ring readback")
    written = writer._compare(original, (tuple(map(bytes, buffers)), tuple(bindings), tuple(writes)))
    return dict(written=written, stream=stream, screen=screen, mappings=ring.frame,
                mapped=ring.mapped, peak_mapping=ring.peak, last_remap_us=ring.joined,
                guarded_slack_us=min(r.submitted-t for r, t in zip(rows, ready)),
                sha256=ring.digest.hexdigest())


def verify(*, gather_us=0):
    return _replay(*writer.fixture(), _fresh(), gather_us=gather_us)


class GridRing(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.old, cls.rows, cls.book, cls.packets = writer.fixture()
        cls.chunks = _fresh()

    @classmethod
    def tearDownClass(cls):
        del cls.old, cls.rows, cls.book, cls.packets, cls.chunks

    def test_all_leases_and_bytes_at_last_admissible_range_cost(self):
        write, seal = _Ring.write, _Ring.seal
        spans, frames, storage = [], [], set()

        @contextmanager
        def track(ring, row, lo, hi, start, stop):
            with write(ring, row, lo, hi, start, stop) as view:
                self.assertIs(view.obj, ring.storage)
                self.assertEqual(len(view.obj), 4*1024**2)
                storage.add(id(view.obj))
                spans.append((row.frame, lo, hi))
                yield view
            self.assertRaises(ValueError, len, view)

        @contextmanager
        def check(ring, row, cut):
            with seal(ring, row, cut) as view:
                self.assertTrue(view.readonly)
                self.assertEqual(len(view), row.mapping)
                frames.append((row.frame, row.submitted-cut))
                yield view
            self.assertRaises(ValueError, len, view)

        with patch.object(_Ring, "write", track), patch.object(_Ring, "seal", check):
            x = _replay(self.old, self.rows, self.book, self.packets, self.chunks, gather_us=65)
        self.assertEqual(len(storage), 1)
        self.assertEqual([f for f, _ in frames], list(range(57)))
        self.assertEqual(len(spans), 1056+80+1)
        self.assertEqual(sum(hi-lo for _, lo, hi in spans), 73036288)
        self.assertEqual([s for s in spans if s[0] == 24], [(24, 0, 33024), (24, 33024, 1028864)])
        self.assertEqual(sum(f == 10 for f, _, _ in spans), 33)
        self.assertEqual(min(slack for _, slack in frames), 28)
        self.assertEqual(x, dict(written=4931584, mappings=57, mapped=73036288, peak_mapping=2130176,
                                 last_remap_us=1899067, guarded_slack_us=28, sha256=RING_HASH,
                                 screen=dict(frame=24, start=33024, end=1028864, staged=995840,
                                             sha256=SCREEN_HASH),
                                 stream=dict(stored_per_pass=67123424, copies=1056,
                                             staged=67108864, sha256=s.payload.ROSTER_HASH)))

    def test_overlap_and_unretired_mapping(self):
        ring = _Ring()
        row = self.rows[0]
        with ring.write(row, 0, row.mapping, 0, row.ready):
            with self.assertRaises(BufferError), ring.write(row, 0, 1, 0, 1):
                self.fail()
            with self.assertRaises(BufferError), ring.seal(row, row.ready):
                self.fail()
        with ring.seal(row, row.ready):
            with self.assertRaises(BufferError), ring.seal(row, row.ready):
                self.fail()
        start = _begin(self.rows[1])
        ring.joined = start+1
        with self.assertRaises(BufferError), ring.write(self.rows[1], 0, 1, start, start+2):
            self.fail()

    def test_child_views_block_writer_close_and_reuse(self):
        row = self.rows[0]
        for child in (lambda v: v[1:], lambda v: memoryview(v).cast("I"),
                      lambda v: v.toreadonly(), lambda v: memoryview(v.obj)[:0]):
            ring = _Ring()
            with self.assertRaisesRegex(BufferError, "escaped"):
                with ring.write(row, 0, row.mapping, 0, row.ready) as span:
                    leaked = child(span)
            leaked.release()
            self.assertTrue(ring.busy)
            self.assertEqual((ring.cursor, ring.frame, ring.mapped), (0, 0, 0))

        ring = _Ring()
        with ring.write(row, 0, row.mapping, 0, row.ready):
            pass
        with self.assertRaisesRegex(BufferError, "escaped"):
            with ring.seal(row, row.ready) as sealed:
                child = sealed[16:32]
        child.release()
        self.assertTrue(ring.busy)
        self.assertEqual((ring.frame, ring.mapped), (0, 0))

    def test_reject_before_first_writer(self):
        with patch.object(_Ring, "write", side_effect=AssertionError("early write")):
            for cost, error in ((66, BufferError), (True, ValueError)):
                self.assertRaises(error, _replay, self.old, self.rows, self.book, self.packets,
                                  self.chunks, gather_us=cost)
            for row in (self.rows[24]._replace(ui=0), self.rows[56]._replace(success=1),
                        self.rows[1]._replace(piece=self.rows[2].piece)):
                self.assertRaises(ValueError, _replay, self.old, p._replace(self.rows, row.frame, row),
                                  self.book, self.packets, self.chunks)
            wide = memoryview(self.chunks[0]*2).cast("H")
            self.assertRaises(ValueError, _replay, self.old, self.rows, self.book, self.packets,
                              p._replace(self.chunks, 0, wide))

    def test_failure_after_prefix_abandons_the_join(self):
        direct = source.direct

        def late_failure(*args):
            direct(*args)
            raise ValueError("late stream failure")

        def wrong_source_offset(packet, body, deliver):
            def altered(part, offset, view):
                # Same verified source and length, but includes the header.
                deliver(part, offset, memoryview(body)[:len(view)] if not offset else view)
            direct(packet, body, altered)

        bad = p._replace(self.packets, 2, source.changed(self.packets[2], 65535))
        for decoder, packets, last in ((direct, bad, 1), (late_failure, self.packets, 2),
                                       (wrong_source_offset, self.packets, 1)):
            with patch.object(source, "direct", decoder), \
                    patch.object(writer, "_copy", wraps=writer._copy) as copy:
                self.assertRaises(ValueError, _replay, self.old, self.rows, self.book,
                                  packets, self.chunks)
                self.assertEqual([call.args[3] for call in copy.call_args_list], list(range(last)))

    def test_damaged_screen_data_and_alignment_bytes(self):
        target = bytearray(995840)
        _screen(memoryview(target), self.chunks)
        for at in (0, 524288, 524288+192096, 908543, 908544, 993695, 993791, 995839):
            target[at] ^= 1
            self.assertRaises(ValueError, _check_screen, memoryview(target).toreadonly(), self.chunks)
            target[at] ^= 1


if __name__ == "__main__":
    unittest.main()
