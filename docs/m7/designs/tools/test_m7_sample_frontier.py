"""Q21 post-Step-11 suspension against an independent whole-span merge."""

from copy import deepcopy
from itertools import permutations
from typing import NamedTuple
import unittest


class Tick(NamedTuple):
    start: int
    end: int
    # (sample, strength, stable occurrence). The fixture keeps 23 of
    # 24 voice slots occupied. The last slot has 200-sample clips.
    requests: tuple


GROUPS = {
    "A": [Tick(0, 800, ((400, 4, "a0"), (600, 5, "a1")))],
    "B": [Tick(0, 400, ((400, 6, "b0"),)),
          Tick(400, 800, ((400, 7, "b1"), (600, 9, "b2")))],
    "C": [Tick(0, 800, ((700, 8, "c0"),))],
    "D": [Tick(0, 800, ((600, 5, "d0"),))],
}


def serial(groups):
    requests = [row for ticks in groups.values() for tick in ticks for row in tick.requests]
    starts = []
    denied = []
    for sample, strength, key in sorted(requests, key=lambda r: (r[0], -r[1], r[2])):
        if starts and starts[-1][0] + 200 > sample:
            denied.append(key)
        else:
            starts.append((sample, key))
    faces = {}
    for group, ticks in groups.items():
        for index, tick in enumerate(ticks):
            faces[group, index] = next((key for s, key in starts if s < tick.end <= s+200), None)
    return starts, denied, faces


def staged(groups, order, banks, slots, capacity, trace, boundary_cap=4, interrupt=False):
    # One live candidate span per group. Bound right-edge copies separately,
    # conservatively including candidates from the following interval.
    times = [s for ticks in groups.values() for t in ticks for s, _, _ in t.requests]
    cuts = {t.end for ticks in groups.values() for t in ticks}
    if any(times.count(cut) > boundary_cap for cut in cuts):
        raise BufferError
    if slots < len(groups) or capacity < sum(max(len(t.requests) for t in ticks)
                                             for ticks in groups.values()):
        raise BufferError
    pending = {}
    indices = {group: 0 for group in order}
    optional = set()
    boundary = []
    scratch = []
    starts, denied, faces = [], [], {}
    position = 0
    while True:
        for group in order:
            index = indices[group]
            if group in pending or index == len(groups[group]):
                continue
            tick = groups[group][index]
            assert tick.start == position
            trace.append(("prepare", group, index))
            scratch[:] = tick.requests
            pending[group] = tick.end, scratch.copy()
            if len(optional) < banks:
                optional.add(group)
            scratch[:] = ["reused"]
        if not pending:
            break
        trace.append(("live", len(pending), len(optional)))
        end = min(stop for stop, rows in pending.values())
        ready = {}
        deferred = []
        for stop, rows in list(pending.values()) + [(end, boundary)]:
            for sample, strength, key in rows:
                if sample < end:
                    assert sample >= position
                    ready.setdefault(sample, []).append((-strength, key))
                elif sample == end:
                    deferred.append((sample, strength, key))
            rows[:] = [row for row in rows if row[0] > end]
        boundary = deferred
        for sample in sorted(ready):
            contenders = sorted(ready[sample])
            if not starts or starts[-1][0] + 200 <= sample:
                starts.append((sample, contenders.pop(0)[1]))
            denied.extend(key for strength, key in contenders)
        position = end
        for group in sorted(pending):
            stop, rows = pending[group]
            if stop != end:
                continue
            index = indices[group]
            faces[group, index] = (starts[-1][1] if starts and starts[-1][0]+200 >= end
                                   else None)
            trace.append(("finish", group, index))
            assert not rows
            del pending[group]
            optional.discard(group)
            indices[group] += 1
        if interrupt and position == 400:
            # Restore only persistent state. Lose every speculative result.
            saved = deepcopy((pending, indices, boundary, starts, denied, faces))
            pending.clear()
            boundary.clear()
            optional.clear()
            pending, indices, boundary, starts, denied, faces = saved
            trace.append(("restore", position, len(boundary)))
            interrupt = False
    assert not boundary
    return starts, denied, faces


class SampleFrontier(unittest.TestCase):
    def test_shared_voice_uses_second_interval(self):
        expected = serial(GROUPS)
        self.assertEqual(expected[0], [(400, "b1"), (600, "b2")])
        self.assertIsNone(expected[2]["B", 0])
        self.assertEqual(expected[2]["A", 0], "b2")
        without_second = dict(GROUPS, B=GROUPS["B"][:1])
        self.assertEqual(serial(without_second)[2]["A", 0], "a1")
        for banks in (0, 1, 2):
            for order in permutations(GROUPS):
                trace = []
                self.assertEqual(staged(GROUPS, order, banks, 4, 6, trace), expected)
                self.assertIn(("live", 4, banks), trace)
                self.assertLess(trace.index(("finish", "B", 0)), trace.index(("prepare", "B", 1)))
                self.assertLess(trace.index(("prepare", "B", 1)), trace.index(("finish", "A", 0)))
                for phase in ("prepare", "finish"):
                    self.assertEqual(sum(row[0] == phase for row in trace), 5)

    def test_reserve_before_first_tick(self):
        for slots, rows, edges in ((3, 6, 4), (4, 5, 4), (4, 6, 2)):
            trace = []
            with self.assertRaises(BufferError):
                staged(GROUPS, list(GROUPS), 2, slots, rows, trace, boundary_cap=edges)
            self.assertEqual(trace, [])

    def test_zero_sample_tick_and_interrupted_boundary(self):
        ticks = list(GROUPS["B"])
        ticks.insert(1, Tick(400, 400, ((400, 10, "zero"),)))
        groups = dict(GROUPS, B=ticks)
        trace = []
        expected = serial(groups)
        self.assertEqual(expected[0][0], (400, "zero"))
        self.assertIsNone(expected[2]["B", 1])
        self.assertEqual(staged(groups, list(groups), 1, 4, 6, trace, interrupt=True), expected)
        self.assertIn(("restore", 400, 2), trace)
        self.assertLess(trace.index(("finish", "B", 1)), trace.index(("prepare", "B", 2)))


if __name__ == "__main__":
    unittest.main()
