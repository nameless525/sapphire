"""D2/D35 private scene leases. One sequence, fixed births and cooked binding."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import unittest
from typing import NamedTuple

if __package__:
    from . import luau_check, m7_api
    from .test_m7_runtime import Row, State
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    from test_m7_runtime import Row, State


MAX_EPOCH = (1 << 64) - 1
MAX_TICKS = (1 << 53) - 1
COMMANDS = ("start_scene", "stop_scene", "set_scene_tempo", "set_scene_intensity")


class Request(NamedTuple):
    command: str
    receipt: tuple
    epoch: int
    interval: int
    source: tuple
    latest: int


class Sequence:
    """Reference lifecycle with one sequence, fixed births and two paid outcomes."""

    def __init__(self, epoch=1, *, occupied=True):
        if type(epoch) is not int or not 1 <= epoch <= MAX_EPOCH:
            raise ValueError("invalid binding epoch")
        self.epoch = epoch
        self.occupied = occupied
        self.interval = 1
        self.pending = {}
        self.reserved_start = None
        self.applied = []

    def enqueue(self, command, receipt, issued, *, source=None, latest=MAX_TICKS):
        # latest is the native scheduler's proved upper bound for this
        # reservation. The default fixture ends at the last exact Luau tick.
        if (not self.epoch or issued != (self.epoch, self.interval)
                or any(type(field) is not int for field in issued)):
            return "stale_handle"
        if (len(self.pending) == 2 or type(latest) is not int or not 0 <= latest <= MAX_TICKS
                or (command == "start_scene" and (self.reserved_start or self.occupied))):
            return "out_of_space"
        if (command not in COMMANDS or len(receipt) != 4
                or any(type(v) is not int or not 0 <= v <= MAX_EPOCH for v in receipt)):
            raise ValueError("invalid command or receipt")
        if command != "start_scene" and not self.occupied:
            return "stale_handle"
        # The simple fixtures have one owner and one frame per control.
        source = (1, receipt[2], 0) if source is None else tuple(source)
        if (len(source) != 3 or any(type(field) is not int or not 0 <= field <= MAX_EPOCH for field in source)
                or source[2] >= 1 << 32 or any(item.source == source for item in self.pending)):
            raise ValueError("invalid owner/frame/ordinal")
        request = Request(command, tuple(receipt), *issued, source, latest)
        self.pending[request] = None
        if command == "start_scene":
            self.reserved_start = request
        return request

    def drain(self, request, crossing=None):
        # The borrowed object represents this sequence's exact private reservation.
        # An equal tuple from a different coordinator cannot name it.
        if not any(r is request for r in self.pending) or self.pending[request] is not None:
            return
        start = request.command == "start_scene"
        if ((request.epoch, request.interval) != (self.epoch, self.interval)
                or start == self.occupied or (start and self.reserved_start is not request)):
            self.pending[request] = "stale_handle"
        elif crossing is None:
            return
        elif (len(crossing) != 2 or
              any(type(v) is not int or not 0 <= v <= MAX_EPOCH for v in crossing)
              or crossing[1] > request.latest):
            raise ValueError("invalid crossing")
        elif crossing[0] < request.receipt[2]:
            return
        else:
            self.occupied = True
            self.applied.append(request)
            self.pending[request] = crossing[1]  # effective group tick, independent of control
        if self.reserved_start is request:
            self.reserved_start = None

    def cut(self, *, retire=False):
        # Zero is an unavailable tombstone. Never issue a wrapped counter.
        self.epoch = self.epoch + 1 if 0 < self.epoch < MAX_EPOCH else 0
        if retire or not self.epoch:
            self.occupied = False
        for request in self.pending:
            self.drain(request)  # invalidate without waiting for a crossing

    def dispatch(self, request):
        if not any(r is request for r in self.pending) or self.pending[request] is None:
            return None
        outcome = self.pending.pop(request)
        if request.interval != self.interval:
            return None
        target = (self.epoch, self.interval) if request.epoch == self.epoch else None
        return outcome, target


class SceneEpochTests(unittest.TestCase):
    def test_tick_proof_and_live_slot_survive_ack_delivery(self):
        scene = Sequence(occupied=False)
        args = "start_scene", (8, 2, MAX_EPOCH, 1), (1, 1)
        for latest in (None, -1, True, MAX_TICKS+1, MAX_EPOCH):
            self.assertEqual(scene.enqueue(*args, latest=latest), "out_of_space")
        with self.assertRaises(ValueError):
            scene.enqueue(*args, source=(1, 1, 1 << 32))
        self.assertFalse(scene.pending or scene.reserved_start)
        start = scene.enqueue(*args, source=(1, 1, (1 << 32)-1))
        for tick in (MAX_TICKS+1, MAX_TICKS+2):
            with self.assertRaises(ValueError):
                scene.drain(start, (MAX_EPOCH, tick))
            self.assertFalse(scene.occupied or scene.applied)
            self.assertIs(scene.reserved_start, start)
        scene.drain(start, (MAX_EPOCH, MAX_TICKS))
        self.assertEqual(scene.enqueue(*args), "out_of_space")
        self.assertEqual(scene.dispatch(start), (MAX_TICKS, (1, 1)))
        self.assertEqual(scene.enqueue(*args), "out_of_space")
        scene.cut()  # A recast preserves occupancy.
        self.assertEqual(scene.enqueue(*args[:2], (2, 1)), "out_of_space")
        scene.cut(retire=True)
        self.assertEqual(scene.enqueue(*args), "stale_handle")
        fresh = scene.enqueue(*args[:2], (3, 1), latest=4)
        with self.assertRaises(ValueError):
            scene.drain(fresh, (MAX_EPOCH, 5))
        scene.drain(fresh, (MAX_EPOCH, 4))
        self.assertEqual(scene.applied, [start, fresh])

    def test_equal_private_rows_cannot_release_a_different_reservation(self):
        scene, other = Sequence(occupied=False), Sequence(occupied=False)
        args = "start_scene", (8, 2, 1, 1), (1, 1)
        original, foreign = (s.enqueue(*args) for s in (scene, other))
        self.assertEqual(foreign, original)
        scene.drain(foreign, (1, 8))
        for bad in ((1, None), (1,), (1.0, 8), (1, True), (1, MAX_EPOCH + 1)):
            with self.assertRaises(ValueError):
                scene.drain(original, bad)
        self.assertFalse(scene.applied)
        self.assertIs(scene.reserved_start, original)
        scene.drain(original, (1, 9))
        self.assertIsNone(scene.dispatch(foreign))
        self.assertEqual(scene.dispatch(original), (9, (1, 1)))
        self.assertEqual(scene.applied, [original])

    def test_same_receipt_same_command_distinct_sources(self):
        # Redraw and independent module callbacks can borrow the same receipt.
        sequence = Sequence(1 << 54)
        receipt = (8, 2, 1, 1)
        command = "set_scene_tempo"
        issue = (sequence.epoch, 1)
        self.assertEqual(sequence.enqueue(command, receipt, (float(issue[0]), 1)), "stale_handle")
        for source in ((7, 2, 4), (8, 1, 4), (7, 1, 5)):
            sequence = Sequence(issue[0])
            first = sequence.enqueue(command, receipt, issue, source=(7, 1, 4))
            with self.assertRaises(ValueError):
                sequence.enqueue("stop_scene", receipt, issue, source=(7, 1, 4))
            second = sequence.enqueue(command, receipt, issue, source=source)
            sequence.drain(first, (1, 9))
            sequence.drain(second, (1, 10))
            self.assertEqual(sequence.dispatch(first), (9, issue))
            self.assertIsNone(sequence.dispatch(first))
            self.assertEqual(sequence.dispatch(second), (10, issue))

    def test_two_cuts_before_and_after_activation(self):
        for command in COMMANDS:
            for activated in (False, True):
                with self.subTest(command=command, activated=activated):
                    scene = Sequence(1 << 54, occupied=command != "start_scene")
                    lease = scene.epoch, scene.interval
                    receipt = [8, 2, 4, 1]
                    item = scene.enqueue(command, receipt, lease)
                    scene.drain(item, (3, 20))  # earlier crossing in this pump
                    self.assertFalse(scene.applied)
                    if activated:
                        scene.drain(item, (4, 21))
                    scene.cut()
                    scene.cut()
                    self.assertEqual(scene.epoch, lease[0] + 2)
                    self.assertEqual(scene.enqueue(command, receipt, lease), "stale_handle")
                    scene.drain(item, (5, 22))
                    self.assertEqual(scene.applied, [item] if activated else [])
                    self.assertEqual(scene.dispatch(item), (21 if activated else "stale_handle", None))
                    self.assertIsNone(scene.dispatch(item))
                    self.assertFalse(scene.pending)

    def test_freeze_releases_receipts_cancelled_start_cannot_clear_replacement(self):
        for slots in (4, 8):
            ring = [[8, 2, 0, 1] for _ in range(slots)]
            scene = Sequence(occupied=False)
            state = State(rate=1)  # 0.05x
            for control in range(1, 20):
                state = state.apply(Row())
                self.assertEqual(state.steps, 0)
                receipt = ring[control % slots]
                receipt[2] = control
                if control == 1:
                    old = scene.enqueue("start_scene", receipt, (1, 1))
                scene.drain(old)
            self.assertEqual(old.receipt, (8, 2, 1, 1))
            self.assertNotEqual(ring[1][2], old.receipt[2])
            self.assertEqual(scene.reserved_start, old)
            scene.cut()
            self.assertIsNone(scene.reserved_start)
            fresh = scene.enqueue("start_scene", receipt, (2, 1))
            self.assertEqual(scene.enqueue("stop_scene", receipt, (2, 1)), "out_of_space")
            self.assertEqual(scene.dispatch(old), ("stale_handle", None))
            self.assertEqual(scene.reserved_start, fresh)
            self.assertEqual(state.apply(Row()).steps, 1)
            scene.drain(fresh, (20, 1))
            self.assertEqual(scene.dispatch(fresh), (1, (2, 1)))
            self.assertEqual(scene.applied, [fresh])
            self.assertFalse(scene.pending)

    def test_exhaustion_permanently_retires_binding_and_regrant_hides_outcome(self):
        scene = Sequence(MAX_EPOCH - 1)
        scene.cut()
        item = scene.enqueue("set_scene_tempo", (8, 2, 1, 1), (MAX_EPOCH, 1))
        scene.cut()
        scene.cut()
        for candidate in (0, 1, MAX_EPOCH):
            self.assertEqual(scene.enqueue("start_scene", item.receipt, (candidate, 1)), "stale_handle")
        scene.interval += 1
        self.assertIsNone(scene.dispatch(item))
        self.assertFalse(scene.applied or scene.pending)


class PilotMutationTests(unittest.TestCase):
    def test_birth_only_checks_fail_at_each_boundary(self):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            self.skipTest("Luau pilot needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            self.skipTest(str(error))
        runner = luau_check.build()
        source = m7_api.assemble("scene")
        for before, after, failure in (
            ("matches(event.target, live)", "sameBirths(event.target, live)", "stale ready event issued a handle"),
            ("matches(lease.target, live)", "sameBirths(lease.target, live)", "stale lease admitted"),
            ("matches(r.target, live)", "sameBirths(r.target, live)", "late acknowledgment lent a handle"),
            ("matches(r.target, active)", "sameBirths(r.target, active)", "stale start activated"),
            ("matches(r.target, active)", '(if r.command == "set_scene_tempo" then '
             'sameBirths(r.target, active) else matches(r.target, active))', "stale tempo activated"),
        ):
            with self.subTest(failure=failure):
                self.assertEqual(source.count(before), 1)
                run = subprocess.run([runner, "pilot", "scene.luau"], text=True, timeout=30,
                                     input=source.replace(before, after), capture_output=True)
                self.assertEqual(run.returncode, 1, run.stderr)
                self.assertRegex(run.stderr, rf"^scene\.luau:\d+: {failure}$")


if __name__ == "__main__":
    unittest.main()
