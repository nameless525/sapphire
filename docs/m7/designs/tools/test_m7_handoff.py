"""SREPLAY and M6 handoff design vectors. No engine, device or release evidence.

The segment codec uses short, single-chunk BLAKE3 fixtures. Long traces exercise
the rotation algorithm by spans. The history model uses a synthetic registry.
"""
from dataclasses import dataclass, replace
from itertools import product
from pathlib import Path
import re
from struct import Struct, pack, unpack, unpack_from
from typing import Optional
import unittest

if __package__:
    from .test_m7_coop import xxh3_fixture
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_coop import xxh3_fixture


ROOT = Path(__file__).resolve().parents[1]
ARCH = (ROOT / "m7-architecture.md").read_text(encoding="utf-8").replace("`", "")
PLAN = (ROOT / "m7-plan.md").read_text(encoding="utf-8").replace("`", "")
D40 = next(ROOT.glob("subsystems/*/m7-d40-*.md")).read_text(encoding="utf-8").replace("`", "")
LIMIT = int(re.search(r"([\d,]+)-record bound", ARCH)[1].replace(",", ""))
MAX64 = (1 << 64) - 1
MAGIC = b"SREPLAY\0"
HEADER = Struct("<8sIIIIQQ32s32sQI32s")
ACTOR = Struct("<IIBBHbbb")
ZERO = bytes(32)
PROFILE = bytes(range(32))
OPENING = bytes(range(32, 64))


def require(condition, error):
    if not condition:
        raise ValueError(error)


def exact_timing(data):
    """Bit 2 of the format 5 setup byte, after the scenario name and the section layout."""
    require(len(data) >= 49 and len(data) >= 49 + data[48] + 13, "setup")
    layout, setup = unpack_from("<IB", data, 49 + data[48])
    require(1 <= layout <= 4 and setup <= 7, "setup")
    return bool(setup & 4)


def dispatch(data, checksum):
    require(len(data) >= 16 and data[:8] == MAGIC, "prefix")
    version, layout = unpack_from("<II", data, 8)
    # G1's checksum revision is external. Bytes [16,24) are its seed.
    if 1 <= version <= 5 and (layout, checksum) == (1, 10):
        return "G1"
    # M6 writes layout 11 only while a format 5 run with exact timing has an assist set.
    if (version, layout, checksum) == (5, 1, 11):
        require(exact_timing(data), "legacy timing")
        return "G1"
    require((version, layout, checksum) == (6, 2, 12)
            and data[16:20] == pack("<I", checksum), "tuple")
    return "M7"


def read_actions(data, owners, *, stage_buttons=0):
    """The fixture shares one signed StageScript button allowlist across owners."""
    require(data and data[0] <= 8 and len(data) == 1 + data[0] * 15, "actor count")
    rows = list(ACTOR.iter_unpack(data[1:]))
    last = 0
    for actor, generation, slot, origin, buttons, *axes in rows:
        require(actor > last, "actor order")
        require(slot <= 3 and origin <= 1 and owners.get(actor) == (generation, slot), "owner")
        require(buttons <= 0x1ff and -128 not in axes and (buttons or any(axes)), "motion")
        if origin:
            # A malformed grant cannot authorize LOCK_ON, TOUCH or any axis.
            allowed = stage_buttons & 0xBF  # bits 0–7 except LOCK_ON (6)
            require(not (buttons & ~allowed) and not any(axes), "StageScript motion")
        last = actor
    return rows


class HandoffTests(unittest.TestCase):
    def test_version_dispatch(self):
        expected = {(i, 1, 10) for i in range(1, 6)} | {(5, 1, 11), (6, 2, 12)}
        actual = set()
        for version, layout, revision in product(range(8), range(4), range(9, 14)):
            data = pack("<8sIIQ", MAGIC, version, layout, revision if version == 6 else 7)
            if version == 5:  # one-letter name, plain sections, exact timing
                data += bytes(24) + b"\1a" + pack("<IBQ", 1, 4, 0)
            try:
                dispatch(data, revision)
                actual.add((version, layout, revision))
            except ValueError:
                pass
        self.assertEqual(actual, expected)
        self.assertEqual(tuple(map(int, re.search(
            r"format (\d+), input layout (\d+) and checksum (\d+)", PLAN).groups())), (6, 2, 12))
        self.assertRegex(D40, r"CHECKSUM_LAYOUT = 12\b")
        self.assertRegex(ARCH, r"\| G1 \| 1–4 \| 1 \| 10 \|")
        self.assertRegex(ARCH, r"\| G1, M6 repairs \| 5 \| 1 \| 10, or 11 with a non-default assist \|")
        self.assertRegex(ARCH, r"\| M7 writer and reader \| 6 \| 2 \| 12 \|")

    def test_legacy_framing_and_file_checksums(self):
        # First two are nav-patrol and dialogue-closeup from a73ae4f.
        # The corpus has no v3/v4 files. Synthetic headers below use a negative
        # flag and a checkpoint with a cleared encounter, respectively.
        total, plain, commands = map(int, re.search(
            r"(\d+) pinned files.*?\((\d+) format 1, (\d+) format 2\)", ARCH).groups())
        self.assertEqual((total, plain, commands), (52, 39, 13))
        self.assertEqual(total, plain + commands)

        def run(n, actions=b"\0"):
            result = bytearray()
            while n > 127:
                result.append(0x80 | (n & 127))
                n >>= 7
            return bytes(result) + bytes([n]) + actions

        patrol = run(700) + run(190, pack("<BIHbb", 1, 1, 0, 90, -114)) + run(1200)
        # Each expected file checksum was independently computed with xxhash-rust.
        fixtures = [
            (13, 3, 0xcc64717facdcbcd2, 700+190+1200, b"nav-patrol", patrol, 0x28ea0b8681fd71f6),
            (7, 8, 0xa8ef221477ab562c, 36, b"dialogue-closeup",
             pack("<IIBI", 1, 4, 0, 0) + b"\x24\0", 0x030333e829a5edf1),
            (7, 8, 10, 1, b"a", pack("<IIQi", 0, 1, 9, -4) + b"\1\0", 0x6cb3cf4c2c944edc),
            (7, 8, 10, 1, b"a", bytes(8) + b"\2cp\1\0" + bytes(range(16)) + b"\1\0",
             0xf7360ed1b085ba29),
        ]
        for version, (seed, pool, tables, ticks, name, body, expected) in enumerate(fixtures, 1):
            header = pack("<8sIIQIQQIB", MAGIC, version, 1, seed, pool, 1000000, tables, ticks, len(name))
            data = header + name + body
            self.assertEqual(dispatch(data, 10), "G1")
            self.assertEqual(xxh3_fixture(data), expected)
            self.assertNotEqual(xxh3_fixture(data[:-1] + b"\1"), expected)
            self.assertRaises(ValueError, dispatch, data, 11)

        # Format 5 keeps the header and adds section layout, setup and cast digest after the
        # name, then a row digest per setting command. Here timing assist goes to Wider at tick 0.
        for setup, expected in ((4, 0x7cc3028e7d13dcf7), (0, 0x8def4c7e09a28b1d)):
            data = (pack("<8sIIQIQQIB", MAGIC, 5, 1, 7, 8, 1000000, 10, 1, 1) + b"a"
                    + pack("<IBQ", 2, setup, 0x1122334455667788)
                    + pack("<IIBI", 1, 0, 6, 2) + pack("<Q", 0x99aabbccddeeff00) + b"\1\0")
            self.assertEqual(xxh3_fixture(data), expected)
            self.assertEqual(dispatch(data, 10), "G1")
            if setup:
                self.assertEqual(dispatch(data, 11), "G1")
            else:
                self.assertRaisesRegex(ValueError, "legacy timing", dispatch, data, 11)
            self.assertRaises(ValueError, dispatch, data, 12)

    def test_canonical_actions_and_sparse_ownership(self):
        owners = {i: (10 + i, 3 if i % 2 else 1) for i in range(1, 10)}
        rows = [(i, *owners[i], 0, 511, -127, 127, 0) for i in owners]

        def encode(items):
            return bytes([len(items)]) + b"".join(ACTOR.pack(*row) for row in items)

        data = encode(rows[:8])
        self.assertEqual(len(data), int(re.search(r"(\d+) B maximum action set", D40)[1]))
        self.assertEqual(data[1:16].hex(), "010000000b0000000300ff01817f00")
        self.assertEqual(read_actions(data, owners), rows[:8])
        self.assertEqual(read_actions(b"\0", owners), [])
        self.assertEqual(read_actions(encode([(1, 11, 3, 0, 0, 0, 0, -1)]), owners)[0][-1], -1)
        for malformed in (b"", data[:-1], data + b"\0", encode(rows), encode(rows[1::-1]),
                          encode(rows[:1] * 2), encode([(1, 11, 3, 1, 0, 0, 0, 0)])):
            self.assertRaises(ValueError, read_actions, malformed, owners)
        for index, value in enumerate([0, 10, 0, 2, 512, -128, -128, -128]):
            row = list(rows[0])
            row[index] = value
            self.assertRaises(ValueError, read_actions, encode([row]), owners)

    def test_stage_buttons_require_grant_and_cannot_set_native_fields(self):
        def read(buttons, *axes, mask=0):
            data = b"\x01" + ACTOR.pack(1, 11, 3, 1, buttons, *axes)
            return read_actions(data, {1: (11, 3)}, stage_buttons=mask)

        self.assertEqual(read(128, 0, 0, 0, mask=128), [(1, 11, 3, 1, 128, 0, 0, 0)])
        for buttons in (1, 3):
            with self.assertRaisesRegex(ValueError, "StageScript"):
                read(buttons, 0, 0, 0, mask=buttons & ~1)
        for fields in ((64, 0, 0, 0), (256, 0, 0, 0), (257, 0, 0, 0),
                       (1, 1, 0, 0), (1, 0, -1, 0), (1, 0, 0, 1)):
            with self.assertRaisesRegex(ValueError, "StageScript"):
                read(*fields, mask=511)


def short_root(data):
    """Unkeyed BLAKE3-256 for one nonempty chunk. No tree or extension modes."""
    require(0 < len(data) <= 1024, "short vector only")
    iv = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
          0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]
    mask = 0xffffffff

    def mix(a, b, c, d, x, y):
        for word, r, s in ((x, 16, 12), (y, 8, 7)):
            v[a] = (v[a] + v[b] + word) & mask
            t = v[d] ^ v[a]
            v[d] = (t >> r) | ((t << (32 - r)) & mask)
            v[c] = (v[c] + v[d]) & mask
            t = v[b] ^ v[c]
            v[b] = (t >> s) | ((t << (32 - s)) & mask)

    cv = iv
    for start in range(0, len(data), 64):
        block = data[start:start + 64]
        flags = int(start == 0) | (2 | 8 if start + 64 >= len(data) else 0)
        v = cv + iv[:4] + [0, 0, len(block), flags]
        m = unpack("<16I", block.ljust(64, b"\0"))
        for _ in range(7):
            for i in range(4):
                mix(i, 4+i, 8+i, 12+i, *m[2*i:2*i+2])
            for i in range(4):
                mix(i, 4+(i+1)%4, 8+(i+2)%4, 12+(i+3)%4, *m[8+2*i:10+2*i])
            m = [m[i] for i in (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)]
        cv = [v[i] ^ v[i+8] for i in range(8)]
    return pack("<8I", *cv)


# Test registry only. A trusted fixture binds opaque payloads to transitions
# and canonical state images independently of the bytes sent for verification.
FIRST = (1 << 32) + 23
RUN = (1 << 40) + 7
CUTS = {b"A": (4, 9), b"B": (9, 15)}
STATES = [bytes([i]) * 80 for i in range(5)]
CHECKPOINTS = [OPENING] + [short_root(s) for s in STATES[1:]]
CLOSE = [xxh3_fixture(s) for s in STATES]
TERMINAL = ((1, b"C"),)  # Standalone cancellation, no rebind or reset.
DELAY = 3  # Fixture-only before tag. The enclosing control binds its target.


@dataclass(frozen=True)
class Control:
    index: int
    sources: tuple
    before: tuple = ()
    gameplay: int = 70
    remainder: int = 19
    actions: bytes = b"\0"
    commands: tuple = ()


# Framing-only vectors with opaque command payloads and state images. The
# historical tests below exercise D40 group alignment and actual transitions.
TRACE = (
    Control(FIRST, ((1, 40), (3, 18)), commands=((2, b"pause"),)),
    Control(FIRST+1, ((1, 41), (3, 19))),
    Control(FIRST+2, ((0, 1), (3, 1)), before=((1, b"A"), (1, b"B"))),
)


def sized(data):
    return pack("<I", len(data)) + data


def commands(items):
    return sized(b"".join(pack("<H", tag) + sized(value) for tag, value in items))


def batch(row):
    mask = sum(1 << slot for slot, _ in row.sources)
    seq = b"".join(pack("<I", n) for _, n in row.sources)
    return (pack("<Q", row.index) + commands(row.before)
            + pack("<QBB", row.gameplay, row.remainder, mask) + seq
            + row.actions + commands(row.commands))


def seal(body):
    return body + short_root(b"SREPLAY6" + body)


def frame(first, opening, epoch, previous, rows, closing, terminal, post):
    body = HEADER.pack(MAGIC, 6, 2, 12, int(terminal is not None), RUN, epoch, PROFILE,
                       opening, first, len(rows), previous)
    require(len(closing) == len(rows)+1, "digest count")
    for i, row in enumerate(rows, 1):
        body += sized(batch(row)) + pack("<Q", closing[i])
    body += pack("<Q", closing[-1])
    if terminal is not None:
        body += commands(terminal) + pack("<Q", post)
    return seal(body)


def segment(start, rows, epoch, previous=ZERO, terminal=None):
    end = start + len(rows)
    return frame(FIRST+start, CHECKPOINTS[start], epoch, previous, rows,
                 CLOSE[start:end+1], terminal, CLOSE[end + bool(terminal)])


class Reader:
    def __init__(self, data):
        self.data = data
        self.pos = 0

    def take(self, n):
        require(0 <= n <= len(self.data) - self.pos, "truncated")
        self.pos += n
        return self.data[self.pos-n:self.pos]

    def word(self, n):
        return int.from_bytes(self.take(n), "little")

    def blob(self, cap):
        n = self.word(4)
        require(n <= cap, "byte cap")
        return self.take(n)

    def records(self, *allowed):
        # Negotiated bounds for this synthetic profile, not engine defaults.
        stream = Reader(self.blob(32))
        result = []
        while stream.pos < len(stream.data):
            tag = stream.word(2)
            require(len(result) < 2 and tag in allowed, "list registry")
            result.append((tag, stream.blob(8)))
        return tuple(result)

    def end(self):
        require(self.pos == len(self.data), "trailing bytes")

    def control(self):
        index, before = self.word(8), self.records(1, DELAY)
        # At most one timing change, after any roster transition at this cut.
        require(all(tag != DELAY for tag, _ in before[:-1]), "delay order")
        game, rem, mask = self.word(8), self.word(1), self.word(1)
        require(rem < 20 and 0 < mask < 16, "clock or mask")
        seq = tuple((slot, self.word(4)) for slot in range(4) if mask & (1 << slot))
        n = self.word(1)
        require(n <= 8, "actor count")
        actions = bytes([n]) + self.take(15*n)
        read_actions(actions, {})  # This trace binds neutral rows only.
        row = Control(index, seq, before, game, rem, actions, self.records(2))
        self.end()
        return row


def rotate(first, spans):
    """Accept chunks of confirmed controls. Hold a full tail until another arrives."""
    require(0 < LIMIT <= 0xffffffff and 0 <= first <= MAX64, "origin or limit")
    count = 0
    for size, new_epoch in spans:
        require(0 <= size <= MAX64 - first - count, "overflow")
        while size:
            if count and (new_epoch or count == LIMIT):
                yield first, count, False
                first, count = first + count, 0
            new_epoch = False
            step = min(size, LIMIT - count)
            count += step
            size -= step
    yield first, count, True


def apply_cut(epoch, token):
    require(token in CUTS and CUTS[token][0] == epoch, "cut predecessor")
    return CUTS[token][1]


def group_start(control, c0):
    require(control >= c0 and (control-c0) % 4 == 0, "partial group")


def change_delay(control, c0, delay, payload):
    group_start(control, c0)
    require(len(payload) == 4, "delay length")
    old, new = unpack("<HH", payload)
    require(old == delay and old != new, "delay predecessor")
    require(new <= 17, "delay bound")
    return new


@dataclass(frozen=True)
class Manifest:
    root: bytes
    count: int = 3
    segments: int = 2
    first: int = FIRST
    epoch: int = 4
    terminal: tuple = TERMINAL
    c0: int = FIRST
    delay: int = 17


def verify(parts, manifest, replayed=CLOSE, *, trace=TRACE, checkpoints=CHECKPOINTS):
    """Compare short vectors to an independent trace of finalized, isolated controls."""
    expected = trace[:manifest.count]
    require(len(expected) == manifest.count and len(parts) == manifest.segments, "manifest length")
    index, epoch, previous = 0, manifest.epoch, ZERO
    c0, delay = manifest.c0, manifest.delay
    for number, part in enumerate(parts):
        require(dispatch(part, 12) == "M7", "version")
        require(len(part) >= 148 + 8 + 32, "segment size")
        require(short_root(b"SREPLAY6" + part[:-32]) == part[-32:], "seal")
        r = Reader(part[:-32])
        r.take(20)
        flag, run, bound_epoch = r.word(4), r.word(8), r.word(8)
        require(flag == int(number == len(parts)-1), "terminal flag")
        require(run == RUN and r.take(32) == PROFILE, "identity")
        require(r.take(32) == checkpoints[index], "checkpoint")
        first, count = r.word(8), r.word(4)
        require(first == manifest.first + index and count <= MAX64 - first, "continuity")
        require(0 < count <= LIMIT or (count == 0 and flag and not number), "count")
        require(count <= manifest.count - index, "total")
        require(r.take(32) == previous and (previous == ZERO) == (number == 0), "link")
        if not count:
            require(bound_epoch == epoch, "opening epoch")
        for local in range(count):
            row = Reader(r.blob(256)).control()
            for tag, payload in row.before:
                if tag == DELAY:
                    delay = change_delay(row.index, c0, delay, payload)
                else:
                    require(not local, "mid-segment cut")
                    epoch = apply_cut(epoch, payload)
                    c0 = row.index
            require(epoch == bound_epoch, "epoch")
            require(row.index == first+local and row == expected[index], "input")
            index += 1
            require(r.word(8) == replayed[index], f"closing digest {row.index}")
        require(r.word(8) == replayed[index], "pre-terminal digest")
        if flag:
            tail = r.records(1)
            for _, token in tail:
                if token != b"C":
                    epoch = apply_cut(epoch, token)
            require(tail == manifest.terminal, "terminal command list")
            require(r.word(8) == replayed[index + bool(tail)], "post-terminal digest")
        r.end()
        previous = part[-32:]
    require(parts and index == manifest.count and previous == manifest.root, "trusted manifest")
    return index, epoch


class SegmentTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.head = segment(0, TRACE[:2], 4)
        cls.tail = segment(2, TRACE[2:], 15, cls.head[-32:], TERMINAL)
        cls.parts = (cls.head, cls.tail)
        cls.trust = Manifest(cls.tail[-32:])

    def test_declared_batch_widths_and_bounds(self):
        text = ARCH.split("Canonical D40 batch.", 1)[1].split("\n\n", 1)[0]
        fields = re.findall(r"(\w+):u(\d+)", text)
        self.assertEqual([key for key, _ in fields], [
            "control", "before_bytes", "gameplay", "remainder", "present", "sequence",
            "commands_bytes", "tag", "payload_bytes"])
        widths = {key: int(bits) // 8 for key, bits in fields}
        fixed = sum(widths.values()) - widths["sequence"] - widths["tag"] - widths["payload_bytes"]
        for mask in range(1, 16):
            slots = tuple((i, 100 + i) for i in range(4) if mask & (1 << i))
            row = Control(FIRST, slots, commands=((2, b"p"),))
            data = batch(row)
            size = fixed + len(slots)*widths["sequence"] + len(row.actions)
            self.assertEqual(len(data), size + widths["tag"] + widths["payload_bytes"] + 1)
            self.assertEqual(Reader(data).control(), row)
            for n in range(len(data)):
                self.assertRaises(ValueError, Reader(data[:n]).control)
            self.assertRaises(ValueError, Reader(data + b"\0").control)
        for row in (replace(row, sources=()), replace(row, remainder=20),
                    replace(row, commands=((2, bytes(9)),)), replace(row, commands=((2, b"p"),)*3)):
            self.assertRaises(ValueError, Reader(batch(row)).control)

    def test_roots_and_lengths(self):
        self.assertEqual(HEADER.size, int(re.search(r"(\d+)-byte header", ARCH.split("A v6 segment")[1])[1]))
        self.assertEqual((len(self.head), len(self.tail)), (293, 268))
        # Rust blake3 1.8.8, over b"SREPLAY6" plus unsigned bytes.
        self.assertEqual(self.head[-32:].hex(), "76f863d38be2032d1539dfce4059f460295447f8714b6cd7c53f7bf04bcfd8f6")
        self.assertEqual(self.tail[-32:].hex(), "2895075de348916ec37c12625883fa3c9a9d7bd9df18c0cdf870d15546de6692")
        self.assertEqual(verify(self.parts, self.trust), (3, 15))
        self.assertEqual(self.head[198:206], pack("<Q", CLOSE[1]))
        self.assertEqual(self.head[245:261], pack("<QQ", CLOSE[2], CLOSE[2]))
        self.assertEqual(self.tail[201:217], pack("<QQ", CLOSE[3], CLOSE[3]))
        self.assertEqual(self.tail[228:236], pack("<Q", CLOSE[4]))

    def test_empty_and_after_last(self):
        empty = segment(0, (), 4, terminal=())
        self.assertEqual(len(empty), 148 + 8 + 4 + 8 + 32)
        self.assertEqual(empty[-32:].hex(), "c867fab128efe85f0430df8992c1e0b86e6f0f30de044a1f0795853ba55b7058")
        manifest = Manifest(empty[-32:], 0, 1, terminal=())
        self.assertEqual(verify([empty], manifest), (0, 4))
        cut = ((1, b"A"),)
        changed = segment(0, (), 4, terminal=cut)
        trust = replace(manifest, root=changed[-32:], terminal=cut)
        self.assertEqual(verify([changed], trust), (0, 9))
        for terminal, reason in [(((1, b"A"), (1, b"A")), "predecessor"),
                                 (((2, b"step"),), "registry"), (((3, b"grant"),), "registry")]:
            bad = segment(0, (), 4, terminal=terminal)
            self.assertRaisesRegex(ValueError, reason, verify, [bad], replace(trust, root=bad[-32:]))

    def test_rotation_and_exact_eof(self):
        self.assertEqual(LIMIT, 4 * 3600 * 60)
        for total, widths in [(0, [0]), (1, [1]), (863999, [863999]), (864000, [864000]),
                              (864001, [864000, 1]), (1296000, [864000, 432000]),
                              (1728000, [864000, 864000])]:
            for chunk in (37, LIMIT-1, LIMIT, LIMIT+1, total+1):
                spans = ((min(chunk, total-i), False) for i in range(0, total, chunk))
                parts = list(rotate(FIRST, spans))
                self.assertEqual(parts, [(FIRST + sum(widths[:j]), n, j == len(widths)-1)
                                         for j, n in enumerate(widths)])
        for n in (1, LIMIT-1, LIMIT):
            self.assertEqual(list(rotate(0, [(n, False), (0, True)])), [(0, n, True)])
            self.assertEqual(list(rotate(0, [(n, False), (1, True)])), [(0, n, False), (n, 1, True)])
        self.assertEqual(list(rotate(MAX64-1, [(1, False)])), [(MAX64-1, 1, True)])
        self.assertRaises(ValueError, list, rotate(MAX64-1, [(1, False), (1, True)]))
        ledger = re.search(r"([\d,]+) B/s \(([\d,]+) B per full segment and ([\d,]+) B per six hours", ARCH)
        self.assertEqual([int(n.replace(",", "")) for n in ledger.groups()], [60*8, LIMIT*8, 6*3600*60*8])

    def test_high_bit_drift_even_on_no_carry(self):
        # Final values, root and all later controls agree. The first still fails.
        bad = CLOSE.copy()
        bad[1] ^= 1 << 63
        self.assertRaisesRegex(ValueError, f"closing digest {FIRST}", verify, self.parts, self.trust, bad)
        for missing in ((), self.parts[:1], self.parts[1:], self.parts[::-1], self.parts * 2):
            self.assertRaises(ValueError, verify, missing, self.trust)
        for field, wrong in (("count", 4), ("count", 2), ("segments", 1), ("root", ZERO),
                             ("epoch", 9), ("terminal", ()), ("first", FIRST+1)):
            self.assertRaises(ValueError, verify, self.parts, replace(self.trust, **{field: wrong}))

    def test_malformed_even_with_valid_seal(self):
        # Mutate the last segment, then recompute its hash and manifest root.
        # Offsets below are absolute, independent of the encoder's cursor.
        def reject(body, message):
            tail = seal(body)
            self.assertRaisesRegex(ValueError, message, verify, (self.head, tail),
                                   replace(self.trust, root=tail[-32:]))

        body = self.tail[:-32]
        for offset, reason in [
            (0, "prefix"), (8, "tuple"), (12, "tuple"), (16, "tuple"), (20, "terminal flag"),
            (24, "identity"), (32, "epoch"), (40, "identity"), (72, "checkpoint"),
            (104, "continuity"), (116, "link"), (152, "input"), (164, "registry"),
            (170, "predecessor"), (178, "input"), (186, "clock"), (187, "mask"),
            (188, "input"), (192, "input"), (196, "actor count"), (208, "closing digest"),
            (216, "pre-terminal digest"), (221, "registry"), (235, "post-terminal digest"),
        ]:
            with self.subTest(offset=offset):
                reject(body[:offset] + bytes([body[offset] ^ 128]) + body[offset+1:], reason)
        for offset in (148, 160, 166, 197, 217, 223):
            reject(body[:offset] + b"\xff"*4 + body[offset+4:], "byte cap")
        for n in (0, LIMIT+1, 0xffffffff):
            reject(body[:112] + pack("<I", n) + body[116:], "count")
        reject(body + b"\0", "trailing")
        for n in (156, 208, 209, 217, 221, 228, 235):
            reject(body[:n], "truncated")
        for n in range(len(self.tail)):
            self.assertRaises(ValueError, verify, (self.head, self.tail[:n]), self.trust)

    def test_roster_cut_is_ordered_and_starts_segment(self):
        for before in ((), ((1, b"B"),), TRACE[-1].before[::-1], TRACE[-1].before * 2):
            row = replace(TRACE[-1], before=before)
            tail = segment(2, [row], 15, self.head[-32:], TERMINAL)
            self.assertRaises(ValueError, verify, (self.head, tail), replace(self.trust, root=tail[-32:]))
        joined = segment(0, TRACE, 4, terminal=TERMINAL)
        self.assertRaisesRegex(ValueError, "mid-segment cut", verify, [joined], Manifest(joined[-32:], 3, 1))
        # A normal rotation preserves both sparse slot sequences.
        left = segment(0, TRACE[:1], 4)
        right = segment(1, TRACE[1:2], 4, left[-32:], ())
        self.assertEqual(verify([left, right], Manifest(right[-32:], 2, 2, terminal=())), (2, 4))


@dataclass(frozen=True)
class Binding:
    epoch: int
    first: int  # Sequence origin t
    c0: int  # First live source group, fixed for the epoch
    permission: int
    slots: tuple  # (slot, sequence base, primary actor, generation)


CUT = FIRST + 4
OLD = Binding(4, FIRST, FIRST, 5, ((1, 40, 11, 2), (3, 18, 33, 4)))
MID = Binding(9, CUT, CUT, 6, ((0, 12, 11, 3), (3, 90, 33, 4)))
NEW = Binding(15, CUT, CUT, 7, ((0, 30, 11, 3), (2, 25, 22, 1)))
REBOUND = Binding(16, CUT+4, CUT+4, 8, ((0, 2, 11, 3), (2, 4, 22, 1)))
RESETS = ((1, b"A"), (1, b"B"))  # Each atomic roster record includes PermissionReset.
REBIND = (1, b"rebind")


def successor(binding, control, record):
    group_start(control, binding.c0)
    for command, prior, after in ((RESETS[0], OLD, MID), (RESETS[1], MID, NEW),
                                  (REBIND, NEW, REBOUND)):
        if record == command and binding == prior and control == after.first:
            return after
    raise ValueError("reset predecessor")


@dataclass(frozen=True)
class History:
    control: int
    binding: Binding
    consumed: int
    tether: bool
    rate: int = 0
    gameplay: int = 70
    remainder: int = 19
    delay: int = 17
    allowance: int = 8
    deadlines: tuple = ()

    def image(self):
        b = self.binding
        # Keep the checksum input within the short XXH3 fixture's 96 bytes.
        detail = (pack("<QHB", b.c0, self.delay, self.allowance)
                  + b"".join(pack("<BIII", *slot) for slot in b.slots)
                  + b"".join(pack("<Q", end) for end in self.deadlines))
        return (pack("<6Q?BBB", self.control, self.gameplay, self.consumed, b.epoch, b.first,
                     b.permission, self.tether, self.rate, self.remainder, len(b.slots))
                + short_root(detail))

    def reset(self):
        require(self.binding.permission < MAX64, "permission epoch exhausted")
        return replace(self, binding=replace(self.binding, permission=self.binding.permission+1),
                       tether=False)

    def boundary(self, record, *, allow_reset=True):
        if record[0] == DELAY:
            delay = change_delay(self.control, self.binding.c0, self.delay, record[1])
            return replace(self, delay=delay)
        require(allow_reset, "mid-segment cut")
        after = successor(self.binding, self.control, record)
        clean = self.reset()
        require(clean.binding.permission == after.permission, "permission epoch")
        return replace(clean, binding=after, rate=20)

    def replay(self, row, epoch, *, consumed=None):
        # Only a segment's first control has an authenticated roster prefix.
        start = 0 if consumed is None else consumed
        state = self
        for record in row.before[start:]:
            state = state.boundary(record, allow_reset=consumed is not None)
        require(state.binding.epoch == epoch, "control epoch")
        return state.step(row)

    def step(self, row):
        require((row.index, row.gameplay, row.remainder)
                == (self.control, self.gameplay, self.remainder), "opening clock")
        offset = self.control - self.binding.first
        require(offset >= 0 and row.sources == tuple((s, base+offset)
                for s, base, _, _ in self.binding.slots), "slot sequence")
        carry, remainder = divmod(self.remainder + self.rate, 20)
        state = replace(self, control=self.control+1, gameplay=self.gameplay+carry,
                        remainder=remainder)
        # Grant and panel denote committed S3 outcomes in this fixture.
        # Playback never produces live evidence or delivers effects.
        withdrawn = (2, b"withdraw") in row.commands
        if withdrawn:
            state = replace(state, tether=False)
        for _, token in row.commands:
            if token == b"withdraw":
                continue
            elif token == b"pause":
                state = replace(state, rate=0)
            elif token == b"resume":
                state = replace(state, rate=20)
            elif token == b"panel":
                require(carry, "panel without carry")
                duration = 10 + self.delay + self.allowance
                require(duration <= 65535 and self.gameplay <= MAX64-duration, "deadline")
                state = replace(state, deadlines=state.deadlines + (self.gameplay+duration,))
            else:
                require(token == b"grant" and state.binding == NEW and not withdrawn,
                        "historical grant")
                require(carry, "grant without carry")
                state = replace(state, consumed=state.consumed+1, tether=True)
        return state


def prefix_root(terminal, records):
    # Include each record's framing but exclude the enclosing list length.
    return short_root(b"SREPLAY6/CUT" + pack("<BI", terminal, len(records)) + commands(records)[4:])


@dataclass(frozen=True)
class Anchor:
    run: int
    ordinal: int
    segment_root: bytes
    control: Optional[int]  # None denotes the terminal list.
    count: int
    prefix: bytes
    prior: Binding
    current: Binding
    state_root: bytes


def resume(part, ordinal, anchor, state, trusted, export=True):
    """Seek in a sealed segment. Only local playback can start before the list."""
    require(anchor in trusted, "untrusted anchor")
    require(ordinal == anchor.ordinal and part[-32:] == anchor.segment_root
            and short_root(b"SREPLAY6" + part[:-32]) == anchor.segment_root, "segment identity")
    r = Reader(part[:-32])
    _, _, _, _, flag, run, epoch, _, opening, first, count, _ = HEADER.unpack(r.take(HEADER.size))
    rows = [(Reader(r.blob(256)).control(), r.word(8)) for _ in range(count)]
    closing = r.word(8)
    tail = r.records(1) if flag else ()
    post = r.word(8) if flag else closing
    r.end()

    terminal = anchor.control is None
    require(run == anchor.run and ((terminal and flag and state.control == first+count)
            or (not terminal and rows and anchor.control == first == state.control)), "cursor")
    records = tail if terminal else rows[0][0].before
    n = anchor.count
    require(0 <= n <= len(records) and (n or not export), "record count")
    require(anchor.prefix == prefix_root(terminal, records[:n]), "boundary prefix")
    binding = anchor.prior
    for record in records[:n]:  # Validate descriptors only, never execute a consumed reset.
        binding = successor(binding, state.control, record)
    require(binding == anchor.current == state.binding, "binding")
    require(short_root(state.image()) == anchor.state_root, "stale state")
    if not n:
        require((xxh3_fixture(state.image()) == closing if terminal
                 else anchor.state_root == opening), "opening state")

    if terminal:
        for record in records[n:]:
            state = state.boundary(record)
    else:
        for i, (row, digest) in enumerate(rows):
            state = state.replay(row, epoch, consumed=n if i == 0 else None)
            require(xxh3_fixture(state.image()) == digest, "closing digest")
        require(xxh3_fixture(state.image()) == closing, "pre-terminal digest")
        for record in tail:
            state = state.boundary(record)
    require(xxh3_fixture(state.image()) == post, "post-terminal digest")
    return state


class HistoricalPlaybackTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Independent expected images. Withdrawal on a paused row changes the
        # digest. Both resets precede one control whose opening rate funds
        # the grant. The pause takes effect on the following control.
        cls.left = tuple(History(FIRST+i, OLD, 8, i < 3) for i in range(5))
        cls.cuts = (cls.left[-1], History(CUT, MID, 8, False, 20), History(CUT, NEW, 8, False, 20))
        cls.right = tuple(History(CUT+i, NEW, 9, True, gameplay=71) for i in range(1, 5))
        cls.head_rows = tuple(Control(FIRST+i, ((1, 40+i), (3, 18+i)),
                                      commands=((2, b"withdraw"),) if i == 2 else ()) for i in range(4))
        cls.rows = tuple(Control(CUT+i, ((0, 30+i), (2, 25+i)), RESETS if i == 0 else (),
                                 gameplay=70 + (i > 0), commands=cmd) for i, cmd in enumerate(
                                     (((2, b"pause"), (2, b"grant")), (), (), ())))

        def digests(states):
            return tuple(xxh3_fixture(s.image()) for s in states)

        def head(terminal=None):
            return frame(FIRST, short_root(cls.left[0].image()), 4, ZERO, cls.head_rows,
                         digests(cls.left), terminal, xxh3_fixture(cls.cuts[-1].image()))

        cls.head = head()
        cls.terminal = head(RESETS)
        cls.closing = digests((cls.left[-1],) + cls.right)
        cls.tail = frame(CUT, short_root(cls.left[-1].image()), 15, cls.head[-32:],
                         cls.rows, cls.closing, (), cls.closing[-1])
        # Pinned independently of the segment and state later supplied by a peer.
        cls.start = Anchor(RUN, 0, cls.head[-32:], FIRST, 0, prefix_root(False, ()),
                           OLD, OLD, short_root(cls.left[0].image()))
        cls.entries = tuple(Anchor(RUN, ordinal, part[-32:], control, n,
                                   prefix_root(control is None, RESETS[:n]), OLD,
                                   state.binding, short_root(state.image()))
                            for ordinal, part, control in ((1, cls.tail, CUT), (0, cls.terminal, None))
                            for n, state in enumerate(cls.cuts))

    def test_grant_and_panel_require_carry(self):
        opening = self.cuts[-1]
        paused = opening.replay(self.rows[0], NEW.epoch, consumed=len(RESETS))
        self.assertEqual(paused, self.right[0])
        self.assertEqual(paused.step(self.rows[1]), replace(paused, control=CUT+2))
        withdrawal = replace(self.rows[1], commands=((2, b"withdraw"),))
        self.assertEqual(paused.step(withdrawal), replace(paused, control=CUT+2, tether=False))
        for rate, remainder in ((0, 19), (1, 18)):
            state = replace(opening, rate=rate, remainder=remainder)
            for token in (b"grant", b"panel"):
                with self.subTest(rate=rate, token=token):
                    row = replace(self.rows[0], before=(), remainder=remainder, commands=((2, token),))
                    self.assertRaisesRegex(ValueError, "without carry", state.step, row)
        # Withdrawal runs first even if the grant appears earlier in the batch.
        self.assertRaisesRegex(ValueError, "historical grant", opening.step, replace(
            self.rows[0], before=(), commands=((2, b"grant"), (2, b"withdraw"))))

    def test_quarantined_anchor_and_live_activation(self):
        opening = resume(self.head, 0, self.start, self.left[0], (self.start,), export=False)
        self.assertEqual(opening, self.cuts[0])
        self.assertFalse(opening.tether)
        self.assertEqual(opening.gameplay, self.left[0].gameplay)
        start = replace(self.start, segment_root=self.terminal[-32:])
        end = resume(self.terminal, 0, start, self.left[0], (start,), export=False)
        self.assertEqual(end, self.cuts[-1])
        played = resume(self.tail, 1, self.entries[0], opening, self.entries, export=False)
        self.assertEqual(played, self.right[-1])
        for entry in self.entries:
            terminal = entry.control is None
            part = self.terminal if terminal else self.tail
            with self.subTest(terminal=terminal, consumed=entry.count):
                historical = resume(part, entry.ordinal, entry, self.cuts[entry.count],
                                    self.entries, export=bool(entry.count))
                self.assertEqual(historical, end if terminal else played)
                if terminal:
                    self.assertEqual(historical.control, CUT)
                    continue
                # Incumbent and joiner agree at J. One new common reset
                # invalidates the replayed grant and preserves its high-water.
                activated = historical.reset()
                self.assertEqual(activated, History(CUT+4, replace(NEW, permission=8),
                                                    9, False, gameplay=71))
                self.assertNotEqual(activated.reset(), activated)
                # Even with a funded carry the old permission epoch is invalid.
                self.assertRaisesRegex(ValueError, "historical grant", replace(activated, rate=20).step,
                                       Control(CUT+4, ((0, 34), (2, 29)), gameplay=71,
                                               commands=((2, b"grant"),)))
        exhausted = replace(opening, binding=replace(OLD, permission=MAX64))
        self.assertRaises(ValueError, exhausted.reset)

    def test_anchor_identity_prefix_and_state(self):
        entry, state = self.entries[1], self.cuts[1]
        self.assertEqual(entry.prefix, short_root(b"SREPLAY6/CUT" + bytes.fromhex(
            "00 01000000 0100 01000000 41")))
        self.assertNotEqual(entry.prefix, self.entries[4].prefix)
        self.assertRaisesRegex(ValueError, "record count", resume, self.tail, 1,
                               self.entries[0], self.cuts[0], self.entries)
        for field, value in (("run", RUN+1), ("ordinal", 0), ("segment_root", ZERO),
                             ("control", CUT+1), ("control", None), ("count", -1),
                             ("count", 0), ("count", 2), ("count", 3), ("prefix", ZERO),
                             ("prior", NEW), ("current", OLD), ("state_root", ZERO)):
            bad = replace(entry, **{field: value})
            with self.subTest(field=field, value=value):
                self.assertRaisesRegex(ValueError, "untrusted anchor", resume, self.tail, 1,
                                       bad, state, self.entries)
                # Even a locally pinned but internally inconsistent entry fails.
                self.assertRaises(ValueError, resume, self.tail, 1, bad, state, (bad,))
        for binding in (OLD, NEW, replace(MID, permission=5), replace(MID, first=CUT-4),
                        replace(MID, slots=((0, 13, 11, 3), MID.slots[1])),
                        replace(MID, slots=((0, 12, 11, 4), MID.slots[1]))):
            self.assertRaisesRegex(ValueError, "binding", resume, self.tail, 1, entry,
                                   replace(state, binding=binding), self.entries)
        for stale in (replace(state, consumed=7), replace(state, tether=True),
                      replace(state, delay=1), replace(state, allowance=7),
                      replace(state, deadlines=(135,)),
                      replace(state, rate=0), replace(state, remainder=0)):
            self.assertRaisesRegex(ValueError, "stale state", resume, self.tail, 1,
                                   entry, stale, self.entries)

    def test_whole_list_and_batch_are_authenticated_before_seek(self):
        for records in (RESETS[:1], RESETS[1:], RESETS[::-1], RESETS + RESETS[1:]):
            rows = (replace(self.rows[0], before=records),) + self.rows[1:]
            tail = frame(CUT, short_root(self.cuts[0].image()), 15, self.head[-32:],
                         rows, self.closing, (), self.closing[-1])
            self.assertRaisesRegex(ValueError, "segment identity", resume, tail, 1,
                                   self.entries[1], self.cuts[1], self.entries)
        # Keep the original seal and mutate an in-control command after both resets.
        changed = self.tail.replace(b"pause", b"grant")
        self.assertRaisesRegex(ValueError, "segment identity", resume, changed, 1,
                               self.entries[2], self.cuts[2], self.entries)

    def test_partial_group_cannot_reset(self):
        rebound = History(CUT+4, REBOUND, 9, False, rate=20, gameplay=71)
        for i in range(1, 5):
            # Recording may end on any row. Only row four permits a terminal rebind.
            for records in ((), (REBIND,)):
                expected = rebound if records else self.right[i-1]
                part = frame(CUT, short_root(self.cuts[0].image()), 15, self.head[-32:],
                             self.rows[:i], self.closing[:i+1], records, xxh3_fixture(expected.image()))
                start = replace(self.entries[0], segment_root=part[-32:])
                args = (part, 1, start, self.cuts[0], (start,))
                if records and i < 4:
                    self.assertRaisesRegex(ValueError, "partial group", resume, *args, export=False)
                else:
                    self.assertEqual(resume(*args, export=False), expected)

    def test_delay_change_survives_correction_and_join(self):
        # Separate step-100 openings reproduce D37's two reference deadlines.
        change = ((DELAY, pack("<HH", 17, 1)),)
        panel = ((2, b"panel"), (2, b"pause"))
        for delay, deadline in ((17, 135), (1, 119)):
            state = replace(self.cuts[-1], gameplay=100, delay=delay)
            row = replace(self.rows[0], before=(), gameplay=100, commands=panel)
            self.assertEqual(state.step(row).deadlines, (deadline,))

        # In continuous play the two openings need distinct carries. Change
        # delay while paused at CUT+4, then open at 101 with the old 135 intact.
        play = ((2, b"resume"),)
        rows = (
            replace(self.rows[0], gameplay=99),
            replace(self.rows[1], gameplay=100),
            replace(self.rows[2], gameplay=100, commands=play),
            replace(self.rows[3], gameplay=100, commands=panel),
            Control(CUT+4, ((0, 34), (2, 29)), change, gameplay=101, commands=play),
            Control(CUT+5, ((0, 35), (2, 30)), gameplay=101, commands=panel),
            Control(CUT+6, ((0, 36), (2, 31)), gameplay=102),
            Control(CUT+7, ((0, 37), (2, 32)), gameplay=102),
        )
        opening = replace(self.cuts[0], gameplay=99)
        states = (opening,) + tuple(
            History(CUT+i, NEW, 9, True, rate=20 if i in (3, 5) else 0, gameplay=step,
                    delay=17 if i <= 4 else 1,
                    deadlines=() if i < 4 else (135,) if i <= 5 else (135, 120))
            for i, step in enumerate((100, 100, 100, 101, 101, 102, 102, 102), 1))
        roots = tuple(short_root(state.image()) for state in states)
        closing = tuple(xxh3_fixture(state.image()) for state in states)
        part = frame(CUT, roots[0], NEW.epoch, ZERO, rows, closing, (), closing[-1])
        trust = Manifest(part[-32:], len(rows), 1, CUT, terminal=())
        self.assertEqual(verify([part], trust, closing, trace=rows, checkpoints=roots), (8, 15))

        # Rewind on either side of the committed change. The immutable log
        # supplies a pending change exactly once, even with gameplay paused.
        for rewind in (3, 4, 5):
            corrected = states[rewind]
            for row, expected in zip(rows[rewind:], states[rewind+1:]):
                corrected = corrected.replay(Reader(batch(row)).control(), NEW.epoch)
                self.assertEqual(corrected, expected)
        for n in (0, 1, 2):
            state = replace(self.cuts[n], gameplay=99)
            entry = replace(self.entries[n], ordinal=0, segment_root=part[-32:],
                            state_root=short_root(state.image()))
            joined = resume(part, 0, entry, state, (entry,), export=bool(n))
            self.assertEqual(joined, states[-1])
            self.assertEqual(joined.reset().deadlines, (135, 120))

    def test_delay_and_live_group_origin_survive_rotation(self):
        # Start three live rows into a startup epoch with 17 neutral controls.
        # Rotate after the first change, one row into its four-row group.
        binding = replace(OLD, first=FIRST-17)
        changes = {4: (17, 1), 8: (1, 14)}
        rows = tuple(Control(FIRST+i, ((1, 40+17+i), (3, 18+17+i)),
                             ((DELAY, pack("<HH", *changes[i])),) if i in changes else ())
                     for i in range(3, 9))
        states = tuple(History(FIRST+i, binding, 8, True, delay=delay)
                       for i, delay in enumerate((17, 17, 1, 1, 1, 1, 14), 3))
        roots = tuple(short_root(state.image()) for state in states)
        closing = tuple(xxh3_fixture(state.image()) for state in states)
        left = frame(FIRST+3, roots[0], 4, ZERO, rows[:2], closing[:3], None, None)
        right = frame(FIRST+5, roots[2], 4, left[-32:], rows[2:], closing[2:], (), closing[-1])
        trust = Manifest(right[-32:], len(rows), 2, FIRST+3, terminal=(), c0=FIRST)
        self.assertEqual(verify([left, right], trust, closing, trace=rows, checkpoints=roots),
                         (6, 4))
        state = states[0]
        for ordinal, part in enumerate((left, right)):
            anchor = Anchor(RUN, ordinal, part[-32:], state.control, 0, prefix_root(False, ()),
                            binding, binding, short_root(state.image()))
            state = resume(part, ordinal, anchor, state, (anchor,), export=False)
        self.assertEqual(state, states[-1])

    def test_invalid_delay_even_with_trusted_seal(self):
        change = (DELAY, pack("<HH", 17, 1))
        for index, records, reason in (
            (1, (change,), "partial group"),
            (4, ((DELAY, pack("<HH", 14, 1)),), "delay predecessor"),
            (4, ((DELAY, pack("<HH", 17, 18)),), "delay bound"),
            (4, ((DELAY, b"\x11\x01"),), "delay length"),
            (4, (change, change), "delay order"),
            (4, (REBIND,), "mid-segment cut"),
        ):
            with self.subTest(index=index, records=records):
                rows = list(self.rows) + [Control(CUT+4, ((0, 34), (2, 29)), gameplay=71)]
                rows[index] = replace(rows[index], before=records)
                opening = short_root(self.cuts[0].image())
                closing = self.closing + (self.closing[-1],)
                part = frame(CUT, opening, NEW.epoch, ZERO, rows, closing, (), closing[-1])
                trust = Manifest(part[-32:], len(rows), 1, CUT, terminal=())
                self.assertRaisesRegex(ValueError, reason, verify, [part], trust, closing,
                                       trace=rows, checkpoints=(opening,))
                entry = replace(self.entries[2], ordinal=0, segment_root=part[-32:])
                self.assertRaisesRegex(ValueError, reason, resume, part, 0, entry,
                                       self.cuts[2], (entry,))


if __name__ == "__main__":
    unittest.main()
