"""D4 simultaneous ML readers with localized differences in accepted poses."""
from pathlib import Path
import random
import struct
import sys
from typing import NamedTuple
import unittest

if sys.flags.isolated and not __package__:
    sys.path.append(str(Path(__file__).resolve().parent))
if __package__:
    from . import test_m7_deform_views as views
else:
    import test_m7_deform_views as views

d = views.layout
MASK = (1 << 20) - 1
# In this fixture each 64-corner block has one independent Y driver,
# after garment, face and weld closure. Fixed 2^-12 m step, scale 1/16 m.
WORDS = {i: struct.pack("<H", views.pack_velocity((0, i/4096, 0), 1/16, (4, 5, 4), 3))
         for i in range(-255, 256)}


def geo(i, pairs):
    return i//2 if i < 2*pairs else i-pairs


class Redirect(NamedTuple):
    window: bool
    descriptor: d._Descriptor


def choose(r, game, preview, cursor):
    """First and last differing logical blocks. Include any clean gap between."""
    if (type(cursor) is not int or cursor < r.end or cursor % 4 or
            any(type(row) is not bytes or len(row) != (r.n+63)//64 for row in (game, preview))):
        raise ValueError("extent")
    if game == preview:
        return None, cursor
    first = next(i for i in range(len(game)) if game[i] != preview[i])
    last = next(i for i in reversed(range(len(game))) if game[i] != preview[i])
    word = cursor//4
    start = geo(first*64, r.pairs)
    stop = geo(min((last+1)*64, r.n), r.pairs)
    size = d._align4(2*(stop-start))
    full = d._align4(2*(r.n-r.pairs))
    window = last-first < 4 and first < 1024 and word <= MASK and size < full
    if window:
        word |= first << 20 | (last-first) << 30
    else:
        size = full
    base = r.descriptor(False)
    return Redirect(window, base._replace(plane_words=base.plane_words[:3]+(word,))), cursor+size


def unpack(r, redirect):
    if not redirect.window:
        return 0, r.n, 4*redirect.descriptor.plane_words[3]
    word = redirect.descriptor.plane_words[3]
    first = (word >> 20) & 1023
    return first*64, min(r.n, (first+1+(word >> 30))*64), 4*(word & MASK)


def check_draw(data, r, current, game, preview, entry, end):
    """Write by quartet and read by logical corner. Compare two independent private ranges."""
    a, b, at = unpack(r, entry)
    desc = entry.descriptor
    origin = geo(a, r.pairs)
    writer = at
    for i in range(a, b, 4):
        g = geo(i, r.pairs)
        count = 2 if i < 2*r.pairs else min(4, r.n-i)
        now, prev = current[i//64], preview[i//64]
        lo, hi = WORDS[now-prev], WORDS[now//2-prev//2]
        for lane in range(0, count, 2):
            pos = at + (g+lane-origin)*2
            if pos != writer or pos+4 > end:
                raise AssertionError("hole, alias or overrun")
            data[pos:pos+4] = lo + (hi if lane+1 < count else b"\0\0")
            writer += 4
    if writer != end:
        raise AssertionError("extent")

    # Each successive geometric vertex alternates full and half Y displacement.
    # Build independent logical corner arrays, including both members of a pair.
    def dense(row):
        return [row[i//64] >> ((i//2 if i < 2*r.pairs else i-r.pairs) & 1)
                for i in range(r.n)]

    ys = dense(current)

    def motion(row):
        return b"".join(WORDS[x-y] for x, y in zip(ys, dense(row)))

    planes = d._inputs(random.Random(r.start), r.n, r.pairs, r.width, r.split, False)
    shift = 10 if r.width == 4 else 21
    codes = [(y << shift).to_bytes(r.width, "little") for y in range(256)]
    planes[0] = b"".join(codes[y] for y in ys)
    primary = planes[:3]+[motion(game)]
    other = planes[:3]+[motion(preview)]
    data[r.start:r.end] = d._store(primary, r.pairs)
    d._verify_draw(data[r.start:r.end], primary, r.descriptor(False))
    # Derive the primary velocity from the unchanged outline offset, even when absent.
    base = 4*desc.plane_words[2] + (d._align4(2*(r.n-r.pairs)) if r.split else 0)
    if base != 4*r.descriptor(False).plane_words[3]:
        raise AssertionError("base")
    result = bytearray(data[r.start:base])
    for i in range(r.n):
        g = geo(i, r.pairs)
        addr = at + 2*(g-origin) if a <= i < b else base + 2*g
        word = data[addr:addr+2]
        if word != other[3][2*i:2*i+2]:
            raise AssertionError("wrong incoming motion")
        if i >= 2*r.pairs or i%2 == 0:
            result.extend(word)
    result.extend(bytes(-len(result) % 4))
    if result != d._store(other, r.pairs):
        raise AssertionError("private bytes")
    d._verify_draw(result, other, r.descriptor(False))


class Roster:
    """One continuous generation. One snapshot pins both display packets and the allocation."""
    def __init__(self, game, preview):
        self.pool = d._Placement(True)
        self.data = self.pool.data + d.POISON*(d.LIMIT-self.pool.reserved)
        self.held = game, preview
        self.publication = object()
        self.pending = None

    def submit(self, publication, current, *, limit=d.LIMIT, instance=8192, frame=12288):
        if self.pending is not None:
            raise BufferError("busy")
        if publication is not self.publication:
            raise ValueError("stale publication")
        if any(type(n) is not int or n < 0 for n in (limit, instance, frame)):
            raise ValueError("credit")
        ranges = self.pool.ranges
        for packet in (*self.held, current):
            if (type(packet) is not tuple or len(packet) != len(ranges) or
                    any(type(s) is not bytes or len(s) != (r.n+63)//64
                        for r, s in zip(ranges, packet))):
                raise ValueError("missing history or geometry")
        cursor = self.pool.reserved
        rows = []
        for i, r in enumerate(ranges):
            if d.HEADER.unpack_from(self.data, r.start) != (r.n, r.pairs, r.width, 2 | r.split):
                raise ValueError("stale header")
            entry, cursor = choose(r, self.held[0][i], self.held[1][i], cursor)
            if entry is not None:
                rows.append((i, entry, cursor))
        # Price a complete second directory even if only one member diverges.
        if (cursor > min(limit, d.LIMIT, len(self.data)) or
                rows and (instance < 64*len(ranges) or frame < 96*len(ranges))):
            raise BufferError("credit")
        for i, entry, end in rows:
            check_draw(self.data, ranges[i], current[i], self.held[0][i], self.held[1][i], entry, end)
        self.pending = object(), current
        return len(rows), cursor-self.pool.reserved

    def retire(self, token, game, preview):
        if (self.pending is None or self.pending[0] is not token or
                type(game) is not bool or type(preview) is not bool):
            raise ValueError("stale receipt")
        self.held = tuple(self.pending[1] if ok else prev
                          for ok, prev in zip((game, preview), self.held))
        self.pending = None
        self.publication = object()


def poses(changes, base=11):
    rows = []
    for r in d._Placement(True, limit=0).ranges:
        row = bytearray([base])*((r.n+63)//64)
        for index, value in changes:
            row[index] = value
        rows.append(bytes(row))
    return tuple(rows)


class MotionWindows(unittest.TestCase):
    def test_simultaneous_all_ranges_and_retirement(self):
        a, c, now = poses([]), poses([(-2, 15)]), poses([], base=19)
        roster = Roster(c, a)
        pub = roster.publication
        self.assertEqual(sum(2*(r.n-r.pairs) for r in roster.pool.ranges), 716384)
        self.assertEqual(roster.submit(pub, now), (128, 16384))
        self.assertEqual(d.LIMIT-roster.pool.reserved-16384, 1448)
        token = roster.pending[0]
        with self.assertRaises(BufferError):
            roster.submit(pub, now)
        roster.retire(token, False, False)
        self.assertEqual(roster.held, (c, a))
        with self.assertRaises(ValueError):
            roster.submit(pub, now)
        # On retry only the long range advances past C. Keep preview dormant.
        stay = c[:-1]+(now[-1],)
        self.assertEqual(roster.submit(roster.publication, stay), (128, 16384))
        with self.assertRaises(ValueError):
            roster.retire(token, True, True)
        roster.retire(roster.pending[0], True, False)
        self.assertEqual(roster.held, (stay, a))
        replacement = Roster(*roster.held)
        with self.assertRaises(ValueError):
            replacement.submit(roster.publication, now)
        # The dormant view still has A. Changing the entire last range now forces
        # a full 3,424-byte redirect there and makes the joint attempt unaffordable.
        before = bytes(replacement.data)
        with self.assertRaises(BufferError):
            replacement.submit(replacement.publication, now)
        self.assertEqual(before, replacement.data)

    def test_mixed_admission(self):
        base = poses([])
        one = poses([(-2, 15)])
        two = poses([(-2, 15), (-3, 16)])
        for n in (11, 12):
            roster = Roster(base, two[:n]+one[n:])
            needed = 128*(128+n)
            if n == 11:
                self.assertEqual(roster.submit(roster.publication, base), (128, needed))
                self.assertEqual(d.LIMIT-roster.pool.reserved-needed, 40)
            else:
                with self.assertRaises(BufferError):
                    roster.submit(roster.publication, base)
                self.assertEqual(d.LIMIT-roster.pool.reserved-needed, -88)

    def test_short_credits_late_corruption_and_broad_changes(self):
        same = poses([])
        now = poses([(0, 12)])
        roster = Roster(same, poses([(-2, 1)]))
        for short in (dict(limit=d.LIMIT-1449), dict(instance=8191), dict(frame=12287)):
            before = bytes(roster.data)
            with self.assertRaises(BufferError):
                roster.submit(roster.publication, now, **short)
            self.assertEqual(before, roster.data)
        roster.data[roster.pool.ranges[-1].start] ^= 1
        before = bytes(roster.data)
        with self.assertRaises(ValueError):
            roster.submit(roster.publication, now)
        self.assertEqual(before, roster.data)
        for other in (poses([(-2, 15), (-3, 16)]), poses([(0, 1), (-1, 1)])):
            roster = Roster(same, other)
            before = bytes(roster.data)
            with self.assertRaises(BufferError):
                roster.submit(roster.publication, now)
            self.assertEqual(before, roster.data)
        roster = Roster(same, same)
        self.assertEqual(roster.submit(roster.publication, now, instance=0, frame=0), (0, 0))
        roster = Roster(same, same[:-1]+(None,))
        with self.assertRaises(ValueError):
            roster.submit(roster.publication, now)

    def test_paired_boundary_odd_tail_sparse_gap_and_full_fallback(self):
        for width in (4, 8):
            for pairs in (0, 2, 62, 64, 98, 256):
                n = 513
                r = d._Range(16, 32+d._length(n, pairs, width, True, True),
                             n, pairs, width, True, False)
                current = bytes(range(9))
                game = bytes([9])*9
                for start, stop in ((0, 0), (0, 1), (1, 3), (5, 8), (8, 8), (0, 4)):
                    preview = bytearray(game)
                    preview[start], preview[stop] = 2, 255
                    preview = bytes(preview)
                    entry, end = choose(r, game, preview, r.end+20)
                    self.assertEqual(entry.window, stop-start < 4)
                    data = bytearray(d.POISON)*(end+8)
                    check_draw(data, r, current, game, preview, entry, end)
                    self.assertEqual((data[r.end:r.end+20], data[end:]), (d.POISON*20, d.POISON*8))
                    if stop == 8:
                        self.assertEqual(data[end-2:end], bytes(2))


if __name__ == "__main__":
    unittest.main()
