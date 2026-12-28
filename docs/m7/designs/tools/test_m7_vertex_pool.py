"""ML legacy mesh trial, independent of index width and topology ownership.

VertexStreams (sapphire_assets/src/mesh/{mod,encoding}.rs) and the three
per-vertex bindings of sapphire_render/{src/pipelines.rs,shaders/frame.wgsl}.
Only immutable, quantized static meshes in the 80-slot fixture are eligible.
No skin, morph, foliage, streaming writes or changes to slot 0 or indices.
The signed source bytes, draw records and Python test data are external to
the serial verifier. This is an allocation and byte comparison, not GPU time.
"""
from itertools import islice
from math import isfinite
from mmap import mmap
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_thermal_fixed as fixed
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_thermal_fixed as fixed


SLOTS, VERTICES, PAGE = 80, 32_768, 16_384
IMAGE = VERTICES * 8
REFERENCE = IMAGE
DIRECTORY = 3 * PAGE  # three generations x 80 slots x three 64 B references
PRIVATE = (SLOTS,)*3
POSITION, SHADING, SURFACE = Struct("<4H"), Struct("<4h"), Struct("<2H4B")
DRAW = Struct("<II3f3f4f")
BASES = Struct("<III")  # three byte offsets in the already charged directory
G2_BYTES = (2*SLOTS+1)*IMAGE
STORAGE_LIMIT = 128*1024*1024
FORMATS = ("0:Unorm16x4@0", "1:Snorm16x2@0,2:Snorm16x2@4",
           "3:Unorm16x2@0,4:Unorm8x4@4")


def delta(*, unique=(80, 80, 1), retired=0):
    """Signed bytes relative to 240 private independently backed streams.

    Count physical images after exact grouping, including every unshareable
    private stream. Keep all distinct old allocations until their final release.
    Choose private up front when the groups cannot pay for the verifier. A
    switch back from active pooling retains its verifier and directory too.
    """
    if (type(unique) is not tuple or len(unique) != 3
            or any(type(n) is not int or not 1 <= n <= SLOTS for n in unique)
            or type(retired) is not int or not 0 <= retired <= 2*3*SLOTS):
        raise ValueError("invalid physical stream counts")
    fixed = REFERENCE + DIRECTORY
    current = fixed - (3*SLOTS - sum(unique))*IMAGE
    if current >= 0:
        current = fixed if retired else 0
    return current + retired*IMAGE


class Image(NamedTuple):
    role: int
    layout: str
    device_epoch: int
    revision: int  # immutable layout and decode contract
    data: bytes


class Draw(NamedTuple):
    streams: tuple
    record: bytes
    generation: int
    relocatable: tuple = (True, True, True)


class Plan(NamedTuple):
    rows: tuple
    owners: tuple
    unique: tuple
    # Allocation receipts stay separate from the draw-side owner references.
    # Three 80-bit role masks per generation fit in the funded directory tail.
    backed: tuple


def valid_id(n):
    return type(n) is int and 0 < n < 2**64


def checked(row):
    if (type(row) is not Draw or type(row.streams) is not tuple or len(row.streams) != 3
            or type(row.relocatable) is not tuple or len(row.relocatable) != 3
            or any(type(b) is not bool for b in row.relocatable)
            or not valid_id(row.generation)
            or type(row.record) is not bytes or len(row.record) != DRAW.size):
        raise ValueError("invalid static draw")
    decoded = DRAW.unpack(row.record)
    if not all(map(isfinite, decoded[2:])) or min(*decoded[5:8], *decoded[10:12]) < 0:
        raise ValueError("invalid dequantization")
    for role, image in enumerate(row.streams, 1):
        if (type(image) is not Image or type(image.role) is not int or image.role != role
                or type(image.layout) is not str or image.layout != FORMATS[role-1]
                or not valid_id(image.device_epoch) or not valid_id(image.revision)
                or image.device_epoch != row.streams[0].device_epoch
                or type(image.data) is not bytes or len(image.data) != IMAGE):
            raise ValueError("unsupported vertex stream")
    p, _, surface = row.streams
    if any(p.data[6::8]) or any(p.data[7::8]) or max(surface.data[7::8]) > 7:
        raise ValueError("nonzero reserved position or flags")


def plan(rows, *, bucket=hash):
    """Offline grouping by full signed identity, in stable original order.

    The shipping verifier processes each proposed class serially against
    one CPU representative. Physical bindings start at vertex zero. Relocate
    only when all readers support independently bound whole streams.
    """
    rows = tuple(islice(rows, SLOTS+1))
    if len(rows) != SLOTS:
        raise ValueError("incomplete or oversized roster")
    classes, owners = {}, []
    for slot, row in enumerate(rows):
        checked(row)
        refs = []
        for image, eligible in zip(row.streams, row.relocatable):
            owner = slot
            if eligible:
                group = classes.setdefault(bucket(image), [])
                # Even a forced hash collision must compare the role, layout,
                # generation of the decode contract, device and all 262144 B.
                for other, index in group:
                    if other == image:
                        owner = index
                        break
                else:
                    group.append((image, slot))
            refs.append(owner)
        owners.append(tuple(refs))
    counts = tuple(len(set(column)) for column in zip(*owners))
    if not delta(unique=counts):
        owners, counts = [(i, i, i) for i in range(SLOTS)], PRIVATE
    backed = tuple(sum(1 << slot for slot, refs in enumerate(owners) if refs[i] == slot)
                   for i in range(3))
    return Plan(rows, tuple(owners), counts, backed)


def bind(pool, slot, original, *, epoch, generation, base=0, first_instance=0):
    """Reject stale or incompatible bindings before encoding any draw."""
    if (not valid_id(epoch) or not valid_id(generation)
            or type(slot) is not int or not 0 <= slot < SLOTS
            or pool.rows[slot] is not original or generation != original.generation
            or epoch != original.streams[0].device_epoch):
        raise ValueError("stale draw")
    if type(base) is not int or base != 0 or type(first_instance) is not int or first_instance != 0:
        raise ValueError("requires zero base and first instance")
    refs = pool.owners[slot]
    if (type(refs) is not tuple or len(refs) != 3
            or type(pool.backed) is not tuple or len(pool.backed) != 3
            or any(type(o) is not int or not 0 <= o <= slot or
                   type(pool.backed[i]) is not int or not 0 <= pool.backed[i] < 1 << SLOTS or
                   not pool.backed[i] & (1 << o) or
                   type(pool.owners[o]) is not tuple or len(pool.owners[o]) != 3 or
                   type(pool.owners[o][i]) is not int or pool.owners[o][i] != o or
                   (o != slot and not (original.relocatable[i] and pool.rows[o].relocatable[i]))
                   for i, o in enumerate(refs))):
        raise ValueError("invalid physical owner")
    # Static previous-position binding (slot 4) repeats slot 1. Any reader
    # needing separate deforming history is outside this placement.
    streams = tuple(pool.rows[owner].streams[i] for i, owner in enumerate(refs))
    if streams != original.streams:
        raise ValueError("changed physical stream")
    return original._replace(streams=streams)


def fetch(row, i):
    """Check shader inputs and affine bounds. Preserve both packed oct pairs."""
    if type(i) is not int or not 0 <= i < VERTICES:
        raise ValueError("vertex outside binding")
    position, shading, surface = row.streams
    p = POSITION.unpack_from(position.data, 8*i)
    oct_pairs = SHADING.unpack_from(shading.data, 8*i)
    s = SURFACE.unpack_from(surface.data, 8*i)
    d = DRAW.unpack(row.record)
    xyz = tuple(d[2+k] + d[5+k]*(p[k]/65535) for k in range(3))
    uv = tuple(d[8+k] + d[10+k]*(s[k]/65535) for k in range(2))
    return d[:2], xyz, oct_pairs, uv, s[2:5], round(s[5]/255*255)


def surface_slab(pool, *, epoch, generation):
    """One immutable G2 binding, with a separately bound index buffer.

    Allocate this placement from the outset. An existing monolith contributes
    its whole size until retired. Each address is relative to this binding.
    """
    if pool.unique != (SLOTS, SLOTS, 1) or len(pool.rows) != SLOTS:
        raise ValueError("requires a single surface class")
    planes = []
    addresses = [[] for _ in pool.rows]
    for role in range(3):
        for slot, original in enumerate(pool.rows):
            if role == 0:
                bind(pool, slot, original, epoch=epoch, generation=generation)
                if any(image.revision != 7 for image in original.streams):
                    raise ValueError("unverified G2 decoder revision")
                if pool.owners[slot] != (slot, slot, 0) or not all(original.relocatable):
                    raise ValueError("different slab placement")
            if role < 2 or slot == 0:
                planes.append(original.streams[role].data)
            addresses[slot].append((len(planes)-1)*IMAGE)
    return b"".join(planes), tuple(BASES.pack(*offsets) for offsets in addresses)


def surface_offsets(slot, record):
    """The raw decoder checks bounds. Check ordinal and role ownership too."""
    if (type(slot) is not int or not 0 <= slot < SLOTS
            or type(record) is not bytes or len(record) != BASES.size):
        raise ValueError("invalid directory reference")
    offsets = BASES.unpack(record)
    if offsets != (slot*IMAGE, (slot+SLOTS)*IMAGE, 2*SLOTS*IMAGE):
        raise ValueError("wrong slot or role")
    return offsets


def grid():
    """Same 256 x 128 prefix order at 32, 128 and 256 columns."""
    positions, surface = bytearray(), bytearray()
    for step in (8, 2, 1):
        for y in range(128):
            for x in range(0, 256, step):
                if (step == 2 and not x % 8) or (step == 1 and not x % 2):
                    continue
                u, v = x*257, round(y*65535/127)
                positions.extend(POSITION.pack(u, v, 0, 0))
                surface.extend(SURFACE.pack(u, v, 255-x, 128+y, 127, 3))
    for slot in range(SLOTS):
        # Each draw retains its own position bounds, UV transform, shading
        # and two draw IDs. Equal surface bytes occupy distinct source spans.
        positions[4::8] = bytes([slot])*VERTICES
        shading = SHADING.pack(37*slot, -219, 1, 2)*VERTICES
        images = tuple(Image(i, FORMATS[i-1], 1, 7, data)
                       for i, data in enumerate((bytes(positions), shading, bytes(surface)), 1))
        record = DRAW.pack(slot, 101+slot, slot, 2, 3, 10, 20, 30, slot, 1, 2, 3+slot)
        yield Draw(images, record, 11)


def retired_images(allocations, receipts):
    """Price complete old allocations until every physical owner acknowledges.

    Each key is (device epoch, allocation serial). An allocation holds one
    stream or a whole unsplit bank. Each requires distinct reader and fence
    tokens. Stale or repeated receipts grant no additional release.
    """
    live = {}
    for key, count, pins in allocations:
        if (type(key) is not tuple or len(key) != 2 or not all(map(valid_id, key))
                or key in live or type(count) is not int or not 1 <= count <= 3*SLOTS
                or type(pins) is not tuple or any(type(p) is not str or not p for p in pins)
                or len(set(pins)) != len(pins) or not {"reader", "fence"} <= set(pins)):
            raise ValueError("unverified physical owner")
        live[key] = count, set(pins)
    for key, pin in receipts:
        if (type(key) is not tuple or len(key) != 2 or not all(map(valid_id, key))
                or type(pin) is not str):
            raise ValueError("malformed receipt")
        if key in live:
            live[key][1].discard(pin)
    return sum(n for n, pins in live.values() if pins)


class VertexPool(unittest.TestCase):
    def test_surface_pool_matches_fixed_actor_pull_at_every_ordinal(self):
        programs = fixed.programs(compact=True)
        pool = plan(grid())
        slab, records = surface_slab(pool, epoch=1, generation=11)
        self.assertEqual(len(records), SLOTS)
        self.assertEqual(len(slab), G2_BYTES)
        self.assertEqual(G2_BYTES, 42_205_184)
        self.assertLessEqual(len(slab), STORAGE_LIMIT)
        self.assertEqual(len(slab)+REFERENCE+DIRECTORY-3*SLOTS*IMAGE, delta())
        # A retiring copy of this slab stays fully charged, even if its
        # last outstanding reader only touches the final surface.
        self.assertEqual(delta(retired=161)-delta(), len(slab))
        # 80 delayed images is only the separate surface bank. Transitioning
        # from an intact old 60 MiB slab also keeps positions and shading.
        self.assertEqual(delta(retired=240)-delta(retired=80), 41_943_040)
        self.assertEqual(delta(retired=240), len(slab)+REFERENCE+DIRECTORY)
        seen = set()
        for slot, row in enumerate(pool.rows):
            offsets = surface_offsets(slot, records[slot])
            seen.update(offsets)
            # Full byte comparison covers every vertex accessed by every
            # draw, independent of LOD winding, repeats or index width.
            for begin, image in zip(offsets, row.streams):
                self.assertEqual(slab[begin:begin+IMAGE], image.data)
            for lod, prefix in enumerate((32768, 16384, 4096)):
                for width in (2, 4):
                    _, _, limit = fixed.route_list(programs, slot, lod, width)
                    self.assertEqual(limit, prefix)
                for v in (0, prefix//2, prefix-1):
                    words = fixed.legacy_vertex(slab, v, prefix, offsets=offsets)
                    for pair, image in zip(words, row.streams):
                        data = b"".join(w.to_bytes(4, "little") for w in pair)
                        self.assertEqual(data, image.data[8*v:8*v+8])
                with self.assertRaises(ValueError):
                    fixed.legacy_vertex(slab, prefix, prefix, offsets=offsets)
        self.assertEqual(seen, set(range(0, G2_BYTES, IMAGE)))
        with self.assertRaisesRegex(ValueError, "wrong slot"):
            surface_offsets(1, records[0])
        with self.assertRaisesRegex(ValueError, "wrong slot"):
            surface_offsets(0, BASES.pack(SLOTS*IMAGE, 0, 2*SLOTS*IMAGE))
        with self.assertRaisesRegex(ValueError, "stale draw"):
            surface_slab(pool, epoch=2, generation=11)
        last = pool.rows[-1]
        changed = last._replace(streams=(last.streams[0]._replace(revision=8),)+last.streams[1:])
        with self.assertRaisesRegex(ValueError, "decoder revision"):
            surface_slab(plan(pool.rows[:-1]+(changed,)), epoch=1, generation=11)

    def test_raw_binding_limit_and_disjoint_complete_planes(self):
        # Sparse test mapping. Touch only the boundary words.
        with mmap(-1, STORAGE_LIMIT+4) as mapping, memoryview(mapping).cast("I") as all_words:
            with all_words[:-1] as exact:
                last = STORAGE_LIMIT-IMAGE
                offsets = (0, IMAGE, last)
                mapping[STORAGE_LIMIT-4:STORAGE_LIMIT] = b"\x01\x02\x03\x04"
                words = fixed.legacy_vertex(exact, VERTICES-1, VERTICES, offsets=offsets)
                self.assertEqual(words[2][1], 0x04030201)
                for bad in ((0, IMAGE, last+4), (0, IMAGE-4, last), (0, IMAGE, IMAGE),
                            (-4, IMAGE, last), (0, IMAGE, last-2), (False, IMAGE, last)):
                    with self.assertRaises(ValueError):
                        fixed.legacy_vertex(exact, 0, VERTICES, offsets=bad)
            with self.assertRaises(ValueError):
                fixed.legacy_vertex(all_words, 0, VERTICES, offsets=offsets)

    def test_all_eighty_independent_draw_records(self):
        pool = plan(grid())
        self.assertEqual(pool.unique, (80, 80, 1))
        for i, src in enumerate(pool.rows):
            self.assertEqual(pool.owners[i], (i, i, 0))
            dst = bind(pool, i, src, epoch=1, generation=11)
            self.assertIs(dst.record, src.record)
            self.assertIs(dst.streams[2], pool.rows[0].streams[2])
            if i:
                self.assertIsNot(src.streams[2].data, dst.streams[2].data)
            # Every corner, including the 4096 and 16384 LOD prefixes.
            for a, b in zip(dst.streams, src.streams):
                self.assertEqual(a.data, b.data)
            for corner in (0, 4095, 4096, 16383, 16384, 32767):
                self.assertEqual(fetch(dst, corner), fetch(src, corner))
            ids, xyz, octs, uv, color, flags = fetch(dst, 32767)
            self.assertEqual(ids, (i, 101+i))
            self.assertEqual((xyz[0], octs[0], uv), (i+10, 37*i, (i+2, i+4)))
            self.assertEqual((color, flags), ((0, 255, 127), 3))

    def test_whole_images_and_role_collisions(self):
        row = next(grid())
        rows = [row]
        for role, length in enumerate((6, 8, 8)):
            for byte in range(length):
                images = list(row.streams)
                data = bytearray(images[role].data)
                data[-8+byte] ^= 1  # includes both UV words, RGB and flags
                images[role] = images[role]._replace(data=bytes(data))
                rows.append(row._replace(streams=tuple(images)))
        pool = plan(rows + [row]*(SLOTS-len(rows)), bucket=lambda _: 0)
        self.assertEqual(pool.unique, (7, 9, 9))
        zero = tuple(image._replace(data=bytes(IMAGE)) for image in row.streams)
        common = row._replace(streams=zero)
        pool = plan([common]*SLOTS, bucket=lambda _: 0)
        self.assertEqual(pool.unique, (1, 1, 1))
        self.assertEqual(len(set(pool.rows[0].streams)), 3)
        # Put identical bytes into each role at different first occurrences.
        # Cross-role equality must never select an earlier owner's other slot.
        rows = [row._replace(streams=zero[:i]+row.streams[i:]) for i in range(1, 4)]
        pool = plan(rows + [common]*(SLOTS-3), bucket=lambda _: 0)
        self.assertEqual(pool.owners[-1], (0, 1, 2))

    def test_shared_positions_and_shading_keep_private_draw_bounds(self):
        first, second = islice(grid(), 2)
        second = second._replace(streams=first.streams)
        pool = plan([first]+[second]*(SLOTS-1))
        self.assertEqual(pool.unique, (1, 1, 1))
        draw = bind(pool, 1, second, epoch=1, generation=11)
        self.assertEqual(draw.record, second.record)
        self.assertEqual(len(draw.record), 48)
        for corner in (0, 32767):
            self.assertEqual(fetch(draw, corner), fetch(second, corner))
            self.assertNotEqual(fetch(draw, corner)[1], fetch(first, corner)[1])
            self.assertNotEqual(fetch(draw, corner)[3], fetch(first, corner)[3])
        for bad in (-1, True, 2):
            owners = pool.owners[:1] + ((0, 0, bad),) + pool.owners[2:]
            with self.assertRaises(ValueError):
                bind(pool._replace(owners=owners), 1, second, epoch=1, generation=11)

    def test_format_layout_epoch_and_stale_generations(self):
        row = next(grid())
        p, n, s = row.streams
        incompatible = row._replace(streams=(p, n, s._replace(revision=8)))
        new_device = row._replace(streams=tuple(x._replace(device_epoch=2) for x in row.streams))
        private = row._replace(relocatable=(False, True, False))
        pool = plan([row, incompatible, new_device, private]+[row]*(SLOTS-4))
        self.assertEqual(pool.unique, (3, 2, 4))
        for change in (dict(layout="Float32x3"), dict(role=2), dict(device_epoch=True),
                       dict(data=p.data[:-1]), dict(data=bytearray(p.data)),
                       dict(data=p.data[:-1]+b"\x01")):
            with self.assertRaises(ValueError):
                checked(row._replace(streams=(p._replace(**change), n, s)))
        with self.assertRaises(ValueError):
            checked(row._replace(streams=(p, n, s._replace(data=s.data[:-1]+b"\x80"))))
        for args in (dict(epoch=2), dict(epoch=True), dict(generation=10),
                     dict(base=1), dict(base=False), dict(first_instance=1)):
            with self.assertRaises(ValueError):
                bind(pool, 0, row, **{"epoch": 1, "generation": 11, **args})
        with self.assertRaises(ValueError):
            bind(pool, 0, row._replace(), epoch=1, generation=11)

    def test_unbacked_draw_alias_with_identical_bytes(self):
        original = next(grid())
        pool = plan([original]*SLOTS)
        self.assertEqual(pool.backed, (1, 1, 1))
        self.assertLessEqual(3 * (SLOTS*3*64 + 3*16), DIRECTORY)
        # Slot one has equal bytes but owns no backing. Reject both a chain
        # and a forged self-reference even when directory bytes look plausible.
        for role in range(3):
            for owner in (1, 2):
                refs = tuple(owner if i == role else 0 for i in range(3))
                changed = pool._replace(owners=pool.owners[:2] + (refs,) + pool.owners[3:])
                with self.assertRaisesRegex(ValueError, "physical owner"):
                    bind(changed, 2, original, epoch=1, generation=11)
        retired = pool._replace(backed=(1, 1, 0))
        with self.assertRaisesRegex(ValueError, "physical owner"):
            bind(retired, 2, original, epoch=1, generation=11)

    def test_real_release_before_credit_and_private_switch(self):
        key, pins = (1, 17), ("reader", "fence", "shadow")
        # 80 surface spans in a retained unsplit bank are still 80 images.
        old = ((key, SLOTS, pins),)
        receipts = [(key, "reader"), (key, "reader"), ((2, 17), "shadow"), (key, "fence")]
        self.assertEqual(retired_images(old, receipts), 80)
        self.assertEqual(delta(retired=80), 2*IMAGE + DIRECTORY)
        self.assertEqual(delta(unique=PRIVATE, retired=80), 81*IMAGE + DIRECTORY)
        self.assertEqual(retired_images(old, receipts + [(key, "shadow")]), 0)
        self.assertEqual(delta(unique=PRIVATE), 0)
        for bad in (old*2, ((key, 1, pins+pins),), ((key, True, pins),)):
            with self.assertRaises(ValueError):
                retired_images(bad, ())
        with self.assertRaises(ValueError):
            retired_images(old, [((True, 17), "reader")])

    def test_signed_delta_and_fallback(self):
        self.assertEqual(3*SLOTS*3*64, 46_080)
        self.assertEqual(DIRECTORY, 49_152)
        self.assertEqual((IMAGE, REFERENCE), (262_144, 262_144))
        self.assertEqual(delta(), -20_398_080)
        self.assertEqual(delta(unique=(1, 1, 1)), -61_816_832)
        self.assertEqual(delta(unique=(80, 80, 78)), -IMAGE+DIRECTORY)
        self.assertEqual(delta(unique=(80, 80, 79)), 0)
        self.assertEqual(delta(unique=PRIVATE, retired=480), 481*IMAGE+DIRECTORY)
        for bad in ([80, 80, 1], (1, 1), (True, 1, 1), (0, 1, 1), (80, 81, 1)):
            with self.assertRaises(ValueError):
                delta(unique=bad)
        for old in (-1, 481, 1.5, True):
            with self.assertRaises(ValueError):
                delta(retired=old)


if __name__ == "__main__":
    unittest.main()
