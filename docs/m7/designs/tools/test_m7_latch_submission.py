"""D11 split-submit ownership controls. Offline queue model, no driver or timing claims.

wgpu 30.0.2 src/api/queue.rs:95–100,203–212. Dropping a write view schedules
a copy. Even submit([]) can carry it, independently of the intended draw.
"""
from pathlib import Path
import sys
import unittest

if __package__:
    from .test_m7_post import Center, Primary
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_post import Center, Primary


# Logical byte addresses across five independent UBOs, excluding binding padding.
# M6 line 77 (08a724504): view 480 with fog_volumes at 464, temporal 160, distortion 128.
# ShaftUniforms patches two ranges, sun and light at 0 and rays at 48. The 16 B reticle is an M7 block.
FULL = ((0, 480), (480, 640), (640, 672), (672, 736), (736, 864), (864, 880))
SPARSE = (FULL[0], (480 + 48, 480 + 112), (480 + 144, 640), FULL[2], FULL[3],
          (736, 736 + 64), (736 + 96, 864), FULL[5])
FOG_VOLUMES = 464
BASE = bytes(880)
TURN = b"".join((b"V" * 464, b"F" * 16, bytes(48), b"T" * 64, bytes(32), b"M" * 16,
                 b"S" * 16, b"L" * 16, b"Y" * 64, b"D" * 64, bytes(32), b"A" * 32, b"R" * 16))


class Queue:
    """Physical ordering for one device queue. Only B's distinct slot is modeled."""

    def __init__(self, epoch=1):
        self.epoch = epoch
        self.pending = []
        self.batches = {}
        self.gpu = bytearray(BASE)
        self.draws = []
        self.last = 0  # Local order paired with opaque wgpu::SubmissionIndex handles.

    def drop_view(self, offset, payload):
        self.pending.append((offset, payload))

    def submit(self, commands=()):
        self.last += 1
        self.batches[self.last] = self.pending + list(commands)
        self.pending = []
        return self.epoch, self.last

    def complete(self, fence):
        epoch, index = fence
        if epoch != self.epoch or index not in self.batches:
            return False
        while self.batches:
            first = next(iter(self.batches))
            if first > index:
                break
            for command in self.batches.pop(first):
                if command == "draw B":
                    self.draws.append(bytes(self.gpu))
                else:
                    start, data = command
                    self.gpu[start:start + len(data)] = data
        return True


class Slot:
    """One allocation generation. Hold the whole destination set conservatively."""

    def __init__(self, queue, mirror=BASE):
        self.queue = queue
        self.mirror = mirror
        self.fence = None
        self.open = True
        self.recording = False

    def begin(self, route, ranges, target):
        if not self.open or self.recording or self.fence:
            raise RuntimeError("unavailable")
        if ranges == SPARSE and self.mirror != BASE:
            raise ValueError("missing base")
        self.recording = True
        self.route = route
        self.copies = []
        self.todo = list(ranges)
        self.target = target

    def patch(self):
        if not self.recording:
            raise RuntimeError("no reservation")
        start, end = self.todo.pop(0)
        data = self.target[start:end]
        if self.route == "explicit":
            self.copies.append((start, data))
        else:
            # Already reserved, including when the guard drops during unwinding.
            self.mirror = None
            self.queue.drop_view(start, data)

    def check_gate(self):
        if not self.open or (self.recording and self.route == "views"):
            raise RuntimeError("gate")

    def unrelated_submit(self):
        self.check_gate()
        return self.queue.submit()

    def close(self):
        self.check_gate()
        self.open = False
        if self.recording:  # Only an explicit packet may still be under construction.
            self.finish(abort=True)
        return self.queue.epoch, self.queue.last

    def finish(self, abort=False, submit_error=False):
        # Serialized through recording the tail. No present marker doubles as a drain.
        if not self.recording or (self.todo and not abort):
            raise RuntimeError("incomplete")
        self.recording = False
        if abort and not self.queue.pending:
            self.copies.clear()
            return None
        if submit_error:
            # An index can escape even on error (wgpu_core.rs:2109–2116).
            # Stop admission. Without a proven carrier retain until teardown.
            self.open = False
            self.mirror = None
            return None
        commands = [] if abort else self.copies + ["draw B"]
        self.fence = self.queue.submit(commands)
        self.mirror = None if abort else self.target
        return self.fence

    def retire(self, fence):
        if self.queue.complete(fence) and self.fence and fence[1] >= self.fence[1]:
            self.fence = None


class LatchSubmission(unittest.TestCase):
    def test_counterexample_a_fence_and_unrelated_empty_submit(self):
        q = Queue()
        a = q.submit()
        q.drop_view(0, TURN[:480])
        # Next range fails. No B command buffer ever enters the queue.
        q.complete(a)
        self.assertEqual(q.gpu, BASE)
        self.assertEqual(q.pending, [(0, b"V" * 464 + b"F" * 16)])
        q.complete(q.submit())
        self.assertEqual(q.gpu, TURN[:480] + BASE[480:])
        self.assertEqual(q.draws, [])

    def test_late_payload_covers_every_view_dependent_byte(self):
        self.assertEqual((len(BASE), len(TURN)), (880, 880))
        self.assertEqual([end - start for start, end in FULL], [480, 160, 32, 64, 128, 16])
        for ranges in (FULL, SPARSE):
            # Disjoint and in order, and every byte the late turn changes is written.
            self.assertTrue(all(a[1] <= b[0] for a, b in zip(ranges, ranges[1:])))
            patched = bytearray(BASE)
            for start, end in ranges:
                patched[start:end] = TURN[start:end]
            self.assertEqual(patched, TURN)
        # The first 464 B alone would leave the fog mask of the base view.
        self.assertEqual(TURN[FOG_VOLUMES:FULL[0][1]], b"F" * 16)

    def test_failure_before_each_range_and_after_final_drop(self):
        for ranges, size in ((FULL, 880), (SPARSE, 768)):
            self.assertEqual(sum(end - start for start, end in ranges), size)
            for route in ("explicit", "views"):
                for count in range(len(ranges) + 1):
                    with self.subTest(size=size, route=route, written=count):
                        q = Queue()
                        slot = Slot(q)
                        a = q.submit()
                        slot.begin(route, ranges, TURN)
                        expected = bytearray(BASE)
                        for start, end in ranges[:count]:
                            slot.patch()
                            if route == "views":
                                expected[start:end] = TURN[start:end]
                                with self.assertRaisesRegex(RuntimeError, "gate"):
                                    slot.unrelated_submit()
                            else:
                                slot.unrelated_submit()
                        slot.retire(a)
                        self.assertEqual(q.gpu, BASE)
                        with self.assertRaisesRegex(RuntimeError, "unavailable"):
                            slot.begin(route, FULL, BASE)
                        drain = slot.finish(abort=True)
                        self.assertFalse(q.pending)
                        later = slot.unrelated_submit()
                        if route == "views" and count:
                            self.assertEqual(drain, (1, 2))
                            self.assertIsNone(slot.mirror)
                            with self.assertRaisesRegex(RuntimeError, "unavailable"):
                                slot.begin(route, FULL, BASE)
                            slot.retire(drain)
                            self.assertEqual(q.gpu, expected)
                            with self.assertRaisesRegex(ValueError, "missing base"):
                                slot.begin(route, SPARSE, TURN)
                        else:
                            self.assertIsNone(drain)
                            self.assertEqual(slot.mirror, BASE)
                        slot.retire(later)
                        self.assertEqual(q.gpu, expected)
                        self.assertEqual(q.draws, [])
                        # Reinitialize the same slot only after the carrier retired.
                        slot.begin(route, FULL, BASE)
                        for _ in FULL:
                            slot.patch()
                        slot.retire(slot.finish())
                        self.assertEqual(q.draws, [BASE])

    def test_close_serializes_with_partial_upload_and_captures_real_tail(self):
        for route in ("explicit", "views"):
            q = Queue()
            slot = Slot(q)
            a = q.submit()
            slot.begin(route, SPARSE, TURN)
            slot.patch()
            if route == "views":
                # Close cannot cut between guard drop and the owner's drain.
                with self.assertRaisesRegex(RuntimeError, "gate"):
                    slot.close()
                drain = slot.finish(abort=True)
                tail = slot.close()
                self.assertEqual(tail, drain)
                self.assertNotEqual(tail, a)
                slot.retire(a)
                self.assertEqual(slot.fence, drain)
            else:
                tail = slot.close()
                self.assertEqual(tail, a)
                self.assertFalse(slot.copies)
            self.assertFalse(q.pending)
            with self.assertRaisesRegex(RuntimeError, "gate"):
                slot.unrelated_submit()
            slot.retire(tail)
            self.assertIsNone(slot.fence)
            self.assertEqual(q.draws, [])

    def test_lost_or_late_presentation_does_not_undo_writes(self):
        for route in ("explicit", "views"):
            for lost in (True, False):
                with self.subTest(route=route, lost=lost):
                    view = Primary(Center((1, 1, "game", 1), 0, 0., 1., 0., None))
                    b, c = (1, 1, "game", 2), (1, 1, "game", 3)
                    q = Queue()
                    slot = Slot(q)
                    a = q.submit()
                    slot.begin(route, SPARSE, TURN)
                    for _ in SPARSE:
                        slot.patch()
                    carrier = slot.finish()
                    view.select_and_present(b, 4, .125, None)
                    marker = slot.unrelated_submit()
                    slot.retire(a)
                    if lost:
                        self.assertTrue(view.receipt(b, "lost"))
                    with self.assertRaisesRegex(RuntimeError, "unavailable"):
                        slot.begin(route, FULL, BASE)
                    self.assertEqual(view.select_and_present(c, 8, .25, None), 8 if lost else None)
                    self.assertFalse(view.receipt(b, "shown"))
                    slot.retire(marker if lost else carrier)
                    self.assertEqual(q.draws, [TURN])
                    self.assertEqual(slot.mirror, TURN)
                    self.assertEqual(view.accepted.px, 0)
                    self.assertTrue(view.receipt(c, "shown"))
                    self.assertEqual(view.accepted.px, 8)

    def test_unknown_submission_no_rescue_or_cross_epoch_retirement(self):
        old = Slot(Queue())
        a = old.queue.submit()
        old.begin("views", FULL, TURN)
        old.patch()
        old.finish(abort=True, submit_error=True)
        old.retire(a)
        self.assertIsNone(old.mirror)
        with self.assertRaisesRegex(RuntimeError, "gate"):
            old.unrelated_submit()
        with self.assertRaisesRegex(RuntimeError, "unavailable"):
            old.begin("explicit", FULL, BASE)
        self.assertTrue(old.queue.pending)
        # Confirmed device teardown, fresh queue and allocation, reused index 1.
        new = Slot(Queue(epoch=2), mirror=None)
        with self.assertRaisesRegex(ValueError, "missing base"):
            new.begin("views", SPARSE, TURN)
        new.begin("explicit", FULL, TURN)
        for _ in FULL:
            new.patch()
        fence = new.finish()
        new.retire(a)
        self.assertEqual(new.fence, (2, 1))
        self.assertEqual(new.queue.draws, [])
        new.retire(fence)
        self.assertIsNone(new.fence)
        self.assertEqual(new.queue.draws, [TURN])


if __name__ == "__main__":
    unittest.main()
