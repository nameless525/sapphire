"""WL1 body motion and per-view history. Synthetic rigid wrist samples in a BMT."""
from math import pi, tan
from struct import Struct
from typing import NamedTuple
import unittest


PREFIX = Struct("<3f4h4BII")
TAIL = Struct("<20xIII")
WRIST = (-.120, 0., .120)


class Actor(NamedTuple):
    uid: int
    phase: int
    x: float = 0.
    life: int = 1
    rig: int = 1
    clips: int = 1
    accessory: int = 0
    coverage: int = 255
    tier: str = "B"

    def key(self):
        return (self.uid, self.life, self.rig, self.clips, self.accessory, self.coverage, self.tier)

    def wire(self):
        # One test clip. The low bits of 24..32 carry the sampled frame.
        pose = PREFIX.pack(self.x, 0., 20., 0, 0, 0, 32767,
                           128, self.coverage, 0, 0, self.phase, 0)
        return pose + TAIL.pack(self.accessory, self.uid & 0x3fff, 0)


class Frame(NamedTuple):
    batches: tuple
    view: int = 1
    epoch: int = 1
    resident: bool = True  # False retains only an exact CPU recovery image.


def gather(old, current, *, alias=True, continuous=False):
    """Return prior prefixes in current draw order and bytes staged to the GPU."""
    by_key = {}
    for batch in old.batches:
        for actor in batch:
            if actor.key() in by_key:
                raise ValueError("ambiguous predecessor")
            by_key[actor.key()] = actor
    rows = []
    uploaded = 0
    for i, batch in enumerate(current.batches):
        same = old.view == current.view and old.epoch == current.epoch
        direct = (alias and same and old.resident and i < len(old.batches)
                  and tuple(x.key() for x in batch) == tuple(x.key() for x in old.batches[i]))
        if direct:
            slab = b''.join(actor.wire() for actor in old.batches[i])
            rows.extend(slab[j:j+32] for j in range(0, len(slab), 64))
            continue
        uploaded += PREFIX.size*len(batch)
        for actor in batch:
            prior = by_key.get(actor.key()) if same else None
            if prior is None and continuous:
                raise ValueError("reconstruct required")
            rows.append(prior.wire()[:32] if prior else None)
    return rows, uploaded


def wrist_motion(actor, prefix):
    def position(row):
        fields = PREFIX.unpack(row)
        return (fields[0]+WRIST[fields[-2]])/fields[2]
    return (position(actor.wire()[:32])-position(prefix))*1080/tan(pi/6)


class History:
    """One view. Serial presentation decisions, overlapping GPU readers."""
    def __init__(self, accepted):
        self.accepted = accepted
        self.readers = {}
        self.sequence = 0
        self.pending = None

    def submit(self, slot, frame):
        if self.pending is not None or slot in self.readers:
            raise BufferError("unresolved attempt or busy range")
        rows, _ = gather(self.accepted, frame)
        self.readers[slot] = self.accepted, frame
        self.sequence += 1
        self.pending = self.sequence, slot
        return rows

    def resolve(self, sequence, slot, shown):
        if self.pending != (sequence, slot):
            raise ValueError("stale receipt")
        if shown:
            self.accepted = self.readers[slot][1]
        self.pending = None


class CrowdMotionTests(unittest.TestCase):
    def test_same_current_bytes_opposite_prior_swings(self):
        still = Actor(77, 1)
        self.assertEqual((PREFIX.size, len(still.wire())), (32, 64))
        for view, phase, sign in ((1, 0, 1), (2, 2, -1)):
            old = Frame(((Actor(77, phase),),), view)
            current = Frame(((still,),), view)
            rows, _ = gather(old, current)
            self.assertAlmostEqual(wrist_motion(still, rows[0]), sign*11.224, places=3)
            self.assertEqual(gather(old, current._replace(view=3))[0], [None])

    def test_crossing_and_compaction_keep_identity(self):
        left, right = Actor(1, 0, -.25), Actor(16385, 2, .25)
        old = Frame(((left, right),))
        now = (right._replace(phase=1, x=-.25), left._replace(phase=1, x=.25))
        rows, uploaded = gather(old, Frame((now,)))
        self.assertEqual(uploaded, 64)
        self.assertEqual(rows, [right.wire()[:32], left.wire()[:32]])
        self.assertLess(wrist_motion(now[0], rows[0]), -57.)
        self.assertGreater(wrist_motion(now[1], rows[1]), 57.)
        self.assertGreater(wrist_motion(now[0], left.wire()[:32]), 0.)
        self.assertEqual(gather(old, Frame(((now[0],),)))[0], rows[:1])

    def test_lifetime_accessories_and_coverage(self):
        a = Actor(7, 0)
        prior = Frame(((a,),))
        for changes in (dict(uid=7+16384), dict(life=2), dict(accessory=1), dict(rig=2),
                        dict(clips=2), dict(coverage=128), dict(tier="C")):
            current = Frame(((a._replace(**changes),),))
            self.assertEqual(gather(prior, current)[0], [None])
            with self.assertRaisesRegex(ValueError, "reconstruct"):
                gather(prior, current, continuous=True)
        self.assertRaises(ValueError, gather, Frame(((a, a),)), prior)

    def test_failed_submission_and_recovery_keep_last_accepted_pose(self):
        def sample(phase):
            return Frame(((Actor(9, phase),),))
        accepted, rejected, next_frame = map(sample, (0, 2, 1))
        view = History(accepted)
        pinned = view.submit(0, rejected)
        self.assertRaises(BufferError, view.submit, 1, next_frame)
        view.resolve(1, 0, False)
        # The candidate's readers survive the failed presentation.
        self.assertRaises(BufferError, view.submit, 0, next_frame)
        retry = view.submit(1, next_frame)
        self.assertEqual(pinned, retry)
        self.assertNotEqual(retry, gather(rejected, next_frame)[0])
        self.assertRaises(ValueError, view.resolve, 1, 0, True)
        view.resolve(2, 1, True)
        self.assertEqual(view.accepted, next_frame)
        self.assertEqual(view.readers.pop(0), (accepted, rejected))
        self.assertEqual(view.submit(0, next_frame), gather(next_frame, next_frame)[0])
        self.assertRaises(ValueError, view.resolve, 1, 0, True)
        # Separate branch from the original accepted center after device loss.
        after_loss = next_frame._replace(epoch=2)
        self.assertEqual(gather(accepted, after_loss)[0], [None])
        restored = accepted._replace(epoch=2, resident=False)
        self.assertEqual(gather(restored, after_loss, continuous=True), (retry, 32))

    def test_unmodified_slices_and_adverse_order(self):
        old = Frame(tuple(tuple(Actor(i, i%3) for i in range(b, b+100))
                          for b in range(0, 1000, 100)))
        for changed in (0, 2, 10):
            now = Frame(tuple(tuple(a._replace(phase=1) for a in
                                    (reversed(batch) if i < changed else batch))
                              for i, batch in enumerate(old.batches)))
            control, cost = gather(old, now, alias=False)
            actual, staged = gather(old, now)
            self.assertEqual(actual, control)
            self.assertEqual((len(actual), cost, staged), (1000, 32000, changed*3200))
            self.assertEqual(sum(map(len, actual)), cost)
            self.assertEqual(gather(old._replace(resident=False), now), (control, cost))


if __name__ == "__main__":
    unittest.main()
