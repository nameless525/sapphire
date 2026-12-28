"""Offline ML GVP1 writer from authenticated 64 KiB grid sidecars.

Use --bench for warm CPU samples. The test owns an offline source archive,
an independent reference, output readback and trace. The modeled writer has
one mapping, a bounded row scratch and the original source and worker costs.
It never reads mapped staging or fetches an original plane to build output.
"""
from pathlib import Path
from statistics import median
import sys
from time import process_time_ns
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_grid_transfer as grid, test_m7_grid_planes as p
    from . import test_m7_transfer_source as source
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_grid_transfer as grid
    import test_m7_grid_planes as p
    import test_m7_transfer_source as source


m, g, w, s = grid.m, grid.g, grid.w, grid.s
EARLY = "early"
CAP = m.Capacity()


def _ranges(slot):
    """Destination, byte start, length. One index span after contiguous fill."""
    slab, local = p.LOCATIONS[slot]
    if not slot:
        yield 6, 0, p.NARROW
    if slot == p.CARRIERS[EARLY][slab]:
        used = p.BATCHES[slab]*p.RECORD_SIZE
        yield slab, 0, p.SURFACE
        yield slab, p.SURFACE+used, p.DIRECTORY-used
    yield slab, p.SURFACE+local*p.RECORD_SIZE, p.RECORD_SIZE
    yield slab, p.SURFACE+p.DIRECTORY+local*p.TAIL, p.TAIL


def _windows(row, gather_us):
    """At most two slot reservations in the single display aperture.

    Each tuple gives the slot, mapping interval, writer acquisition time
    and upper bound on the joined writer. All clocks are integer us.
    """
    writer = reader = w.ceil_div(row.frame*1_000_000, 30)
    cursor = 0
    if row.piece is not None:
        cursor = row.piece.end - row.piece.start
        reader = max(reader, row.proof.verified)
        writer = reader + CAP.setup + s._us(cursor, CAP.stage) + 33*gather_us
        if writer >= w.SUBMIT + row.piece.ordinal*w.PERIOD:
            raise BufferError("late stream writer")
    owned = []
    for slot in range(row.first, row.first + row.count):
        size = sum(length for _, _, length in _ranges(slot))
        # No mesh write during the stream writer. The first slot emits
        # indices, so it must acquire before even the first wide row.
        reader += CAP.setup
        verified = g.WIDE if slot else 0
        acquire = max(writer, reader+s._us(verified, CAP.source))
        reader = acquire + s._us(g.SLOT-verified, CAP.source)
        writer = reader + s._us(size, CAP.stage)
        reader = writer  # the same worker pays for its staging before the next slot
        owned.append((slot, cursor, cursor+size, acquire, writer))
        cursor += size
    if (cursor + row.ui != row.mapping or row.mapping > m.STAGE
            or any((start | end) % 256 for _, start, end, _, _ in owned)):
        raise BufferError("writer aperture")
    if row.ui:
        writer = max(writer, s.UI.ready) + CAP.setup + s._us(row.ui, CAP.stage)
    if (writer < row.ready or writer > row.submitted
            or row.proof and row.frame % 3 == 0 and writer > row.proof.pinned):
        raise BufferError(f"display {row.frame} writer slack {row.submitted-writer} us")
    return owned, writer


def guarded_ready(rows, *, gather_us=0):
    """Bind all 57 original dates and cuts, including the zero-slot date."""
    if type(gather_us) is not int or not 0 <= gather_us < 2**64:
        raise ValueError("invalid range overhead")
    if not p._same(rows, grid.plan(grid.permit(EARLY))):
        raise ValueError("unapproved grid receipts")
    triples = tuple((r.first, r.count, r.mesh) for r in rows)
    if not p._same(triples, p.calendar(EARLY)):
        raise ValueError("wrong grid debit")
    return tuple(_windows(row, gather_us)[1] for row in rows)


def _fill(book, packet, slot, aperture, templates):
    """Consume private row fragments synchronously. No view escapes."""
    slab, local = p.LOCATIONS[slot]
    carrier = slot == p.CARRIERS[EARLY][slab]
    cursor = 0
    z = normal = None
    amounts = [0]*5

    def put(chunk):
        nonlocal cursor
        end = cursor + len(chunk)
        if end > len(aperture):
            raise BufferError("crossed slot boundary")
        aperture[cursor:end] = chunk
        cursor = end

    def emit(index, role, offset, data):
        nonlocal z, normal
        if (index != slot or not 0 <= role < 5 or offset != amounts[role]
                or not len(data) or len(data) % 8):
            raise ValueError("wrong source fragment")
        amounts[role] += len(data)
        if role == 0:
            if not slot:
                zero = bytes(len(data)//4)
                if data[2::4] != zero or data[3::4] != zero:
                    raise ValueError("wide high bits")
                narrow = bytearray(len(data)//2)
                narrow[::2], narrow[1::2] = data[::4], data[1::4]
                put(narrow)
        elif role == 1:
            if offset == 0:
                z = data[4:8]
            for k in range(4):
                if data[k+4::8] != z[k:k+1]*(len(data)//8):
                    raise ValueError("nonconstant position high word")
        elif role == 2:
            if not offset:
                normal = data[:8]
            if data != normal*(len(data)//8):
                raise ValueError("nonconstant shading")
        elif role == 3:
            if carrier:
                put(data)
        else:
            n = p.BATCHES[slab]
            if carrier:
                put(bytes(p.DIRECTORY-n*p.RECORD_SIZE))
            put(p.HEADER.pack(int.from_bytes(z, "little"), *p.WORDS.unpack(normal),
                              p.MAGIC, slot, slab, local, n, 1, 11, 7, g.VERTICES))
            put(data)

    # Signed cook checks every XY against UV before this route is eligible.
    # consume rechecks the entire decoded hash including non-carrier bytes.
    draw = source.consume(book, slot, packet, emit, templates)
    if cursor != len(aperture) or amounts != [g.WIDE, p.SURFACE, p.SURFACE, p.SURFACE, p.TAIL]:
        raise BufferError("incomplete slot writer")
    c = p.SURFACE + local*p.RECORD_SIZE
    return slab, p.BASES.pack(p.TAG | c, c+4, 0), draw


def _copy(sealed, owned, buffers, frame, writes):
    """Simulated GPU reads only after writer views close and all checks pass."""
    if not sealed.readonly:
        raise BufferError("unsealed mapping")
    for slot, cursor, end, _, _ in owned:
        if not 0 <= cursor < end <= len(sealed):
            raise BufferError("missing mapping range")
        for dest, pos, length in _ranges(slot):
            if (cursor+length > end or pos+length > len(buffers[dest])
                    or (cursor | pos | length) % 256):
                raise BufferError("misaligned or unowned copy")
            buffers[dest][pos:pos+length] = sealed[cursor:cursor+length]
            writes.append((frame, slot, dest, pos, pos+length))
            cursor += length
        if cursor != end:
            raise ValueError("unconsumed aperture")


def _write(rows, book, packets, *, gather_us=0):
    """Offline destinations and trace stay private through the final check.

    Stream and UI bytes have separate independent proofs. Only their
    occupied ranges and writer cuts are modeled here.
    """
    ready = guarded_ready(rows, gather_us=gather_us)
    source.check_book(book)
    if type(packets) is not tuple or len(packets) != g.SLOTS:
        raise ValueError("incomplete source archive")
    templates = tuple(m.t._row_templates())
    ring = bytearray(m.STAGE)
    buffers = tuple(bytearray(n) for n in p.EXTENTS)
    writes, bindings = [], []
    retired = 0
    for row in rows:
        if retired > w.ceil_div(row.frame*1_000_000, 30):
            raise BufferError("unretired display")
        owned, finish = _windows(row, gather_us)
        if finish != ready[row.frame]:
            raise BufferError("different worker cut")
        # A failed later slot invalidates this entire mapping. There is
        # no per-fragment publication and no materialized 2 MiB slot.
        for slot, begin, end, _, _ in owned:
            with memoryview(ring)[begin:end] as aperture:
                bindings.append(_fill(book, packets[slot], slot, aperture, templates))
        with memoryview(ring)[:row.mapping].toreadonly() as sealed:
            _copy(sealed, owned, buffers, row.frame, writes)
        retired = row.remapped
    return tuple(map(bytes, buffers)), tuple(bindings), tuple(writes)


def _compare(original, emitted):
    blobs, bindings, writes = emitted
    candidate = p.Pending(blobs, bindings, writes, original.indices, original.draws)
    if (p._join(EARLY, candidate) != p._join(EARLY, original)
            or bindings != original.bindings or source.label(*blobs[:6]) != grid.SLAB_DIGEST):
        raise ValueError("physical images or bindings differ")
    return sum(map(len, blobs))


def fixture():
    indices, draws = m.roster()
    old = p._pack(EARLY, p.calendar(EARLY), indices, draws)
    book, packets = source.archive(indices, draws)
    return old, grid.plan(grid.permit(EARLY)), book, packets


def verify():
    """Cross-check the streaming writer against independent original-plane emission."""
    old, rows, book, packets = fixture()
    return _compare(old, _write(rows, book, packets))


class GridSource(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.old, cls.rows, cls.book, cls.packets = fixture()

    @classmethod
    def tearDownClass(cls):
        del cls.old, cls.rows, cls.book, cls.packets

    def test_private_writer_matches_full_original(self):
        # Even the offline original roster is unavailable during emission.
        with patch.object(m, "roster", side_effect=AssertionError("unexpected source read")), \
                patch.object(source, "consume", wraps=source.consume) as consume:
            emitted = _write(self.rows, self.book, self.packets, gather_us=65)
            self.assertEqual([args[1] for args, _ in consume.call_args_list], list(range(80)))
        self.assertEqual(_compare(self.old, emitted), 4_931_584)
        self.assertEqual(len(emitted[2]), 173)
        self.assertEqual(sum(r.mapping for r in self.rows), 73_036_288)
        self.assertEqual(sum(r.decoded for r in self.rows), 235_876_864)
        # Keep the original source debits and price the extra root page.
        price = grid.quote(extra=source.ROOT_BYTES)
        self.assertEqual(price["loading"]["fit"], 72)
        self.assertEqual(price["loading"]["peak"], 1_584_671_002)
        self.assertEqual(price["settled"]["comfort_margin"], 40_903_602)
        self.assertEqual(price["last_remap_us"], 1_899_067)
        self.assertEqual(price["source_credit"], 0)

    def test_every_aperture_and_cut(self):
        ready = guarded_ready(self.rows)
        self.assertEqual(ready[:3], (17_331, 56_161, 74_578))
        self.assertEqual(ready[24], 811_168)
        self.assertEqual(_windows(self.rows[1], 0)[0],
                         [(2, 2097152, 2130176, 53657, 56161)])
        for cost, slack in ((0, 2173), (65, 28)):
            dates = guarded_ready(self.rows, gather_us=cost)
            self.assertEqual(min(r.submitted-t for r, t in zip(self.rows, dates)), slack)
            for row in self.rows:
                spans, finish = _windows(row, cost)
                start = w.ceil_div(row.frame*1_000_000, 30)
                cursor = 0
                if row.piece:
                    cursor = 2097152
                    start = max(start, row.proof.verified)+5407+33*cost
                for slot, lo, hi, acquired, joined in spans:
                    self.assertEqual(lo, cursor)
                    self.assertGreaterEqual(acquired, start)
                    self.assertLess(acquired, joined)
                    self.assertEqual(hi-lo, sum(n for _, _, n in _ranges(slot)))
                    cursor, start = hi, joined
                self.assertEqual(cursor+row.ui, row.mapping)
                self.assertLessEqual(start, finish)
        self.assertRaisesRegex(BufferError, "slack -5", guarded_ready, self.rows, gather_us=66)
        for cost in (False, 0., -1, 1 << 64):
            self.assertRaises(ValueError, guarded_ready, self.rows, gather_us=cost)
        for wrong in (self.rows[:-1], self.rows[::-1], grid.plan(grid.permit("fixed")),
                      p._replace(self.rows, 1, self.rows[1]._replace(success=1)),
                      p._replace(self.rows, 24, self.rows[24]._replace(ui=0)),
                      p._replace(self.rows, 56, self.rows[56]._replace(remapped=1_899_068))):
            self.assertRaises(ValueError, guarded_ready, wrong)

    def test_failure_after_fill_never_seals_part_of_a_mapping(self):
        # Simulate a digest failure after the second slot already wrote.
        # Display 9 spans two slabs. Display 56 includes the last source.
        real = source.consume
        for frame in (0, 9, 56):
            row = self.rows[frame]
            self.assertEqual(row.count, 2)
            partial = []

            def fail(book, slot, packet, emit, templates):
                draw = real(book, slot, packet, emit, templates)
                if slot == row.first+1:
                    partial.append(slot)
                    raise ValueError("late hash")
                return draw

            module = sys.modules[__name__]
            with patch.object(source, "consume", fail), patch.object(module, "_copy", wraps=_copy) as copy:
                self.assertRaisesRegex(ValueError, "late hash", _write, self.rows, self.book, self.packets)
                self.assertEqual(partial, [row.first+1])
                self.assertEqual([args[3] for args, _ in copy.call_args_list], list(range(frame)))
        self.assertRaises(BufferError, _copy, memoryview(bytearray(8)), (), (), 0, [])

    def test_metadata_corruption_and_changed_eligibility(self):
        self.assertRaises(ValueError, _write, self.rows, source.changed(self.book, 0), self.packets)
        for i in (0, 7, 13, 79):
            damaged = p._replace(self.packets, i, source.changed(self.packets[i], 65535))
            self.assertRaises(ValueError, _write, self.rows, self.book, damaged)
        # Alter returned data without changing the slot debit or starting
        # another copy. The independent reader still checks every byte.
        blobs, bindings, writes = _write(self.rows, self.book, self.packets)
        for i, offset in ((0, 1), (5, p.SURFACE), (5, p.SURFACE+8192),
                          (5, len(blobs[5])-1), (6, p.NARROW-1)):
            damaged = p._replace(blobs, i, source.changed(blobs[i], offset))
            self.assertRaises(ValueError, _compare, self.old, (damaged, bindings, writes))


def benchmark():
    old, rows, book, packets = fixture()
    samples = []
    for iteration in range(6):
        start = process_time_ns()
        result = _write(rows, book, packets)
        elapsed = process_time_ns() - start
        _compare(old, result)
        del result
        if iteration:
            samples.append(elapsed/1e6)
    print("warm 80-slot writer median and max ms", median(samples), max(samples))


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        unittest.main()
