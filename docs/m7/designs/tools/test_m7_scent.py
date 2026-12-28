"""D23 SO3. One receiver at a committed calendar cut, before D18 propagation."""
from fractions import Fraction
from itertools import chain
from math import floor
from pathlib import Path
from struct import Struct
import unittest
from typing import NamedTuple


HOT, WIRE = Struct("<I4B"), Struct("<Q4B")
OWNER, PARTNER, FRIEND, OTHER = 7, 0x80000001, 12, 13
ISSUED = {OWNER, PARTNER, FRIEND, OTHER}
FIRST = (PARTNER, (12, 9, 0), 1)
SECOND = (FRIEND, (0, 2, 4), 0)


class Cut(NamedTuple):
    seconds: Fraction
    rain: bool
    exposed: bool
    ring: tuple


def encode(ring, layout=WIRE):
    rows = b"".join(layout.pack(source, *levels, flag) for source, levels, flag in ring)
    return rows.ljust(2 * layout.size, b"\0")


def restore(payload):
    if (type(payload) not in (bytes, bytearray, memoryview)
            or not memoryview(payload).c_contiguous or memoryview(payload).nbytes != 2 * WIRE.size):
        raise ValueError("invalid ring length")
    payload = bytes(payload)
    ring = []
    for source, perfume, sweat, alcohol, flag in WIRE.iter_unpack(payload):
        levels = perfume, sweat, alcohol
        if source == flag == 0 and not any(levels):
            continue
        if (source not in ISSUED or source == OWNER or flag > 1 or not any(levels)
                or any((s, f) == (source, flag) for s, _, f in ring)):
            raise ValueError("invalid provenance")
        ring.append((source, levels, flag))
    if encode(ring) != payload:
        raise ValueError("invalid ring")
    return tuple(ring)


def validate_contact(row):
    if (type(row) is not tuple or len(row) != 3
            or type(row[0]) is not int or row[0] not in ISSUED
            or type(row[1]) is not tuple or len(row[1]) != 3
            or any(type(v) is not int or not 0 <= v <= 255 for v in row[1])
            or type(row[2]) is not int or row[2] not in (0, 1)):
        raise ValueError("invalid scent contact")


def deposit(ring, incoming):
    """Only called for accepted, identity-checked contacts."""
    validate_contact(incoming)
    source, levels, flag = incoming
    if source == OWNER or not any(levels):
        return ring
    for index, (old, strengths, romantic) in enumerate(ring):
        if (old, romantic) == (source, flag):
            incoming = source, tuple(map(max, levels, strengths)), flag
            break
    else:
        if len(ring) < 2:
            return ring + (incoming,)
        index = next((i for i, row in enumerate(ring) if not row[2]), None)
        if index is None:
            if not flag:
                return ring
            index = 0
    return ring[:index] + ring[index + 1:] + (incoming,)


def advance(opening, end, accepted=()):
    """Consume only the serial S3 prefix. Each change takes effect after its cut."""
    start, rain, exposed, ring = opening
    if type(ring) is not tuple or len(ring) > 2:
        raise ValueError("invalid ring")
    for row in ring:
        validate_contact(row)
        if row[0] == OWNER or not any(row[1]):
            raise ValueError("invalid ring")
    if len({(s, f) for s, _, f in ring}) != len(ring):
        raise ValueError("invalid ring")
    if type(rain) is not bool or type(exposed) is not bool:
        raise ValueError("invalid exposure")
    for at, changes in chain(accepted, ((end, {}),)):
        if (any(type(t) not in (int, Fraction) for t in (start, at, end))
                or not start <= at <= end):
            raise ValueError("unordered or uncommitted crossing")
        if ring:
            seconds = floor(at) - floor(start)
            if seconds >= 255:
                ring = ()
            elif seconds:
                loss = seconds * (2 if rain and exposed else 1)
                ring = tuple((source, tuple(max(0, n - loss) for n in levels), flag)
                             for source, levels, flag in ring if max(levels) > loss)
        rain = changes.get("rain", rain)
        exposed = changes.get("exposed", exposed)
        if type(rain) is not bool or type(exposed) is not bool:
            raise ValueError("invalid exposure")
        if "contact" in changes:
            ring = deposit(ring, changes["contact"])
        start = at
    return Cut(end, rain, exposed, ring)


class Scent(unittest.TestCase):
    opening = Cut(0, False, True, (FIRST, SECOND))

    def test_expiry_bound_requires_exact_authorized_byte_strengths(self):
        for contact in ((FRIEND, (256, 0, 0), 0), (FRIEND, (0, -1, 0), 1),
                        (FRIEND, (True, 0, 0), 0), (FRIEND, [0, 0, 1], 0),
                        (FRIEND, (1, 0, 0), 1.0), (2**32 + FRIEND, (1, 0, 0), 0)):
            with self.assertRaises(ValueError):
                advance(self.opening._replace(ring=(contact,)), 255)
            with self.assertRaises(ValueError):
                advance(self.opening, 255, ((0, {"contact": contact}),))
        with self.assertRaisesRegex(ValueError, "exposure"):
            advance(self.opening, 255, ((0, {"rain": "no"}),))

    def test_authority_and_shelter(self):
        path, = Path(__file__).resolve().parents[1].glob("subsystems/*/m7-d23-*.md")
        rule = path.read_text(encoding="utf-8").split('id="lingering-scent"')[1].split("TastePreference")[0]
        for key in ("BI6.sim_weather", "SensoryFrameInput", "Never read [M6 W9]"):
            self.assertIn(key, rule)
        for rain, exposed, loss in ((False, True, 1), (True, False, 1), (True, True, 2)):
            cut = self.opening._replace(rain=rain, exposed=exposed)
            self.assertEqual(advance(cut, 0), cut)
            self.assertEqual(advance(cut, 1).ring[0][1], (12 - loss, 9 - loss, 0))

    def test_ordered_crossings_dormancy_and_rollback(self):
        # Losses at seconds 1..5 are 1,2,1,2,1. End weather alone gives 5.
        changes = ((1, {"rain": True}), (2, {"exposed": False}),
                   (Fraction(7, 2), {"exposed": True}), (4, {"rain": False}))
        dormant = advance(self.opening, 5, changes)
        self.assertEqual(dormant.ring, ((PARTNER, (5, 2, 0), 1),))
        active = self.opening
        for at, event in changes:
            active = advance(active, at, ((at, event),))
        self.assertEqual(advance(active, 5), dormant)
        saved = advance(self.opening, Fraction(5, 4), changes[:1])
        payload = encode(saved.ring)
        refused = advance(saved, 5)
        self.assertNotEqual(refused, dormant)
        resumed = saved._replace(ring=restore(payload))
        for i in range(6, 21):
            end = Fraction(i, 4)
            due = tuple(row for row in changes if resumed.seconds < row[0] <= end)
            resumed = advance(resumed, end, due)
            self.assertEqual(restore(encode(resumed.ring)), resumed.ring)
        self.assertEqual(resumed, dormant)
        with self.assertRaises(ValueError):
            advance(self.opening, 5, changes[::-1])

    def test_transfer_at_expiry_and_unrelated_hugs(self):
        contact = OTHER, (6, 0, 4), 0
        for ignored in ((OWNER, (4, 2, 1), 0), (OTHER, (0, 0, 0), 1)):
            self.assertEqual(deposit(self.opening.ring, ignored), self.opening.ring)
        cut = advance(self.opening, 4, ((4, {"contact": contact}),))
        self.assertEqual(cut.ring, ((PARTNER, (8, 5, 0), 1), contact))
        refreshed = deposit(cut.ring, (PARTNER, (2, 7, 0), 1))
        self.assertEqual(refreshed, (contact, (PARTNER, (8, 7, 0), 1)))
        self.assertEqual(deposit(refreshed, SECOND), (refreshed[1], SECOND))
        both = FIRST, (OTHER, (1, 0, 0), 1)
        self.assertEqual(deposit(both, SECOND), both)

    def test_one_owner_two_slots_and_checked_wire(self):
        ring = self.opening.ring
        self.assertEqual((len(encode(ring, HOT)), len(encode(ring))), (16, 24))
        self.assertEqual(restore(encode(ring)), ring)
        for invalid in ((FIRST, FIRST), ((PARTNER + 2**32, FIRST[1], 1),),
                        ((1, FIRST[1], 1),),
                        ((OWNER, FIRST[1], 1),), ((FRIEND, FIRST[1], 2),),
                        ((0, (0, 0, 0), 0), FIRST), ((OTHER, (0, 0, 0), 1),)):
            with self.assertRaises(ValueError):
                restore(encode(invalid))

    def test_refuse_all_short_and_extra_records_before_decoding(self):
        packet = encode(self.opening.ring)
        self.assertEqual(restore(memoryview(packet).cast("I")), self.opening.ring)
        for bad in (memoryview(packet*4).cast("I"), memoryview(packet*2)[::2], list(packet)):
            with self.assertRaisesRegex(ValueError, "ring length"):
                restore(bad)
        for n in range(len(packet)):
            with self.subTest(prefix=n), self.assertRaisesRegex(ValueError, "ring length"):
                restore(packet[:n])
        for suffix in (b"\0", bytes(WIRE.size), packet):
            with self.assertRaisesRegex(ValueError, "ring length"):
                restore(packet + suffix)

    def test_fractional_changes_and_expiry_before_same_instant_contact(self):
        changes = ((Fraction(i,256), {"rain": bool(i%2)}) for i in range(256))
        opening = advance(self.opening, Fraction(255,256), changes)
        self.assertIs(opening.ring, self.opening.ring)
        self.assertEqual(advance(opening, 1).ring[0][1], (10, 7, 0))
        for alias in (True, 1.0, float(2**53 + 1)):
            with self.assertRaises(ValueError):
                advance(self.opening, alias)
        replacement = PARTNER, (1, 2, 3), 1
        for end in (255, 2**63):
            self.assertEqual(advance(opening, end, ((end, {"contact": replacement}),)).ring,
                             (replacement,))

    def test_constant_span_matches_second_by_second_at_large_calendar_values(self):
        # Whole-second indices past binary64 precision must not swallow a cut.
        origin = (1 << 53) + 1
        slot = (PARTNER, (255, 3, 127), 1)
        for rain, exposure in ((False, True), (True, False), (True, True)):
            start = Cut(Fraction(origin) - Fraction(1, 3), rain, exposure, (slot,))
            scalar = start
            rate = 2 if rain and exposure else 1
            for count in range(1, 257):
                end = origin + count - 1
                scalar = advance(scalar, end)
                whole = advance(start, end)
                self.assertEqual(whole, scalar)
                levels = tuple(max(0, n - count * rate) for n in slot[1])
                self.assertEqual(whole.ring, ((PARTNER, levels, 1),) if any(levels) else ())
            self.assertEqual(advance(start, origin + (1 << 40)).ring, ())


if __name__ == "__main__":
    unittest.main()
