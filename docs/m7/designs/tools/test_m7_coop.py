"""Independent byte and bounded-recovery checks for the D40 design. No device timings."""

import itertools
import random
import re
import struct
import sys
import unittest
from collections import Counter
from dataclasses import dataclass, replace
from fractions import Fraction
from pathlib import Path
from typing import Optional

if __package__:
    from .experiments import network
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import network

DOC = next(Path(__file__).resolve().parents[1].glob("subsystems/*/m7-d40-*.md"))
CONTRACT = DOC.read_text(encoding="utf-8")
SOURCE = struct.Struct("<BIBBH12b")  # 3 absolute axes for each of four controls
CHANGING = struct.Struct("<BI6s12b")
ACK = struct.Struct("<BI16s")
SYMBOL = struct.Struct("<BB" + "Hbbb" * 4)
REPAIR = struct.Struct(f"<BI{SYMBOL.size}s")
DIGEST = struct.Struct("<QQ")
L = 1 << 16
FREQUENCIES = {0: 128, **{s * d: 8 for d in range(1, 9) for s in (1, -1)}}
CDF = {s: sum(list(FREQUENCIES.values())[:i]) for i, s in enumerate(FREQUENCIES)}
# One table per codec, indexed by the low byte. The last field is rank - CDF.
DECODE = tuple((symbol, frequency, offset)
               for symbol, frequency in FREQUENCIES.items() for offset in range(frequency))


def xxh3_fixture(data):
    """Unseeded XXH3-64 for the 65..96 byte checksum inputs in this fixture."""
    if not 65 <= len(data) <= 96:
        raise ValueError("outside fixture length")
    secret = bytes.fromhex(
        "b8fe6c3923a44bbe7c01812cf721ad1c ded46de9839097db7240a4a4b7b3671f "
        "cb79e64eccc0e578825ad07dccff7221 b8084674f743248ee03590e6813a264c "
        "3c2852bb91c300cb88d0658b1b532ea3 71644897a20df94e3819ef46a9deacd8"
    )
    mask = (1 << 64) - 1
    acc = len(data) * 0x9E3779B185EBCA87
    for i, offset in enumerate((0, -16, 16, -32, 32, -48)):
        a, b = struct.unpack_from("<QQ", data, offset)
        x, y = struct.unpack_from("<QQ", secret, i * 16)
        p = (a ^ x) * (b ^ y)
        acc += (p & mask) ^ (p >> 64)
    acc &= mask
    acc = ((acc ^ (acc >> 37)) * 0x165667919E3779F9) & mask
    return acc ^ (acc >> 32)


def progress_slot(version, *, suffix=b"", change=None):
    # Zone ID in text byte order. None checkpoint and empty cleared + flags
    # vectors are one zero each. Only schema 2 has the final looks vector.
    payload = bytes(range(16)) + bytes(3 + int(version == 2)) + suffix
    h = 0xCBF29CE484222325
    for byte in b"sapphire::game::Progress":
        h = ((h ^ byte) * 0x100000001B3) & ((1 << 64) - 1)
    inner = struct.pack("<4sIQIIQ", b"SPSV", 1, h, version, 0, len(payload))
    slot = bytearray(struct.pack("<4sIQIIQQ", b"SPSL", 1, 7, version, 0,
                                 len(inner) + len(payload), 0) + inner + payload)
    if change:
        slot[change[0]] = change[1]
    struct.pack_into("<Q", slot, 32, xxh3_fixture(slot[:32] + slot[40:]))
    return bytes(slot)


def parse_empty_progress(slot):
    """Read this specific postcard fixture, without sharing writer struct layouts."""
    def field(start, end):
        return int.from_bytes(slot[start:end], "little")

    if field(32, 40) != xxh3_fixture(slot[:32] + slot[40:]):
        raise ValueError("checksum")
    version = field(16, 20)
    if (slot[:4] != b"SPSL" or field(4, 8) != 1 or version not in (1, 2)
            or field(20, 24) or field(24, 32) != len(slot) - 40):
        raise ValueError("outer")
    if (slot[40:44] != b"SPSV" or field(44, 48) != 1
            or field(48, 56) != 0x5B960DC4C3C6C582 or field(56, 60) != version
            or field(60, 64) or field(64, 72) != len(slot) - 72):
        raise ValueError("inner")
    if slot[88:] != (bytes(3) if version == 1 else bytes(4)):
        raise ValueError("postcard")
    return slot[72:88]


def encode_exhaustive(residuals, trace=None):
    """Table-driven reference. Attempt all supported tails, including ties."""
    if len(residuals) != 9:
        raise ValueError("expected nine residuals")
    state = L
    out = bytearray()
    for symbol in reversed(residuals):
        if symbol not in FREQUENCIES:
            return None
        freq = FREQUENCIES[symbol]
        while state >= L * freq:
            out.append(state & 255)
            state >>= 8
        q, r = divmod(state, freq)
        state = 256 * q + CDF[symbol] + r
        if trace is not None:
            trace.append(state)
    coded = state.to_bytes(4, "little") + out[::-1]
    return coded if len(coded) < 9 else None


ZERO_TAIL = bytes.fromhex("00 00 02 00 00")  # table 1, nine zero residuals


def encode(residuals, trace=None):
    """Table 1 only. None selects the original absolute axes in raw mode."""
    if type(residuals) not in (tuple, list, bytes, bytearray):
        return encode_exhaustive(residuals, trace)
    if len(residuals) != 9:
        raise ValueError("expected nine residuals")
    if residuals[-1] not in FREQUENCIES:  # preserve immediate raw rejection
        return None
    zeros = residuals.count(0)
    # Supported tails take 5 + floor(nonzeros / 2) bytes. Unsupported
    # symbols also choose raw, so a tie needs no further range checks.
    if zeros < 2:
        if type(residuals) in (tuple, list):
            try:
                hash(tuple(residuals))
            except TypeError:  # preserve the reference's malformed-symbol order
                return encode_exhaustive(residuals, trace)
        return None
    if zeros == 9:
        return ZERO_TAIL
    state, out = L, bytearray()
    for symbol in reversed(residuals):
        if symbol == 0:
            if state >= L * 128:
                out.append(state & 255)
                state >>= 8
            state = ((state >> 7) << 8) + (state & 127)
        else:
            offset = CDF.get(symbol)
            if offset is None:
                return None
            if state >= L * 8:
                out.append(state & 255)
                state >>= 8
            state = ((state >> 3) << 8) + offset + (state & 7)
        if trace is not None:
            trace.append(state)
    return state.to_bytes(4, "little") + out[::-1]


# Nonzero residuals in {-8..-1, +1..+8} have exactly 16 values (4 bits each).
_PACKED_ENC = {s: i for i, s in enumerate((*range(-8, 0), *range(1, 9)))}
_PACKED_DEC = tuple((*range(-8, 0), *range(1, 9)))


def encode_packed(residuals, trace=None):
    """Fixed-bit 9-bit nonzero mask + 4-bit nibble codec for [-8..+8] tails.

    Requires 0 rANS state updates (no divisions, no CDF lookups, no renorm loop),
    packs any valid 9-symbol tail into 2..6 bytes (always <= rANS Table 1 and
    strictly < 9 raw bytes), and returns None on any unsupported residual.
    """
    if len(residuals) != 9:
        raise ValueError("expected nine residuals")
    mask = 0
    nibbles = 0
    shift = 9
    for i, sym in enumerate(residuals):
        if sym == 0:
            continue
        code = _PACKED_ENC.get(sym)
        if code is None:
            return None
        mask |= 1 << i
        nibbles |= code << shift
        shift += 4
    word = mask | nibbles
    byte_len = (shift + 7) // 8
    return word.to_bytes(byte_len, "little")


def decode_packed(coded):
    if not 2 <= len(coded) <= 6:
        raise ValueError("noncanonical packed tail size")
    word = int.from_bytes(coded, "little")
    mask = word & 0x1FF
    shift = 9
    out = []
    for i in range(9):
        if (mask >> i) & 1:
            out.append(_PACKED_DEC[(word >> shift) & 0xF])
            shift += 4
        else:
            out.append(0)
    if (shift + 7) // 8 != len(coded) or (word >> shift) != 0:
        raise ValueError("invalid packed tail trailing bits")
    return out


def decode(coded):
    if not 4 <= len(coded) < 9:
        raise ValueError("noncanonical size")
    state = int.from_bytes(coded[:4], "little")
    pos, decoded = 4, []
    for _ in range(9):
        if not L <= state < L * 256:
            raise ValueError("bad state")
        symbol, frequency, offset = DECODE[state & 255]
        decoded.append(symbol)
        state = (state >> 8) * frequency + offset
        while state < L:
            if pos >= len(coded):
                raise ValueError("truncated")
            state = state * 256 + coded[pos]
            pos += 1
    if pos != len(coded) or state != L:
        raise ValueError("invalid end")
    return decoded


REPEAT = struct.Struct("<BIBBH3b5s")
REPEAT_CHANGING = struct.Struct("<BI6s3b5s")


def _check_source(group, rows, stage, extension, urgent, allowed):
    """Frozen primary rows only. Epoch binding and reliable lists are separate."""
    if (type(group) is not int or not 0 <= group < 2**32 or
            type(rows) is not tuple or len(rows) != 4 or
            type(stage) is not int or not 0 <= stage < 16 or
            type(extension) is not int or not 0 <= extension < 16 or
            type(urgent) is not int or not 0 <= urgent < 16 or
            type(allowed) is not int or not 0 <= allowed < 512 or allowed & 0x140):
        raise ValueError("invalid source group, masks or StageScript allowance")
    for i, row in enumerate(rows):
        if type(row) is not tuple or len(row) != 4:
            raise ValueError("invalid source row")
        buttons, x, z, lean = row
        if (type(buttons) is not int or not 0 <= buttons < 512 or
                type(x) is not int or not -127 <= x <= 127 or
                type(z) is not int or not -127 <= z <= 127 or
                type(lean) is not int or not -127 <= lean <= 127):
            raise ValueError("invalid buttons or signed axes")
        if stage & (1 << i) and (not buttons or buttons & ~allowed or x or z or lean):
            raise ValueError("invalid StageScript primary")


def _pack_source(group, rows, stage, extension, urgent, encoder=encode, direct=True):
    """Table 1. Only for a complete, validated group in canonical control order."""
    (a, x, z, l), (b, x1, z1, l1), (c, x2, z2, l2), (d, x3, z3, l3) = rows
    repeated = direct and x == x1 == x2 == x3 and z == z1 == z2 == z3 and l == l1 == l2 == l3
    constant = a == b == c == d
    if constant:
        masks = stage | (urgent << 4)
        if repeated:
            return REPEAT.pack(1, group, masks, extension, a, x, z, l, ZERO_TAIL)
    else:
        levels = a | (b << 9) | (c << 18) | (d << 27)
        masks = (stage | (extension << 4) | (levels << 8) | (urgent << 44)).to_bytes(6, "little")
        if repeated:
            return REPEAT_CHANGING.pack(6, group, masks, x, z, l, ZERO_TAIL)
    axes = x, z, l, x1, z1, l1, x2, z2, l2, x3, z3, l3
    raw = (SOURCE.pack(0, group, masks, extension, a, *axes) if constant
           else CHANGING.pack(5, group, masks, *axes))
    residuals = [(after - before + 128) % 256 - 128 for after, before in zip(axes[3:], axes)]
    coded = encoder(residuals)
    return raw if coded is None else bytes([raw[0]+1]) + raw[1:-9] + coded


def form_source(group, rows, *, stage=0, extension=0, urgent=0, allowed=0):
    """Four immutable (buttons, X, Z, lean) primary samples for one source."""
    _check_source(group, rows, stage, extension, urgent, allowed)
    return _pack_source(group, rows, stage, extension, urgent)


def mul(a, b):
    product = 0
    while b:
        if b & 1:
            product ^= a
        a <<= 1
        if a > 255:
            a ^= 0x11D
        b >>= 1
    return product


def inv(a):
    if not a:
        raise ValueError("dependent repair equations")
    return next(i for i in range(1, 256) if mul(a, i) == 1)


def recover(equations):
    """Independent full-rank solve for the two original 22-byte symbols."""
    (a, b, x), (c, d, y) = equations
    if (not all(type(n) is int and 0 <= n <= 255 for n in (a, b, c, d))
            or not all(isinstance(row, bytes) and len(row) == SYMBOL.size for row in (x, y))):
        raise ValueError("malformed repair equation")
    scale = inv(mul(a, d) ^ mul(c, b))

    def column(left, right):
        return bytes(mul(scale, mul(left, u) ^ mul(right, v)) for u, v in zip(x, y))

    return column(d, b), column(c, a)


def lost_groups(link, p):
    """10,000 live samples. GE erasures on original and two staggered datagrams."""
    state, bad = link + 1, False
    rows = []
    for _ in range(2500):
        dropped = []
        for _ in range(3):
            dropped.append(bad)
            state = (1664525 * state + 1013904223) & 0xFFFFFFFF
            if bad:
                bad = state * 10 >= 9 * (1 << 32)
            else:
                bad = state * 10 * (100 - p) < (1 << 32) * 9 * p
        rows.append(dropped)
    return rows


def repair_opportunities(p):
    """Map each lost (seed, group) to its first sufficient (window offset, repair row)."""
    result = {}
    for seed in range(1, 13):
        rows = lost_groups(seed - 1, p)
        previous_known = True
        for i, (lost, *repairs) in enumerate(rows):
            if not lost:
                previous_known = True
                continue
            # With both columns unknown, the first repair alone cannot
            # recover either source. A later solve prices both at repair 1.
            available = [r for r in (0, 1) if not repairs[r]]
            need = 1 if previous_known else 2
            previous_known = len(available) >= need
            if previous_known:
                result[seed, i] = (0, available[need - 1])
                continue
            result[seed, i] = None  # retain unrecovered losses in denominator
            if i + 1 < len(rows):
                # Rank two from the next source and either repair, or both repairs.
                equations = [j for j, erased in enumerate(rows[i + 1]) if not erased]
                if len(equations) >= 2:
                    result[seed, i] = (1, equations[1] - 1)
    return result


class ServiceTests(unittest.TestCase):
    """Source-only synthetic trace, exact milliseconds from first sample."""

    tick = Fraction(1000, 60)
    flight = 60

    @classmethod
    def setUpClass(cls):
        cls.losses = {p: repair_opportunities(p) for p in (2, 5)}

    def arrival(self, window, repair):
        return (3 + 4 * window) * self.tick + (10, 33)[repair] + self.flight

    @staticmethod
    def service(ready, period, phase):
        # Work published at the cutoff misses this pump's closed prefix.
        return ready + period - (ready - phase) % period

    def test_seeded_rank_and_startup_denominators(self):
        for p, counts in ((2, (523, 53, 2, 0)), (5, (1337, 121, 12, 3))):
            lost = self.losses[p]
            self.assertEqual(Counter(lost.values()), Counter({
                key: n for key, n in zip(itertools.product(range(2), repeat=2), counts) if n
            }))
            self.assertIn(f"{sum(counts[2:])}/{len(lost):,}", CONTRACT)
            # The microfixture has 2,500 live groups. A separate run ending
            # after 10,000 debits from startup may cut a group in two.
            self.assertEqual(len(lost_groups(0, p)) * 4, 10_000)
            for delay, full, tail in ((14, 2496, 2), (17, 2495, 3)):
                self.assertEqual(divmod(10_000 - delay, 4), (full, tail))
                complete = sum(g < full for _, g in lost)
                first_due = sum(delay + g * 4 < 10_000 for _, g in lost)
                expected = (578, 578) if p == 2 else ((1471, 1472) if delay == 14 else (1470, 1471))
                self.assertEqual((complete, first_due), expected)
        late = {k for k, v in self.losses[5].items() if v == (1, 1)}
        self.assertEqual(late, {(4, 1071), (4, 1609), (10, 1477)})
        for seed, g in ((4, 1610), (10, 1478)):
            self.assertEqual(self.losses[5][seed, g], (0, 1))

    def test_original_deadlines_and_late_ack(self):
        arrival = self.arrival(1, 1)
        self.assertEqual(arrival, Fraction(629, 3))
        self.assertEqual(14 * self.tick - arrival, Fraction(71, 3))
        self.assertEqual(17 * self.tick - arrival - self.flight, Fraction(41, 3))
        self.assertGreater(arrival + self.flight, 16 * self.tick)
        self.assertGreater(self.arrival(1, 0) + self.flight, 14 * self.tick)
        # Even with instant dispatch and verification on return, a 30 Hz
        # receiving pump that just ran at +200 ms is already too late.
        solved = self.service(arrival, 2 * self.tick, 0)
        self.assertEqual(solved, 14 * self.tick)  # FEC must finish strictly before
        self.assertEqual(solved + self.flight - 17 * self.tick, 10)
        self.assertEqual(self.service(solved + self.flight, 2 * self.tick, 0), 300)

    def test_both_peer_phases(self):
        # Ideal timed sends. Independently sweep receiver solve/ACK and
        # sender ACK verification. The group period divides into whole
        # pumps, so each phase pair persists for the entire run.
        for p, hz, worst in (
            (2, 30, (0, 578, 2)), (2, 60, (0, 55, 0)), (2, 120, (0, 2, 0)),
            (5, 30, (3, 1473, 15)), (5, 60, (0, 136, 3)), (5, 120, (0, 15, 3)),
        ):
            counts = Counter(self.losses[p].values())
            period = Fraction(1000, hz)
            self.assertEqual(4 * self.tick % period, 0)
            phases = [period * i / 12 for i in range(12)]
            misses = []
            for rx, tx in itertools.product(phases, repeat=2):
                fec14 = ack14 = ack17 = 0
                for kind, n in counts.items():
                    solved = self.service(self.arrival(*kind), period, rx)
                    verified = self.service(solved + self.flight, period, tx)
                    fec14 += n * (solved >= 14 * self.tick)
                    ack14 += n * (verified >= 14 * self.tick)
                    ack17 += n * (verified >= 17 * self.tick)
                misses.append((fec14, ack14, ack17))
            self.assertEqual(tuple(map(min, zip(*misses))), (0, 2 if p == 2 else 15, 0), (p, hz))
            self.assertEqual(tuple(map(max, zip(*misses))), worst, (p, hz))
            # The aggregate FEC target can pass despite individual misses.
            total = len(self.losses[p])
            self.assertGreaterEqual(Fraction(total - worst[0], total), Fraction("0.9948"))

    def test_independent_transport_budget(self):
        # Example only. Four queues, each with at most a 2.5 ms wait and
        # 0.5 ms work. Include both dispatches, solve through ACK send,
        # and final ACK verification. Bounds apply to arbitrary phases.
        period, work = Fraction(5, 2), Fraction(1, 2)
        budget = period + work
        fec_max = self.arrival(1, 1) + 3 * budget
        ack_max = fec_max + self.flight + budget
        self.assertLess(fec_max, 14 * self.tick)
        self.assertLess(ack_max, 17 * self.tick)
        self.assertEqual(17 * self.tick - ack_max, Fraction(5, 3))
        # All current repairs fit even at D14. Every next-window ACK
        # misses D14 even at zero service time.
        self.assertLess(self.arrival(0, 1) + self.flight + 4 * budget, 14 * self.tick)
        for p, lost in self.losses.items():
            counts = Counter(lost.values())
            late = sum(n for k, n in counts.items()
                       if self.arrival(*k) + self.flight >= 14 * self.tick)
            self.assertEqual(late, 2 if p == 2 else 15)
            for tx, rx in itertools.product((period * i / 12 for i in range(12)), repeat=2):
                for window, repair in counts:
                    ready = (3 + 4 * window) * self.tick
                    source = self.service(ready, period, tx) + work
                    sent = self.service(source + (10, 33)[repair], period, tx) + work
                    solved = self.service(sent + self.flight, period, rx) + work
                    verified = self.service(solved + self.flight, period, tx) + work
                    self.assertLessEqual(solved, fec_max)
                    self.assertLessEqual(verified, ack_max)
                    self.assertEqual(verified >= 14 * self.tick, bool(window))


@dataclass(frozen=True)
class Slot:
    generation: int
    dependency: tuple[str, int]

    @classmethod
    def image(cls, n):
        # In this fixture each integer uniquely identifies a sealed frame
        # and its single (content-addressed name, expected bytes) root.
        return cls(n, (f"d{n}", n))


@dataclass(frozen=True)
class Damaged:
    """A present frame classified by an independent checksum reader.

    Preserve the exact bytes. An absent path, unknown value or intact
    frame with a different identity cannot provide this evidence.
    """
    image: bytes


def valid_damage(value):
    return type(value) is Damaged and type(value.image) is bytes and bool(value.image)


@dataclass(frozen=True)
class Done:
    transaction: int
    floor: int
    pair: tuple[Slot, Slot]
    target: str
    repair: Optional[Damaged] = None


@dataclass(frozen=True)
class Prepare:
    previous: Done
    protected: str
    target: str
    transaction: int
    candidate: Slot
    repair: Optional[Damaged] = None

    @property
    def preimage(self):
        pair = list(self.previous.pair)
        if self.repair is not None:
            pair["AB".index(self.target)] = self.repair
        return tuple(pair)

    @property
    def archive_entry(self):
        if self.repair is not None:
            return self.target, self.repair
        if self.previous.target == self.target:  # intact higher frame, failed dependency
            return self.target, self.previous.floor
        return None

    @property
    def replacement(self):
        pair = list(self.previous.pair)
        pair["AB".index(self.target)] = self.candidate
        return tuple(pair)

    @property
    def result(self):
        return Done(self.transaction, self.candidate.generation, self.replacement, self.target,
                    self.repair)


def valid_slot(slot):
    # Python equality alone admits True for 1 and 2.0 for 2.
    return (type(slot) is Slot and type(slot.generation) is int
            and 0 <= slot.generation < 1 << 64
            and type(slot.dependency) is tuple and len(slot.dependency) == 2
            and type(slot.dependency[0]) is str and type(slot.dependency[1]) is int
            and slot == Slot.image(slot.generation))


def valid_done(record):
    if (type(record) is not Done or type(record.transaction) is not int or record.transaction <= 0
            or type(record.pair) is not tuple or len(record.pair) != 2
            or not all(map(valid_slot, record.pair))
            or type(record.target) is not str or record.target not in ("A", "B")
            or type(record.floor) is not int
            or not (record.repair is None or valid_damage(record.repair))):
        return False
    target = "AB".index(record.target)
    return record.floor == record.pair[target].generation > record.pair[1 - target].generation


def valid_intent(record):
    return (type(record) is Prepare and valid_done(record.previous)
            and type(record.protected) is str and type(record.target) is str
            and (record.protected, record.target) in (("A", "B"), ("B", "A"))
            and type(record.transaction) is int and record.transaction > record.previous.transaction
            and valid_slot(record.candidate)
            and (record.repair is None or valid_damage(record.repair))
            and record.candidate.generation == record.previous.floor + 1)


class StoreModel:
    """One store, distinct directory entries, one immutable dependency per generation.

    A failed barrier can leave a visible rename without durable publication.
    A restart loses the writer's proof. A power cut also discards volatile state.
    """

    def __init__(self):
        initial = Done(1, 1, (Slot.image(1), Slot.image(0)), "A")
        self.stable = dict(A=1, B=0, d0=0, d1=1, journal=("DONE", initial))
        self.visible = self.stable.copy()
        self.transactions = itertools.count(2)
        self.proven = True
        self.writes = []
        self.acked = {1}
        # The caller can lose or present the wrong receipt. Model the
        # independent issuer's equality check, never a recovery source.
        self.receipt = self._issued = initial

    def issued(self, record):
        return valid_done(record) and record == self._issued

    def restart(self, power=False):
        self.proven = False
        if power:
            self.visible = self.stable.copy()

    def publish(self, key, value, fault):
        # Every invocation stages a fresh copy. Failure before rename leaves
        # the target untouched. A failed parent sync may roll back on power loss.
        self.writes.append((key, value))
        if fault == (key, "file") or fault == (key, "verify"):
            raise OSError
        self.visible[key] = value
        if fault == (key, "dir"):
            raise OSError
        self.stable[key] = value

    def pair(self):
        result = []
        for key in "AB":
            value = self.visible.get(key)
            if type(value) is int and 0 <= value < 1 << 64:
                result.append(Slot.image(value))
            elif valid_damage(value):
                result.append(value)
            else:
                raise ValueError("invalid pair")
        return tuple(result)

    def archive(self):
        rows = self.visible.get("archive", ())
        if (type(rows) is not tuple or len(rows) > 2
                or any(type(row) is not tuple or len(row) != 2 or type(row[0]) is not str
                       or row[0] not in ("A", "B") or not (valid_damage(row[1])
                       or type(row[1]) is int and 0 <= row[1] < 1 << 64) for row in rows)):
            raise ValueError("invalid archive")
        return rows

    def has_dependency(self, slot):
        name, expected = slot.dependency
        return type(self.visible.get(name)) is int and self.visible[name] == expected

    def complete(self, key, slot):
        return (type(self.visible.get(key)) is int and self.visible[key] == slot.generation
                and self.has_dependency(slot))

    def select(self, done):
        # First maximum wins A on a tie. Check dependency bytes even for DONE.
        # B0 in the bootstrap pair is a placeholder, never a save.
        usable = [key for key, slot in zip("AB", done.pair)
                  if slot.generation and self.complete(key, slot)]
        if not usable:
            raise ValueError("incomplete closure")
        return max(usable, key=self.visible.get)

    def journal(self):
        entry = self.visible.get("journal")
        if type(entry) is tuple and len(entry) == 2 and type(entry[0]) is str:
            phase, record = entry
            if ((phase == "DONE" and valid_done(record))
                    or (phase == "PREPARE" and valid_intent(record))):
                return entry
        raise ValueError("invalid journal")

    def confirmed(self):
        phase, record = self.journal()
        if (phase != "DONE" or not self.issued(self.receipt) or self.receipt != record
                or any(actual != expected and not valid_damage(actual)
                       for actual, expected in zip(self.pair(), record.pair))):
            raise ValueError("unconfirmed pair")
        self.select(record)  # Require a complete surviving closure even for collection.
        return record

    def retry(self):
        # Retain the full immutable plan with the retry bytes. Once the target
        # has changed, the live pair cannot prove which frame it replaced.
        intent = self.visible.get("redo")
        if not valid_intent(intent):
            raise ValueError("invalid retry data")
        if self.receipt is None:
            # PREPARE and redo can agree with each other on a future plan.
            # Verify the embedded predecessor or the already issued result.
            if not self.issued(intent.previous) and not self.issued(intent.result):
                raise ValueError("unverified retry lineage")
        elif not self.issued(self.receipt) or self.receipt != intent.previous:
            raise ValueError("unexpected predecessor")
        if self.pair() not in (intent.preimage, intent.replacement):
            raise ValueError("unexpected pair")
        if intent.archive_entry is not None and intent.archive_entry not in self.archive():
            raise ValueError("missing repair archive")
        if self.select(intent.previous) != intent.protected:
            raise ValueError("unexpected protected slot")
        return intent

    def save(self, n, fault=None, *, supported=True):
        if not self.proven:
            raise BlockingIOError
        if supported is not True:
            raise OSError("unsupported volume")
        previous = self.confirmed()
        protected = self.select(previous)
        target = "B" if protected == "A" else "A"
        floor = max(previous.floor, *(s.generation for s in previous.pair))
        if floor >= (1 << 64) - 1:
            raise OverflowError
        if type(n) is not int or n != floor + 1:
            raise ValueError("wrong generation")
        damage = self.visible[target] if valid_damage(self.visible[target]) else None
        intent = Prepare(previous, protected, target, next(self.transactions), Slot.image(n), damage)
        self.proven = False
        entry = intent.archive_entry
        if entry is not None:
            # Model the two-entry forensic ring as one strictly replaced file.
            archive = self.archive()
            if entry not in archive:
                archive = (*archive[-1:], entry)
            self.publish("archive", archive, fault)
            if (self.archive() != archive or self.pair() != intent.preimage
                    or self.confirmed() != previous or self.select(previous) != protected):
                raise ValueError("changed during archive")
        self.publish("redo", intent, fault)
        if fault == ("redo", "semantic"):
            raise ValueError("trial restore")
        if self.confirmed() != previous or self.retry() != intent:
            raise ValueError("stale validation")
        self.publish("journal", ("PREPARE", intent), fault)
        self.finish(intent, fault)

    def read_protected(self):
        # A verified receipt binds both exact members. A different journal
        # cannot veto a complete survivor or substitute its own predecessor.
        if self.issued(self.receipt):
            return self.visible[self.select(self.receipt)]

        # Without that proof, a non-target member alone cannot bind a
        # transaction. Require the entire observed pair and never read the
        # pending candidate. A missing journal permits only a replacement
        # independently identified by redo.
        pair = self.pair()
        try:
            phase, record = self.journal()
        except ValueError:
            phase, record = "REDO", self.visible.get("redo")
            if not valid_intent(record):
                raise
        if phase == "DONE":
            if pair != record.pair:
                raise ValueError("unexpected pair")
            key = "B" if record.target == "A" else "A"
            slot = record.pair["AB".index(key)]
        else:
            # A future PREPARE could name this pending candidate as its
            # protected predecessor. Require corroboration before replacement.
            if pair != record.replacement and (phase != "PREPARE" or self.retry() != record):
                raise ValueError("unexpected pair or intent")
            key = record.protected
            slot = record.previous.pair["AB".index(key)]
        if not slot.generation or not self.complete(key, slot):
            raise ValueError("incomplete closure")
        return slot.generation

    def recover(self, fault=None):
        self.proven = False
        phase, record = self.journal()
        if phase == "PREPARE":
            if self.retry() != record:
                raise ValueError("retry mismatch")
            self.publish("journal", (phase, record), fault)
            self.finish(record, fault)
        else:
            self.done(record, fault)

    def finish(self, intent, fault):
        def check_intent():
            if self.journal() != ("PREPARE", intent) or self.retry() != intent:
                raise ValueError("retry mismatch")

        check_intent()
        self.publish(*intent.candidate.dependency, fault)
        check_intent()
        if not self.has_dependency(intent.candidate):
            raise ValueError("incomplete closure")
        self.publish(intent.target, intent.candidate.generation, fault)
        self.done(intent.result, fault, intent)

    def done(self, record, fault, intent=None):
        pending = not self.issued(self.receipt) or self.receipt != record
        # Only a previously acknowledged DONE can reconcile a damaged
        # member. Keep even that member byte-identical across the barrier.
        guard = record.pair if pending else self.pair()

        def verify(expected):
            if self.journal() != expected or self.pair() != guard:
                raise ValueError("unexpected journal or pair")
            if not pending:
                if self.confirmed() != record:
                    raise ValueError("changed completion receipt")
                return
            if self.retry().result != record:
                raise ValueError("retry mismatch")
            if not all(self.complete(k, slot) for k, slot in zip("AB", record.pair)):
                raise ValueError("incomplete closure")

        verify(("PREPARE", intent) if intent is not None else ("DONE", record))
        self.publish("journal", ("DONE", record),
                     ("journal", fault[1]) if fault and fault[0] == "retire" else None)
        verify(("DONE", record))
        if pending:
            self.acked.add(record.pair["AB".index(record.target)].generation)
            self.receipt = self._issued = record
        self.proven = True

    def collect(self):
        if not self.proven:
            raise BlockingIOError
        done = self.confirmed()
        live = {slot.dependency[0] for slot in done.pair}
        for key in list(self.visible):
            if key == "redo" or (key.startswith("d") and key not in live):
                del self.visible[key]
                self.stable.pop(key, None)


class PublicationTests(unittest.TestCase):
    def test_legacy_start_and_opaque_flags(self):
        saved_zone, start = "ward", ("market", ("court",))
        saved_flags = [(10, 0), (11, -3), (42, 7)]
        known = {10, 11}

        def run_start(zone, progress):
            if saved_zone != zone:
                return None
            return start, [(k, n) for k, n in progress["flags"] if k in known and n != 0]

        progress = dict(flags=saved_flags, looks=[])
        self.assertIsNone(run_start("court", progress))
        self.assertEqual(run_start("ward", progress), (start, [(11, -3)]))
        dressed = dict(progress, looks=[("heroine", "dusk")])
        self.assertEqual(run_start("ward", progress), run_start("ward", dressed))
        # A new value may replace active gameplay state while leaving opaque
        # flags in the imported save and out of the recorded RunStart.
        rewritten = {k: n for k, n in saved_flags if k not in known}
        rewritten.update({11: 9})
        self.assertEqual(rewritten, {11: 9, 42: 7})

    def test_legacy_write_during_interrupted_first_import(self):
        def old_target(slots):
            # M6 refuses an intact future frame anywhere in the pair.
            if any(fmt > 1 for _, fmt, _ in slots.values()):
                raise ValueError("newer")
            return "B" if slots["A"][0] > slots["B"][0] else "A"

        legacy = {"A": (1, 1, "old"), "B": (2, 1, "selected")}
        staged = (1, 2, legacy["B"][2])
        for newer in "AB":
            mixed = dict(legacy, **{newer: staged})
            with self.assertRaises(ValueError):
                old_target(mixed)
        # M6 cannot see the interrupted PREPARE in the isolated destination.
        dest = {"prepare": staged}
        legacy[old_target(legacy)] = (3, 1, "later legacy save")
        dest["A"] = dest.pop("prepare")
        self.assertEqual((dest["A"][2], legacy["A"][2]), ("selected", "later legacy save"))
        del dest["A"]  # damage cannot trigger a cross-store fallback
        self.assertIsNone(dest.get("A") or dest.get("B"))

    def test_m6_outer_guard_requires_whole_frame(self):
        # Deliberately synthetic: M6 checks these fields before deciding
        # format compatibility. It never needs to parse a v2 section.
        def refused(data):
            magic, fmt, _, schema, _, size, checksum = struct.unpack_from("<4sIQIIQQ", data)
            whole = (magic == b"SPSL" and len(data) == 40 + size
                     and checksum == xxh3_fixture(data[:32] + data[40:]))
            return whole and (fmt != 1 or schema > 2)

        legacy = progress_slot(2)
        future = progress_slot(2, change=(4, 2))
        for pair in ((legacy, future), (future, legacy)):
            self.assertTrue(any(map(refused, pair)))
        damaged = future[:-1] + bytes([future[-1] ^ 1])
        self.assertFalse(any(map(refused, (legacy, damaged))))

    def test_release_authority_survives_reopen(self):
        # Both signatures and protected extra files are valid in every case.
        # Mount metadata is patchable. Its declared simulation digest must
        # independently match the resolved assets and this build's allowance.
        def accepts(build, namespace, declared, resolved):
            return namespace == 7 and build >= 12 and resolved == declared == "sim1"

        self.assertTrue(accepts(12, 7, "sim1", "sim1"))
        self.assertFalse(accepts(11, 7, "sim1", "sim1"))  # downgrade
        self.assertFalse(accepts(12, 6, "sim1", "sim1"))
        self.assertFalse(accepts(12, 7, "sim2", "sim2"))  # unapproved change
        self.assertFalse(accepts(12, 7, "sim1", "sim2"))  # hidden override

    def test_late_damage_and_stale_transactions(self):
        # Slot tuples stand for (content digest, verified generation, dependency root).
        # A captured publish guard includes both, even when only one is playable.
        a1, b2 = ("a", 1, "ra"), ("b", 2, "rb")
        damaged = ("broken", None, None)
        captured = ("local", "tx2", a1, b2)

        def next_generation(pair, certified_floor):
            floor = max(certified_floor, *(generation or 0 for _, generation, _ in pair))
            if floor >= (1 << 64) - 1:
                raise OverflowError
            return floor + 1

        self.assertEqual(next_generation((a1, damaged), 0), 2)  # unsafe reuse
        self.assertEqual(next_generation((a1, damaged), 2), 3)
        self.assertEqual(next_generation((a1, ("closed but bad", 4, "r4")), 2), 5)
        with self.assertRaises(OverflowError):
            next_generation((a1, damaged), (1 << 64) - 1)
        for current in (("restored", "tx2", a1, b2), ("local", "tx3", a1, b2),
                        ("local", "tx2", damaged, b2),
                        ("local", "tx2", a1, ("b", 2, "other"))):
            self.assertEqual(current[-1][1], captured[-1][1])
            self.assertNotEqual(current, captured)

    def test_preflight_precedes_intent(self):
        store = StoreModel()
        initial = store.stable["journal"]
        with self.assertRaises(OSError):
            store.save(2, supported=False)
        self.assertFalse(store.writes)
        with self.assertRaises(ValueError):
            store.save(2, ("redo", "semantic"))
        self.assertEqual(store.stable["journal"], initial)
        self.assertEqual(store.read_protected(), 1)

    def test_second_write_before_power_loss(self):
        for key, step in itertools.product(("redo", "journal", "d2", "B", "retire"),
                                           ("file", "verify", "dir")):
            with self.subTest(target=key, fault=step):
                store = StoreModel()
                with self.assertRaises(OSError):
                    store.save(2, (key, step))
                store.restart()
                if (key, step) == ("B", "dir"):
                    self.assertEqual((store.visible["B"], store.stable["B"]), (2, 0))
                    # GC based on visible slots alone would discard d0 here.
                    before = store.writes.count(("B", 2))
                    with self.assertRaises(OSError):
                        store.recover(("B", "dir"))
                    self.assertEqual(store.writes.count(("B", 2)), before + 1)
                with self.assertRaises(BlockingIOError):
                    store.save(3)
                with self.assertRaises(BlockingIOError):
                    store.collect()
                self.assertEqual(store.acked, {1})
                store.restart(power=True)
                for slot in "AB":
                    n = store.visible[slot]
                    self.assertEqual(store.visible[f"d{n}"], n)
                prepared = key in {"d2", "B", "retire"}
                store.recover()
                self.assertEqual(store.visible["B"], 2 if prepared else 0)
                if not prepared:
                    store.save(2)
                store.save(3)
                store.collect()
                store.restart(power=True)
                self.assertEqual((store.visible["A"], store.visible["B"]), (3, 2))
                self.assertEqual((store.visible["d3"], store.visible["d2"]), (3, 2))

    def test_redo_required_even_when_new_slot_is_visible(self):
        store = StoreModel()
        with self.assertRaises(OSError):
            store.save(2, ("B", "dir"))
        store.restart()
        del store.visible["redo"]
        with self.assertRaises(ValueError):
            store.recover()
        self.assertEqual(store.read_protected(), 1)
        with self.assertRaises(BlockingIOError):
            store.collect()
        del store.visible["d1"]
        with self.assertRaises(ValueError):
            store.read_protected()

    def assert_fenced(self, store):
        store.restart()
        before = (store.writes.copy(), store.visible.copy(), store.stable.copy(),
                  store.acked.copy(), store.receipt)
        self.assertRaises(ValueError, store.recover)
        self.assertRaises(BlockingIOError, store.collect)
        self.assertRaises(BlockingIOError, store.save, 3)
        self.assertEqual(store.read_protected(), store.receipt.floor)
        self.assertEqual((store.writes, store.visible, store.stable, store.acked, store.receipt),
                         before)

    def test_malformed_prepare_cannot_redirect_a_retry(self):
        for cut in (("d2", "file"), ("B", "dir")):
            store = StoreModel()
            self.assertRaises(OSError, store.save, 2, cut)
            _, intent = store.visible["journal"]
            prior = intent.previous
            for bad in (replace(intent, target=intent.protected),
                        replace(intent, protected="B", target="A"),
                        replace(intent, target="AB"),
                        replace(intent, transaction=2.0),
                        replace(intent, previous=replace(prior, floor=True)),
                        replace(intent, previous=replace(prior, transaction=8)),
                        replace(intent, previous=replace(prior, pair=prior.pair[:1])),
                        replace(intent, candidate=Slot(2, ("d1", 2))),
                        replace(intent, candidate=Slot(2, ("d2", 2.0)))):
                with self.subTest(cut=cut, bad=bad):
                    store.visible["journal"] = ("PREPARE", bad)
                    self.assert_fenced(store)

    def test_retry_must_bind_the_old_pair_and_exact_successor(self):
        store = StoreModel()
        store.save(2)
        self.assertRaises(OSError, store.save, 3, ("A", "dir"))
        _, intent = store.visible["journal"]
        # A3 has replaced A1. The observed A3/B2 alone cannot rule out A0/B2.
        prior = replace(intent.previous, pair=(Slot.image(0), Slot.image(2)))
        store.visible["journal"] = ("PREPARE", replace(intent, previous=prior))
        self.assert_fenced(store)
        for bad in (replace(intent, previous=prior), replace(intent, transaction=2),
                    replace(intent, candidate=Slot.image(4))):
            with self.subTest(bad=bad):
                store.visible.update(journal=("PREPARE", bad), redo=bad,
                                     A=bad.candidate.generation)
                self.assert_fenced(store)

    def test_pending_done_requires_exact_journal_and_retry_data(self):
        store = StoreModel()
        self.assertRaises(OSError, store.save, 2, ("retire", "dir"))
        _, done = store.visible["journal"]
        intent = store.visible["redo"]
        for entry in (None, ("UNKNOWN", done), ("PREPARE", done), ("DONE", intent),
                      ("DONE", done, None), ("DONE", replace(done, floor=0)),
                      ("DONE", replace(done, floor=2.0)), ("DONE", replace(done, target="A")),
                      ("DONE", replace(done, transaction=3)),
                      ("DONE", replace(done, pair=(Slot(True, ("d1", 1)), Slot.image(2))))):
            with self.subTest(entry=entry):
                store.visible["journal"] = entry
                self.assert_fenced(store)
        store.visible["journal"] = ("DONE", done)
        for bad in (None, replace(intent, transaction=3), replace(intent, candidate=Slot.image(4))):
            with self.subTest(redo=bad):
                store.visible["redo"] = bad
                self.assert_fenced(store)
        store.visible["redo"] = intent
        store.receipt = None  # lost predecessor receipt, full retry proof still present
        store.recover()
        self.assertEqual(store.acked, {1, 2})
        store.collect()
        store.stable["d2"] = -1
        store.restart(power=True)
        store.recover()  # acknowledged before damage, redo already reclaimed
        self.assertEqual(store.read_protected(), 1)

    def test_alternate_journal_cannot_redirect_or_hide_a_receipted_survivor(self):
        for n in (3, 4):
            target = "A" if n == 3 else "B"
            other = StoreModel()
            for i in range(2, n-1):
                other.save(i)
            stale = other.visible["journal"]
            other.save(n-1)
            other.save(n)
            other.save(n+1)
            # The future transaction treats the pending n as already safe.
            future = other.visible["journal"]
            plan = ("PREPARE", other.visible["redo"])
            for cut, journal in itertools.product(((target, "dir"), ("retire", "file"),
                                                   ("retire", "dir")), (stale, future, plan)):
                with self.subTest(n=n, cut=cut, journal=journal):
                    store = StoreModel()
                    for i in range(2, n):
                        store.save(i)
                    self.assertRaises(OSError, store.save, n, cut)
                    store.visible["journal"] = journal
                    self.assert_fenced(store)
                    self.assertNotIn(n, store.acked)
                    receipt = store.receipt
                    store.receipt = None
                    self.assertRaises(ValueError, store.read_protected)
                    store.receipt = receipt
                    del store.visible[f"d{n-1}"]
                    self.assertRaises(ValueError, store.read_protected)
                    store.restart(power=True)
                    self.assertEqual(store.read_protected(), n-1)
                    store.recover()
                    self.assertEqual(store.read_protected(), n)

    def test_visibility_alone_cannot_supply_a_completion_receipt(self):
        store = StoreModel()
        store.save(2)
        self.assertRaises(OSError, store.save, 3, ("retire", "dir"))
        done = store.visible["journal"][1]
        for unissued in (done, replace(done, transaction=99),
                         replace(done, pair=(Slot.image(3), Slot.image(1))),
                         replace(done, floor=3.0)):
            with self.subTest(receipt=unissued):
                store.receipt = unissued
                before = store.writes.copy()
                self.assertEqual(store.read_protected(), 2)
                self.assertRaises(ValueError, store.recover)
                self.assertEqual(store.writes, before)
                self.assertEqual(store.acked, {1, 2})
                self.assertRaises(BlockingIOError, store.collect)
        store.receipt = None
        store.visible["A"] = 77
        self.assertRaises(ValueError, store.read_protected)
        del store.visible["journal"]
        self.assertRaises(ValueError, store.read_protected)
        store.visible["A"] = 3
        self.assertEqual(store.read_protected(), 2)  # exact replacement in redo
        del store.visible["redo"]
        self.assertRaises(ValueError, store.read_protected)

    def test_matching_future_intent_and_redo_cannot_skip_a_completion(self):
        for n in (2, 3):
            target = "B" if n == 2 else "A"
            store, future = StoreModel(), StoreModel()
            for i in range(2, n):
                store.save(i)
                future.save(i)
            self.assertRaises(OSError, store.save, n, (target, "dir"))
            future.save(n)
            future.save(n+1)
            foreign = future.visible["redo"]
            self.assertEqual(store.pair(), foreign.preimage)
            store.restart()
            store.receipt = None
            store.visible.update(journal=("PREPARE", foreign), redo=foreign)
            before = store.writes.copy()
            self.assertRaises(ValueError, store.read_protected)
            self.assertRaises(ValueError, store.recover)
            self.assertRaises(BlockingIOError, store.collect)
            self.assertEqual(store.writes, before)
            self.assertEqual(store.acked, set(range(1, n)))
            store.restart(power=True)
            self.assertEqual(store.read_protected(), n-1)
            store.recover()
            self.assertEqual(store.read_protected(), n)
            store.receipt = None  # result issued, but its local receipt was lost
            store.restart()
            self.assertEqual(store.read_protected(), n-1)
            store.recover()
            self.assertEqual(store.read_protected(), n)

    def test_read_only_evidence_at_all_publication_cuts(self):
        for n in (2, 3, 4):
            target = "B" if n % 2 == 0 else "A"
            for key, step, power in itertools.product(
                    ("redo", "journal", f"d{n}", target, "retire"),
                    ("file", "verify", "dir"), (False, True)):
                with self.subTest(n=n, key=key, step=step, power=power):
                    store = StoreModel()
                    for i in range(2, n):
                        store.save(i)
                    self.assertRaises(OSError, store.save, n, (key, step))
                    store.restart(power=power)
                    before = (store.writes.copy(), store.visible.copy(), store.stable.copy())
                    self.assertEqual(store.read_protected(), n-1)
                    store.receipt = None
                    # Before PREPARE is visible only the older DONE remains.
                    # Its own target is unproven if we lose the receipt.
                    prior = key == "redo" or key == "journal" and (step != "dir" or power)
                    expected = n-2 if prior else n-1
                    if expected:
                        self.assertEqual(store.read_protected(), expected)
                    else:
                        self.assertRaises(ValueError, store.read_protected)  # no B0 save
                    self.assertNotIn(n, store.acked)
                    self.assertRaises(BlockingIOError, store.collect)
                    self.assertEqual((store.writes, store.visible, store.stable), before)

    def test_lost_receipt_keeps_pending_done_target_out_of_read_only_recovery(self):
        for n in (2, 3):
            with self.subTest(candidate=n):
                store = StoreModel()
                if n == 3:
                    store.save(2)
                self.assertRaises(OSError, store.save, n, ("retire", "dir"))
                store.restart()
                store.receipt = None
                self.assertEqual(store.read_protected(), n - 1)
                self.assertNotIn(n, store.acked)
                del store.visible[f"d{n - 1}"]
                self.assertRaises(ValueError, store.read_protected)
                store.visible[f"d{n - 1}"] = n - 1
                del store.visible["redo"]
                self.assertRaises(ValueError, store.recover)
                self.assertEqual(store.read_protected(), n - 1)
                store.restart(power=True)
                self.assertEqual(store.read_protected(), n - 1)
                store.recover()
                self.assertIn(n, store.acked)
                self.assertEqual(store.read_protected(), n)

    def test_recheck_evidence_after_each_barrier(self):
        for cut, damaged in itertools.product(("PREPARE", "d2", "B", "DONE"), ("journal", "redo")):
            with self.subTest(cut=cut, damaged=damaged):
                class DamagedStore(StoreModel):
                    def publish(self, key, value, fault):
                        super().publish(key, value, fault)
                        if (value[0] if key == "journal" else key) == cut:
                            self.visible.pop(damaged)
                            self.last_safe_write = len(self.writes)

                store = DamagedStore()
                self.assertRaises(ValueError, store.save, 2)
                self.assertEqual(len(store.writes), store.last_safe_write)
                self.assertEqual(store.acked, {1})
                self.assert_fenced(store)

    def test_visible_done_cannot_ack_a_damaged_candidate(self):
        for n, missing in itertools.product((2, 3), (False, True)):
            with self.subTest(candidate=n, missing=missing):
                store = StoreModel()
                if n == 3:
                    store.save(2)
                self.assertRaises(OSError, store.save, n, ("retire", "dir"))
                store.restart()
                self.assertEqual(store.visible["journal"][0], "DONE")
                self.assertEqual(store.stable["journal"][0], "PREPARE")
                redo = store.stable["redo"]
                for image in (store.visible, store.stable):
                    if missing:
                        del image[f"d{n}"]
                    else:
                        image[f"d{n}"] = -1
                self.assertEqual(store.read_protected(), n - 1)
                before = store.writes.copy()
                self.assertRaisesRegex(ValueError, "incomplete closure", store.recover)
                self.assertRaises(BlockingIOError, store.collect)
                self.assertRaises(BlockingIOError, store.save, n + 1)
                self.assertEqual(store.writes, before)
                self.assertNotIn(n, store.acked)

                # Power loss exposes the original intent. Redo must survive
                # even a second failed retirement after replay repairs dN.
                store.restart(power=True)
                self.assertEqual(store.visible["redo"], redo)
                self.assertRaises(OSError, store.recover, ("retire", "dir"))
                self.assertNotIn(n, store.acked)
                store.restart()
                store.recover()
                self.assertIn(n, store.acked)
                store.collect()
                store.restart(power=True)
                self.assertEqual(store.read_protected(), n)
                self.assertNotIn("redo", store.visible)

    def test_confirmed_late_damage_keeps_the_generation_floor(self):
        store = StoreModel()
        store.save(2)
        receipt = store.receipt
        store.stable["d2"] = -1
        store.restart(power=True)
        # A different transaction could have staged identical bytes.
        for unproven in (None, Done(99, 2, receipt.pair, "B")):
            store.receipt = unproven
            self.assertRaises(ValueError, store.recover)
            self.assertRaises(BlockingIOError, store.collect)
            self.assertEqual(store.read_protected(), 1)
        store.receipt = receipt
        store.recover()
        self.assertEqual(store.stable["journal"][1].floor, 2)
        self.assertRaises(ValueError, store.save, 2)
        store.save(3)
        self.assertEqual(store.stable["archive"], (("B", 2),))
        self.assertEqual((store.stable["A"], store.stable["B"]), (1, 3))

    @staticmethod
    def damaged_frame(key="B"):
        store = StoreModel()
        store.save(2)
        store.collect()
        store.stable[key] = Damaged(b"checksum failure " + key.encode())
        store.restart(power=True)
        return store

    def test_late_frame_damage_rotates_only_the_failed_member(self):
        for target, protected, good in (("B", "A", 1), ("A", "B", 2)):
            for cut, step, power in itertools.product(
                    ("archive", "redo", "journal", "d3", target, "retire"),
                    ("file", "verify", "dir"), (False, True)):
                with self.subTest(target=target, cut=cut, step=step, power=power):
                    store = self.damaged_frame(target)
                    frame = store.visible[target]
                    self.assertEqual(store.read_protected(), good)
                    store.recover()
                    self.assertRaises(ValueError, store.save, 2)
                    self.assertRaises(OSError, store.save, 3, (cut, step))
                    self.assertEqual(store.read_protected(), good)
                    self.assertNotIn(3, store.acked)
                    self.assertRaises(BlockingIOError, store.collect)
                    store.restart(power=power)
                    if cut in ("archive", "redo", "journal"):
                        self.assertEqual(store.visible[target], frame)
                    receipt, store.receipt = store.receipt, None
                    prior = cut in ("archive", "redo") or (
                        cut == "journal" and (step != "dir" or power))
                    if prior:
                        # The damaged pair cannot substantiate the old DONE.
                        self.assertRaises(ValueError, store.read_protected)
                    else:
                        self.assertEqual(store.read_protected(), good)
                    store.receipt = receipt
                    store.recover()
                    if 3 not in store.acked:  # interrupted before durable intent
                        self.assertEqual(store.receipt.floor, 2)
                        store.save(3)
                    store.collect()
                    store.restart(power=True)
                    store.recover()
                    self.assertEqual(store.stable["archive"], ((target, frame),))
                    self.assertEqual(store.stable[protected], good)
                    self.assertEqual(store.stable[target], 3)
                    self.assertEqual(store.read_protected(), 3)
                    self.assertEqual(store.acked, {1, 2, 3})

    def test_missing_foreign_and_unproven_frames_never_rotate(self):
        for bad in (None, False, 2.0, -1, 77, Damaged(b""), Damaged(bytearray(b"stale"))):
            store = self.damaged_frame()
            store.visible["B"] = bad
            if bad is None:
                self.assertRaises(ValueError, store.recover)
                del store.visible["B"]
            store.visible["d77"] = 77
            before = store.writes.copy()
            self.assertRaises(ValueError, store.recover)
            self.assertRaises(BlockingIOError, store.collect)
            self.assertRaises(BlockingIOError, store.save, 3)
            self.assertEqual(store.read_protected(), 1)
            self.assertEqual(store.writes, before)
        for loss in ("receipt", "dependency", "both"):
            store = self.damaged_frame()
            if loss == "receipt":
                store.receipt = None
            elif loss == "dependency":
                del store.visible["d1"]
            else:
                store.visible["A"] = Damaged(b"second")
            before = store.writes.copy()
            self.assertRaises(ValueError, store.recover)
            self.assertEqual(store.writes, before)
        store = StoreModel()
        self.assertRaises(OSError, store.save, 2, ("retire", "dir"))
        store.visible["B"] = Damaged(b"pending")
        self.assertRaises(ValueError, store.recover)
        self.assertEqual(store.acked, {1})
        self.assertEqual(store.read_protected(), 1)

    def test_frame_retry_binds_actual_damage_and_archive_through_ack(self):
        other = Damaged(b"different checksum failure")
        for cut, change in itertools.product((("d3", "file"), ("B", "dir"), ("retire", "dir")),
                                              ("target", "archive", "redo", "protected")):
            with self.subTest(cut=cut, change=change):
                store = self.damaged_frame()
                store.recover()
                self.assertRaises(OSError, store.save, 3, cut)
                if change == "target":
                    store.visible["B"] = other
                elif change == "archive":
                    store.visible["archive"] = (("B", other),)
                elif change == "redo":
                    store.visible["archive"] += (("B", other),)
                    store.visible["redo"] = replace(store.visible["redo"], repair=other)
                else:
                    store.visible["A"] = other
                before = store.writes.copy()
                self.assertRaises(ValueError, store.recover)
                self.assertEqual(store.writes, before)
                self.assertNotIn(3, store.acked)
                self.assertRaises(BlockingIOError, store.collect)
                store.restart(power=True)
                store.recover()
                self.assertEqual(store.read_protected(), 3)

    def test_change_during_repair_publication_keeps_fence(self):
        for point in ("DONE", "archive", "redo", "PREPARE", "d3", "B", "retire"):
            with self.subTest(point=point):
                store = self.damaged_frame()
                publish = store.publish
                changed = Damaged(b"changed frame")

                def replace_after_sync(key, value, fault):
                    publish(key, value, fault)
                    stage = value[0] if key == "journal" else key
                    if stage == "DONE" and value[1].floor == 3:
                        stage = "retire"
                    if point == stage:
                        store.visible["B"] = changed

                store.publish = replace_after_sync
                if point == "DONE":
                    self.assertRaises(ValueError, store.recover)
                else:
                    store.recover()
                    self.assertRaises(ValueError, store.save, 3)
                self.assertEqual(store.visible["B"], changed)
                self.assertEqual(store.read_protected(), 1)
                self.assertEqual(store.acked, {1, 2})
                self.assertRaises(BlockingIOError, store.collect)
                self.assertRaises(BlockingIOError, store.save, 3)

    def test_dependency_damage_before_acknowledgement(self):
        for cut, dependency in (("d2", "d1"), ("d2", "d2"), ("B", "d1"),
                                ("B", "d2"), ("DONE", "d2")):
            with self.subTest(cut=cut, dependency=dependency):
                class DamagedStore(StoreModel):
                    def publish(self, key, value, fault):
                        super().publish(key, value, fault)
                        if (value[0] if key == "journal" else key) == cut:
                            self.stable[dependency] = self.visible[dependency] = -1

                store = DamagedStore()
                self.assertRaises(ValueError, store.save, 2)
                self.assertEqual(store.stable["B"], 0 if cut == "d2" else 2)
                store.restart(power=True)
                self.assertEqual(store.visible["journal"][0], "DONE" if cut == "DONE" else "PREPARE")
                self.assertRaises(ValueError, store.recover)
                self.assertRaises(BlockingIOError, store.collect)
                self.assertEqual(store.acked, {1})
                self.assertIn("redo", store.visible)

    def test_repair_rotation_through_two_interruptions(self):
        # Starting at A1/B2 or A3/B2. Each row fixes the expected fallback
        # independently of the model, including an intact frame with bad data.
        for floor, good, protected, target in ((2, 2, "B", "A"), (2, 1, "A", "B"),
                                                (3, 3, "A", "B"), (3, 2, "B", "A")):
            dependency = f"d{floor + 1}"
            # Old pair, volatile replacement, durable replacement or volatile DONE.
            cuts = ((dependency, "file"), (target, "dir"), ("retire", "file"), ("retire", "dir"))
            for cut in cuts:
                keys = (("retire",) if cut == ("retire", "dir")
                        else ("journal", dependency, target, "retire"))
                for retry in itertools.product(keys, ("file", "verify", "dir")):
                    with self.subTest(floor=floor, good=good, first=cut, retry=retry):
                        self.check_rotation(floor, good, protected, target, cut, retry)

    def check_rotation(self, floor, good, protected, target, cut, retry):
        store = StoreModel()
        n = floor + 1
        for generation in range(2, n):
            store.save(generation)
        if good != floor:
            store.visible[f"d{floor}"] = store.stable[f"d{floor}"] = -1
        self.assertEqual(store.read_protected(), good)
        self.assertRaises(OSError, store.save, n, cut)
        store.restart(power=cut[1] != "dir")
        if cut != ("retire", "dir"):
            self.assertEqual(store.read_protected(), good)
        self.assertEqual(store.stable.get("archive", ()), ((target, floor),) if good != floor else ())
        self.assertRaises(OSError, store.recover, retry)
        store.restart()
        self.assertRaises(BlockingIOError, store.collect)
        self.assertRaises(BlockingIOError, store.save, n + 1)
        self.assertNotIn(n, store.acked)

        # Even a visible DONE may roll back to PREPARE after another cut.
        store.restart(power=True)
        self.assertEqual(store.read_protected(), good)
        store.recover()
        store.collect()
        store.restart(power=True)
        self.assertEqual((store.visible[protected], store.visible[target]), (good, n))
        self.assertEqual((store.visible[f"d{good}"], store.visible[f"d{n}"]), (good, n))
        self.assertNotIn("redo", store.visible)
        self.assertIn(n, store.acked)
        store.recover()
        store.save(n + 1)
        self.assertEqual((store.stable[protected], store.stable[target]), (n + 1, n))

    def test_repair_requires_original_identity_and_retry_bytes(self):
        for cut, fault in itertools.product((("d3", "file"), ("retire", "file")),
                                            ("missing", "stale", "foreign", "closure")):
            with self.subTest(cut=cut, fault=fault):
                store = StoreModel()
                store.save(2)
                del store.stable["d2"], store.visible["d2"]
                self.assertRaises(ValueError, store.save, 2)  # never reuse B2
                # Abort before intent. The next attempt has the same candidate
                # bytes and generation but must use its own transaction.
                self.assertRaises(OSError, store.save, 3, ("journal", "file"))
                old_redo = store.stable["redo"]
                store.restart(power=True)
                store.recover()
                self.assertRaises(OSError, store.save, 3, cut)
                if fault == "missing":
                    del store.stable["redo"]
                elif fault == "stale":
                    store.stable["redo"] = old_redo
                elif fault == "foreign":
                    store.stable.update(B=9, d9=9)
                else:
                    del store.stable["d1"]
                store.restart(power=True)
                before = store.writes.copy()
                self.assertRaises(ValueError, store.recover)
                self.assertEqual(store.writes, before)
                self.assertRaises(BlockingIOError, store.collect)
                self.assertRaises(BlockingIOError, store.save, 4)
                self.assertNotIn(3, store.acked)
                if fault == "closure":
                    self.assertRaises(ValueError, store.read_protected)
                else:
                    self.assertEqual(store.read_protected(), 1)

    def test_required_archive_failure_keeps_original_pair(self):
        for step in ("file", "verify", "dir"):
            store = StoreModel()
            store.save(2)
            store.visible["d2"] = store.stable["d2"] = -1
            before = store.stable.copy()
            self.assertRaises(OSError, store.save, 3, ("archive", step))
            store.restart(power=True)
            self.assertEqual(store.visible, before)
            store.recover()
            store.save(3)
            self.assertEqual((store.stable["A"], store.stable["B"]), (1, 3))

    def test_script_region_and_bitmap_pressure(self):
        frame = 16 + (65536 // 512) * (6 + 512)
        self.assertIn(f"{64 + frame:,} B", CONTRACT)
        blocks = (frame + 65535) // 65536
        self.assertEqual(blocks, 2)
        self.assertIn(f"{64 + frame + (blocks - 1) * 64:,} B", CONTRACT)
        shortfalls = []
        for p3, p5, active, cap in ((109, 43, 24, 1024), (115, 43, 64, 1024),
                                     (427, 348, 96, 4096)):
            spans = (p3 + p5) * 16384 + (208 + 384) * 1024
            self.assertLess(spans // 512, cap * 8)
            stripes = (spans + active * 512 * 160) // 512
            shortfalls.append(f"{(stripes + 7) // 8 - cap:,}")
        self.assertIn("/".join(shortfalls) + " B", CONTRACT)
        ultra = 348 + (16384 - 8192) * (128 + 3 * 24 + 64 + 8) // 16384
        self.assertEqual(ultra, 484)
        self.assertIn(f"{int(shortfalls[-1].replace(',', '')) + (ultra - 348) * 4:,} B", CONTRACT)
        for comfort, hard in ((1305, 1536), (1196, 1408)):
            self.assertIn(f"{comfort - ultra:,}/{hard - ultra:,}", CONTRACT)
        # Hybrid DirtyStripeTrackerV2 fits strictly inside 1,024 B ML / 4,096 B DA with 0% overflow.
        self.assertEqual((52 * 16 + 128 + 64, 216 * 16 + 512 + 128), (1024, 4096))
        self.assertIn("832 + 128 + 64 = 1,024 B", CONTRACT)
        self.assertIn("3,456 + 512 + 128 = 4,096 B", CONTRACT)


def rans_cases():
    return (("unchanged axes", (0,) * 9),
            ("raw tie", (-8, 8, -7, 7, -6, 6, -5, 5, 0)),
            ("one byte saved", (-8, 8, 0, 0, 1, 2, 3, 4, 5)),
            ("unsupported residual", (0,) * 8 + (9,)))


def comparison_rows():
    for name, tail in rans_cases():
        before, after = [], []
        reference = encode_exhaustive(tail, before)
        candidate = encode_packed(tail, after)
        if reference is not None:
            assert candidate is not None and len(candidate) <= len(reference)
            assert decode_packed(candidate) == list(tail)
        elif candidate is not None:
            assert len(candidate) < 9 and decode_packed(candidate) == list(tail)
        else:
            assert all(s not in FREQUENCIES for s in tail) or any(s not in FREQUENCIES for s in tail)
        yield (f"D40 {name}", "rANS state updates", len(before), len(after),
               "Exhaustive rANS encoder vs fixed-bit 9-bit mask + 4-bit nibble codec on one nine-symbol tail. "
               "0 rANS state updates, strictly smaller lossless wire bytes on all supported tails.")


def input_delay(g, rtt_q8, jitter_q8, peers, pump_ticks, lossy):
    """D40 input delay D in 60 Hz ticks for the slowest pair of one epoch.

    rtt_q8 is the 95th percentile round trip and jitter_q8 the 99th percentile one-way
    delay variation, both in 1/256 tick and rounded up. pump_ticks is the control ticks
    of each network pump of the slowest peer: 1 at 60 fps, 2 at 30 fps.
    """
    if (any(type(v) is not int for v in (g, rtt_q8, jitter_q8, peers, pump_ticks))
            or type(lossy) is not bool or g not in (2, 4) or peers not in (2, 3, 4)
            or pump_ticks not in (1, 2) or min(rtt_q8, jitter_q8) < 0):
        raise ValueError("link")
    if lossy and g != 2:
        raise ValueError("a lossy link binds G = 2")
    if rtt_q8 > 8 * 256:
        raise ValueError("link too slow")
    # With three or four peers the merged ACK passes through one more pump.
    pump = pump_ticks - 1 if peers == 2 else 2 * pump_ticks - 1
    margin = 4 if lossy else 0
    delay = max(0, -(-(256 * (2 * g - 9) + rtt_q8 + jitter_q8) // 256) + pump + margin)
    # Predicted rows, delay, catch-up and a partial group fit the held rows: 24 or 32.
    if 8 + delay + 4 + g - 1 > {2: 24, 4: 32}[g]:
        raise ValueError("link too slow")
    return delay


def prediction_stalls(g, pumps, rtt_q8, delay, phases, *, ticks=10_000, copies=1, loss=0.0, seed=1):
    """Event model of the header ACK path. Returns (stalled pumps, stall events) of each peer.

    Times are integers in 1/512 tick, so that half a round trip is exact. Every datagram
    carries the last `copies` groups, the merged contiguous ACK and a NACK of the holes.
    Loss is Gilbert-Elliott with a mean burst of 10/9 datagrams. A peer predicts at most
    eight ticks past the frontier that all peers have acknowledged, and catches up at
    most eight ticks a pump.
    """
    unit, n = 512, len(phases)
    rng = random.Random(seed)
    enter, leave = 0.9 * loss / (1 - loss), 0.9
    held = [[set() for _ in range(n)] for _ in range(n)]     # Groups beyond the first hole.
    prefix = [[0] * n for _ in range(n)]                     # Contiguous groups, own ones included.
    acked = [[0] * n for _ in range(n)]
    asked = [[set() for _ in range(n)] for _ in range(n)]
    bad = [[False] * n for _ in range(n)]
    inbox = [[] for _ in range(n)]
    executed, stalled, events, stopped = [0] * n, [0] * n, [0] * n, [False] * n
    schedule = sorted((k * pumps[p] * unit + phases[p], p)
                      for p in range(n) for k in range(ticks // pumps[p]))

    def send(now, p, q, groups, ack):
        lost = bad[p][q]
        bad[p][q] = rng.random() >= leave if lost else rng.random() < enter
        if not lost:
            holes = [group for group in range(prefix[p][q] + 1, max(held[p][q], default=0))
                     if group not in held[p][q]]
            inbox[q].append((now + rtt_q8, p, groups, ack, holes))

    for now, p in schedule:
        waiting = []
        for datagram in inbox[p]:
            due, q, groups, ack, holes = datagram
            if due > now:
                waiting.append(datagram)
                continue
            held[p][q].update(group for group in groups if group > prefix[p][q])
            while prefix[p][q] + 1 in held[p][q]:
                prefix[p][q] += 1
                held[p][q].discard(prefix[p][q])
            acked[p][q] = max(acked[p][q], ack)
            asked[p][q].update(holes)
        inbox[p] = waiting
        owed = (now - phases[p]) // unit + 1
        sealed, before = owed // g, prefix[p][p]
        prefix[p][p] = sealed
        merged = min(prefix[p])
        if sealed > before:
            for q in range(n):
                if q != p:
                    first = max(1, sealed - copies + 1)
                    send(now, p, q, range(first, sealed + 1), merged)
                    repair = sorted(group for group in asked[p][q] if group < first)
                    if repair:
                        send(now, p, q, repair, merged)
                    asked[p][q].clear()
        frontier = delay + g * min([merged] + [acked[p][q] for q in range(n) if q != p])
        executed[p] = max(executed[p], min(owed, executed[p] + 8, frontier + 8))
        stall = executed[p] < owed
        stalled[p] += stall
        events[p] += stall and not stopped[p]
        stopped[p] = stall
    return stalled, events


class WireTests(unittest.TestCase):
    def test_repeated_triples_keep_all_masks_and_button_levels(self):
        group = 2**32 - 1
        for levels in ((1, 1, 1, 1), (1, 2, 3, 1)):
            rows = tuple((buttons, 0, 0, 0) for buttons in levels)
            for stage, extension, urgent in itertools.product(range(16), repeat=3):
                image = form_source(group, rows, stage=stage, extension=extension, urgent=urgent, allowed=3)
                self.assertEqual(image, _pack_source(group, rows, stage, extension, urgent,
                                                     encode_exhaustive, False))
                self.assertEqual(image[1:5], bytes([255])*4)
                self.assertEqual(image[-8:], bytes(3)+ZERO_TAIL)
                if levels[0] == levels[1]:
                    self.assertEqual((image[0], image[5:-8]),
                                     (1, bytes([stage + urgent*16, extension, 1, 0])))
                else:
                    self.assertEqual(image[0], 6)
                    word = int.from_bytes(image[5:-8], "little")
                    self.assertEqual((word % 16, word // 16 % 16), (stage, extension))
                    word //= 256
                    for button in levels:
                        self.assertEqual(word % 512, button)
                        word //= 512
                    self.assertEqual(word, urgent)

    def test_repeated_nonzero_axes_bypass_the_residual_encoder(self):
        def forbidden(_):
            self.fail("unnecessary residual encode")

        for x in range(-127, 128):
            for levels in ((511,)*4, (0, 511, 256, 64)):
                rows = tuple((a, x, -x, 127) for a in levels)
                packet = form_source(0, rows, extension=5, urgent=10)
                self.assertEqual(packet, _pack_source(0, rows, 0, 5, 10, forbidden))
                self.assertEqual(packet, _pack_source(0, rows, 0, 5, 10, encode_exhaustive, False))
                self.assertEqual(struct.unpack("<3b", packet[-8:-5]), (x, -x, 127))

    def test_each_changed_axis_breaks_the_repeat_path_including_signed_wrap(self):
        kinds = set()
        for i, axis in itertools.product(range(4), range(1, 4)):
            for before, after in ((-127, 127), (127, -127), (0, 8), (-8, 1)):
                for levels in ((0,)*4, (1, 0, 0, 1)):
                    values = [[b, before, before, before] for b in levels]
                    values[i][axis] = after
                    rows = tuple(map(tuple, values))
                    image = form_source(4, rows)
                    self.assertEqual(image, _pack_source(4, rows, 0, 0, 0, encode_exhaustive, False))
                    kinds.add(image[0])
                    if abs(after-before) == 9:
                        self.assertIn(image[0], (0, 5))
                        self.assertEqual(struct.unpack("<12b", image[-12:]),
                                         tuple(v for row in rows for v in row[1:]))
                    else:
                        self.assertIn(image[0], (1, 6))
                        self.assertNotEqual(image[-5:], ZERO_TAIL)
        self.assertEqual(kinds, {0, 1, 5, 6})

    def test_source_validates_all_rows_before_repeat(self):
        rows = ((1, 0, 0, 0),)*4
        for bad in (rows[:3], rows+rows[:1], list(rows), rows[:3]+([1, 0, 0, 0],),
                    rows[:3]+((1, 0, 0),)):
            self.assertRaises(ValueError, form_source, 0, bad)
        for group in (-1, True, 3., 2**32):
            self.assertRaises(ValueError, form_source, group, rows)
        for name in ("stage", "extension", "urgent", "allowed"):
            for invalid in (-1, 0., False, 512 if name == "allowed" else 16):
                self.assertRaises(ValueError, form_source, 0, rows, **{name: invalid})
        for row in ((0, 0, 0, 0), (1, 0, 0, -1), (1, 1, 0, 0), (1, 0, 1, 0),
                    (2, 0, 0, 0), (64, 0, 0, 0), (256, 0, 0, 0)):
            self.assertRaises(ValueError, form_source, 0, (row,)*4, stage=8, allowed=1)
        self.assertRaises(ValueError, form_source, 0, rows, stage=1)
        for i in range(4):
            for bad in (False, 0., -128, 512 if i == 0 else 128):
                row = rows[0][:i] + (bad,) + rows[0][i+1:]
                self.assertRaises(ValueError, form_source, 0, (row,)*4)
                self.assertRaises(ValueError, form_source, 0, rows[:3]+(row,))

    def test_correction_freezes_an_iterable_at_the_ingress_cut(self):
        for start in (0, 7, (1 << 32) - 2, (1 << 64) - 6):
            # Reuse the same receive buffer across the three sender groups.
            def drain():
                buffer = []
                for slot in (3, 1, 2):
                    buffer[:] = [(start + i, slot, value) for i, value in
                                 enumerate((slot, 0, 127, -127), 1)]
                    yield buffer
            self.assertEqual(network._partial_group(start, drain()), (6, 2))
            self.assertEqual(network._check(start, 4, drain()), (12, 4))
            expected = network._reference(start, 4, {
                (tick, slot): value for packet in drain() for tick, slot, value in packet})
            for batch in (False, True):
                actual, work = network._repair(start, 4, drain(), batch)
                self.assertEqual(actual, expected)
                self.assertEqual(work, 4 if batch else 12)  # reference work, no pump
        for bad in (-1, True, 1.0, (1 << 64) - 5):
            self.assertRaises(ValueError, network._partial_group, bad, ())
        for row in ((1, 1, False), (1, True, 1), (1.0, 1, 1), (1, 1, -0.5)):
            self.assertRaises(ValueError, network._repair, 0, 4, [[row]], True)

    def test_join_serialization_matches_each_original_region_frame(self):
        chunks = tuple(bytes([i]) * i for i in range(32))
        records = [(len(chunk), network._root(chunk)) for chunk in chunks]
        page = network._root(network._manifest(records))
        for mask in (0, 1, 1 << 31, 0x55555555, 0xAAAAAAAA, 0xFFFFFFFF):
            cache = {i: data for i, data in enumerate(chunks) if mask & (1 << i)}
            request, hits = network._request(page, records, cache)
            expected = b"".join(struct.pack("<II", i, len(chunk)) + chunk
                                for i, chunk in enumerate(chunks) if i not in cache)
            response = network._respond(page, chunks, request)
            self.assertEqual(response, expected)
            self.assertEqual(network._assemble(page, records, hits, response), chunks)

    def test_mid_group_recovery_preserves_partial_deliveries(self):
        # Each control produces a pair of sequenced effects. Different
        # destinations can have acknowledged different parts of the same tick.
        def recover(first_live, frontiers, delivered):
            edge = max(frontiers)
            end = first_live + ((edge - first_live) // 4 + 1) * 4 - 1
            rebuilt = [(t, i, bytes((t, i))) for t in range(56, end + 1) for i in range(2)]
            if any(rows != rebuilt[:len(rows)] for rows in delivered):
                raise ValueError("released history changed")
            return end, [rebuilt[len(rows):] for rows in delivered]

        history = [(t, i, bytes((t, i))) for t in range(56, 60) for i in range(2)]
        for delay, high_ack, cut in ((14, 61, 61), (17, 60, 60), (14, 65, 65)):
            partial = [history, history[:-1], history[:1]]
            self.assertEqual(recover(delay, (59,), partial)[0], 61 if delay == 14 else 60)
            end, backlog = recover(delay, (59, high_ack), partial)
            self.assertEqual(end, cut)
            for before, pending in zip(partial, backlog):
                self.assertEqual(before + pending, partial[0] + backlog[0])
                self.assertEqual(len(before) + len(pending), (cut - 55) * 2)
            with self.assertRaises(ValueError):
                recover(delay, (59, high_ack), [history[:-1] + [(59, 1, b"changed")]])

    def test_consumed_entry_requires_exit_despite_rekey_and_no_carry(self):
        self.assertEqual(struct.calcsize("<7QB7x32s32s"), 128)
        # Active occupants have already spent their entry evidence. One
        # unrelated occupant and an independent freeze must both survive.
        owners = {"a": 1, "b": 1, "c": 2}
        occupied, frozen = set(owners), {"b"}
        pending, evidence = set(), {1: {"new grant"}, 2: {"other"}}
        def withdraw(owner):
            evidence.pop(owner, None)
            pending.update(k for k in occupied if owners[k] == owner)
        withdraw(1)
        withdraw(1)
        self.assertEqual(evidence, {2: {"other"}})
        self.assertEqual(occupied, {"a", "b", "c"})  # still paused
        owners["a"] = 3
        evidence.clear()  # PermissionReset
        self.assertEqual(pending, {"a", "b"})
        ejected = []
        for _ in range(2):  # first gameplay carry and next one
            ejected.extend(sorted(pending))
            occupied.difference_update(pending)
            pending.clear()
        self.assertEqual(ejected, ["a", "b"])
        self.assertEqual(occupied | frozen, {"b", "c"})

    def test_merged_roster_capacity_before_wire_admission(self):
        def admits(actors):
            ids = [actor for slot in actors for actor in slot]
            return all(actors) and len(set(ids)) == len(ids) <= 8

        roster = [[1, 5], [2, 6], [3, 7], [4, 8]]
        self.assertTrue(admits(roster))
        roster[0].append(9)
        # Even the largest slot fits a long record for one row, yet merging
        # all of them could require a ninth TickActions entry.
        # One typed envelope wraps the row's supplemental actor array.
        record = 8 + 2 + 3 + (len(roster[0]) - 1) * 15
        self.assertEqual(record, 43)
        self.assertLessEqual(record, 256)
        self.assertFalse(admits(roster))
        roster[0][2:] = []
        roster[3][1] = 5
        self.assertFalse(admits(roster))

    def test_ack_credit_requires_independent_retirement(self):
        issued = 8
        retired = 0
        long_held = True

        def receive(first_byte):
            nonlocal retired, long_held
            kind = first_byte & 15
            advance = ((first_byte >> 4) - retired) % 16
            if kind not in (2, 7, 8) or advance > min(8, issued - retired):
                raise ValueError("credit")
            if kind == 8 and not long_held:
                raise ValueError("unearned long grant")
            retired += advance
            if kind == 8:
                long_held = False
            return 8 - (issued - retired)

        for g in range(8):
            ack = ACK.pack(2, g, bytes(16))
            self.assertEqual(receive(ack[0]), 0)  # still pinned
        self.assertEqual(receive(0x17), 1)
        self.assertTrue(long_held)
        issued += 1
        self.assertEqual(receive(0x18), 0)
        self.assertFalse(long_held)
        with self.assertRaises(ValueError):
            receive(0x18)
        self.assertEqual(receive(0x92), 8)
        with self.assertRaises(ValueError):
            receive(0xA7)  # nothing outstanding
        issued += 8
        self.assertEqual(receive(0x17), 8)  # cumulative 17, nibble wraps to 1
        self.assertEqual(retired, issued)
        issued += 8
        with self.assertRaises(ValueError):
            receive(0x07)  # delta 15
        steady = (CHANGING.size + 2 * REPAIR.size + ACK.size + 1) * 15 + DIGEST.size
        self.assertIn(f"{steady:,} B/s", CONTRACT)

    def test_sequence_includes_neutral_prefix(self):
        first = 2**32 + 23  # absolute control and per-slot sequence are distinct
        for delay, bases in ((14, (0,)), (17, (0,)), (0, (40, 18))):
            live = first + delay
            last = ((2**32 - max(bases) - delay) // 4) - 1
            if delay:
                self.assertIn(f"0x{last:08x}", CONTRACT)
            for g in (0, last - 1, last, last + 1):
                controls = range(live + 4 * g, live + 4 * g + 4)
                sequences = [[base + (c - first) for base in bases] for c in controls]
                self.assertEqual(max(sequences[-1]) < 2**32, g <= last)
                if g == 0:
                    self.assertEqual(sequences[0], [base + delay for base in bases])

    def test_ack_omits_execution_fields(self):
        # Replay of neutral actors on sparse slots 1 and 3. Slot 1 carries
        # one compact pause command; openings can change under correction.
        control = 2**32 + 23
        wire = struct.pack("<BH", 2, 5) + b"pause"
        tag, size = struct.unpack_from("<BH", wire)
        expanded = struct.pack("<HI", tag, size) + wire[3:]
        projected = (struct.pack("<QIBIIBI", control, 0, 10, 40, 18, 0, len(expanded))
                     + expanded)
        for gameplay, phase in ((70, 19), (71, 0)):
            replay = (struct.pack("<QIQBBII", control, 0, gameplay, phase, 10, 40, 18)
                      + bytes(1) + struct.pack("<IHI", 11, 2, 5) + b"pause")
            self.assertEqual(replay[:12] + replay[21:], projected)

    def test_owner_seal_and_independent_urgent_record(self):
        # The slot's only long extension can stay pinned while the urgent
        # record for the first subsequent unsealed row arrives independently.
        def admit(credit, focus, mapping, decision):
            return decision if credit and focus and mapping else None

        for ready in itertools.product((False, True), repeat=3):
            self.assertEqual(bool(admit(*ready, b"approval")), all(ready))
        for index in range(4):
            sealed = bytes(248) + admit(True, True, True, b"approval")
            urgent = struct.pack("<IB", 1, 3 << (index * 2))
            self.assertEqual(len(sealed) + 8 * len(urgent) + 88, 384)
            flags = [(urgent[4] >> (2 * i)) & 3 for i in range(4)]
            self.assertEqual(sum(bool(f) << i for i, f in enumerate(flags)), 1 << index)
            granted, resume = sealed.endswith(b"approval"), False
            for i, f in enumerate(flags):  # no gameplay carry on any row
                if f & 1:
                    granted = False
                if f & 2:
                    resume = True
                self.assertEqual((granted, resume), (i < index, i >= index))

    def test_lost_host_prefix_requires_original_ack(self):
        # Both survivors acknowledged group 7. The lost host may already
        # have confirmed it. Freeze each survivor before comparing evidence.
        frozen = {"A": 7, "B": 7}
        def migration_cut(received):
            voters = set(frozen)
            if not all(voters | {"H"} <= set(received[v]) for v in voters):
                return None
            agreed = min(min(received[v].values()) for v in voters)
            return agreed if agreed >= max(frozen.values()) else None

        held = {v: frozen.copy() for v in frozen}
        self.assertIsNone(migration_cut(held))
        held["A"]["H"] = 7
        held["B"]["H"] = 6
        self.assertIsNone(migration_cut(held))
        held["B"]["H"] = 7
        self.assertEqual(migration_cut(held), 7)

    def test_prompt_requires_fresh_owner_activation(self):
        # Opening input starts held. A presentation callback alone cannot arm
        # the modal. Neutral may have arrived before or after that callback.
        def decide(events):
            shown, neutral = False, False
            for event in events:
                if event in {"blur", "terms_changed", "withdrawn", "timeout"}:
                    return False
                if event == "presented":
                    shown = True
                elif event == "released":
                    neutral = True
                elif event in {"press", "accessible"}:
                    if shown and neutral:
                        return True
                    neutral = False
            return False

        for activation in ("press", "accessible"):
            for sequence in itertools.permutations(("presented", "released", activation)):
                self.assertEqual(decide(sequence), sequence[-1] == activation)
            ready = ("presented", "released")
            for invalid in ("blur", "terms_changed", "withdrawn", "timeout"):
                self.assertFalse(decide((*ready, invalid, activation)))
        self.assertFalse(decide(("presented", "repeat", "released", "stage", "repeat")))

    def test_implied_releases_after_paused_mixed_presses(self):
        def transitions(rows):
            held, released = {}, []
            for levels, stage in rows:
                if levels == 0 and stage:
                    raise ValueError("noncanonical neutral")
                for button in range(8):
                    if levels & (1 << button):
                        held.setdefault(button, stage)
                    elif button in held:
                        released.append((button, held.pop(button)))
            return released

        rows = [(1, True), (3, False), (0, False), (0, False)]
        # Simulate neutral omission on replay with explicit enclosing presence.
        replay = [(levels, origin) if levels else (0, False) for levels, origin in rows]
        self.assertEqual(transitions(replay), [(0, True), (1, False)])
        self.assertEqual(transitions(rows), transitions(replay))
        with self.assertRaises(ValueError):
            transitions([(0, True)])

    def test_nested_legacy_spsv(self):
        # Independent xxhsum -H3 vectors for generation 7 and ID 00..0f.
        for version, checksum in ((1, 0x5D6DB5B5F6E80BB7), (2, 0x584D142E3F289812)):
            slot = progress_slot(version)
            self.assertEqual(int.from_bytes(slot[32:40], "little"), checksum)
            self.assertEqual(parse_empty_progress(slot), bytes(range(16)))
            self.assertIn(f"0x{checksum:016x}", CONTRACT)
            for mutation in ((40, 0), (44, 2), (48, 0), (56, 3 - version),
                             (56, 3), (60, 1), (64, 0)):
                with self.assertRaisesRegex(ValueError, "inner"):
                    parse_empty_progress(progress_slot(version, change=mutation))
            with self.assertRaisesRegex(ValueError, "postcard"):
                parse_empty_progress(progress_slot(version, suffix=bytes(1)))
            with self.assertRaisesRegex(ValueError, "checksum"):
                parse_empty_progress(slot[:-1] + b"!")
        for change in ((4, 2), (16, 3), (20, 1), (24, 0)):
            with self.assertRaisesRegex(ValueError, "outer"):
                parse_empty_progress(progress_slot(2, change=change))

    def test_directed_link_budget(self):
        for name, wire in (("Source", SOURCE), ("Changing buttons", CHANGING),
                           ("Prefix ACK", ACK), ("Repair", REPAIR),
                           ("`TickDigestWire`", DIGEST)):
            row = next(line for line in CONTRACT.splitlines() if line.startswith(f"| {name} |"))
            self.assertEqual(int(row.split("|")[-2].split()[0]), wire.size)
        ordinary = (SOURCE.size + ACK.size) * 15 + DIGEST.size
        protected = ordinary + 2 * REPAIR.size * 15
        for budget in ordinary, protected:
            self.assertIn(f"{budget:,} B/s", CONTRACT)
        self.assertLessEqual(ordinary, 0.76 * 1024)
        self.assertLessEqual(protected, 1.5 * 1024)
        # A permanent RPC burst in protected mode would exceed the steady cap.
        self.assertGreater(protected + 128, 1.5 * 1024)
        changing = (CHANGING.size + ACK.size + 2 * REPAIR.size) * 15 + DIGEST.size
        self.assertIn(f"{changing:,} B/s", CONTRACT)
        self.assertLessEqual(changing, 1.5 * 1024)

    def test_all_button_bits_survive_repair_normalization(self):
        for i in range(4):
            for buttons in range(1, 512):
                packed = 0x5A + (buttons << (8 + 9 * i)) + (1 << (44 + i))
                msg = CHANGING.pack(5, 17, packed.to_bytes(6, "little"), *range(12))
                # Extract by a bit stream, independently of the packing shifts.
                bits = int.from_bytes(msg[5:11], "little")
                masks = [bits & 15, (bits >> 4) & 15]
                bits >>= 8
                normalized = masks[:]
                for row in range(4):
                    normalized.extend([bits % 512, *msg[11 + row * 3:14 + row * 3]])
                    bits //= 512
                self.assertEqual(bits, 1 << i)
                normalized[0] |= bits << 4
                result = SYMBOL.unpack(SYMBOL.pack(*normalized))
                self.assertEqual(result[:2], (10 | (16 << i), 5))
                self.assertEqual(result[2::4], tuple(buttons if i == j else 0 for j in range(4)))

    def test_adjacent_group_extensions(self):
        # Normalize a short list on arrival. Holding the only receive credit until
        # execution delays the next group even on a zero-loss path.
        commands = struct.calcsize("<II") + 3 * struct.calcsize("<HBHH")
        self.assertIn(f"{commands} B", CONTRACT)
        self.assertLessEqual(SYMBOL.size + commands, 64)
        self.assertLess(4 * 17, 8 * 4 * 4)  # Four slots, 17 controls, eight 4-row groups
        group_ms = 1000 / 15
        end_of_first = (17 + 3) * 1000 / 60
        second_deadline = 17 * 1000 / 60 + group_ms
        self.assertGreater(end_of_first + 60 + 120, second_deadline)
        self.assertLess(50 + group_ms + 120, second_deadline)
        protected = (SOURCE.size + ACK.size + 2 * REPAIR.size) * 15 + DIGEST.size
        self.assertGreater(protected + 15 * commands, 1.5 * 1024)
        self.assertLess(protected + 15 * commands, 2232)

    def test_rans_mode_and_end_state(self):
        self.assertEqual(sum(FREQUENCIES.values()), 256)
        self.assertEqual(len(DECODE), 256)
        for rank, row in enumerate(DECODE):
            symbol = max((s for s in CDF if CDF[s] <= rank), key=CDF.get)
            self.assertEqual(row, (symbol, FREQUENCIES[symbol], rank - CDF[symbol]))
        for width in (0, 8, 10):
            self.assertRaises(ValueError, encode, bytes(width))
        lengths = set()
        for residuals in itertools.product((0, -8, 8), repeat=9):
            coded = encode(residuals)
            self.assertEqual(coded, encode_exhaustive(residuals))
            if coded:
                lengths.add(len(coded))
                self.assertEqual(tuple(decode(coded)), residuals)
        self.assertEqual(lengths, {5, 6, 7, 8})
        self.assertIsNone(encode([9] + [0] * 8))
        self.assertIsNone(encode([1] * 9))  # raw wins
        coded = encode([0] * 9)
        for bad in (coded[:-1], coded + b"x", bytes(5), coded[:4] + b"\1"):
            with self.assertRaises(ValueError):
                decode(bad)

    def test_rans_table_one_length_bound(self):
        # Bound every CDF choice for each pattern. For fixed f the state
        # transform is increasing and the emitted byte decision is shared.
        for pattern in itertools.product((0, 1), repeat=9):
            low = high = L
            length = 4
            for nonzero in pattern:
                f = FREQUENCIES[nonzero]
                self.assertEqual(low >= L * f, high >= L * f)
                if low >= L * f:
                    low >>= 8
                    high >>= 8
                    length += 1
                self.assertLess(high, L * f)
                low = 256 * (low // f) + low % f + CDF[nonzero]
                high = 256 * (high // f) + high % f + CDF[-8 if nonzero else 0]
                self.assertTrue(L <= low <= high < 256 * L)
            self.assertEqual(length, 5 + sum(pattern) // 2)

    def test_rans_complete_source_images(self):
        def wrap(x):
            return (x + 128) % 256 - 128

        # Include signed wrap at both boundaries and unsupported deltas in
        # every position. Raw mode must send absolute axes, never residuals.
        rng = random.Random(20261213)
        alphabet = tuple(CDF) + (0,) * 8
        tails = itertools.chain((r for _, r in rans_cases()),
                                ((0,) * i + (s,) + (0,) * (8 - i)
                                 for i in range(9) for s in range(-128, 128)),
                                (tuple(rng.choice(alphabet) for _ in range(9))
                                 for _ in range(4096)),
                                itertools.product((0, -8, 8), repeat=9))
        for tail in tails:
            axes = [127, -128, 1]
            for s in tail:
                axes.append(wrap(axes[-3] + s))
            deltas = [wrap(a - b) for a, b in zip(axes[3:], axes)]
            coded = encode(deltas)
            expected = encode_exhaustive(tail)
            for raw in (SOURCE.pack(0, 17, 0, 0, 5, *axes),
                        CHANGING.pack(5, 17, (1 << 8).to_bytes(6, "little"), *axes)):
                prefix = bytes([raw[0] + 1]) + raw[1:-9]
                self.assertEqual(raw if coded is None else prefix + coded,
                                 raw if expected is None else prefix + expected)
            if coded is not None:
                self.assertEqual(decode(coded), deltas)

    def test_rans_shortcut_boundaries(self):
        for _, tail in rans_cases():
            self.assertEqual(encode(list(tail)), encode_exhaustive(tail))
        for bad in (bytes(8), bytes(10), [1] * 10, (0,) * 8):
            self.assertRaises(ValueError, encode, bad)
        for bad in ((1,) * 8 + ([],), ([],) + (1,) * 8, ([],) + (0,) * 8):
            self.assertRaises(TypeError, encode, bad)
        for tail in (memoryview(bytes(9)), [None] + [0] * 8, [1] * 8 + [None],
                     [[], 9] + [1] * 7):
            self.assertEqual(encode(tail), encode_exhaustive(tail))

    def test_packed_fixed_bit_codec_lossless_and_zero_rans(self):
        rng = random.Random(4040)
        for name, tail in rans_cases():
            trace = []
            coded = encode_packed(tail, trace)
            self.assertEqual(trace, [])
            if name == "unsupported residual":
                self.assertIsNone(coded)
            else:
                self.assertIsNotNone(coded)
                self.assertLess(len(coded), 9)
                self.assertEqual(decode_packed(coded), list(tail))
                rans = encode_exhaustive(tail)
                if rans is not None:
                    self.assertLessEqual(len(coded), len(rans))
        # Exhaustive check over all 3^9 = 19,683 {-8, 0, +8} tails.
        for tail in itertools.product((0, -8, 8), repeat=9):
            coded = encode_packed(tail)
            self.assertEqual(decode_packed(coded), list(tail))
            self.assertLessEqual(len(coded), 6)
        # Random [-8..+8] tails.
        alphabet = tuple(range(-8, 9))
        for _ in range(4096):
            tail = tuple(rng.choice(alphabet) for _ in range(9))
            coded = encode_packed(tail)
            self.assertEqual(decode_packed(coded), list(tail))
        # Reject corrupt/truncated packed tails.
        for bad in (b"", b"\0", bytes(7), b"\x00\x02"):
            self.assertRaises(ValueError, decode_packed, bad)

    def test_every_two_erasure_pattern(self):
        sources = [bytes(range(SYMBOL.size)), bytes(range(255, 255 - SYMBOL.size, -1))]
        equations = [(1, 0, sources[0]), (0, 1, sources[1])]
        for i in (0, 1):
            a, b = (inv(i ^ j) for j in (2, 3))
            parity = bytes(mul(a, x) ^ mul(b, y) for x, y in zip(*sources))
            equations.append((a, b, parity))
        for pair in itertools.combinations(equations, 2):
            self.assertEqual(recover(pair), tuple(sources))
        for bad in (equations[0], (0, 1, sources[1][1:]), (0, 1, sources[1] + b"x"),
                    (0, -1, sources[1]), (256, 1, sources[1])):
            self.assertRaises(ValueError, recover, (equations[0], bad))

    def test_majority_intersection_and_owner_binding(self):
        # A double certificate needs a double voter, for every supported roster.
        slots = range(4)
        cases = 0
        for size in range(2, 5):
            roster = set(range(size))
            owners = {s: f"peer-{s}" for s in roster}
            quorums = []
            for mask in range(16):
                visible = {s for s in slots if (mask >> s) & 1} & roster
                majority = 2 * len(visible) > size
                if majority:
                    quorums.append(visible)
                connected = {owners[s]: s for s in visible}
                for owner, sender, host, evidence in itertools.product(slots, repeat=4):
                    cases += 1
                    key = f"peer-{sender}"
                    # Binding is by verified key and active membership. Treating the
                    # new host as owner, even while the real owner is absent, fails.
                    bound = connected.get(key)
                    decision = bound == owner and evidence == 0
                    self.assertEqual(decision, owner == sender and owner in visible and not evidence)
                    eligible = majority and host in visible
                    if eligible:
                        self.assertGreater(len(visible), len(roster - visible))
                        if owner != host and sender == host:
                            self.assertFalse(decision)
            self.assertTrue(all(a & b for a, b in itertools.combinations(quorums, 2)))
        self.assertEqual(cases, 12288)

    def test_confirm_prefix_ignores_ack_arrival_order(self):
        # Two peers' authenticated ACKs, each cumulative. Row 0 is missing from
        # local input until 'a' arrives. A barrier at the first row cannot wait
        # for execution of that row to acknowledge its complete input group.
        for events in itertools.permutations("abAB"):
            available, received = set(), set()
            through = -1
            for event in events:
                (available if event.islower() else received).add(event.lower())
                local = -1 if "a" not in available else int("b" in available)
                verified = [ord(tag) - ord("a") for tag in received
                            if ord(tag) - ord("a") <= local]
                front = min(local, max(verified, default=-1))
                self.assertGreaterEqual(front, through)
                if "a" not in available or not received:
                    self.assertEqual(front, -1)
                through = front
            self.assertEqual(through, 1)

    def test_closure_of_bounded_windows(self):
        rows = dict(re.findall(r"^\| (Undo|Transport window|Host ring) \| ([0-9,]+)", CONTRACT, re.M))
        sizes = {key: int(n.replace(",", "")) for key, n in rows.items()}
        self.assertEqual(sizes, {"Undo": 84992, "Transport window": 12288, "Host ring": 1024})
        self.assertEqual(sum(sizes.values()), 6 * 16384)
        # Rebalanced Transport window: 1,536 fallback rANS/FEC + 4,608 inputs + 1,024 digests
        # + 3,584 reorder + 1,536 crypto = 12,288 B (reclaiming 4,608 B dead Wire v3 FEC).
        self.assertEqual(sizes["Transport window"], 1536 + 4608 + 1024 + 3584 + 1536)
        delta = sizes["Undo"] - 8 * 128 - 2048
        self.assertEqual(delta, 81920)
        self.assertEqual(delta, 8 * 10240)
        self.assertEqual((10240 - 16) // (512 + 6), 19)

    def test_packed_framing(self):
        legacy = struct.calcsize("<4sIQIIQQ")
        self.assertEqual(legacy, 40)
        self.assertEqual(legacy + struct.calcsize("<Q32s32sQQ"), 128)
        self.assertEqual(struct.calcsize("<8sQQQ32s"), 64)
        # Naturally 8-byte aligned D40 UgcHeader256: 192 B signed prefix + 64 B Ed25519 signature = 256 B.
        sig_offset = struct.calcsize("<QQIIHHH2s32s32s32s64s")
        inner = struct.calcsize("<QQIIHHH2s32s32s32s64s64s")
        self.assertEqual(sig_offset, 192)
        self.assertEqual(inner, 256)
        self.assertEqual(inner - sig_offset, 64)
        self.assertIn(f"{256 * 1024 - 128 - inner:,} B", CONTRACT)

    def test_interrupted_v7_extent_placement_and_metering(self):
        # One entry, one auxiliary row, one segment and one pipeline key.
        toc = bytes(range(64 + 12 + 16 + 16))
        for start in (256, 8 * 1024**2):
            end = start + len(toc)
            data = (end + 63) & ~63
            part = bytes(256) + b"P" * (start - 256) + toc + bytes(data - end) + b"payload"
            layout = [0, 256, start, end, data, len(part)]
            received = [0] * 5
            staged = bytearray(len(part))
            # Prefix, first attempt interrupted inside TOC, then a resumed
            # overlapping transfer through the padding and part of the data.
            for lo, hi in ((256, start), (0, 256), (start, start + 25),
                           (start + 10, data + 3), (data + 3, len(part))):
                staged[lo:hi] = part[lo:hi]
                for i, (left, right) in enumerate(zip(layout, layout[1:])):
                    received[i] += max(0, min(hi, right) - max(lo, left))
            self.assertEqual(staged, part)
            self.assertEqual(staged[start:end], toc)
            self.assertNotEqual(staged[256:data], toc)
            self.assertEqual(received, [256, start - 256, len(toc) + 15, 20, 7])
            self.assertEqual(sum(received), len(part) + 15)

    def test_cdc_expected_length(self):
        # Survival sum for independent trials, explicitly testing MIN and NORMAL.
        survival, mean = 1.0, 2048.0
        for length in range(2048, 32768):
            survival *= 1 - 2 ** (-15 if length < 6736 else -11)
            mean += survival
        self.assertIn(f"E[L]={mean:,.2f} B", CONTRACT)


class InputDelayTests(unittest.TestCase):
    RTT = -(-120 * 60 * 256 // 1000)  # 120 ms in 1/256 tick, rounded up.

    def test_negotiated_table_and_refusals(self):
        def row(rtt, lossy, groups=(2, 4)):
            return [[input_delay(g, rtt, 0, peers, pump, lossy) for g in groups]
                    for peers, pump in ((2, 1), (2, 2), (4, 1), (4, 2))]

        self.assertEqual(row(self.RTT, False), [[3, 7], [4, 8], [4, 8], [6, 10]])
        self.assertEqual(row(self.RTT, True, (2,)), [[7], [8], [8], [10]])
        self.assertEqual([round(d * 1000 / 60) for d in (3, 7, 4, 8, 6, 10)], [50, 117, 67, 133, 100, 167])
        # Largest whole-tick round trip, in ms, for D = 0, 1 and 2.
        for g, peers, expected in ((2, 2, [83, 100, 117]), (4, 2, [17, 33, 50]), (2, 4, [67, 83, 100])):
            self.assertEqual([round(max(t for t in range(9) if input_delay(g, 256 * t, 0, peers, 1, False) <= d)
                                    * 1000 / 60) for d in range(3)], expected)
        # One 1/256 tick more round trip or jitter costs a whole tick. Three peers count as four.
        self.assertEqual([input_delay(2, 5 * 256 + r, j, 2, 1, False) for r, j in ((0, 0), (1, 0), (0, 1))], [0, 1, 1])
        self.assertEqual(input_delay(2, self.RTT, 0, 3, 2, False), 6)
        self.assertEqual(input_delay(2, 8 * 256, 256, 4, 2, True), 11)
        for args in ((2, 8 * 256, 257, 4, 2, True),    # D = 12 does not fit the 24 held rows.
                     (4, 8 * 256, 7 * 256 + 1, 4, 2, False),  # D = 18 does not fit 32.
                     (2, 8 * 256 + 1, 0, 2, 1, False)):
            with self.assertRaisesRegex(ValueError, "link too slow"):
                input_delay(*args)
        self.assertEqual(input_delay(4, 8 * 256, 7 * 256, 4, 2, False), 17)
        for args in ((3, 0, 0, 2, 1, False), (2, 0, 0, 5, 1, False), (2, 0, 0, 2, 3, False), (2, -1, 0, 2, 1, False),
                     (2, 7.2, 0, 2, 1, False), (2, 0, 0, 2, 1, 1), (4, 0, 0, 2, 1, True)):
            with self.assertRaises(ValueError):
                input_delay(*args)

    def test_negotiated_delay_never_stalls_prediction_without_loss(self):
        for peers in (2, 4):
            for g in (2, 4):
                for pumps in ([1] * peers, [2] * peers, [1, 2] * (peers // 2)):
                    delay = input_delay(g, self.RTT, 0, peers, max(pumps), False)
                    rng = random.Random(peers * 100 + g)
                    for ticks, count in ((10_000, 1), (300, 20)):
                        for _ in range(count):
                            phases = [rng.randrange(512 * p) for p in pumps]
                            self.assertEqual(prediction_stalls(g, pumps, self.RTT, delay, phases, ticks=ticks),
                                             ([0] * peers, [0] * peers), (g, pumps, phases))
        # Every pump offset of two 60 fps peers. One tick less stalls at some of them.
        for g in (2, 4):
            delay = input_delay(g, self.RTT, 0, 2, 1, False)
            stalled = [sum(any(prediction_stalls(g, [1, 1], self.RTT, d, [0, offset], ticks=80)[0])
                           for offset in range(512)) for d in (delay, delay - 1)]
            self.assertEqual(stalled, [0, 103])

    def test_stalls_that_remain_on_a_lossy_link(self):
        # Four peers at 60 fps, 120 ms, G = 2, K = 3. Model results, not a network measurement.
        delay = input_delay(2, self.RTT, 0, 4, 1, True)
        minutes = 3 * 4 * 10_000 / 3600
        for loss, limit in ((0.02, 6), (0.05, 15)):
            stalled = events = 0
            for seed in range(3):
                rng = random.Random(100 + seed)
                phases = [rng.randrange(512) for _ in range(4)]
                pumps, starts = prediction_stalls(2, [1] * 4, self.RTT, delay, phases, copies=3, loss=loss, seed=seed)
                stalled, events = stalled + sum(pumps), events + sum(starts)
            print(f"loss {loss:.0%}, D {delay}: {events / minutes:.1f} stall events and "
                  f"{stalled / minutes:.1f} stalled ticks a peer-minute")
            self.assertGreater(events, 0)
            self.assertLessEqual(events / minutes, limit)


def axis_replay(lines):
    """Host-only source formation. Project consecutive samples within each recording."""
    from statistics import median
    from time import process_time_ns

    groups, names, trailing = [], set(), 0
    for _ in range(52):
        kind, name, count = next(lines).split()
        if kind != "run" or name in names:
            raise ValueError("wrong recording set")
        names.add(name)
        rows = [(*map(int, next(lines).split()), 0) for _ in range(int(count))]
        trailing += len(rows) % 4
        groups.extend((i//4, tuple(rows[i:i+4])) for i in range(0, len(rows)-3, 4))
    if next(lines, None) is not None or 4*len(groups)+trailing != 90558:
        raise ValueError("wrong sample count")
    print("Raw actor ID 1, neutral on omission, zero lean and masks")
    print("Recordings", len(names), "trailing samples outside full groups", trailing)
    paths = ((encode_exhaustive, False), (encode, False), (encode, True))
    active = [(g, r) for g, r in groups if any(any(row) for row in r)]
    varying = [(g, r) for g, r in active if any(row[1:] != r[0][1:] for row in r[1:])]
    print("Process ms, 12 rotations. Exhaustive, tail shortcut, direct packing.")
    print("First after field checks, then including field checks.")
    for label, data in (("all", groups), ("nonneutral", active), ("varying", varying)):
        total = 0
        for group, rows in data:
            packet = form_source(group, rows)
            if any(packet != _pack_source(group, rows, 0, 0, 0, *path) for path in paths[:2]):
                raise AssertionError("different source image")
            total += len(packet)
        samples = [[] for _ in range(6)]
        for trial in range(-1, 12):
            for offset in range(6):
                i = (trial+offset) % 6
                encoder, direct = paths[i % 3]
                start = process_time_ns()
                for group, rows in data:
                    if i >= 3:
                        _check_source(group, rows, 0, 0, 0, 0)
                    _pack_source(group, rows, 0, 0, 0, encoder, direct)
                if trial >= 0:
                    samples[i].append(process_time_ns()-start)
        print(label, len(data), "groups", total, "B", [round(median(s)/1e6, 3) for s in samples])


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--axes":
        if __package__:
            from .test_m7_cue_empty import capture
        else:
            from test_m7_cue_empty import capture
        axis_replay(capture(Path(sys.argv[2]), axes=True))
    else:
        unittest.main()
