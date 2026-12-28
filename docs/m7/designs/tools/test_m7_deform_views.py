"""D4 optional two-view ML velocity placement, independent of temporal admission."""
from pathlib import Path
import random
import struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from .experiments import deformation as layout
    from .test_m7_skinning import pack_velocity
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import deformation as layout
    from test_m7_skinning import pack_velocity


class View(NamedTuple):
    current: tuple       # complete equality witness in this model, never a digest
    predecessor: tuple
    descriptor: layout._Descriptor
    allocation: layout._Range
    generation: tuple   # pinned descriptor publication, replaced on each submit


def checked_descriptor(desc):
    return (type(desc) is layout._Descriptor and type(desc.output_word) is int
            and type(desc.velocity_valid) is bool and type(desc.plane_words) is tuple
            and len(desc.plane_words) == 4 and all(type(w) is int for w in desc.plane_words))


def alternate(r, index, cursor, game, preview):
    for view in (game, preview):
        if view.allocation is not r:
            raise ValueError("stale allocation")
        if (type(view.current) is not tuple
                or tuple(map(type, view.current)) != (int, int, str, str, str, str)):
            raise ValueError("invalid geometry witness")
        if (type(view.predecessor) is not tuple or len(view.predecessor) != 2
                or type(view.predecessor[0]) is not int or not 0 <= view.predecessor[0] < 2**64
                or type(view.predecessor[1]) is not str or not view.predecessor[1]):
            raise ValueError("invalid predecessor")
        if not checked_descriptor(view.descriptor):
            raise ValueError("source descriptor")
    if game.current != preview.current or game.current[0] != index:
        raise ValueError("different geometry")
    base = r.descriptor(False)
    if game.descriptor != base or preview.descriptor != base:
        raise ValueError("source descriptor")
    if not game.predecessor or not preview.predecessor or game.predecessor == preview.predecessor:
        raise ValueError("need two valid distinct histories")
    if type(cursor) is not int or cursor % 4 or cursor < r.end:
        raise ValueError("velocity address")
    end = cursor + ((2 * (r.n - r.pairs) + 3) & ~3)
    desc = base._replace(plane_words=base.plane_words[:3] + (cursor // 4,))
    return desc, end


def reserve(pool, requests, *, limit=layout.LIMIT, instance=8192, frame=12288):
    """This fixture uses a single free tail and one descriptor per affected draw/job."""
    if pool.reader is not None or pool.data is None:
        raise BufferError("busy")
    if (any(type(n) is not int or n < 0 for n in (limit, instance, frame, pool.reserved))
            or len(pool.data) != pool.reserved
            or pool.reserved != pool.ranges[-1].end + layout.PRESSURE):
        raise ValueError("invalid extent or credit")
    generation, ranges, data, reserved = pool.descriptors, pool.ranges, pool.data, pool.reserved
    cursor = reserved
    result = {}
    for item in requests:
        if (type(item) is not tuple or len(item) != 3
                or type(item[1]) is not View or type(item[2]) is not View):
            raise ValueError("malformed request")
        i, game, preview = item
        if type(i) is not int or not 0 <= i < len(ranges) or i in result:
            raise ValueError("range ownership")
        r = ranges[i]
        # A retired reader frees the buffer, but cannot validate a request
        # prepared against an earlier publication at the very same addresses.
        if game.generation is not generation or preview.generation is not generation:
            raise ValueError("stale publication")
        if generation and not generation[i].velocity_valid:
            raise ValueError("birth has no predecessor")
        result[i], cursor = alternate(r, i, cursor, game, preview)
    # Even the iterator's terminal next() may submit, retire or replace storage.
    # Validate the entire plan against one publication after the last callback.
    if pool.reader is not None:
        raise BufferError("busy")
    if (pool.descriptors is not generation or pool.ranges is not ranges or pool.data is not data
            or type(pool.reserved) is not int or pool.reserved != reserved or len(data) != reserved):
        raise ValueError("stale publication")
    for i in result:
        r = ranges[i]
        if layout.HEADER.unpack_from(data, r.start) != (r.n, r.pairs, r.width, 2 | r.split):
            raise ValueError("header")
    if cursor > min(limit, layout.LIMIT) or 64 * len(result) > instance or 96 * len(result) > frame:
        raise BufferError("credit")
    return result, cursor


def request(i, r, generation=()):
    game = View((i, 17, "grid", "weld", "garment", "smear"), (5, "C"),
                r.descriptor(False), r, generation)
    return i, game, game._replace(predecessor=(1, "A"))


def draw_as_contiguous(data, r, desc, expected):
    """Reconstruct the alternate draw through descriptor offsets for the legacy verifier."""
    ref = r.descriptor(False)
    if (not checked_descriptor(desc) or desc != expected
            or desc.output_word != ref.output_word or not desc.velocity_valid
            or desc.plane_words[:3] != ref.plane_words[:3]):
        raise ValueError("stale mirror")
    start = 4 * desc.plane_words[3]
    stop = 4 * ref.plane_words[3]
    if start < r.end:
        raise ValueError("overlapping plane")
    if start + r.end - stop > len(data):
        raise ValueError("truncated alternate")
    return data[r.start:stop] + data[start:start + r.end - stop]


class DeformViews(unittest.TestCase):
    def test_iterator_cannot_grant_across_publications_or_change_prior_headers(self):
        pool = layout._Placement(True)
        i = next(i for i, r in enumerate(pool.ranges) if r.n == 1344)

        def current(j):
            return request(j, pool.ranges[j], pool.descriptors)

        def publish(retire, second):
            yield current(i)
            pool.submit(random.Random(9), False)
            if retire:
                pool.retire(pool.reader)
            if second:
                yield current(i+1)

        with self.assertRaisesRegex(BufferError, "busy"):
            reserve(pool, publish(False, False))
        pool.retire(pool.reader)
        for second in (False, True):
            previous = pool.descriptors
            with self.assertRaisesRegex(ValueError, "publication"):
                reserve(pool, publish(True, second))
            self.assertEqual(pool.descriptors, previous)
            self.assertIsNot(pool.descriptors, previous)
        self.assertEqual(len(reserve(pool, (current(j) for j in (i, i+1)))[0]), 2)

        def damage(kind):
            yield current(i)
            if kind == "replace":
                pool.data = pool.data.copy()
            elif kind == "resize":
                pool.data.pop()
            else:
                pool.data[pool.ranges[i].start] ^= 1

        for kind in ("replace", "header", "resize"):
            with self.assertRaisesRegex(ValueError, "header" if kind == "header" else "publication"):
                reserve(pool, damage(kind))

    def test_same_address_different_generation_and_bad_credits(self):
        pool, replacement = layout._Placement(True), layout._Placement(True)
        i = next(i for i, r in enumerate(pool.ranges) if r.swap)
        row = request(i, pool.ranges[i], pool.descriptors)
        with self.assertRaisesRegex(ValueError, "allocation"):
            reserve(replacement, [row])
        for key in ("limit", "frame", "instance"):
            with self.assertRaisesRegex(ValueError, "credit"):
                reserve(pool, [row], **{key: float("nan")})
        replacement.data.pop()
        with self.assertRaisesRegex(ValueError, "extent"):
            reserve(replacement, [request(i, replacement.ranges[i])])
        pool.submit(random.Random(9), True)
        pool.retire(pool.reader)
        with self.assertRaisesRegex(ValueError, "publication"):
            reserve(pool, [row])
        with self.assertRaisesRegex(ValueError, "birth"):
            reserve(pool, [request(i, pool.ranges[i], pool.descriptors)])
        j = len(pool.ranges)-1
        fresh = request(j, pool.ranges[j], pool.descriptors)
        self.assertEqual(reserve(pool, [fresh])[1], pool.reserved + 3424)

    def test_two_views_six_ranges_one_byte_short_and_overflow(self):
        pool = layout._Placement(True)
        rows = [request(i, r) for i, r in enumerate(pool.ranges) if r.n == 1344]
        full = sum(pool.ranges[i].end - pool.ranges[i].start for i, _, _ in rows[:2])
        self.assertEqual((full, layout.LIMIT - pool.reserved - full), (21536, -3704))
        for count, spare in ((1, 15144), (2, 12456), (6, 1704)):
            mapping, end = reserve(pool, rows[:count], instance=count*64, frame=count*96)
            self.assertEqual((len(mapping), end - pool.reserved), (count, count*2688))
            self.assertEqual(layout.LIMIT - end, spare)
            before = bytes(pool.data)
            for short in (dict(limit=end-1), dict(instance=count*64-1), dict(frame=count*96-1)):
                with self.assertRaises(BufferError):
                    reserve(pool, rows[:count], **short)
                self.assertEqual(pool.data, before)
        with self.assertRaises(BufferError):
            reserve(pool, rows[:7])

    def test_all_logical_corners_match_two_full_writers(self):
        # Also test odd tails and a paired split at both position widths.
        rng = random.Random(2026)
        for width, n, pairs, split in ((4, 1344, 0, False), (4, 8000, 2688, True),
                                        (8, 513, 2, True), (8, 5, 0, False)):
            planes = layout._inputs(rng, n, pairs, width, split, False)
            current = [12 + j % 3 for j in range(n-pairs)]
            logical = [current[i//2 if i < 2*pairs else i-pairs] for i in range(n)]
            # Use local Y on an exactly representable grid, C=8 and A=0.
            planes[0] = b"".join((v << (10 if width == 4 else 21)).to_bytes(width, "little")
                                 for v in logical)
            def word(y, prev):
                return pack_velocity((0, (y-prev)/128, 0), 15/128, (4,5,4), 3)

            refs = [planes[:3] + [b"".join(struct.pack("<H", word(y, prev)) for y in logical)]
                    for prev in (8, 0)]
            full, other = (layout._store(p, pairs) for p in refs)
            r = layout._Range(16, 16+len(full), n, pairs, width, split, False)
            row = request(1, r)
            start = r.end + 20
            desc, end = alternate(r, 1, start, *row[1:])
            out = bytearray(layout.POISON) * (end+8)
            out[r.start:r.end] = full
            writer = set()
            for first in range(0, n, 4):
                g = first//2 if first < 2*pairs else first-pairs
                count = 2 if first < 2*pairs else min(4, n-first)
                for j in range(g, g+count, 2):
                    at = 4*desc.plane_words[3] + j*2
                    self.assertNotIn(at, writer)
                    writer.add(at)
                    hi = word(current[j+1], 0) if j+1 < len(current) else 0
                    struct.pack_into("<HH", out, at, word(current[j], 0), hi)
            self.assertEqual(writer, set(range(start, end, 4)))
            self.assertEqual((out[r.end:start], out[end:]), (layout.POISON*20, layout.POISON*8))
            layout._verify_draw(out[r.start:r.end], refs[0], r.descriptor(False))
            fetched = draw_as_contiguous(out, r, desc, desc)
            self.assertEqual(fetched, other)
            layout._verify_draw(fetched, refs[1], r.descriptor(False))
            with self.assertRaisesRegex(ValueError, "stale"):
                draw_as_contiguous(out, r, r.descriptor(False), desc)
            with self.assertRaisesRegex(ValueError, "truncated"):
                draw_as_contiguous(out[:end-1], r, desc, desc)

    def test_refuse_stale_alias_and_live_reader_before_writing(self):
        pool = layout._Placement(True)
        i = len(pool.ranges)-1
        r = pool.ranges[i]
        row = request(i, r)
        _, game, preview = row
        for field in range(len(game.current)):
            current = list(preview.current)
            current[field] = "other"
            with self.assertRaisesRegex(ValueError, "geometry"):
                reserve(pool, [(i, game, preview._replace(current=tuple(current)))])
        for bad in (game, preview._replace(predecessor=()),
                    preview._replace(descriptor=game.descriptor._replace(velocity_valid=False))):
            with self.assertRaises(ValueError):
                reserve(pool, [(i, game, bad)])
        with self.assertRaisesRegex(ValueError, "ownership"):
            reserve(pool, [row, row])
        pool.submit(random.Random(31), False)
        with self.assertRaises(BufferError):
            reserve(pool, [row])
        pool.retire(pool.reader)
        row = request(i, r, pool.descriptors)
        pool.data[r.start] ^= 1
        before = bytes(pool.data)
        with self.assertRaisesRegex(ValueError, "header"):
            reserve(pool, [request(i-1, pool.ranges[i-1], pool.descriptors), row])
        self.assertEqual(pool.data, before)


if __name__ == "__main__":
    unittest.main()
