"""Desktop D26 placement oracle. Python objects model independent test images."""
from pathlib import Path
from random import Random
from struct import Struct
from types import MappingProxyType
import unittest


KEY = Struct("<Hhii")
DTO = Struct("<12s6HH3s8s8s18sB")
EMPTY, MID, SAT = 0xFFFF, 0x3FFFE, 0x3FFFF
# The retired packed-header trial. The slab of COLD layers is also the canonical one.
HOT, COLD, EXTRA = 3008, 3584, 1600
# Canonical Desktop. The optional bank has its own Pool 5 pages.
RESIDENT, BANK, BRICKS = 2768, 2025, 2048
PROFILES = {"DA": 8192, "UC": 16384}


def check(ok):
    if not ok:
        raise ValueError("invalid resident image")


def check_extent(data, size):
    # The resident map is byte-addressed. len(view) can count wider elements.
    check(type(data) in (bytes, bytearray, memoryview))
    view = memoryview(data)
    check(view.ndim == 1 and view.itemsize == 1 and view.c_contiguous and view.nbytes == size)


def pack(values, width):
    check(all(0 <= v < 1 << width for v in values))
    word = sum(v << (i * width) for i, v in enumerate(values))
    return word.to_bytes((len(values) * width + 7) // 8, "little")


def unpack(raw, width, length=8):
    word = int.from_bytes(raw, "little")
    check(word >> (width * length) == 0)
    return tuple((word >> (i * width)) & ((1 << width) - 1) for i in range(length))


def pair(vertices, quads):
    check(type(vertices) is int and type(quads) is int
          and 0 <= vertices <= 64 and 0 <= quads <= 192)
    return vertices * 193 + quads


class Desktop:
    def __init__(self, profile, layout="dense", peers=(), *, origins=None):
        check(profile in PROFILES and layout in ("dense", "ordinary", "bank"))
        check(all(peer == (profile, layout) for peer in peers))
        self.n = PROFILES[profile]
        self.bits = (self.n - 1).bit_length()
        self.dense = layout == "dense"
        self.header = 12 + self.link_bytes + 3 + 14 + self.bits + 2 if self.dense else 64
        # Resident layers, then the 0x8000 slab, then the 0x8E00 bank.
        self.banks = ((RESIDENT, COLD, BANK) if layout == "bank"
                      else (HOT, COLD, EXTRA if self.dense else 0))
        self.bank_first = layout == "bank"
        self.limit = min(4 * BRICKS, sum(self.banks))
        pins = {realm: tuple(xyz) for realm, xyz in (origins or {}).items()}
        for realm, xyz in pins.items():
            check(type(realm) is int and 0 <= realm < EMPTY and len(xyz) == 3)
            check(all(type(a) is int and -(1 << 31) <= a < (1 << 31) for a in xyz))
        self.origins = MappingProxyType(pins)

    def check_layers(self, keys):
        check(len(keys) <= self.limit and len({k[:-1] for k in keys}) <= BRICKS)
        for realm, x, y, z, layer in keys:
            check(all(type(a) is int for a in (realm, x, y, z, layer)))
            check(realm in self.origins and 0 <= layer < 4)
            for a, origin in zip((x, y, z), self.origins[realm]):
                check(-(1 << 31) <= a < (1 << 31) and -32768 <= a - origin <= 32767)

    @property
    def link_bytes(self):
        return (self.bits * 6 + 7) // 8

    def directory(self, keys):
        for slot, key in keys.items():
            check(type(slot) is int and 0 <= slot < self.n
                  and type(key) is tuple and len(key) == 4 and all(type(x) is int for x in key)
                  and 0 <= key[0] < EMPTY and -32768 <= key[1] <= 32767
                  and all(-(1 << 31) <= x < (1 << 31) for x in key[2:]))
        check(len(set(keys.values())) == len(keys))
        return {key: slot for slot, key in keys.items()}, frozenset(keys)

    def encode(self, slot, directory, dto):
        check(self.dense and type(slot) is int and 0 <= slot < self.n)
        check_extent(dto, DTO.size)
        dto = bytes(dto)
        by_key, live = directory
        raw, *links, free, masks, vertices, quads, refs, pad = DTO.unpack(dto)
        if slot not in live:
            check(free == EMPTY or (0 <= free < self.n and free != slot
                                    and free not in live))
            check(dto == bytes(24) + dto[24:26] + bytes(38))
            return dto[24:26] + bytes(self.header - 2)
        key = KEY.unpack(raw)
        check(by_key.get(key) == slot and free == EMPTY and pad == 0)
        for i, axis in enumerate((2, 2, 1, 1, 3, 3)):
            face = list(key)
            face[axis] += 1 if i % 2 else -1
            check(links[i] == by_key.get(tuple(face), EMPTY))
        counts = [pair(v, q) for v, q in zip(vertices, quads)]
        ids = unpack(refs, 18)
        check(all(r < 3 * self.n or r in (MID, SAT) for r in ids))
        backed = [r for r in ids if r < 3 * self.n]
        check(len(set(backed)) == len(backed))
        end = (1 << (self.bits + 2)) - 1
        return (raw + pack([slot if i == EMPTY else i for i in links], self.bits)
                + masks + pack(counts, 14)
                + pack([end - (SAT - r) if r >= MID else r for r in ids], self.bits + 2))

    def decode(self, slot, directory, row):
        check_extent(row, self.header)
        row = bytes(row)
        if slot not in directory[1]:
            dto = bytes(24) + row[:2] + bytes(38)
        else:
            i = 12 + self.link_bytes
            links = unpack(row[12:i], self.bits, 6)
            vertices, quads = zip(*(divmod(v, 193) for v in unpack(row[i+3:i+17], 14)))
            ids = unpack(row[i+17:], self.bits + 2)
            end = (1 << (self.bits + 2)) - 1
            refs = pack([SAT - (end - r) if r >= end - 1 else r for r in ids], 18)
            dto = DTO.pack(row[:12], *(EMPTY if s == slot else s for s in links), EMPTY,
                           row[i:i+3], bytes(vertices), bytes(quads), refs, 0)
        check(self.encode(slot, directory, dto) == row)
        return dto

    def validate_image(self, keys, rows, head, mag_bitmap):
        """Publication gate for the complete private image after row conversion."""
        check(self.dense and len(rows) == self.n and type(head) is int)
        check_extent(mag_bitmap, 3 * self.n // 8)
        directory = self.directory(keys)
        seen = bytearray(3 * self.n // 8)
        for slot in keys:
            dto = self.decode(slot, directory, rows[slot])
            for ref in unpack(DTO.unpack(dto)[-2], 18):
                if ref in (MID, SAT):
                    continue
                bit = 1 << (ref % 8)
                check(not seen[ref // 8] & bit)
                seen[ref // 8] |= bit
        check(seen == mag_bitmap)
        # A single-successor chain ending exactly here visits each vacancy once.
        for _ in range(self.n - len(keys)):
            check(0 <= head < self.n and head not in keys)
            dto = self.decode(head, directory, rows[head])
            head = int.from_bytes(dto[24:26], "little")
        check(head == EMPTY)

    def address(self, ref):
        check(type(ref) is int)
        if ref == EMPTY:
            return None
        hot, cold, extra = self.banks
        if 0 <= ref < hot:
            return 0, ref
        check(0x8000 <= ref < 0x8000 + cold + extra)
        index = ref - 0x8000
        return (1, index) if index < cold else (2, index - cold)

    def ref(self, rank):
        """Reference for the rank-th restored layer."""
        hot, cold, extra = self.banks
        check(0 <= rank < self.limit)
        if rank < hot:
            return rank
        rank -= hot
        if self.bank_first:
            # Its pages are already committed, so fill the bank before the slab.
            rank = cold + rank if rank < extra else rank - extra
        return 0x8000 + rank


# One 1 KiB u32 table. Each source byte occupies a 24-bit Morton group.
SPREAD = tuple(sum(((byte >> i) & 1) << (3 * i) for i in range(8)) for byte in range(256))


def spread_axis(coordinate):
    value = coordinate + (1 << 31)
    return (SPREAD[value & 255] | SPREAD[(value >> 8) & 255] << 24
            | SPREAD[(value >> 16) & 255] << 48 | SPREAD[value >> 24] << 72)


def spatial_order(key):
    realm, x, y, z, layer = key
    return realm, spread_axis(x) | spread_axis(y) << 1 | spread_axis(z) << 2, layer


def layer_order(item):
    key, payload = item
    check_extent(payload, 48)
    return spatial_order(key)


def restore(layout, rows):
    # Hold each checked payload before asking the stream for the next row.
    # The caller can reuse a decode buffer or change the entire second pass.
    frozen = {}
    for key, data in rows:
        check(len(frozen) < layout.limit and type(key) is tuple and len(key) == 5
              and key not in frozen)
        if type(data) is not bytes:
            check_extent(data, 48)
            data = bytes(data)
        check(len(data) == 48)
        frozen[key] = data
    layout.check_layers(frozen)
    refs = {}
    banks = [bytearray(n * 48) for n in layout.banks]
    masks = [bytearray((n + 7) // 8) for n in layout.banks]
    for rank, key in enumerate(sorted(frozen, key=spatial_order)):
        ref = layout.ref(rank)
        b, i = layout.address(ref)
        check(i < len(banks[b]) // 48)
        masks[b][i // 8] |= 1 << (i % 8)
        banks[b][48*i:48*i+48] = frozen[key]
        refs[key] = ref
    return refs, banks, masks


def snapshot(layout, refs, banks, masks):
    check(type(refs) is dict)
    layout.check_layers(refs)
    sizes = layout.banks
    banks = tuple(banks)
    masks = list(masks)
    check(len(banks) == len(masks) == len(sizes))
    for bank, mask, n in zip(banks, masks, sizes):
        check_extent(bank, n * 48)
        check_extent(mask, (n + 7) // 8)
    seen = [bytearray(len(mask)) for mask in masks]
    rows = []
    for key, ref in refs.items():
        check(ref != EMPTY)
        b, i = layout.address(ref)
        bit = 1 << (i % 8)
        check(not seen[b][i // 8] & bit)
        seen[b][i // 8] |= bit
        rows.append((key, bytes(banks[b][48*i:48*i+48])))
    check(seen == masks)
    return sorted(rows, key=layer_order)


class DenseStorm(unittest.TestCase):
    def test_single_read_and_reused_layer_storage(self):
        layout = Desktop("DA", origins={1: (0, 0, 0)})
        key = (1, 0, 0, 0, 0)

        class Rebinding:
            calls = 0

            def __iter__(self):
                self.calls += 1
                yield (key if self.calls == 1 else (EMPTY, 0, 0, 0, 4)), bytes(48)

            def __len__(self):
                return 1

        rows = Rebinding()
        self.assertEqual(snapshot(layout, *restore(layout, rows)), [(key, bytes(48))])
        self.assertEqual(rows.calls, 1)

        def decoded():
            blob = bytearray(48)
            for layer in reversed(range(4)):
                blob[0] = layer
                yield (*key[:-1], layer), memoryview(blob)

        self.assertEqual(snapshot(layout, *restore(layout, decoded())),
                         [((*key[:-1], i), bytes([i]) + bytes(47)) for i in range(4)])

    def test_byte_spreading_matches_signed_bit_interleaving(self):
        lo, hi = -(1 << 31), (1 << 31) - 1
        for shift in range(0, 32, 8):
            for byte in range(256):
                value = byte << shift
                reference = sum(((value >> i) & 1) << (3 * i) for i in range(32))
                self.assertEqual(spread_axis(lo + value), reference)
        rng = Random(131)
        points = [(lo, -1, hi), (hi, lo, 0), (0, hi, lo)]
        points.extend(tuple(rng.randint(lo, hi) for _ in range(3)) for _ in range(512))
        for xyz in points:
            code = sum((((a - lo) >> i) & 1) << (3 * i + axis)
                       for axis, a in enumerate(xyz) for i in range(32))
            self.assertEqual(spatial_order((9, *xyz, 3)), (9, code, 3))

    def test_combined_envelopes(self):
        path = Path(__file__).resolve().parents[1] / "subsystems" / "03-living-world"
        text = next(path.glob("m7-d26-*.md")).read_text(encoding="utf-8")
        for p, start, left in (("DA", 2146304, 4096), ("UC", 4325376, 53248)):
            trial = Desktop(p)
            n = trial.n
            envelope = (136 if p == "DA" else 272) * 16384
            pools = [64*n, trial.header*n, 24*3*n, 256*(n//4), 8*n]
            self.assertTrue(all(size % 64 == 0 for size in pools))
            self.assertEqual(sum(pools), start)
            self.assertEqual(sum(pools) + (64 - trial.header)*n, envelope)
            lease = EXTRA*48 + EXTRA//8 + 824
            self.assertEqual((lease, envelope - start - lease), (77824, left))
            self.assertIn(f"{start:,}", text)
        slab = COLD*48 + (4096+1024)*16 + 43136 + (COLD+4096+1024)//8 + 2048
        self.assertEqual(325632 - slab, 19*1312 + 480)
        self.assertEqual(slab + 25408, 325632)
        self.assertEqual((HOT + COLD + EXTRA, DTO.size), (2048*4, 64))
        self.assertEqual((lease*100//108)//48 + 1, 1502)
        for args in (("MC",), ("DA", "unknown"), ("DA", "dense", [("DA", "ordinary")]),
                     ("UC", "dense", [("DA", "dense")])):
            with self.assertRaises(ValueError):
                Desktop(*args)

    def test_all_counts(self):
        self.assertEqual([pair(v, q) for v in range(65) for q in range(193)],
                         list(range(12545)))
        for bad in ((65, 0), (0, 193), (-1, 192), (1, -1), (True, 0), (0, 1.0)):
            with self.assertRaises(ValueError):
                pair(*bad)

    def test_headers_and_corruption(self):
        key = (65534, -32768, 2**31-1, -2**31)
        for p in PROFILES:
            d = Desktop(p)
            s = d.n - 1
            keys = {s: key, 0: (key[0], key[1], key[2]-1, key[3]),
                    5: (key[0], key[1]+1, key[2], key[3]),
                    6: (key[0], key[1], key[2], key[3]+1)}
            directory = d.directory(keys)
            refs = (0, 3*d.n-1, MID, SAT, 1, 2, 3, 4)
            masks = b"\x80\x01\xa5"
            fields = [KEY.pack(*key), 0, EMPTY, EMPTY, 5, EMPTY, 6, EMPTY, masks,
                      bytes(range(57, 65)), bytes(range(185, 193)), pack(refs, 18), 0]
            raw = DTO.pack(*fields)
            row = d.encode(s, directory, raw)
            self.assertEqual(len(row), 54 if p == "DA" else 56)
            links, codes = {
                "DA": ("00e0ffffff02f0ff0d00", "0080ffafffffff1f0010000c000800"),
                "UC": ("00c0ffffff1700ffbf0100", "0000ffbffeffffff0100020003000400"),
            }[p]
            self.assertEqual(row.hex(), "feff0080ffffff7f00000080" + links
                             + "8001a5b22b1d6bd3e2b7ba2edfeb0303c4" + codes)
            self.assertEqual(d.decode(s, directory, row), raw)
            self.assertEqual(unpack(row[12:12+d.link_bytes], d.bits, 6), (0, s, s, 5, s, 6))
            self.assertEqual(unpack(row[-d.bits-2:], d.bits+2)[2:4],
                             ((4*d.n)-2, (4*d.n)-1))
            for i, bad in ((1, s), (1, EMPTY), (2, 0), (3, 5), (4, 6), (6, 1),
                           (7, 0), (9, bytes([65])*8), (10, bytes([193])*8),
                           (11, pack([3*d.n]*8, 18)), (11, pack([0]*8, 18)), (12, 1)):
                with self.assertRaises(ValueError):
                    d.encode(s, directory, DTO.pack(*fields[:i], bad, *fields[i+1:]))
            i = 12 + d.link_bytes
            for bad in (row[:-1], row + b"x", row[:i-1] + b"\xff" + row[i:],
                        row[:i+3] + pack([12545]*8, 14) + row[i+17:],
                        row[:i+17] + pack([3*d.n]*8, d.bits+2), row[:12]+bytes(i-12)+row[i:]):
                with self.assertRaises(ValueError):
                    d.decode(s, directory, bad)
            with self.assertRaises(ValueError):
                d.directory({0: key, 1: key})
            for bad in ({False: key}, {0: (True, 0, 0, 0)}, {0: (1, 32768, 0, 0)},
                        {0: (1, 0, 2**31, 0)}, {0: (1, 0, 0, -2**31-1)}):
                with self.assertRaises(ValueError):
                    d.directory(bad)
            for nxt in (1, EMPTY, 2, s, d.n):
                vacant = bytes(24) + nxt.to_bytes(2, "little") + bytes(38)
                if nxt in (1, EMPTY):
                    free = d.encode(2, directory, vacant)
                    self.assertEqual(d.decode(2, directory, free), vacant)
                    with self.assertRaises(ValueError):
                        d.decode(2, directory, free[:-1] + b"x")
                else:
                    with self.assertRaises(ValueError):
                        d.encode(2, directory, vacant)

    def test_signs_magnitudes_and_lease_survive_last_slot(self):
        for p in PROFILES:
            d = Desktop(p)
            n = d.n
            key = (0, 0, 0, 0)
            directory = d.directory({n-1: key})
            refs = tuple(range(3*n-8, 3*n))
            header = DTO.pack(KEY.pack(*key), *([EMPTY]*7), bytes(3), bytes(8),
                              bytes(8), pack(refs, 18), 0)
            core = bytes(range(64)) + header
            data = bytes(range(192))
            storage = memoryview(bytearray(272*n))
            headers = 64*n
            magnitudes = headers + d.header*n
            materials = magnitudes + 24*3*n
            lease = materials + 256*(n//4) + 8*n
            storage[lease:lease+77824] = b"\xa5"*77824
            storage[headers-64:headers] = core[:64]
            storage[magnitudes-d.header:magnitudes] = d.encode(n-1, directory, core[64:])
            storage[materials-len(data):materials] = data
            restored = d.decode(n-1, directory, bytes(storage[magnitudes-d.header:magnitudes]))
            self.assertEqual(bytes(storage[headers-64:headers]) + restored, core)
            ids = unpack(DTO.unpack(restored)[-2], 18)
            self.assertEqual(b"".join(storage[magnitudes+r*24:magnitudes+(r+1)*24]
                                      for r in ids), data)
            storage[:lease] = bytes(lease)
            self.assertEqual(storage[lease:lease+77824], b"\xa5"*77824)

    def test_whole_image_ownership(self):
        for p in PROFILES:
            d = Desktop(p)
            keys = {0: (1, 0, 0, 0), d.n-1: (2, 0, 0, 0)}
            directory = d.directory(keys)

            def live(slot, ref):
                ids = (ref, MID, SAT, MID, SAT, MID, SAT, MID)
                dto = DTO.pack(KEY.pack(*keys[slot]), *([EMPTY]*7), bytes(3),
                               bytes(8), bytes(8), pack(ids, 18), 0)
                return d.encode(slot, directory, dto)

            def vacant(nxt):
                return nxt.to_bytes(2, "little") + bytes(d.header-2)

            rows = [live(0, 0)] + [vacant(i+1) for i in range(1, d.n-2)]
            rows.extend([vacant(EMPTY), live(d.n-1, 3*d.n-1)])
            bitmap = bytearray(3*d.n//8)
            bitmap[0], bitmap[-1] = 1, 128
            d.validate_image(keys, rows, 1, bitmap)
            for head in (0, 2, EMPTY, True, 1.0):
                with self.assertRaises(ValueError):
                    d.validate_image(keys, rows, head, bitmap)
            with self.assertRaises(ValueError):
                d.validate_image(keys, rows, 1, memoryview(bitmap).cast("I"))
            for bad in (vacant(1), vacant(EMPTY), vacant(0)):
                with self.assertRaises(ValueError):
                    d.validate_image(keys, rows[:2]+[bad]+rows[3:], 1, bitmap)
            with self.assertRaises(ValueError):
                d.validate_image(keys, rows, 1, bytes(len(bitmap)))
            bitmap[-1] = 0
            with self.assertRaises(ValueError):
                d.validate_image(keys, rows[:-1]+[live(d.n-1, 0)], 1, bitmap)

    def test_checked_layer_windows_and_header_limit(self):
        lo, hi = -2**31, 2**31-1
        origins = {1: (lo, 17, -1), 2: (hi, 17, -1)}
        d = Desktop("DA", origins=origins)
        origins[1] = (0, 0, 0)
        keys = [(1, lo, 17-32768, 32766, 0), (2, hi, 17+32767, -32769, 3)]
        rows = [(k, bytes(48)) for k in keys]
        refs, banks, masks = restore(d, rows)
        self.assertEqual(snapshot(d, refs, banks, masks), rows)
        for key in ((1, hi, 17, -1, 3), (2, lo, 17, -1, 3), (2, hi+1, 17, -1, 3),
                    (2, hi, 17-32769, -1, 3), (2, hi, 17, 32767, 3), (3, hi, 17, -1, 3)):
            with self.assertRaises(ValueError):
                restore(d, [rows[0], (key, bytes(48))])
            with self.assertRaises(ValueError):
                snapshot(d, {keys[0]: 0, key: 1}, banks, masks)
        for origin in ((lo-1, 0, 0), (0, hi+1, 0), (0, 0)):
            with self.assertRaises(ValueError):
                Desktop("DA", origins={1: origin})
        valid = [((1, lo+i, 17, -1, 0), bytes(48)) for i in range(2048)]
        refs, banks, masks = restore(d, valid + [((1, lo, 17, -1, 1), bytes(48))])
        extra = (1, lo+2048, 17, -1, 0)
        refs[extra] = refs.pop((1, lo, 17, -1, 1))
        with self.assertRaises(ValueError):
            snapshot(d, refs, banks, masks)
        with self.assertRaises(ValueError):
            restore(d, valid + [(extra, bytes(48))])

    def test_layer_boundaries_and_restore(self):
        rows = [((r, x, -1, 19, y), bytes([r, x & 255, (x >> 8) & 255, y])*12)
                for r in (1, 2) for x in range(-512, 512) for y in range(4)]
        for p in PROFILES:
            origins = {1: (0, 0, 0), 2: (1, -1, 19)}
            base, d = Desktop(p, "ordinary", origins=origins), Desktop(p, origins=origins)
            for ref, addr in ((0, (0, 0)), (3007, (0, 3007)), (0x8000, (1, 0)),
                              (0x8DFF, (1, 3583)), (0x8E00, (2, 0)),
                              (0x943F, (2, 1599)), (EMPTY, None)):
                self.assertEqual(d.address(ref), addr)
            for ref in (-1, False, 3008, 0x7FFF, 0x9440, 0xFFFE, 0x10000):
                with self.assertRaises(ValueError):
                    d.address(ref)
            with self.assertRaises(ValueError):
                base.address(0x8E00)
            for layout, invalid in ((base, rows[:6593]), (d, rows + rows[:1]),
                                    (d, rows[:1]*2), (d, [(rows[0][0], bytes(47))])):
                with self.assertRaises(ValueError):
                    restore(layout, invalid)
            # Original D25 arrangement of 448 four-layer and 1,600 three-layer bricks.
            subset = [row for i, row in enumerate(rows) if i < 448*4 or i % 4 != 3]
            old = snapshot(base, *restore(base, subset))
            self.assertEqual(snapshot(d, *restore(d, old[::-1])), subset)
            refs, banks, masks = restore(d, rows[::-1])
            self.assertEqual(masks[2], b"\xff"*200)
            self.assertEqual(snapshot(d, refs, banks, masks), rows)
            self.assertEqual(len(set(refs.values())), len(rows))
            for bad in (refs[rows[0][0]], EMPTY, 0x9440):
                with self.assertRaises(ValueError):
                    snapshot(d, {**refs, rows[-1][0]: bad}, banks, masks)
            masks[2][-1] ^= 128
            with self.assertRaises(ValueError):
                snapshot(d, refs, banks, masks)

    def test_layer_extent_is_in_bytes(self):
        layout = Desktop("DA", origins={1: (0, 0, 0)})
        key = (1, 0, 0, 0, 0)
        wide = memoryview(bytes(48 * 4)).cast("I")
        self.assertEqual(len(wide), 48)
        with self.assertRaises(ValueError):
            restore(layout, [(key, wide)])
        refs, banks, masks = restore(layout, [(key, bytes(48))])
        for spans in (banks, masks):
            original = spans[0]
            spans[0] = memoryview(original * 4).cast("I")
            with self.assertRaises(ValueError):
                snapshot(layout, refs, banks, masks)
            spans[0] = original

    def test_canonical_bank_holds_a_full_storm(self):
        origins = {1: (0, 0, 0)}
        rows = [((1, x, -1, 19, y), bytes([x & 255, x >> 8, y])*16)
                for x in range(BRICKS) for y in range(4)]
        layout = Desktop("DA", "bank", origins=origins)
        for ref, addr in ((0, (0, 0)), (2767, (0, 2767)), (0x8000, (1, 0)),
                          (0x8DFF, (1, 3583)), (0x8E00, (2, 0)), (0x95E8, (2, 2024)),
                          (EMPTY, None)):
            self.assertEqual(layout.address(ref), addr)
        for ref in (2768, 0x7FFF, 0x95E9):
            with self.assertRaises(ValueError):
                layout.address(ref)
        refs, banks, masks = restore(layout, rows[::-1])
        self.assertEqual(snapshot(layout, refs, banks, masks), rows)
        self.assertEqual([sum(bin(byte).count("1") for byte in mask) for mask in masks],
                         [2768, 3399, 2025])
        # A fifth layer or one more brick is layer 8,193.
        for key in ((1, 0, -1, 19, 4), (1, BRICKS, -1, 19, 0)):
            with self.assertRaises(ValueError):
                restore(layout, rows + [(key, bytes(48))])
        # A storm smaller than the resident layers and the bank leaves the slab alone.
        part = rows[:RESIDENT + BANK]
        _, _, masks = restore(layout, part)
        self.assertFalse(any(masks[1]))
        # The bank is a layout of its own. A peer with another one is refused.
        with self.assertRaises(ValueError):
            Desktop("DA", "bank", [("DA", "ordinary")])

    def test_canonical_direct_pool5_dense_storm_bank(self):
        # DesktopAAA-DenseStorm funds 2,025 x 48 B layers as an opt-in +6p DA Pool 5 bank.
        # BS2 headers stay 64 B.
        sub = Path(__file__).resolve().parents[1] / "subsystems" / "03-living-world"
        d25 = next(sub.glob("m7-d25-*.md")).read_text(encoding="utf-8")
        d26 = next(sub.glob("m7-d26-*.md")).read_text(encoding="utf-8")
        bitmap = (BANK + 63) // 64 * 8
        bank_bytes = BANK * 48 + bitmap + 824
        self.assertEqual((bitmap, bank_bytes), (256, 98280))
        pages = (bank_bytes + 16383) // 16384
        self.assertEqual((pages, 348 + pages), (6, 354))
        self.assertEqual(pages * 16384 - bank_bytes, 24)
        # One more layer needs a seventh page. The full bank passes the 8% rule
        # on its committed pages. The 1,840 layers a storm needs do not.
        self.assertGreater(bank_bytes + 48, pages * 16384)
        floor = 100 * pages * 16384 // 108 + 1
        self.assertEqual((floor, -(-floor // 48)), (91023, 1897))
        self.assertLess(1840 * 48, floor)
        self.assertGreater(BANK * 48, floor)
        for doc in (d25, d26):
            self.assertIn("98,280 B", doc)
        self.assertIn("`354`p", d25)
        self.assertEqual(1536 - 348, 1188)
        self.assertEqual((round(1188 / 64, 2), round(118800 / 1536, 2)), (18.56, 77.34))
        self.assertIn("`18.56 MiB` (`77.34%`, `1,188` pages) free", d26)


if __name__ == "__main__":
    unittest.main()
