"""Offline GVP1 byte oracle. Authenticate all original sources before publication.

Only the signed static 80-slot fixture qualifies. Opaque private tails use the
split control's synthetic bytes. A complete host readback proves neither GPU
visibility nor permission to expose a slab before its original cut.
"""
from hashlib import sha256
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import m7_transfer as m, m7_grid_transfer as grid, test_m7_split_mesh as split
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_transfer as m
    import m7_grid_transfer as grid
    import test_m7_split_mesh as split


BATCHES = (7, 6, 1, 18, 24, 24)
CARRIERS = {"fixed": (0, 7, 13, 14, 34, 58), "early": (0, 8, 13, 15, 34, 58)}
LOCATIONS = tuple((k, i) for k, n in enumerate(BATCHES) for i in range(n))
SURFACE, DIRECTORY, TAIL, NARROW = 262144, 16384, 32768, 638976
TAG, MAGIC = 1 << 31, b"GVP1"
RECORD_SIZE = 256
BASES, WORDS = Struct("<III"), Struct("<II")
HEADER = Struct("<III4s4I3QI196x")
EXTENTS = tuple(SURFACE+DIRECTORY+n*TAIL for n in BATCHES) + (NARROW,)
TOTAL = sum(EXTENTS)


def calendar(kind):
    """Preserve all 57 frame ordinals, including their zero-count cursor."""
    if type(kind) is not str or kind not in CARRIERS:
        raise ValueError("unsupported GVP1 dates")
    rows = []
    first = 0
    for frame in range(57):
        count = 2 if frame >= 48 or frame % 3 == 0 else 1
        if kind == "early" and frame == 24:
            count = 1
        if frame in ((10,) if kind == "early" else (5, 11)):
            count = 0
        cost = count*(TAIL+RECORD_SIZE) + (NARROW if frame == 0 else 0)
        for slab, carrier in enumerate(CARRIERS[kind]):
            if first <= carrier < first+count:
                cost += SURFACE + DIRECTORY - BATCHES[slab]*RECORD_SIZE
        rows.append((first, count, cost))
        first += count
    if first != 80 or sum(r[2] for r in rows) != TOTAL:
        raise ValueError("incomplete calendar")
    return tuple(rows)


def _same(value, expected):
    """Check concrete types before equality, including every named tuple field."""
    if type(value) is not type(expected):
        return False
    if isinstance(expected, tuple):
        return len(value) == len(expected) and all(_same(a, b) for a, b in zip(value, expected))
    return value == expected


def _constants(draw):
    """Prove raw equivalence. Distinct affine parameters still apply to XY and UV."""
    if (type(draw) is not m.v.Draw or len(draw) != len(m.v.Draw._fields)
            or type(draw.streams) is not tuple or len(draw.streams) != 3
            or any(type(s) is not m.v.Image or len(s) != len(m.v.Image._fields)
                   for s in draw.streams)):
        raise ValueError("bad draw shape")
    m.v.checked(draw)
    if (draw.generation != 11 or not all(draw.relocatable)
            or any(s.device_epoch != 1 or s.revision != 7 for s in draw.streams)):
        raise ValueError("ineligible draw")
    p, shading, surface = (s.data for s in draw.streams)
    if any(p[k::8] != surface[k::8] for k in range(4)):
        raise ValueError("XY differs from UV")
    if any(p[k::8] != p[k:k+1]*32768 for k in range(4, 8)):
        raise ValueError("variable Z or padding")
    if shading != shading[:8]*32768:
        raise ValueError("variable shading")
    return int.from_bytes(p[4:8], "little"), *WORDS.unpack_from(shading)


class Pending(NamedTuple):
    blobs: tuple
    bindings: tuple  # slab ordinal, three packed byte bases, original draw record
    writes: tuple    # frame, slot, destination, half-open byte range
    indices: tuple   # pinned, authenticated inputs in this offline oracle
    draws: tuple


def _pack(kind, triples, indices, draws):
    if not _same(triples, calendar(kind)):
        raise ValueError("bad slot order or debit")
    if (type(indices) is not tuple or type(draws) is not tuple
            or len(indices) != 80 or len(draws) != 80):
        raise ValueError("incomplete immutable roster")
    constants = tuple(map(_constants, draws))
    # Raw equivalence is necessary but insufficient. Authenticate all 80
    # original images, affine records and wide lists even on non-carriers.
    m.preflight(indices, draws, layout="original")
    buffers = tuple(bytearray(n) for n in EXTENTS)
    writes, bindings = [], []

    for frame, (first, count, _) in enumerate(triples):
        for slot in range(first, first+count):
            slab, i = LOCATIONS[slot]
            n = BATCHES[slab]

            def put(dest, pos, data):
                stop = pos+len(data)
                if (pos | stop) % 4 or not 0 <= pos < stop <= EXTENTS[dest]:
                    raise ValueError("copy bounds")
                writes.append((frame, slot, dest, pos, stop))
                buffers[dest][pos:stop] = data

            if not slot:
                m.t._verify_grid(indices[0].wide, bytearray(m.g.WORK),
                                 lambda off, data: put(6, off, data))
            if slot == CARRIERS[kind][slab]:
                put(slab, 0, draws[slot].streams[2].data)
                put(slab, SURFACE+n*RECORD_SIZE, bytes(DIRECTORY-n*RECORD_SIZE))
            c = SURFACE + i*RECORD_SIZE
            put(slab, c, HEADER.pack(*constants[slot], MAGIC, slot, slab, i, n, 1, 11, 7, 32768))
            put(slab, SURFACE+DIRECTORY+i*TAIL, split._tail(slot))
            bindings.append((slab, BASES.pack(TAG | c, c+4, 0), draws[slot].record))
    return Pending(tuple(map(bytes, buffers)), tuple(bindings), tuple(writes), indices, draws)


def _coverage(kind, pending):
    """Check who paid each range as well as geometric nonoverlap and every byte."""
    dates = calendar(kind)
    if (type(pending) is not Pending or len(pending) != len(Pending._fields)
            or any(type(span) is not tuple for span in pending)
            or len(pending.indices) != 80 or len(pending.draws) != 80
            or len(pending.blobs) != 7 or len(pending.bindings) != 80
            or any(type(b) is not bytes or len(b) != n
                   for b, n in zip(pending.blobs, EXTENTS))):
        raise ValueError("wrong physical layout")
    intervals = [[] for _ in EXTENTS]
    debits = [0]*len(dates)
    for row in pending.writes:
        if type(row) is not tuple or len(row) != 5 or any(type(x) is not int for x in row):
            raise ValueError("invalid copy")
        frame, slot, dest, lo, hi = row
        if (not 0 <= frame < len(dates) or not 0 <= dest < len(EXTENTS)
                or not 0 <= lo < hi <= EXTENTS[dest] or (lo | hi) % 4):
            raise ValueError("invalid copy span")
        first, count, _ = dates[frame]
        if not first <= slot < first+count:
            raise ValueError("wrong date")
        slab, i = LOCATIONS[slot]
        if dest == 6:
            if slot:
                raise ValueError("wrong index owner")
        else:
            if dest != slab:
                raise ValueError("wrong slab")
            record = SURFACE + RECORD_SIZE*i
            tail = SURFACE + DIRECTORY + TAIL*i
            ranges = [(record, record+RECORD_SIZE), (tail, tail+TAIL)]
            if slot == CARRIERS[kind][slab]:
                ranges.extend([(0, SURFACE), (SURFACE+RECORD_SIZE*BATCHES[slab], SURFACE+DIRECTORY)])
            if (lo, hi) not in ranges:
                raise ValueError("wrong copy owner")
        intervals[dest].append((lo, hi))
        debits[frame] += hi-lo
    for spans, extent in zip(intervals, EXTENTS):
        cursor = 0
        for lo, hi in sorted(spans):
            if lo != cursor:
                raise ValueError("hole or overlap")
            cursor = hi
        if cursor != extent:
            raise ValueError("incomplete binding")
    if debits != [r[2] for r in dates]:
        raise ValueError("unpaid copy")


def _decode(blob, binding, slot, draw):
    """Check offsets in bytes before shifting or masking could erase bad bits."""
    if type(slot) is not int or not 0 <= slot < 80:
        raise ValueError("bad draw ordinal")
    slab, i = LOCATIONS[slot]
    if (type(binding) is not tuple or len(binding) != 3 or type(binding[0]) is not int
            or binding[0] != slab or type(binding[1]) is not bytes or len(binding[1]) != 12
            or type(binding[2]) is not bytes or binding[2] != draw.record
            or type(blob) is not bytes or len(blob) != EXTENTS[slab]):
        raise ValueError("invalid draw binding")
    a, b, s = BASES.unpack(binding[1])
    c = 262144 + 256*i
    if a != (TAG | c) or b != c+4 or s != 0:
        raise ValueError("wrong tagged bases")
    # Independent 32-bit word view also checks the high halves and padding.
    raw = Struct("<64I").unpack_from(blob, a & ~TAG)
    if raw[3:] != (0x31505647, slot, slab, i, BATCHES[slab], 1, 0, 11, 0, 7, 0, 32768) + (0,)*49:
        raise ValueError("bad record identity or padding")
    return raw[0], WORDS.unpack_from(blob, b), blob[s:s+SURFACE]


def _pull(decoded, index, lod):
    if (type(lod) is not int or not 0 <= lod < 3 or type(index) is not int
            or not 0 <= index < (32768, 16384, 4096)[lod]):
        raise ValueError("outside level prefix")
    z, octets, surface = decoded
    uv, rgba = WORDS.unpack_from(surface, index*8)
    return (uv, z), octets, (uv, rgba)


def _join(kind, pending):
    _coverage(kind, pending)
    indices, draws = pending.indices, pending.draws
    narrow = pending.blobs[6]
    wide = indices[0].wide
    if (any(wide[2::4]) or any(wide[3::4])
            or narrow[::2] != wide[::4] or narrow[1::2] != wide[1::4]):
        raise ValueError("wrong narrow image")
    for slab, n in enumerate(BATCHES):
        if any(pending.blobs[slab][SURFACE+n*256:SURFACE+DIRECTORY]):
            raise ValueError("dirty directory remainder")
    for slot, (slab, local) in enumerate(LOCATIONS):
        blob = pending.blobs[slab]
        z, normal, surface = _decode(blob, pending.bindings[slot], slot, draws[slot])
        # Rebuild every byte of the three input planes, including reserved
        # bits. Static previous position consumes the same verified first plane.
        position = bytearray(SURFACE)
        for k in range(4):
            position[k::8] = surface[k::8]
            position[k+4::8] = z.to_bytes(4, "little")[k:k+1]*32768
        if (position, WORDS.pack(*normal)*32768, surface) != tuple(s.data for s in draws[slot].streams):
            raise ValueError("raw plane mismatch")
        first = 278528 + local*32768
        if blob[first:first+32768] != split._tail(slot):
            raise ValueError("tail mismatch")
    return pending.blobs


def images(kind="fixed", *, indices=None, draws=None):
    """Six immutable slabs followed by the single narrow index buffer."""
    if indices is None and draws is None:
        indices, draws = m.roster()
    return _join(kind, _pack(kind, calendar(kind), indices, draws))


def _verified(kind, triples):
    indices, draws = m.roster()
    pending = _pack(kind, triples, indices, draws)
    return _join(kind, pending)


def verify(kind, triples):
    return sum(map(len, _verified(kind, triples)))


def verify_frames(grant, rows, *, penalty=0):
    """Bind the independent byte calendar to the complete typed transfer."""
    if (type(grant) is not grid.Permit or len(grant) != len(grid.Permit._fields)
            or type(grant.split) is not grid.s.Permit or len(grant.split) != len(grid.s.Permit._fields)
            or type(grant.split.kind) is not str or grant.split.kind not in CARRIERS
            or type(penalty) is not int or not 0 <= penalty < 2**64):
        raise ValueError("invalid grid permit")
    kind = grant.split.kind
    if (not _same(grant, grid.permit(kind)) or grant.layout != MAGIC or grant.revision != 7
            or grant.split.carriers != CARRIERS[kind] or grant.extents != EXTENTS[:-1]
            or not (grant.dormant and grant.reader and grant.matched)):
        raise ValueError("unapproved grid transfer")
    if (type(rows) is not tuple or len(rows) != 57
            or any(type(r) is not grid.Frame or len(r) != len(grid.Frame._fields)
                   or not _same(r[:3], (i, 1, 11)) or r.success is not True
                   for i, r in enumerate(rows))):
        raise ValueError("invalid grid receipt")
    triples = tuple((r.first, r.count, r.mesh) for r in rows)
    if not _same(triples, calendar(kind)) or not _same(rows, grid.plan(grant, penalty=penalty)):
        raise ValueError("late or mismatched transfer")
    blobs = _verified(kind, triples)
    digest = sha256()
    for slab in blobs[:6]:
        digest.update(slab)
    if digest.digest() != grant.digest:
        raise ValueError("grid digest mismatch")
    return sum(map(len, blobs))


def _edit(raw, at):
    """One bit, no change in extent."""
    return raw[:at] + bytes([raw[at] ^ 1]) + raw[at+1:]


def _replace(rows, i, value):
    return rows[:i] + (value,) + rows[i+1:]


class GridPlanes(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.indices, cls.draws = m.roster()
        cls.pending = _pack("early", calendar("early"), cls.indices, cls.draws)

    @classmethod
    def tearDownClass(cls):
        del cls.indices, cls.draws, cls.pending

    def test_all_bytes_both_calendars_and_lod_boundaries(self):
        blobs = _join("early", self.pending)
        self.assertEqual(tuple(map(len, blobs)), (507904, 475136, 311296, 868352, 1064960, 1064960, 638976))
        self.assertEqual(sum(map(len, blobs)), 4931584)
        self.assertEqual(images(indices=self.indices, draws=self.draws), blobs)
        # Pinned independent capture. The full comparisons above cannot be
        # replaced by either digest.
        self.assertEqual(sha256(b"".join(blobs[:6])).hexdigest(),
                         "ad8bdbb4691df675990412034a843af130bbabf7eb778c286551cf6a0ad9b5f3")
        self.assertEqual(sha256(blobs[6]).hexdigest(),
                         "8e67860f3bdbf411079dd52240444058c8962b15aa1426dc78a907612471066e")
        for slot, draw in enumerate(self.draws):
            slab, _ = LOCATIONS[slot]
            binding = self.pending.bindings[slot]
            decoded = _decode(blobs[slab], binding, slot, draw)
            original = b"".join(s.data for s in draw.streams)
            for level, prefix in enumerate((32768, 16384, 4096)):
                for j in (0, 1, prefix//2, prefix-1):
                    self.assertEqual(_pull(decoded, j, level),
                                     m.r.fixed.legacy_vertex(original, j, prefix))
                self.assertRaises(ValueError, _pull, decoded, prefix, level)
        for j, lod in ((False, 1), (0., 1), (1, False), (1, 2.), (1, -1), (-1, 2), (1, 3)):
            self.assertRaises(ValueError, _pull, decoded, j, lod)

    def test_late_noncarrier_and_raw_eligibility(self):
        last = self.draws[79]

        def change(role, data):
            s = last.streams[role]._replace(data=data)
            return last._replace(streams=_replace(last.streams, role, s))

        for role in range(3):
            data = last.streams[role].data
            for byte in range(8 if role != 2 else 4):
                changed = change(role, _edit(data, len(data)-8+byte))
                self.assertRaises(ValueError, _constants, changed)
        # Both signed codes decode to -1. The raw words still differ.
        pair = b"\x00\x80" + bytes(6)
        self.assertRaises(ValueError, _constants, change(1, pair*32767 + b"\x01\x80" + bytes(6)))
        # Uniform changes can still compress. They must fail authentication
        # before any unpublished allocation is provisioned.
        for changed in (change(1, pair*32768), change(2, _edit(last.streams[2].data, SURFACE-2)),
                        last._replace(record=_edit(last.record, 8))):
            _constants(changed)
            self.assertRaises(ValueError, _pack, "fixed", calendar("fixed"),
                              self.indices, self.draws[:-1]+(changed,))
        wide = self.indices[-1].wide
        changed = self.indices[-1]._replace(wide=_edit(wide, len(wide)-1))
        self.assertRaises(ValueError, _pack, "fixed", calendar("fixed"),
                          self.indices[:-1]+(changed,), self.draws)

    def test_aliases_invalid_types_and_bad_lengths(self):
        draw = self.draws[0]
        for bad in (draw._replace(generation=11.), draw._replace(relocatable=(True, 1, True)),
                    draw._replace(relocatable=(True, True, False)),
                    draw._replace(record=bytearray(draw.record)),
                    tuple.__new__(m.v.Draw, draw + (0,)), tuple.__new__(m.v.Draw, draw[:-1])):
            self.assertRaises(ValueError, _constants, bad)
        first = draw.streams[0]
        for bad in (first._replace(role=True), first._replace(device_epoch=True),
                    first._replace(revision=7.), first._replace(data=memoryview(first.data)),
                    tuple.__new__(m.v.Image, first + (0,)), tuple.__new__(m.v.Image, ())):
            self.assertRaises(ValueError, _constants, draw._replace(streams=(bad,)+draw.streams[1:]))
        self.assertRaises(ValueError, images, indices=self.indices, draws=list(self.draws))
        self.assertRaises(ValueError, images, indices=self.indices[:-1], draws=self.draws)

    def test_tagged_bytes_bindings_and_padding(self):
        blob = self.pending.blobs[0]
        slab, bases, record = self.pending.bindings[0]
        draw = self.draws[0]
        self.assertEqual(BASES.unpack(bases), (0x80040000, 262148, 0))
        # Low bits would disappear under a premature shift from bytes to words.
        for i in range(12):
            bad = slab, _edit(bases, i), record
            self.assertRaises(ValueError, _decode, blob, bad, 0, draw)
        for bad in ((0, BASES.pack(262144, 262148, 0), record), (False, bases, record),
                    (0, bytearray(bases), record), (0, bases, _edit(record, 47)),
                    self.pending.bindings[1], self.pending.bindings[7]):
            self.assertRaises(ValueError, _decode, blob, bad, 0, draw)
        for slot in (False, 0., -1, 80):
            self.assertRaises(ValueError, _decode, blob, self.pending.bindings[0], slot, draw)
        for word in range(3, 64):
            with self.assertRaisesRegex(ValueError, "record"):
                _decode(_edit(blob, SURFACE+4*word), self.pending.bindings[0], 0, draw)

    def test_postcopy_corruption_every_region(self):
        blobs = self.pending.blobs
        for slab, byte in ((0, 0), (0, SURFACE-1), (0, SURFACE), (0, SURFACE+4),
                           (0, SURFACE+8), (0, SURFACE+7*256), (0, 278527), (0, 278528),
                           (5, SURFACE+23*256), (5, EXTENTS[5]-1), (6, 0), (6, NARROW-1)):
            corrupt = _replace(blobs, slab, _edit(blobs[slab], byte))
            self.assertRaises(ValueError, _join, "early", self.pending._replace(blobs=corrupt))
        # Equal lengths of the final two slabs do not imply equal identities.
        for bad in (blobs[:4]+(blobs[5], blobs[4], blobs[6]), blobs[:-1], blobs+(b"",),
                    (bytearray(blobs[0]),)+blobs[1:]):
            self.assertRaises(ValueError, _join, "early", self.pending._replace(blobs=bad))

    def test_holes_overlaps_and_source_dates(self):
        writes = self.pending.writes
        for dest in range(7):
            i = next(i for i, r in enumerate(writes) if r[2] == dest)
            for bad in (writes[:i]+writes[i+1:], writes+(writes[i],)):
                self.assertRaises(ValueError, _coverage, "early", self.pending._replace(writes=bad))
        for slab, slot, own, carrier in ((1, 7, 5, 6), (2, 13, 9, 9), (3, 14, 11, 12),
                                         (4, 32, 25, 27), (5, 56, 43, 45)):
            self.assertIn((own, slot, slab, SURFACE, SURFACE+256), writes)
            self.assertIn((carrier, CARRIERS["early"][slab], slab, 0, SURFACE), writes)
        # Record 7 correctly precedes its own surface. No draw is exposed if
        # a later writer omits the directory remainder, even if it reads zero.
        i = next(i for i, r in enumerate(writes) if r[2:4] == (1, SURFACE+6*256))
        self.assertRaises(ValueError, _join, "early", self.pending._replace(writes=writes[:i]+writes[i+1:]))
        for bad in ((6, 9, *writes[i][2:]), (5, 7, *writes[i][2:]),
                    (6., *writes[i][1:]), (6, 8, True, *writes[i][3:])):
            self.assertRaises(ValueError, _coverage, "early", self.pending._replace(writes=_replace(writes, i, bad)))
        early = calendar("early")
        wrong = list(early)
        for f, sign in ((5, 1), (6, -1)):
            first, n, size = wrong[f]
            wrong[f] = first, n, size+sign*(278528-6*256)
        for bad in (tuple(wrong), calendar("fixed"), early[:10]+early[11:], early + (early[-1],),
                    ((False, 2, early[0][2]),)+early[1:], _replace(early, 10, (-1, 0, 0))):
            self.assertRaises(ValueError, _pack, "early", bad, self.indices, self.draws)


class TransferReceipts(unittest.TestCase):
    def test_complete_calendar_binds_every_receipt(self):
        for kind in ("early", "fixed"):
            grant = grid.permit(kind)
            rows = grid.plan(grant)
            self.assertEqual(verify_frames(grant, rows), 4931584)
            empty = next(i for i, r in enumerate(rows) if not r.count)
            for bad in (rows[:empty]+rows[empty+1:], rows[::-1], rows+(rows[0],), list(rows)):
                self.assertRaises(ValueError, verify_frames, grant, bad)
            for i, fields in ((0, dict(frame=False)), (0, dict(epoch=True)),
                              (0, dict(generation=11.)), (0, dict(mesh=float(rows[0].mesh))),
                              (empty, dict(first=-1)), (empty, dict(count=False)),
                              (1, dict(frame=0)), (1, dict(success=1)),
                              (1, dict(piece=rows[1].piece._replace(start=0.))),
                              (56, dict(remapped=rows[56].remapped+1))):
                wrong = _replace(rows, i, rows[i]._replace(**fields))
                self.assertRaises(ValueError, verify_frames, grant, wrong)
            extra = tuple.__new__(type(rows[0]), rows[0]+(0,))
            self.assertRaises(ValueError, verify_frames, grant, _replace(rows, 0, extra))

    def test_approvals_do_not_alias_equal_python_values(self):
        grant = grid.permit("early")
        rows = grid.plan(grant)
        for bad in (grant._replace(dormant=False), grant._replace(matched=False),
                    grant._replace(reader=False), grant._replace(reader=1),
                    grant._replace(digest=bytearray(grant.digest)), grant._replace(revision=7.),
                    grant._replace(split=grant.split._replace(epoch=True)),
                    grant._replace(split=grant.split._replace(carriers=CARRIERS["fixed"])),
                    tuple.__new__(type(grant), grant+(0,)), tuple.__new__(type(grant), ())):
            self.assertRaises(ValueError, verify_frames, bad, rows)
        self.assertRaises(ValueError, verify_frames, grant, rows, penalty=False)
        self.assertRaises(ValueError, verify_frames, grant, rows, penalty=1)


if __name__ == "__main__":
    unittest.main()
