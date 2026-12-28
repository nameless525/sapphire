"""Lossless ML triangle-list pooling under the 80 narrow legacy slot control.

Group at cook time. Reverify one signed group at a time against a single
paid immutable CPU image before publication. Keep already submitted buffers,
the 6 MiB staging ring and the source, conversion and descriptor charges of
test_m7_geometry_capacity. Python objects here are an offline oracle.
"""
from array import array
from functools import lru_cache
from itertools import islice
from pathlib import Path
import struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_geometry_capacity as geo
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_geometry_capacity as geo


REFERENCE = geo.NARROW
DIRECTORY = geo.PAGE  # Three generations of 80 x 64 B physical references.
LEVELS = ((geo.VERTICES, geo.LOD0), (geo.VERTICES // 2, geo.LOD1), (4096, geo.LOD2))


def peak_delta(*, unique=1, retired=0):
    """Signed bytes to add ONCE to a fully narrow control, before admission.

    unique counts physical lists after exact comparison, including every
    unshareable private image. The default is the repeated grid fixture.
    retired is the number of additional live, distinct narrow allocations
    from up to two other generations. Wide lists are already paid separately.
    Select the ordinary route before allocation if pooling has no net win.
    The three generations share one directory and serial verifier. Keep both
    until the last pooled reader retires, even after a switch to private lists.
    """
    if (type(unique) is not int or not 1 <= unique <= geo.SLOTS or
            type(retired) is not int or not 0 <= retired <= 2 * geo.SLOTS):
        raise ValueError("invalid physical image count")
    candidate = REFERENCE + DIRECTORY - (geo.SLOTS - unique) * geo.NARROW
    if candidate >= 0:
        candidate = REFERENCE + DIRECTORY if retired else 0
    return candidate + retired * geo.NARROW


def grid_delta(*, retired=0):
    """Quote only the verified grid control, with no old CPU verifier pinned."""
    return peak_delta(unique=1, retired=retired) - REFERENCE


class GridSource(NamedTuple):
    slot: int
    device_epoch: int
    topology_generation: int
    levels: tuple
    relocatable: bool
    wide: bytes  # Verified source's three contiguous little-endian Uint32 lists.


def _grid_index(x, y):
    # Derive a vertex by its rank in the 256-column lattice. Every eighth
    # column occurs first, then other evens, then odds. Wrap both seams.
    x &= 255
    y &= 127
    if x & 1:
        return 16384 + 128 * y + x // 2
    if x & 7:
        return 4096 + 96 * y + x // 2 - x // 8 - 1
    return 32 * y + x // 8


def _verify_grid(wide, work, emit=None):
    """Compare original u32 cells before writing their exact u16 values.

    The one work slab replaces the ordinary conversion scratch. The sink
    must consume each span synchronously into unpublished staging. Discard
    the entire candidate if any later cell, level or roster check fails.
    """
    if (type(wide) is not bytes or len(wide) != geo.WIDE
            or type(work) is not bytearray or len(work) != geo.WORK):
        raise ValueError("invalid grid extent")
    source, target = struct.Struct("<6I"), struct.Struct("<6H")
    span = memoryview(work).toreadonly()
    offset = 0
    for step in (1, 2, 8):
        start = offset
        used = 0
        for y in range(128):
            for x in range(0, 256, step):
                a, b = _grid_index(x, y), _grid_index(x + step, y)
                c, d = _grid_index(x, y + 1), _grid_index(x + step, y + 1)
                expected = (a, b, c, b, d, c)
                if source.unpack_from(wide, offset) != expected:
                    raise ValueError("not the signed grid")
                target.pack_into(work, used, *expected)
                offset += source.size
                used += target.size
                if used + target.size > len(work):
                    if emit is not None:
                        emit(start // 2, span[:used])
                    start, used = offset, 0
        if emit is not None and used:
            emit(start // 2, span[:used])
    if offset != len(wide):
        raise ValueError("unexpected grid tail")


def _row_templates():
    """Pack independent little-endian u32 lanes into each positive integer."""
    cell = struct.Struct("<6I")
    for step in (1, 2, 8):
        row = bytearray(cell.size * (256 // step))

        def packed(y):
            for i, x in enumerate(range(0, 256, step)):
                a, b = _grid_index(x, y), _grid_index(x + step, y)
                c, d = _grid_index(x, y + 1), _grid_index(x + step, y + 1)
                cell.pack_into(row, i * cell.size, a, b, c, b, d, c)
            return int.from_bytes(row, "little")

        first = packed(0)
        yield len(row), first, packed(1) - first, packed(127)


def _check_rows(wide, templates):
    """Verify every original byte. No narrow conversion for non-emitting slots."""
    if type(wide) is not bytes or len(wide) != geo.WIDE:
        raise ValueError("invalid grid extent")
    offset = 0
    for size, expected, stride, seam in templates:
        # Every lane increases by 32, 96 or 128 through y=126. No lane
        # decreases or exceeds 32767, so neither borrow nor carry crosses
        # a u32 boundary. At y=127 the bottom vertices wrap separately.
        for y in range(128):
            if y == 127:
                expected = seam
            elif y:
                expected += stride
            # Match the whole row in place, then advance by exactly its size.
            if not wide.startswith(expected.to_bytes(size, "little"), offset):
                raise ValueError("not the signed grid")
            offset += size
    if offset != len(wide):
        raise ValueError("unexpected grid tail")


def grid_quote(sources, *, device_epoch, generation, retired=0, emit=None):
    """Consume one signed source at a time. No hash, cached image or prefix shortcut."""
    if any(type(x) is not int or not 0 < x < 2**64 for x in (device_epoch, generation)):
        raise ValueError("invalid grid identity")
    delta = grid_delta(retired=retired)
    templates = None
    rows = iter(sources)
    for slot in range(geo.SLOTS):
        row = next(rows, None)
        if (type(row) is not GridSource or len(row) != len(GridSource._fields)
                or any(type(x) is not int for x in row[:3])
                or row[:3] != (slot, device_epoch, generation) or row.relocatable is not True
                or type(row.levels) is not tuple or len(row.levels) != len(LEVELS)
                or any(type(level) is not tuple or len(level) != 2
                       or any(type(x) is not int for x in level) for level in row.levels)
                or row.levels != LEVELS):
            raise ValueError("ineligible grid source")
        if slot == 0 and emit is not None:
            # Finish and release the scalar conversion slab before building
            # the three templates (29,952 B packed, max row 6,144 B).
            _verify_grid(row.wide, bytearray(geo.WORK), emit)
        else:
            if templates is None:
                templates = tuple(_row_templates())
            _check_rows(row.wide, templates)
        del row
    if any(True for _ in rows):
        raise ValueError("extra grid source")
    return delta


class Image(NamedTuple):
    device_epoch: int
    topology_generation: int
    levels: tuple  # Per-LOD vertex prefix and element count. Uint16 list only.
    data: bytes


def checked(image):
    """No trusted hash or assumed zero tail. Validate the entire image."""
    if (type(image) is not Image or type(image.data) is not bytes or
            any(type(x) is not int or not 0 < x < 2**64 for x in image[:2]) or
            type(image.levels) is not tuple or not 1 <= len(image.levels) <= 3):
        raise ValueError("unverified image")
    for level in image.levels:
        if (type(level) is not tuple or len(level) != 2 or
                any(type(x) is not int or x <= 0 for x in level)):
            raise ValueError("invalid level")
    _check_words(image)
    return image


@lru_cache(maxsize=1)
def _check_words(image):
    """Ordinary route only. Cache one immutable validated CPU image for repeated draws."""
    offset = 0
    for level in image.levels:
        prefix, count = level
        stop = offset + count * 2
        end = stop + 2 * (count % 2)
        if (prefix > 1 << 24 or count % 3 or end > min(REFERENCE, len(image.data))
                or any(image.data[stop:end])):
            raise ValueError("invalid range or padding")
        words = memoryview(image.data)[offset:stop]
        if any(i >= min(prefix, 65535) for (i,) in struct.iter_unpack("<H", words)):
            raise ValueError("ineligible index")
        offset = end
    if offset != len(image.data):
        raise ValueError("unowned data")


def classes(rows, bucket=hash):
    """Offline grouping of verified inputs. A lookup key is only a hint.

    Rows are in signed slot order. A nonrelocatable draw keeps private backing.
    An image also stays private on any change to its exact declared layout,
    epoch, topology generation or bytes. Never intern vertices or draw records.
    """
    buckets = {}
    owners = []
    for slot, (image, relocatable) in enumerate(rows):
        if slot >= geo.SLOTS or type(relocatable) is not bool:
            raise ValueError("invalid slot")
        owner = slot
        if relocatable:
            candidates = buckets.setdefault(bucket(image), [])
            for other, representative in candidates:
                if image == other:
                    owner = representative
                    break
            else:
                candidates.append((image, slot))
        owners.append(owner)
    return tuple(owners)


def quote(images):
    """Price the exact full-size fixture only. Smaller layouts require a new quote."""
    images = tuple(islice(images, geo.SLOTS + 1))
    if len(images) != geo.SLOTS:
        raise ValueError("incomplete or oversized roster")
    seen = set()
    for row in images:
        if type(row) is not tuple or len(row) != 2:
            raise ValueError("expected an immutable slot")
        image, flag = row
        if type(image) is not Image or image.levels != LEVELS or type(flag) is not bool:
            raise ValueError("unsupported layout")
        # A repeated immutable object needs only one full validation.
        if id(image) not in seen:
            checked(image)
            seen.add(id(image))
    return peak_delta(unique=len(set(classes(images))))


# DrawIndexedIndirect uses element units. The signed base vertex and the
# remaining fields must survive even when the old binding was a subrange.
INDIRECT = struct.Struct("<IIIiI")


def relocate(command, image, level, first, generation, *, device_epoch):
    """Admit a verified image on the ML CPU-driven floor, then move the binding."""
    if type(command) is not bytes or len(command) != INDIRECT.size:
        raise ValueError("invalid command")
    checked(image)
    if (type(device_epoch) is not int or not 0 < device_epoch < 2**64
            or device_epoch != image.device_epoch
            or type(generation) is not int or not 0 < generation < 2**64
            or generation != image.topology_generation):
        raise ValueError("stale device or topology")
    _, _, _, base, instance = INDIRECT.unpack(command)
    if base != 0 or instance != 0:
        raise ValueError("unsupported ML base vertex or first instance")
    return _move_index(command, image, level, first)


def _move_index(command, image, level, first):
    """Byte transport only. Preserving a field does not grant device support."""
    if (type(first) is not int or not 0 <= first < 2**32 or
            type(level) is not int or not 0 <= level < len(image.levels)):
        raise ValueError("invalid binding")
    count, instances, start, base, instance = INDIRECT.unpack(command)
    local = start - first
    begin = sum(c + c % 2 for _, c in image.levels[:level])
    limit = begin + image.levels[level][1]
    if (not begin <= local <= local + count <= limit or (local - begin) % 3
            or count % 3 or first + len(image.data) // 2 > 2**32):
        raise ValueError("draw crosses a level")
    return INDIRECT.pack(count, instances, local, base, instance)


@lru_cache(maxsize=1)
def grid():
    data = b"".join(geo.upload(geo.topology(c), prefix)
                    for c, (prefix, _) in zip((256, 128, 32), LEVELS))
    return checked(Image(1, 7, LEVELS, data))


class TopologyPool(unittest.TestCase):
    @staticmethod
    def source_words():
        data = array("I")
        for columns in (256, 128, 32):
            data.extend(geo.topology(columns))
        if sys.byteorder == "big":
            data.byteswap()
        return data

    def test_stream_verified_grid_and_conversion_tails(self):
        # Inputs and independent destination stand in for the paid archive
        # and the final GPU image. No whole CPU comparison copy is passed in.
        wide = self.source_words().tobytes()
        dest = bytearray(geo.NARROW)
        sizes, slab_ids = [], set()

        def emit(start, span):
            self.assertEqual(start, sum(sizes))
            self.assertTrue(span.readonly)
            self.assertEqual(len(span.obj), geo.WORK)
            slab_ids.add(id(span.obj))
            sizes.append(len(span))
            memoryview(dest)[start:start + len(span)] = span

        rows = (GridSource(slot, 1, 7, LEVELS, True, wide) for slot in range(geo.SLOTS))
        self.assertEqual(grid_quote(rows, device_epoch=1, generation=7, emit=emit), -50462720)
        self.assertEqual(len(slab_ids), 1)
        self.assertEqual(sizes, [65532] * 6 + [24] + [65532] * 3 + [12, 49152])
        self.assertEqual(dest, grid().data)
        for retired in range(161):
            self.assertEqual(grid_delta(retired=retired),
                             peak_delta(unique=1, retired=retired) - REFERENCE)

    def test_grid_must_match_all_cells_and_identity(self):
        wide = self.source_words().tobytes()
        row = GridSource(0, 1, 7, LEVELS, True, wide)

        def malformed(source):
            yield source
            self.fail("accepted malformed slot and requested another")

        for wrong in (row._replace(slot=1), row._replace(device_epoch=2),
                      row._replace(topology_generation=6), row._replace(relocatable=False),
                      row._replace(levels=LEVELS[::-1]), row._replace(wide=wide[:-1]),
                      row._replace(wide=wide + b"x"), row._replace(wide=bytearray(wide)),
                      row._replace(device_epoch=True), row._replace(slot=False),
                      row._replace(levels=((float(geo.VERTICES), geo.LOD0),) + LEVELS[1:]),
                      tuple.__new__(GridSource, row[:-1]), tuple.__new__(GridSource, row + (0,))):
            with self.assertRaises(ValueError):
                grid_quote(malformed(wrong), device_epoch=1, generation=7)
        # Last element of every LOD, a chunk edge and an out-of-range high
        # half that would otherwise disappear in a lossy conversion.
        for byte in (2, 65532 * 2, geo.LOD0 * 4 - 4, (geo.LOD0 + geo.LOD1) * 4 - 4,
                     len(wide) - 4):
            changed = bytearray(wide)
            changed[byte] ^= 1
            with self.assertRaisesRegex(ValueError, "signed grid"):
                grid_quote([row, row._replace(slot=1, wide=bytes(changed))],
                           device_epoch=1, generation=7)
        with self.assertRaisesRegex(ValueError, "ineligible"):
            grid_quote([row], device_epoch=1, generation=7)

    def test_grid_packed_lanes_and_wrap(self):
        # Independent rank formula, winding and ordering from geometry_capacity.
        data = self.source_words()
        templates = tuple(_row_templates())
        self.assertEqual(sum(size * 3 for size, *_ in templates), 29952)
        self.assertLessEqual(29952 + 2 * max(size for size, *_ in templates), geo.WORK)
        _check_rows(data.tobytes(), templates)
        changed = bytearray(data)
        start = 0
        for size in (6144, 3072, 768):
            # Exercise each byte of all six lanes. Include both wrapped
            # edges and the transition to the separately derived final row.
            for base in (start, start + 127 * size - 24, start + 127 * size,
                         start + 128 * size - 24):
                for i in range(base, base + 24):
                    changed[i] ^= 128
                    with self.assertRaisesRegex(ValueError, "signed grid"):
                        _check_rows(bytes(changed), templates)
                    changed[i] ^= 128
            start += 128 * size
        self.assertEqual(start, len(changed))

    def test_grid_last_slot_vetoes_the_unpublished_copy(self):
        data = self.source_words()
        dest = bytearray()

        def emit(start, span):
            self.assertEqual(start, len(dest))
            dest.extend(span)

        def sources():
            for slot in range(geo.SLOTS):
                if slot == 1:
                    self.assertEqual(dest, grid().data)
                if slot == geo.SLOTS - 1:
                    memoryview(data).cast("B")[-1] ^= 1
                yield GridSource(slot, 1, 7, LEVELS, True, data.tobytes())
            self.fail("read past a corrupt slot")

        with self.assertRaisesRegex(ValueError, "signed grid"):
            grid_quote(sources(), device_epoch=1, generation=7, emit=emit)

    def test_exact_identity_and_forced_digest_collision(self):
        original = grid()
        copy = original._replace(data=bytes(bytearray(original.data)))
        self.assertIsNot(copy.data, original.data)
        altered = bytearray(copy.data)
        altered[-2] ^= 1
        changed = checked(copy._replace(data=bytes(altered)))
        rows = [(original, True), (copy, True), (changed, True),
                (original._replace(device_epoch=2), True),
                (original._replace(topology_generation=8), True),
                (copy, False), (changed, True)]
        self.assertEqual(classes(rows, bucket=lambda image: 0), (0, 0, 2, 3, 4, 5, 2))
        self.assertEqual(quote([(copy, True)] * geo.SLOTS), -49823744)
        mixed = [(original, True)] * 78 + [(changed, True), (original, False)]
        self.assertEqual(quote(mixed), peak_delta(unique=3))
        self.assertEqual(quote([(original, False)] * geo.SLOTS), 0)
        for wrong in (mixed[:-1], mixed + mixed, [[original, True]] * geo.SLOTS,
                      [(original, 1)] * geo.SLOTS):
            with self.assertRaises(ValueError):
                quote(wrong)

    def test_direct_and_indirect_use_the_same_relative_elements(self):
        image = grid()
        offset = 0
        for i, (_, length) in enumerate(LEVELS):
            for local, count in ((0, 3), (3, length - 3), (length - 3, 3)):
                for slot in range(geo.SLOTS):
                    first = slot * (geo.NARROW // 2)
                    direct = (count, 2, first + offset + local, 0, 0)
                    prior = INDIRECT.pack(*direct)
                    moved = relocate(prior, image, i, first, 7, device_epoch=1)
                    self.assertEqual(INDIRECT.unpack(moved), (count, 2, offset + local, 0, 0))
                    self.assertEqual(moved[:8] + moved[12:], prior[:8] + prior[12:])
            offset += length
        for first, start, count, gen in ((1, 0, 3, 7), (0, 1, 3, 7), (0, 0, 3, 8),
                                         (0, geo.LOD0 - 3, 6, 7), (2**32-4, 2**32-4, 3, 7)):
            with self.assertRaises(ValueError):
                relocate(INDIRECT.pack(count, 1, start, 0, 0), image, 0, first, gen, device_epoch=1)

    def test_transport_does_not_authorize_nonportable_or_stale_draws(self):
        image = grid()
        for base, instance in ((-1, 0), (12345, 0), (0, 5), (12345, 5)):
            command = INDIRECT.pack(3, 2, 32, base, instance)
            self.assertEqual(_move_index(command, image, 0, 32), INDIRECT.pack(3, 2, 0, base, instance))
            with self.assertRaisesRegex(ValueError, "unsupported ML"):
                relocate(command, image, 0, 32, 7, device_epoch=1)
        command = INDIRECT.pack(3, 2, 32, 0, 0)
        with self.assertRaisesRegex(ValueError, "invalid command"):
            relocate(bytearray(command), image, 0, 32, 7, device_epoch=1)
        for invalid in (b"", b"\xff\xff" + image.data[2:]):
            with self.assertRaises(ValueError):
                relocate(command, image._replace(data=invalid), 0, 32, 7, device_epoch=1)
        for epoch in (0, 2, True, 1.0):
            with self.assertRaisesRegex(ValueError, "stale device"):
                relocate(command, image, 0, 32, 7, device_epoch=epoch)

    def test_partial_copy_word_and_level_boundary(self):
        a = geo.upload(array("I", [0, 1, 2]), 3)
        b = geo.upload(array("I", [3, 2, 1]), 4)
        image = checked(Image(1, 1, ((5, 3), (4, 3)), bytes(a + b)))
        cmd = INDIRECT.pack(3, 1, 12, 0, 0)
        self.assertEqual(INDIRECT.unpack(relocate(cmd, image, 1, 8, 1, device_epoch=1))[2], 4)
        for data in (image.data[:-1], image.data + b"\0", image.data[:6] + b"x" + image.data[7:],
                     b"\xff\xff" + image.data[2:], bytearray(image.data)):
            with self.assertRaises(ValueError):
                checked(image._replace(data=data))
        other = checked(image._replace(levels=((4, 3), (4, 3))))
        self.assertEqual(classes([(image, True), (other, True)], bucket=lambda i: 0), (0, 1))
        with self.assertRaises(ValueError):
            quote([(image, True)] * geo.SLOTS)
        with self.assertRaises(ValueError):
            relocate(INDIRECT.pack(3, 1, 3, 0, 0), image, 1, 0, 1, device_epoch=1)

    def test_pressure_and_private_dropback(self):
        self.assertGreaterEqual(DIRECTORY, 3 * geo.SLOTS * 64)
        self.assertEqual(peak_delta(unique=78), -geo.NARROW + DIRECTORY)
        for unique in (79, 80):
            self.assertEqual(peak_delta(unique=unique), 0)
            for retired in (1, 80, 160):
                self.assertEqual(peak_delta(unique=unique, retired=retired),
                                 retired * geo.NARROW + REFERENCE + DIRECTORY)
        for old, expected in enumerate((1382574362, 1444931866, 1507289370)):
            before = geo.peak(old_targets=old, old_lists=old, extra_pins=old)
            self.assertEqual(before + peak_delta(), expected)
        heavy = geo.peak(old_targets=2, old_lists=80, extra_pins=2)
        self.assertEqual(geo.campaign.GUARD - (heavy + peak_delta()), 3643110)
        self.assertLess(heavy + peak_delta(retired=5), geo.campaign.GUARD)
        self.assertGreater(heavy + peak_delta(retired=6), geo.campaign.GUARD)
        # Migrating from an unsplit live narrow bank initially costs extra.
        self.assertEqual(peak_delta(retired=80), 2 * geo.NARROW + DIRECTORY)
        for invalid in (dict(unique=0), dict(unique=True), dict(unique=81),
                        dict(retired=-1), dict(retired=1.5), dict(retired=161)):
            with self.assertRaises(ValueError):
                peak_delta(**invalid)


if __name__ == "__main__":
    unittest.main()
