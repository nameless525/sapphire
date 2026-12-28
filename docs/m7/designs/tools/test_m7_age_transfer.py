"""D24/D31. Check WS5 installs against Valley and the day-seven career exchange.

Run with python3 -ISB. Supply --native PATH for independent byte comparisons
against an already built, trusted age_transfer/main.rs. No compiler is run.
"""
import argparse
from bisect import bisect_left
from pathlib import Path
from struct import pack
import subprocess
import sys
import unittest

if __package__:
    from . import test_m7_promotions as ws5
    from . import test_m7_resident_delta as resident
    from .test_m7_native_life import WORLD_YEAR, heir_eligible
    from .test_m7_persistence import PERIOD, encode_birth
    from .valley import courier
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import test_m7_promotions as ws5
    import test_m7_resident_delta as resident
    from test_m7_native_life import WORLD_YEAR, heir_eligible
    from test_m7_persistence import PERIOD, encode_birth
    from valley import courier


WORLD = courier.world
MESO = ws5.MESO
HIGH = MESO + 3 * (1 << 15)
K = ws5.PROFILE_CAPS["MobileHigh100k"]
MICRO, REMOTE = 25_000, 75_000
BASE, EXT = 25_600, 76_800
EDGES = 8
LOG = 8 + 12 * K
FRAME = LOG + BASE + EXT + 128 * 6
NATIVE = None


def fresh_issue():
    """Before issuing any tickets, give the last ten slots Meso owners.

    The untouched Valley issue has no high Micro IDs. It cannot demote a
    low ID into a nonresident Meso rank. Preserve its whole ferry template.
    """
    template = courier.routes.bookings().projection
    runs = []
    for row in template.runs:
        if row.first + row.size == MICRO + 1:
            left, right = WORLD._cut(row, row.size - K)
            runs.extend((left, right._replace(first=HIGH)))
        else:
            runs.append(row)
    return WORLD._Appointments(runs, template.riders.values(), template.cursor)


def split_at_changes(opening, ids):
    """Keep all issued fragments and cut each changing person out once."""
    cuts = sorted({end for i in ids for end in (i, i + 1)})
    runs = []
    for row in opening.runs:
        start = bisect_left(cuts, row.first + 1)
        end = bisect_left(cuts, row.first + row.size)
        for boundary in cuts[start:end]:
            part, row = WORLD._cut(row, boundary - row.first)
            runs.append(part)
        runs.append(row)
    return WORLD._Appointments(runs, opening.riders.values(), opening.cursor)


def appointments(opening):
    return {row.first + j: (row.ticket + j, row.venue)
            for row in opening.runs for j in range(row.size)}


def check_frame(actual, expected):
    if len(actual) != FRAME or len(expected) != FRAME:
        raise ValueError("age frame width")
    if actual != expected:
        pos = next(i for i, (a, b) in enumerate(zip(actual, expected)) if a != b)
        raise ValueError(f"unexpected age byte at offset {pos}")


def frame(ops, residents, before, remote, by_id, exceptions):
    """Project every byte from immutable original IDs, with no span logic."""
    records = [pack("<HBBII", slot, by_id[leaving], by_id[entering],
                    bisect_left(before, entering), bisect_left(remote, leaving))
               for entering, leaving, slot in ops]
    header = pack("<IHBB", len(remote), 3 * len(records), 0x41, 0x7f)
    base = bytes(map(by_id.__getitem__, residents)).ljust(BASE, b"\0")
    ext = bytes(map(by_id.__getitem__, remote)).ljust(EXT, b"\0")
    wide = []
    for person, high, flags in exceptions:
        index = (residents.index(person) if person in residents
                 else BASE + remote.index(person))
        wide.append((index, high, flags))
    rows = b"".join(pack("<H", high) + index.to_bytes(3, "little") + bytes([flags])
                    for index, high, flags in sorted(wide))
    return b"".join(records) + header + base + ext + rows.ljust(768, b"\0")


def native_bytes(mode):
    result = subprocess.run([NATIVE, mode], input=b"", capture_output=True, timeout=30)
    if result.returncode or result.stderr:
        raise AssertionError((result.returncode, result.stderr[:1024]))
    return result.stdout


class AgeTransfer(unittest.TestCase):
    def test_day_seven_resident_map(self):
        # Use the two actual W15 identities. Their occupation ordinals are
        # 58 and 51, while their sorted age ranks are 3,269 and 3,270.
        first = MESO + 0xcc5
        slots = tuple(range(HIGH, HIGH + MICRO))
        pins = {i: (1, 1, 2, 3) for i in range(1, MICRO + 1)}
        ops = [(first + i, HIGH + i, i + 1) for i in range(2)]
        ticket = (1, *ws5.reserve([[(*op, pins[op[2]]) for op in reversed(ops)]],
                                  slots, pins, cap=K))
        opening = slots, ticket, pins
        self.assertEqual(ws5.step(0, *opening, carry=False, cap=K), opening)
        closing = ws5.step(1, *opening, carry=True, cap=K)
        self.assertEqual(closing[0], (first, first + 1) + slots[2:])
        self.assertIsNone(closing[1])
        self.assertEqual([p[1] for p in closing[2].values()], [2] * 64 + [1] * (MICRO - 64))
        if not NATIVE:
            return

        remote = list(range(MESO, MESO + REMOTE))
        after = [i for i in remote if i not in (first, first + 1)] + [HIGH, HIGH + 1]
        by_id = {person: 128 + i % 120 for i, person in enumerate(slots)}
        by_id.update((person, i % 121) for i, person in enumerate(remote))
        exceptions = [(HIGH, 257, 0), (first, 256, 1), (remote[-1], 511, 2)]
        for person, _, _ in exceptions:
            by_id[person] = 255
        ages = frame(ops, closing[0], remote, after, by_id, exceptions)

        def packed(table):
            return pack(f"<Q{resident.MC}H", table.meter.used["probes"], *table.buckets)

        live = resident.rebuilt(slots, resident.MC)
        before_map = packed(live)
        forward = resident.apply_edge(live, 1, opening, closing)
        rebuilt = resident.rebuilt(closing[0], resident.MC)
        self.assertTrue(live.buckets == rebuilt.buckets)
        inverse = resident.apply_edge(live, 1, opening, closing, undo=True)
        self.assertTrue(live.buckets == resident.rebuilt(slots, resident.MC).buckets)
        work = [cost[name] for cost in (forward, inverse)
                for name in ("probes", "reads", "moves", "writes")]
        expected = ages + before_map + packed(rebuilt) + pack("<8Q", *work)
        actual = native_bytes("--career")
        self.assertEqual(len(actual), len(expected))
        if actual != expected:
            pos = next(i for i, (a, b) in enumerate(zip(actual, expected)) if a != b)
            self.fail(f"unexpected day-seven byte at offset {pos}")

    def test_ferry_issue_and_anniversary(self):
        city = fresh_issue()
        expected = appointments(city)
        self.assertEqual(len(expected), 100_000)
        self.assertEqual(expected[24], (1 << 32, 1))
        boat, _ = courier.depart(True, True, reference=True)
        self.assertTrue(boat.boarded(24))
        original = courier.routes.bookings().projection
        self.assertEqual([r for r in original.runs if r.venue == 1],
                         [r for r in city.runs if r.venue == 1])
        self.assertEqual(city.riders, original.riders)

        residents = tuple(range(1, MICRO - K + 1)) + tuple(range(HIGH, HIGH + K))
        remote = sorted(expected.keys() - set(residents))
        self.assertEqual(remote, list(range(MESO, MESO + REMOTE)))
        revisions = {i: (1, 1, 2, 3) for i in range(1, MICRO + 1)}
        by_id = {person: int(i % 3 == 0) for i, person in enumerate(residents)}
        by_id.update((person, int(i % 2 == 0)) for i, person in enumerate(remote))
        exceptions = [(residents[-1], 257, 0), (remote[0], 256, 1), (remote[-1], 511, 2)]
        for person, _, _ in exceptions:
            by_id[person] = 255

        # Same 365-day retained threshold as Kit's pupil in D44. A separate
        # birth pin supplies both the exact residue and sub-minute evidence.
        pupil = remote[2]
        origin = PERIOD // 2
        anniversary = origin * 3600 + 22 * WORLD_YEAR + 59
        birth = anniversary - 30 * WORLD_YEAR
        minute, phase = divmod(birth, 3600)
        off, high = encode_birth(minute, origin)
        self.assertEqual((high, phase), (1, 59))

        actual = b""
        if NATIVE:
            actual = native_bytes("--valley")
            self.assertEqual(len(actual), EDGES * FRAME)

        # One inexpensive release-independent smoke check by default.
        # The optional native invocation compares all eight carries.
        for edge in range(EDGES if NATIVE else 1):
            ops = []
            for i in range(K):
                slot = MICRO - K + i + 1
                rank = (edge * 1031 + i * 7393) % REMOTE
                ops.append((remote[rank], residents[slot - 1], slot))
            # The producer may request in any order. Check the published
            # order and the held predecessor before the positive carry.
            requests = [(*op, revisions[op[2]]) for op in reversed(ops)]
            pending = (edge + 1, *ws5.reserve([requests], residents, revisions, cap=K))
            self.assertEqual(list(ws5.OP.iter_unpack(pending[1])), ops)
            held = ws5.step(edge, residents, pending, revisions, carry=False, cap=K)
            self.assertEqual(held, (residents, pending, revisions))
            residents, pending, revisions = ws5.step(edge + 1, *held, carry=True, cap=K)
            self.assertIsNone(pending)
            before, remote = remote, sorted(expected.keys() - set(residents))
            self.assertEqual(len(remote), REMOTE)
            changed = {person for op in ops for person in op[:2]}
            city = split_at_changes(city, changed)
            self.assertTrue(appointments(city) == expected)
            # Private projections only. Never publish a second ferry.
            decisions, checkpoint, _ = courier._compact(WORLD._Occurrence(city), 23)
            self.assertEqual((decisions, checkpoint[1]), (boat.mask, boat.checkpoint[1]))
            image = frame(ops, residents, before, remote, by_id, exceptions)
            self.assertEqual(len(image), FRAME)
            if NATIVE:
                received = actual[edge * FRAME:(edge + 1) * FRAME]
                check_frame(received, image)
                image = received
            rank = remote.index(pupil)
            if not edge:
                self.assertEqual(rank, 1)
            epoch = image[LOG + BASE + rank]
            restored = (origin + off - epoch * PERIOD) * 3600 + phase
            self.assertEqual(restored, birth)
            self.assertFalse(heir_eligible(anniversary - 1, restored, (18, 30), 30, 18))
            self.assertTrue(heir_eligible(anniversary, restored, (18, 30), 30, 18))
            self.assertFalse(heir_eligible(anniversary, restored, (18, 30), 18, 18))

    def test_compare_rejects_missing_padding_and_wrong_last_flag(self):
        expected = bytes(FRAME)
        for bad in (expected[:-1], expected + b"\0", expected[:-1] + b"\1",
                    b"\1" + expected[1:]):
            with self.assertRaises(ValueError):
                check_frame(bad, expected)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(allow_abbrev=False, add_help=False)
    parser.add_argument("--native", type=Path)
    args, rest = parser.parse_known_args()
    if args.native is not None:
        NATIVE = args.native.resolve(strict=True)
    unittest.main(argv=[sys.argv[0], *rest])
