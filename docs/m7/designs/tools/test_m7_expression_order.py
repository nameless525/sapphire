"""D2 → O4 crossing, derivative selection and boundary delivery vectors."""

from fractions import Fraction as F
from itertools import permutations
from pathlib import Path
import re
from typing import NamedTuple
import unittest

D6 = (Path(__file__).resolve().parents[1] / "subsystems" / "01-character-and-physics"
      / "m7-d6-face-skin-shadows.md").read_text(encoding="utf-8")
LIMIT = int(re.search(r"Reserve (\d+) coalescible cosmetic derivatives", D6)[1])
RELEASE, ACQUIRE = 0, 1


class Output(NamedTuple):
    member: int
    ordinal: int
    value: str
    strength: int = None  # None means mandatory


class Crossing(NamedTuple):
    offset: F
    kind: int
    instance: int
    track: int
    outputs: tuple


def deliver(rows, capacity):
    # Other §9 fields are equal in this fixture. The source tick is retained
    # even when normalization puts the right edge in the following control.
    mandatory = []
    optional = {}
    for source_tick, event in rows:
        parent = (source_tick + event.offset, event.kind, event.instance,
                  source_tick, event.track)
        for out in event.outputs:
            key = parent + (out.member, out.ordinal)
            if out.strength is None:
                mandatory.append((key, out.value))
            else:
                optional.setdefault(out.member, []).append((-out.strength, key, out.value))
    if len(mandatory) > capacity:
        raise BufferError
    dropped = 0
    selected = mandatory
    for group in optional.values():
        dropped += max(0, len(group) - LIMIT)
        selected.extend((key, value) for _, key, value in sorted(group)[:LIMIT])
    return [value for key, value in sorted(selected)], dropped


def replay(ticks, pumps, capacity=128):
    pending = []
    cursor = 0
    receipts = []
    for count in pumps:
        for _ in range(count):
            batch = pending + [(cursor, event) for event in ticks[cursor]]
            ready = [row for row in batch if row[0] + row[1].offset < cursor + 1]
            receipts.append(deliver(ready, capacity))
            pending = [row for row in batch if row not in ready]
            cursor += 1
    return receipts, pending


def partitions(n):
    if n == 0:
        yield ()
    for span in range(1, n+1):
        for tail in partitions(n-span):
            yield (span,) + tail


class ExpressionOrder(unittest.TestCase):
    def test_crossing_before_track_and_fanout_before_next_crossing(self):
        first = Crossing(F(7, 25), ACQUIRE, 9, 2, (
            Output(7, 0, "other"), Output(3, 1, "second"), Output(3, 0, "first")))
        last = Crossing(F(21, 25), ACQUIRE, 9, 1, (Output(3, 0, "final"),))
        self.assertEqual(sorted((first, last), key=lambda row: row.track), [last, first])
        for events in permutations((first, last)):
            outputs, dropped = deliver([(0, event) for event in events], 4)
            self.assertEqual(outputs, ["first", "second", "other", "final"])
            self.assertEqual(dropped, 0)

    def test_release_order_at_exact_tie_only(self):
        # Same rounded mix sample. Acquisition at the earlier instant wins
        # chronological order even when the release belongs to a lower ID.
        early = Crossing(F(1, 2), ACQUIRE, 9, 2, (Output(1, 0, "enter"),))
        late = Crossing(F(1, 2) + F(1, 10000), RELEASE, 2, 1, (Output(1, 0, "leave"),))
        self.assertEqual(int(800 * early.offset), int(800 * late.offset))
        self.assertEqual(deliver([(0, late), (0, early)], 2)[0], ["enter", "leave"])

    def test_deferred_boundary_and_all_four_tick_partitions(self):
        outgoing = Crossing(F(1), RELEASE, 9, 2, (Output(3, 0, "release 9"),))
        incoming = Crossing(F(0), ACQUIRE, 2, 1, (Output(3, 0, "acquire 2"),))
        updates = tuple(Crossing(F(i, 100), ACQUIRE, 2, i, (Output(3, 0, str(i)),))
                        for i in range(64, 0, -1))
        ticks = [(outgoing,), (incoming,), updates, ()]
        expected = [([], 0), (["release 9", "acquire 2"], 0),
                    ([str(i) for i in range(1, 65)], 0), ([], 0)]
        self.assertEqual(replay(ticks, [1, 0, 0]), ([([], 0)], [(0, outgoing)]))
        for parts in partitions(4):
            self.assertEqual(replay(ticks, [0, *parts, 0]), (expected, []))
        with self.assertRaises(BufferError):
            replay(ticks, [4], capacity=63)
        self.assertEqual(replay(ticks, [4], capacity=64), (expected, []))

    def test_freeze_and_per_member_overflow(self):
        self.assertEqual(LIMIT, 32)
        # First two equal weakest. The later one loses to the strong last
        # candidate. Strength cannot move the last candidate to the front.
        rows = [Crossing(F(i, 40), ACQUIRE, 2, 40-i,
                         (Output(1, 0, str(i), 0 if i <= 2 else i),))
                for i in range(1, 34)]
        rows.append(Crossing(F(1, 2), RELEASE, 9, 1,
                             (Output(1, 0, "release"), Output(2, 0, "peer", 0))))
        expected = [str(i) for i in range(1, 34) if i != 2]
        expected[18:18] = ["release", "peer"]
        self.assertEqual(replay([rows], [0, 0]), ([], []))
        for events in (rows, rows[::-1]):
            self.assertEqual(replay([events] * 4, [0, 4, 0], capacity=1),
                             ([(expected, 1)] * 4, []))
            self.assertEqual(replay([events] * 4, [1, 0, 1, 1, 1], capacity=1),
                             ([(expected, 1)] * 4, []))


if __name__ == "__main__":
    unittest.main()
