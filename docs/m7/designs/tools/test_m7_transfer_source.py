"""ML early split, conditional source formats and exact byte oracles.

Use --bench for CPU service samples on prebuilt immutable data. The original
roster, cook, reference readback and attestation are offline fixtures. Keep
all live capacity, rights, decoded work, release and timing checks.
"""
from hashlib import sha256
from pathlib import Path
from statistics import median
from struct import Struct
import sys
from time import process_time_ns
import unittest

if __package__:
    from . import m7_split_transfer as s, test_m7_split_mesh as mesh
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_split_transfer as s
    import test_m7_split_mesh as mesh


m, payload = s.m, s.payload
w, g, v, t = m.w, m.g, m.v, m.t
SLOT_BYTES, ROOT_BYTES = 65_536, 16_384
# Magic, slot, device, draw generation, layout, decoded size, draw record,
# exact original and stored body labels. One 65,280 B leaf after this header.
HEADER = Struct("<8s5I48s32s32s116x")
WIDTHS = (32, 96, 128)
PAD = bytes(116)
MAGIC = b"MLgrid01"
# Independent ordered manifest fixture, never computed from received bytes.
LOCK = "b804a8da573d42cda9e80ac6ff394dd3e209c493c1f13a2606f65e9993ab037c"


def label(*chunks):
    digest = sha256()
    for chunk in chunks:
        digest.update(chunk)
    return digest.digest()


def cook(slot, wide, draw, tail):
    """Compress only a proven exact source. All seam rows are explicit."""
    body = bytearray()
    offset = 0
    for width in (256, 128, 32):
        size = 24 * width
        first = wide[offset:offset+size]
        step = (int.from_bytes(wide[offset+size:offset+2*size], "little")
                - int.from_bytes(first, "little"))
        offset += 128*size
        body.extend(first)
        body.extend(step.to_bytes(size, "little"))
        body.extend(wide[offset-size:offset])
    pos, normal, surface = (row.data for row in draw.streams)
    offset = 0
    for width in WIDTHS:
        body.extend(surface[offset:offset+8*width])
        offset += 128*8*width
    for y in range(128):
        i = y*8*WIDTHS[0]
        body.extend(surface[i+2:i+4])
        body.append(surface[i+5] - surface[5])
    body.extend(pos[4:8] + normal[:8] + tail + PAD)
    raw = label(wide, pos, normal, surface, tail)
    header = HEADER.pack(MAGIC, slot, 1, 11, 7, g.SLOT, draw.record, raw, label(body))
    packet = header + body
    # Full comparison against the actual submitted input, never a hash-only
    # proof of eligibility or of an unexamined row or non-carrier.
    originals = (wide, pos, normal, surface, tail)
    counts = [0]*5
    for role, fragment in expand(packet):
        start = counts[role]
        if not originals[role].startswith(fragment, start):
            raise ValueError("lossy source")
        counts[role] += len(fragment)
    if counts != list(map(len, originals)) or len(packet) != SLOT_BYTES:
        raise ValueError("incomplete source")
    return packet


def expand(packet, templates=None):
    """One wide row at a time, then three planes and the opaque tail.

    The packed integer addition is shorthand for parallel non-carrying
    lane additions on this verified grid. One working row is at most
    6,144 B. The exact independent wide verifier uses 29,952 B templates.
    """
    view = memoryview(packet)
    cursor = HEADER.size
    for size, first, stride, seam in templates or t._row_templates():
        # Independently derive all three row arguments. Check all lanes
        # before allowing the progression, including the bottom seam.
        for expected in (first, stride, seam):
            if view[cursor:cursor+size] != expected.to_bytes(size, "little"):
                raise ValueError("grid template")
            cursor += size
        for y in range(128):
            row = seam if y == 127 else first + y * stride
            yield 0, row.to_bytes(size, "little")
    rows = view[cursor:cursor+2048]
    cursor += len(rows)
    biases = view[cursor:cursor+384]
    cursor += len(biases)
    z, octs = packet[cursor:cursor+4], packet[cursor+4:cursor+12]
    cursor += 12
    for role in (1, 2, 3):
        if role == 2:
            row = octs * 256
            for _ in range(128):
                yield role, row
            continue
        start = 0
        for width in WIDTHS:
            size = width * 8
            base = rows[start:start+size]
            start += size
            if role == 1:
                # Take UV from the same first row, retain both high words.
                position = bytearray((bytes(4) + z) * width)
                for lane in range(4):
                    position[lane::8] = base[lane::8]
                base = position
            first = int.from_bytes(base, "little")
            for i in range(0, len(biases), 3):
                delta = bytes(2) + biases[i:i+2] + bytes((0, biases[i+2] if role == 3 else 0, 0, 0))
                yield role, (first + int.from_bytes(delta * width, "little")).to_bytes(size, "little")
    yield 4, view[cursor:cursor+mesh.TAIL]
    if view[cursor+mesh.TAIL:] != PAD:
        raise ValueError("source padding")


def archive(indices, draws):
    m.preflight(indices, draws)
    packets = tuple(cook(i, grid.wide, draw, mesh._tail(i))
                    for i, (grid, draw) in enumerate(zip(indices, draws)))
    book = b"".join(label(p[:HEADER.size]) for p in packets).ljust(ROOT_BYTES, b"\0")
    return book, packets


def check_book(book):
    if type(book) is not bytes or len(book) != ROOT_BYTES or label(book).hex() != LOCK:
        raise ValueError("source manifest")


def consume(book, slot, packet, emit, templates=None):
    """Use only after book verification, under the same immutable lease.

    Consume each fragment synchronously. No staging writer may publish
    before final success and the full calendar's completion obligations.
    """
    if (type(slot) is not int or not 0 <= slot < g.SLOTS or type(packet) is not bytes
            or len(packet) != SLOT_BYTES or label(packet[:HEADER.size]) != book[32*slot:32*slot+32]):
        raise ValueError("source header")
    magic, ordinal, epoch, generation, layout, decoded, draw, raw, stored = HEADER.unpack_from(packet)
    if ((magic, ordinal, epoch, generation, layout, decoded) != (MAGIC, slot, 1, 11, 7, g.SLOT)
            or label(memoryview(packet)[HEADER.size:]) != stored):
        raise ValueError("stored leaf")
    digest = sha256()
    counts = [0]*5
    for role, fragment in expand(packet, templates):
        digest.update(fragment)
        emit(slot, role, counts[role], fragment)
        counts[role] += len(fragment)
    if counts != [g.WIDE, v.IMAGE, v.IMAGE, v.IMAGE, mesh.TAIL] or digest.digest() != raw:
        raise ValueError("decoded source")
    return draw


def replay(book, packets, destinations, spans=None, timings=None):
    check_book(book)
    if type(packets) is not tuple or len(packets) != g.SLOTS:
        raise ValueError("slot count")
    carriers = mesh.CARRIERS["early"]
    begin = process_time_ns()
    templates = tuple(t._row_templates())
    copied = 0

    def emit(slot, role, offset, data):
        nonlocal copied
        slab, local = mesh.LOCATIONS[slot]
        n = m.BATCHES[slab]
        if role == 0:
            if slot:
                return
            if data[2::4] != bytes(len(data)//4) or data[3::4] != bytes(len(data)//4):
                raise ValueError("narrowing")
            narrow = bytearray(len(data)//2)
            narrow[::2], narrow[1::2] = data[::4], data[1::4]
            slab, start, data = -1, offset//2, narrow
        elif role == 3:
            if slot != carriers[slab]:
                return
            start = 2*n*v.IMAGE + offset
        elif role == 4:
            start = (2*n+1)*v.IMAGE + local*mesh.TAIL + offset
        else:
            start = ((role-1)*n+local)*v.IMAGE + offset
        end = start + len(data)
        if end > mesh.EXTENTS[slab]:
            raise ValueError("destination extent")
        destinations[slab][start:end] = data
        if spans is not None:
            spans[slab].append((start, end))
        copied += len(data)

    for first, count, billed in mesh._calendar("early"):
        before = copied
        for slot in range(first, first+count):
            if slot and timings is not None:
                begin = process_time_ns()
            consume(book, slot, packets[slot], emit, templates)
            if timings is not None:
                timings.append(process_time_ns()-begin)
        if copied - before != billed:
            raise ValueError("staging charge")
    return copied


def verify_mesh():
    indices, draws = m.roster()
    book, packets = archive(indices, draws)
    storage = tuple(bytearray(n) for n in mesh.EXTENTS)
    spans = tuple([] for _ in storage)
    copied = replay(book, packets, storage, spans)
    if mesh._join(storage, spans, indices, draws) != copied:
        raise ValueError("readback")
    return dict(slot_bytes=SLOT_BYTES, root_bytes=ROOT_BYTES, stored=sum(map(len, packets)),
                decoded=g.SLOTS*g.SLOT, copied=copied, manifest=label(book).hex())


def direct(packet, body, deliver):
    """Private raw-frame view under the existing immutable source lease.

    One complete cold and one reauthenticated pass. This parser accepts
    only the exact signed single raw block grammar, including dictionary,
    segment, content size and final block flag. No staging until the last
    leaf and the complete decoded digest both pass.
    """
    payload._layout(packet)
    if type(body) is not bytes or len(body) != packet.stored:
        raise ValueError("immutable source extent")
    source = memoryview(body)
    whole = sha256()
    for leaf in w.stream.covered(packet, source, 0, packet.stored):
        whole.update(leaf)
    if whole.digest() != packet.stored_hash:
        raise ValueError("cold packet")

    leaves = w.stream.covered(packet, source, 0, packet.stored)
    digest = sha256()
    offset = authenticated = 0
    for size, decoded in packet.sizes:
        leaf = next(leaves, None)
        if leaf is None:
            raise ValueError("missing leaf")
        authenticated += len(leaf)
        start = offset + m.codec.HEADER
        end = offset + size
        if (end > authenticated or source[offset:start] != m.codec.header(decoded, False)
                or end - start != decoded):
            raise ValueError("raw frame")
        digest.update(source[start:end])
        offset = end
    if (offset != authenticated or offset != packet.stored or next(leaves, None) is not None
            or digest.digest() != packet.output_hash):
        raise ValueError("decoded packet")
    # The second writer must keep the same source pinned. It walks the
    # authenticated lengths, skipping headers and splitting exactly one
    # raw block across the two display mappings.
    offset = cursor = 0
    for size, decoded in packet.sizes:
        start = offset + m.codec.HEADER
        remaining = decoded
        while remaining:
            part, dest = divmod(cursor, w.GROUP//2)
            n = min(remaining, w.GROUP//2 - dest)
            deliver(part, dest, source[start:start+n])
            cursor += n
            remaining -= n
            start += n
        offset += size
    if cursor != w.GROUP:
        raise ValueError("short staging")


def verify_stream(native=None):
    """Independent ordered readback. Native verification runs the original
    gathered parser on the same 1,040 frames outside the candidate route.
    """
    packets, plan = payload._preflight(payload.HALVES, payload.pieces(), m.stream_fixture(),
                                       m.source_examples(), payload.SCRATCH)
    joined = sha256()
    refs = 0
    for i, (packet, destination, pair) in enumerate(zip(packets, m.destinations(), plan)):
        expected, body, reference = m.codec.cook(i)
        if expected != packet:
            raise ValueError("wrong source")
        if native is not None and payload.replay(packet, body, native=native) != reference:
            raise ValueError("native reference")
        # The offline destination is for readback only. Live writers get
        # one span in the current mapping and release it at its own cut.
        result = bytearray(w.GROUP)
        previous = 0

        def write(part, offset, view):
            nonlocal previous, refs
            p = pair[part]
            start = p.start - destination.start + offset
            if (view.obj is not body or not view.readonly or start != previous
                    or p.start + offset + len(view) > p.end):
                raise ValueError("wrong payload or offset")
            result[start:start+len(view)] = view
            previous += len(view)
            refs += 1

        direct(packet, body, write)
        if previous != w.GROUP or result != reference:
            raise ValueError("raw readback")
        payload._readback(destination, pair, (memoryview(result)[:w.GROUP//2],
                                             memoryview(result)[w.GROUP//2:]), joined)
        del result, body, reference
    if joined.hexdigest() != payload.ROSTER_HASH:
        raise ValueError("group order")
    return dict(stored_per_pass=sum(p.stored for p in packets), copies=refs,
                staged=w.LOGICAL, sha256=joined.hexdigest())


def guarded_ready(frames, *, gather_us=0):
    """No mesh writer races a stream writer. Retain both original costs.

    Assume inclusive source service by subsection, debit every decoded
    byte and charge all staging again. A transfer from 33 ranges per half
    may have a per-range overhead beyond the staging floor.
    """
    if type(gather_us) is not int or gather_us < 0:
        raise ValueError("range overhead")
    capacity = m.Capacity()
    results = []
    for f in frames:
        begin = w.ceil_div(f.frame*1_000_000, 30)
        writer = reader = begin
        if f.piece is not None:
            reader = max(begin, f.proof.verified)
            writer = (reader + capacity.setup + s._us(f.piece.end-f.piece.start, capacity.stage)
                      + 33*gather_us)
            if writer >= 80_000 + f.piece.ordinal*w.PERIOD:
                raise BufferError("late source consumption")
        for slot in range(f.first, f.first + f.count):
            mesh_bytes = m.STRIDE + (v.IMAGE if slot in mesh.CARRIERS["early"] else 0)
            reader += capacity.setup
            if slot:
                # No index emission after the first slot. Pay separately
                # rounded verification of all the original u32 lanes.
                reader += s._us(g.WIDE, capacity.source)
                reader = max(reader, writer) + s._us(g.SLOT-g.WIDE, capacity.source)
            else:
                mesh_bytes += g.NARROW
                reader = max(reader, writer) + s._us(g.SLOT, capacity.source)
            reader += s._us(mesh_bytes, capacity.stage)
            writer = reader
        if f.ui:
            writer = max(writer, s.UI.ready) + capacity.setup + s._us(f.ui, capacity.stage)
        if (writer < f.ready or writer > f.submitted or
                (f.proof and not f.frame % 3 and writer > f.proof.pinned)):
            raise BufferError("late or uncharged writer")
        results.append(writer)
    return tuple(results)


def qualification(*, receipts=None, releases=None, sources=None, drains=None, gather_us=0):
    """Only for the granted 57-date early plan with exact success receipts.

    Comfort is due after both extra source pairs retire. Without those two
    terminal receipts the largest settled case misses it.
    """
    grant = s.permit("early")
    frames = s.plan(grant) if receipts is None else receipts
    old = m.example_releases(m.timeline()) if releases is None else releases
    pins = m.source_examples() if sources is None else sources
    paid = m.example_drains() if drains is None else drains
    # Preserve all original reservations and add one independent page.
    quote = s.assess(grant, frames, old, source_releases=pins, drains=paid, extra=ROOT_BYTES)
    mesh._checked("early", tuple((f.first, f.count, f.mesh) for f in frames))
    ready = guarded_ready(frames, gather_us=gather_us)
    if (quote["loading"]["fit"] != 72 or quote["settled"]["comfort_margin"] < 0
            or quote["asset_debit"] != 224*m.MIB + 995_840):
        raise BufferError("changed migration")
    raw = tuple(f.count*SLOT_BYTES for f in frames)
    margin = min(f.submitted-t for f, t in zip(frames, ready))
    return dict(slot_reads=raw, root_bytes=ROOT_BYTES, ready=ready, slack_us=margin,
                settled_margin=quote["settled"]["comfort_margin"],
                loading_peak=quote["loading"]["peak"], asset_debit=quote["asset_debit"])


def changed(data, at):
    return data[:at]+bytes([data[at]^1])+data[at+1:]


class TransferSource(unittest.TestCase):
    def test_complete_exact_mesh_and_raw_readbacks(self):
        self.assertEqual(verify_mesh(), dict(slot_bytes=65536, root_bytes=16384,
                                            stored=5242880, decoded=167772160, copied=46776320,
                                            manifest=LOCK))
        self.assertEqual(verify_stream(), dict(stored_per_pass=67123424, copies=1056,
                                              staged=67108864, sha256=payload.ROSTER_HASH))

    def test_wrong_generation_uncovered_tail_padding_and_headers(self):
        book, packets = archive(*m.roster())
        self.assertEqual(HEADER.size, 256)
        for bad in (book[:-1], bytearray(book), changed(book, 0), changed(book, len(book)-1)):
            self.assertRaises(ValueError, check_book, bad)
        for slot, packet in ((True, packets[1]), (79, packets[78]), (79, packets[79][:-1]),
                             (0, bytearray(packets[0])), (80, packets[0])):
            self.assertRaises(ValueError, consume, book, slot, packet, self.fail)
        for k in (0, 16, 28, 255, 256, 256+6144, 256+29951, 256+29952,
                  256+32000, 256+32384, 256+32396, SLOT_BYTES-117, SLOT_BYTES-1):
            self.assertRaises(ValueError, consume, book, 79, changed(packets[79], k), self.fail)
        self.assertRaises(ValueError, replay, book, packets[:-1], ())
        self.assertRaises(ValueError, replay, book, packets[::-1], ())
        # Unrepresented edits must fail cook even if the new image is
        # internally well-formed and has a newly computed digest.
        index = m.roster()[0][-1]
        draw = tuple(v.grid())[-1]
        for role in range(3):
            streams = list(draw.streams)
            streams[role] = streams[role]._replace(data=changed(streams[role].data, v.IMAGE-1))
            self.assertRaises(ValueError, cook, 79, index.wide,
                              draw._replace(streams=tuple(streams)), mesh._tail(79))

    def test_two_complete_stored_passes_and_no_early_output(self):
        from unittest.mock import patch
        packet, body, _ = m.codec.cook(0)
        covered = w.stream.covered
        calls, spans = [], []

        def trace(*args):
            calls.append(0)
            for leaf in covered(*args):
                calls[-1] += len(leaf)
                yield leaf

        def consume_span(part, offset, view):
            self.assertEqual(calls, [packet.stored]*2)
            self.assertIs(view.obj, body)
            spans.append((part, offset, len(view)))

        with patch.object(w.stream, "covered", trace):
            direct(packet, body, consume_span)
        self.assertEqual([sum(k == part for k, _, _ in spans) for part in (0, 1)], [33, 33])
        self.assertEqual(sum(size for _, _, size in spans), w.GROUP)
        for invalid in (body[:-1], bytearray(body), changed(body, 3), changed(body, len(body)-1)):
            self.assertRaises(ValueError, direct, packet, invalid, self.fail)
        for invalid in (packet._replace(stored_hash=bytes(32)),
                        packet._replace(output_hash=bytes(32))):
            self.assertRaises(ValueError, direct, invalid, body, self.fail)
        # A legal RLE block does not have a raw payload view.
        patterned, mixed, _ = m.codec.cook(0, patterned=True)
        self.assertRaises(ValueError, direct, patterned, mixed, self.fail)
        # A damaged frame flag fails even if both stored proofs are fresh.
        altered = changed(body, 12)
        leaves = tuple(label(altered[i:i+w.LEAF]) for i in range(0, len(body), w.LEAF))
        bad = packet._replace(leaves=leaves, stored_hash=label(altered))
        self.assertRaisesRegex(ValueError, "raw frame", direct, bad, altered, self.fail)

    def test_keep_all_debits_writer_joins_and_release_controls(self):
        plan = s.plan(s.permit("early"))
        report = qualification(receipts=plan)
        self.assertEqual(sum(report["slot_reads"])+ROOT_BYTES, 5259264)
        self.assertEqual((report["loading_peak"], report["settled_margin"], report["asset_debit"]),
                         (1601284378, 7578546, 235876864))
        self.assertEqual((report["slack_us"], report["ready"][1]), (1197, 57137))
        # With the extra pairs still held the same plan is 842,830 B over comfort.
        held = s.assess(s.permit("early"), plan, m.example_releases(m.timeline()),
                        source_releases=m.source_examples(), extra=ROOT_BYTES)
        self.assertEqual((held["settled"]["comfort_margin"], held["loading"]["peak"]),
                         (-842830, report["loading_peak"]))
        self.assertRaises(BufferError, qualification, drains=())
        self.assertEqual(qualification(gather_us=36)["slack_us"], 9)
        self.assertRaises(BufferError, qualification, gather_us=37)
        self.assertRaises(ValueError, qualification, gather_us=True)
        for i in (0, 1, 2, 9, 10, 24, 47, 56):
            bad = plan[:i]+(plan[i]._replace(success=False),)+plan[i+1:]
            self.assertRaises(BufferError, qualification, receipts=bad)
        pins = m.source_examples()
        bad = pins[:-1]+(pins[-1]._replace(released=1_600_000),)
        self.assertRaises(BufferError, qualification, sources=bad)
        old = m.example_releases(m.timeline())
        self.assertRaises(ValueError, qualification, releases=old[:-1])


def benchmark():
    book, parts = archive(*m.roster())
    storage = tuple(bytearray(n) for n in mesh.EXTENTS)
    totals, initial, later = [], [], []
    for trial in range(6):
        elapsed = []
        start = process_time_ns()
        if replay(book, parts, storage, timings=elapsed) != 46776320:
            raise AssertionError("copy length")
        cost = process_time_ns()-start
        if trial:
            totals.append(cost)
            initial.append(elapsed[0])
            later.extend(elapsed[1:])
    print("mesh batch median ms", median(totals)/1e6,
          "first median/max us", median(initial)/1e3, max(initial)/1e3,
          "rest median/max us", median(later)/1e3, max(later)/1e3)
    packet, body, reference = m.codec.cook(0)
    output = memoryview(bytearray(w.GROUP))

    def write(part, offset, view):
        start = part*(w.GROUP//2)+offset
        output[start:start+len(view)] = view

    samples = ([], [])
    for trial in range(12):
        for arm in (trial % 2, 1-trial % 2):
            start = process_time_ns()
            if arm:
                direct(packet, body, write)
            else:
                buffer = payload.replay(packet, body)
                output[:] = buffer
                del buffer
            elapsed = process_time_ns() - start
            if output != reference:
                raise AssertionError("wrong decoded bytes")
            if trial:
                samples[arm].append(elapsed)
    print("packet 0, staged ms", [median(values)/1e6 for values in samples])


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    elif sys.argv[1:] == ["--codec"]:
        m.codec.native_trial(lambda decoder: print(verify_stream(decoder)))
    else:
        unittest.main()
