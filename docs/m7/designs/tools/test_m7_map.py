"""S97 scalar fixtures for D19 map transfers, D43 notes and D35 Codex commands.

SHA-256 stands in for a digest comparison. No production codec or disk I/O.
"""
import struct
import unittest
from hashlib import sha256
from typing import NamedTuple


ML, DA = 2688, 17408
HEADER, ROW = struct.Struct("<Q4H"), struct.Struct("<IiiHH")
NEUTRAL = (b"trail ", b"north", b"abcdefgh")
ICON = 0x8001  # Registered in this fixture. Preserve all 16 bits.


def digest(table):
    if not table or len(table) > 255 or any(not 1 <= len(s) <= 8 for s in table):
        raise ValueError("invalid symbol table")
    slots = table + (b"",) * (256 - len(table))
    return sha256(b"".join(s.ljust(8, b"\0") for s in slots) + bytes(map(len, slots))).digest()


class Pin(NamedTuple):
    owner: int = 1
    world: bytes = b"W" * 32
    units: int = 100
    dictionary: bytes = digest(NEUTRAL)
    realm: int = 2
    generation: int = 7


def fixture(entries, pin=Pin(), size=ML, first=1):
    """Pack already coded (icon, bytes) pairs, allowing deliberately invalid images."""
    index, text = bytearray(), bytearray()
    for key, (icon, codes) in enumerate(entries, first):
        text.extend(codes)
        index.extend(ROW.pack(key, -key, key, icon, len(text)))
    head = HEADER.pack(pin.generation, 1, pin.realm, len(entries), len(text))
    return pin, (head + index + text).ljust(size, b"\0")


def expand(codes, table):
    out = bytearray()
    it = iter(codes)
    for code in it:
        if code == 255:
            literal = next(it, None)
            if literal is None:
                raise ValueError("truncated escape")
            part = bytes([literal])
        elif code < len(table):
            part = table[code]
        else:
            raise ValueError("unassigned symbol")
        if len(out) + len(part) > 512:
            raise ValueError("decoded extent")
        out.extend(part)
    return out.decode("utf-8")


def read(record, reader, table=NEUTRAL, size=ML):
    pin, raw = record
    if pin != reader:
        raise PermissionError
    if digest(table) != pin.dictionary:
        raise ValueError("dictionary")
    if len(raw) != size:
        raise ValueError("extent")
    generation, schema, realm, count, used = HEADER.unpack_from(raw)
    base = HEADER.size + count * ROW.size
    if ((generation, schema, realm) != (pin.generation, 1, pin.realm)
            or base + used > size or any(raw[base + used:])):
        raise ValueError("header or padding")
    notes, previous, start = [], -1, 0
    for key, x, z, icon, end in ROW.iter_unpack(raw[HEADER.size:base]):
        if key <= previous or not start <= end <= used or icon not in (0, ICON):
            raise ValueError("index")
        if not icon and end == start:
            raise ValueError("empty note")
        notes.append((key, x, z, icon, expand(raw[base + start:base + end], table)))
        previous, start = key, end
    if start != used:
        raise ValueError("trailing codes")
    return notes


def finish_spill(live, staged, replacement, reserved):
    """Rotate one whole fixture slab into confirmed backing, keeping the old pin."""
    pin, raw = live
    if reserved < len(raw) or staged != live or pin.generation == 2**64 - 1:
        return live
    read(staged, pin)
    read(replacement, pin._replace(generation=pin.generation + 1))
    return replacement


def confirmed_trace(peer, commands):
    # Only bits 0 and 65535 belong to this caller. Bits 1 and 2 are other owners'.
    directory = {0: "discovery", 1: "discovery", 2: "annotation", 65535: "annotation"}
    replay = bytearray()
    for op, key in commands:
        kind = "discovery" if op == "discover" else "annotation"
        if key not in (0, 65535) or directory[key] != kind:
            continue
        bit = 1 << key
        peer["bits"] = peer["bits"] & ~bit if op == "remove" else peer["bits"] | bit
        replay.extend(struct.pack("<BH", ("discover", "add", "remove").index(op), key))
    bits = peer["bits"]
    counts = tuple(sum((bits >> k) & 1 for k in (0, 65535) if directory[k] == kind)
                   for kind in ("discovery", "annotation"))
    return counts, sha256(bits.to_bytes(8192, "little")).digest(), bytes(replay)


def pair_patch(x, y, data, revision, owned, fetch):
    """Prepare one packed map row. Missing neighbor data invalidates the whole patch."""
    n, partial = divmod(len(data), 2)
    if partial or not n or not 0 <= y < 256 or x < 0 or x + n > 256:
        raise ValueError("invalid RG row")
    left, right = x & ~1, (x + n + 1) & ~1
    start = (y * 256 + left) * 2
    stop = (y * 256 + right) * 2
    if owned[0] > start or owned[1] < stop:
        raise ValueError("unowned pair")
    patch = bytearray(data)
    for neighbor in (left, right - 1):
        if x <= neighbor < x + n:
            continue
        source, value = fetch(neighbor, y)
        if source != revision or len(value) != 2:
            raise ValueError("stale or incomplete neighbor")
        at = 0 if neighbor < x else len(patch)
        patch[at:at] = value
    row, column = divmod(start // 4, 4096)
    return (column, row), bytes(patch)


class MapTests(unittest.TestCase):
    def test_map_copy_owns_complete_pairs_and_checks_exact_revision(self):
        # One column at a time at both sides of every physical strip boundary.
        key = (2, 7, 0, 3, 19)  # observer, revision, zoom, layout, epoch
        for y in range(256):
            if y % 32 not in (0, 31):
                continue
            owned = (y * 512, (y + 1) * 512)
            for x in range(256):
                def fetch(col, row):
                    self.assertEqual((col, row), (x ^ 1, y))
                    return key, bytes((col, row))

                dest, patch = pair_patch(x, y, b"RG", key, owned, fetch)
                self.assertEqual(dest, ((y & 31) * 128 + x // 2, y >> 5))
                peer = bytes((x ^ 1, y))
                self.assertEqual(patch, peer + b"RG" if x & 1 else b"RG" + peer)
        # The dirty rectangle in the Metal probe needs both edge neighbors.
        data = bytes(range(24))
        full = (0, 256 * 512)
        self.assertEqual(pair_patch(3, 31, data, key, full, lambda x, y: (key, bytes((x, y)))),
                         ((3969, 0), bytes([2, 31]) + data + bytes([15, 31])))
        for i in range(len(key)):
            stale = key[:i] + (key[i] + 1,) + key[i + 1:]
            self.assertRaises(ValueError, pair_patch, 3, 31, data, key, full,
                              lambda x, y: (key if x == 2 else stale, b"??"))
        self.assertRaises(ValueError, pair_patch, 3, 31, data, key, (31 * 512 + 6, full[1]), None)
        self.assertRaises(ValueError, pair_patch, 255, 255, b"1234", key, full, None)
        self.assertRaises(ValueError, pair_patch, 0, 0, b"?", key, full, None)
        self.assertEqual(pair_patch(254, 255, b"RGBA", key, full, None), ((4095, 7), b"RGBA"))

    def test_exact_tier_fit_and_one_more_byte(self):
        self.assertEqual((HEADER.size, ROW.size), (16, 16))
        for size, count, used in ((ML, 121, 736), (DA, 768, 5104)):
            self.assertEqual(16 + count * 16 + used, size)
            entries = [(0, b"\0\1" * 3)] * count
            for i in range(used - count * 6):
                entries[i] = (ICON, entries[i][1] + b"\1")
            record = fixture(entries, size=size)
            notes = read(record, Pin(), size=size)
            self.assertEqual(len(notes), count)
            self.assertEqual(notes[0], (1, -1, 1, ICON, "trail north" * 3 + "north"))
            entries[-1] = (0, entries[-1][1] + b"\0")
            oversized = fixture(entries, size=size)[1]
            self.assertEqual(len(oversized), size + 1)
            self.assertRaises(ValueError, read, (Pin(), oversized[:size]), Pin(), size=size)
        self.assertEqual(len(read(fixture([(ICON, b"")] * 122), Pin())), 122)

    def test_literal_and_symbol_expansion_limits(self):
        text = "🗺" * 128
        literal = b"".join(bytes([255, b]) for b in text.encode())
        self.assertEqual(len(literal), 1024)
        for codes, expected in ((literal, text), (b"\2" * 64, "abcdefgh" * 64)):
            self.assertEqual(read(fixture([(0, codes)]), Pin())[0][-1], expected)
            self.assertRaises(ValueError, read, fixture([(0, codes + b"\xff!")]), Pin())
        for codes in (b"", b"\3", b"\xff", literal[:-2], b"\xff\xc0\xff\x80"):
            self.assertRaises(ValueError, read, fixture([(0, codes), (ICON, b"\1")]), Pin())

    def test_bad_index_header_and_padding(self):
        pin, raw = fixture([(0, b"\0\1"), (ICON, b"")])
        self.assertEqual(read((pin, raw), pin)[1][-2:], (ICON, ""))
        # Header fields, unknown icon, excessive end, duplicate ID, decreasing end,
        # unconsumed code and nonzero padding. Change one LE word at a time.
        for offset, value in ((0, 8), (8, 2), (10, 1), (12, 65535), (14, 65535),
                              (28, 7), (30, 3), (32, 1), (46, 1), (14, 3), (50, 1)):
            with self.subTest(offset=offset, value=value):
                bad = bytearray(raw)
                struct.pack_into("<H", bad, offset, value)
                self.assertRaises(ValueError, read, (pin, bytes(bad)), pin)

    def test_neutral_dictionary_on_reload_and_partition_isolation(self):
        record = fixture([(ICON, b"\0\1")])
        before = read(record, Pin())
        for locale in ((b"path ", b"south"), ("道".encode(), "北".encode())):
            banks = {digest(t): t for t in (NEUTRAL, locale)}
            self.assertNotEqual(expand(b"\0\1", locale), before[0][-1])
            self.assertRaises(ValueError, read, record, Pin(), locale)
            self.assertEqual(read(record, Pin(), banks[record[0].dictionary]), before)
        for table in (None, (b"",), (b"x" * 9,), NEUTRAL[:2]):
            self.assertRaises(ValueError, read, record, Pin(), table)
        for field, value in dict(owner=2, world=b"X" * 32, units=1, realm=3, generation=8).items():
            self.assertRaises(PermissionError, read, record, Pin()._replace(**{field: value}))

    def test_spill_commit_checks_the_pinned_generation(self):
        entries = [(0, b"\0\1" * 3)] * 121
        old = fixture(entries)
        extra = [(ICON, b"\0")]
        self.assertGreater(len(fixture(entries + extra)[1]), ML)
        new = fixture(extra, Pin(generation=8), first=122)
        for staged, space in ((old, ML - 1), ((Pin(), old[1][:-1]), ML),
                              (fixture(entries, Pin(owner=2)), ML)):
            self.assertIs(finish_spill(old, staged, new, space), old)
        self.assertRaises(PermissionError, finish_spill, old, old, old, ML)
        live = finish_spill(old, old, new, ML)
        self.assertIs(live, new)
        later = fixture([(0, b"\2")], Pin(generation=9), first=123)
        self.assertIs(finish_spill(live, old, later, ML), new)
        self.assertIs(finish_spill(live, live, later, ML), later)
        self.assertEqual(old, fixture(entries))
        retained = read(old, Pin()) + read(live, Pin(generation=8))
        self.assertEqual(retained, read(fixture(entries + extra, size=DA), Pin(), size=DA))
        last = fixture([(ICON, b"")], Pin(generation=2**64 - 1))
        self.assertIs(finish_spill(last, last, fixture([], Pin(generation=0)), ML), last)

    def test_private_notes_do_not_change_public_counts_hash_or_replay(self):
        peers = [dict(bits=6, private=fixture(entries, Pin(owner=owner)))
                 for owner, entries in ((1, []), (2, [(ICON, b"\1")] * 121))]
        for commands, expected in (
            ([("discover", 0), ("remove", 0), ("discover", 65535)], (1, 0)),
            ([("add", 65535)] * 2 + [("remove", 2)], (1, 1)),
            ([("remove", 65535)] * 2, (1, 0)),
        ):
            left, right = [confirmed_trace(peer, commands) for peer in peers]
            self.assertEqual(left, right)
            self.assertEqual(left[0], expected)
        self.assertEqual(peers[0]["bits"], 7)


if __name__ == "__main__":
    unittest.main()
